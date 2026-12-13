//! Capture and compare the protocol messages a client sends to the driver.
//!
//! The driver logs every message it receives when it runs as a browser
//! server with `DEBUG=pw:server:channel`, so playwright-rust and
//! playwright-python are recorded at the same point, after each has
//! serialized its call. `cargo xtask capture-conformance` records
//! playwright-python into a fixture; the `conformance` test records
//! playwright-rust and compares the two case by case.
//!
//! A case is the messages between two marker evaluations,
//! `'conformance:start:<name>'` and `'conformance:end'`, which both
//! clients send as plain expressions.
//!
//! xtask includes this file with `#[path]`.

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::{Child, Command};

const RECEIVED: &str = "\u{25C0} RECV ";
const START: &str = "'conformance:start:";
const END: &str = "'conformance:end'";

/// The page every case starts from.
pub const PAGE: &str = r##"
<ul><li>a</li><li>b</li></ul>
<button id="go">go</button>
<button id="off" disabled>off</button>
<input id="on" type="checkbox" checked>
<input id="unset" type="checkbox">
<a id="link" href="#x" data-kind="link">x</a>
<select id="pick"><option value="1">One</option><option value="2">Two</option></select>
<input id="field">
<p id="hidden" style="display:none">h</p>
<div id="box" class="box" style="width:10px;height:10px">box</div>
"##;

/// The expression that opens the case `name`.
pub fn start_marker(name: &str) -> String {
    format!("{START}{name}'")
}

/// The expression that closes the open case.
pub fn end_marker() -> &'static str {
    END
}

/// Closing stdin closes the server and its browser, which a killed server
/// could leave running. The package path is an argument, not spliced into
/// the script, so a Windows path needs no escaping.
const SERVER_SCRIPT: &str = r#"
const { chromium } = require(process.argv[1]);
(async () => {
  const server = await chromium.launchServer();
  console.log(server.wsEndpoint());
  process.stdin.resume();
  process.stdin.on('close', async () => {
    await server.close();
    process.exit(0);
  });
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
"#;

/// A Chromium browser server that logs each message it receives.
pub struct Server {
    process: Child,
    /// The WebSocket endpoint a client connects to.
    pub endpoint: String,
}

impl Server {
    /// Start a server from the driver package at `package`, logging to
    /// `log`. The log is a file, not a pipe: Node writes a file
    /// synchronously and a pipe asynchronously on macOS, where the last
    /// lines could still be in flight when the server stops.
    pub async fn start(node: &Path, package: &Path, log: &Path) -> Result<Server, String> {
        let stderr =
            std::fs::File::create(log).map_err(|e| format!("create {}: {e}", log.display()))?;
        let mut process = Command::new(node)
            .arg("-e")
            .arg(SERVER_SCRIPT)
            .arg(package)
            .env("DEBUG", "pw:server:channel")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("start {}: {e}", node.display()))?;
        let stdout = process
            .stdout
            .take()
            .ok_or("the server's stdout is not piped")?;
        let mut lines = BufReader::new(stdout).lines();
        let endpoint = tokio::time::timeout(Duration::from_secs(30), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if line.starts_with("ws://") {
                    return Some(line);
                }
            }
            None
        })
        .await;
        let failure = match endpoint {
            Ok(Some(endpoint)) => {
                // A write to a closed stdout would fail the server.
                tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
                return Ok(Server { process, endpoint });
            }
            Ok(None) => "the browser server exited without an endpoint",
            Err(_) => "no endpoint from the browser server in 30 s",
        };
        process.kill().await.ok();
        let stderr = std::fs::read_to_string(log).unwrap_or_default();
        let tail = &stderr[stderr.floor_char_boundary(stderr.len().saturating_sub(4000))..];
        Err(format!("{failure}; its stderr ends:\n{tail}"))
    }

    /// Close the server and its browser, or kill it after 10 s.
    pub async fn stop(mut self) {
        drop(self.process.stdin.take());
        if tokio::time::timeout(Duration::from_secs(10), self.process.wait())
            .await
            .is_err()
        {
            self.process.kill().await.ok();
        }
    }
}

/// Why a log could not be split into cases.
#[derive(Debug, PartialEq)]
pub enum CaptureError {
    /// A received message on this line (counted from 1) is not JSON.
    Unreadable { line: usize },
    /// A case started and did not end before the next one or the log's end.
    Unclosed(String),
    /// Two cases share a name.
    Duplicate(String),
    /// An end marker came with no case open.
    StrayEnd,
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unreadable { line } => write!(f, "log line {line} is not a JSON message"),
            Self::Unclosed(name) => write!(f, "case `{name}` has no end marker"),
            Self::Duplicate(name) => write!(f, "case `{name}` recorded twice"),
            Self::StrayEnd => write!(f, "an end marker with no case open"),
        }
    }
}

/// Every client message in a `pw:server:channel` log, in the order the
/// driver received them. Other log lines are skipped.
pub fn received_messages(log: &str) -> Result<Vec<Value>, CaptureError> {
    log.lines()
        .enumerate()
        .filter_map(|(i, line)| line.split_once(RECEIVED).map(|(_, json)| (i + 1, json)))
        .map(|(line, json)| {
            serde_json::from_str(json.trim()).map_err(|_| CaptureError::Unreadable { line })
        })
        .collect()
}

/// The messages of each case, normalized so two clients' captures compare
/// equal when they ask the driver for the same thing.
pub fn cases(messages: &[Value]) -> Result<BTreeMap<String, Vec<Value>>, CaptureError> {
    let mut cases = BTreeMap::new();
    let mut open: Option<(String, Vec<Value>)> = None;
    for message in messages {
        let expression = message["params"]["expression"]
            .as_str()
            .filter(|_| message["method"] == "evaluateExpression");
        if let Some(name) = expression
            .and_then(|e| e.strip_prefix(START))
            .and_then(|e| e.strip_suffix('\''))
        {
            if let Some((open_name, _)) = open {
                return Err(CaptureError::Unclosed(open_name));
            }
            open = Some((name.to_string(), Vec::new()));
        } else if expression == Some(END) {
            let (name, recorded) = open.take().ok_or(CaptureError::StrayEnd)?;
            let normalized = normalize(&recorded);
            if cases.insert(name.clone(), normalized).is_some() {
                return Err(CaptureError::Duplicate(name));
            }
        } else if let Some((_, recorded)) = &mut open {
            recorded.push(message.clone());
        }
    }
    match open {
        Some((name, _)) => Err(CaptureError::Unclosed(name)),
        None => Ok(cases),
    }
}

/// Params the driver fills in when a client leaves them out: a client that
/// sends one and a client that omits it ask for the same thing.
const DRIVER_DEFAULTS: &[(&str, &str, &str)] = &[("goto", "waitUntil", "load")];

/// Keep what the driver acts on: the object, the method, the params and a
/// nonzero timeout. Call ids, wall times and source locations differ on
/// every run. Methods named `__like_this__` are client bookkeeping (python's
/// `__waitInfo__` labels a wait for its trace), not a request.
fn normalize(messages: &[Value]) -> Vec<Value> {
    let mut ids = IdNumbering::default();
    messages
        .iter()
        .filter(|m| !m["method"].as_str().is_some_and(|m| m.starts_with("__")))
        .map(|m| {
            let mut kept = json!({"guid": m["guid"], "method": m["method"], "params": m["params"]});
            // The driver reads a missing timeout as 0 (`timeout ?? 0`).
            let timeout = &m["metadata"]["timeout"];
            if timeout.as_f64().is_some_and(|t| t != 0.0) {
                kept["timeout"] = timeout.clone();
            }
            for (method, key, default) in DRIVER_DEFAULTS {
                if m["method"] == *method
                    && m["params"][key] == *default
                    && let Some(params) = kept["params"].as_object_mut()
                {
                    params.remove(*key);
                }
            }
            whole_numbers_as_integers(&mut kept);
            ids.rename(&mut kept);
            kept
        })
        .collect()
}

/// Rust writes an `f64` timeout as `5000.0`, python as `5000`.
fn whole_numbers_as_integers(value: &mut Value) {
    match value {
        Value::Number(n) => {
            // `as` saturates, so a round trip also rules out the out of range.
            if let Some(f) = n.as_f64()
                && n.is_f64()
                && (f as i64) as f64 == f
            {
                *value = json!(f as i64);
            }
        }
        Value::Array(items) => items.iter_mut().for_each(whole_numbers_as_integers),
        Value::Object(map) => map.values_mut().for_each(whole_numbers_as_integers),
        _ => {}
    }
}

/// Object ids (`<type>@<32 hex digits>`) differ on every run.
#[derive(Default)]
struct IdNumbering {
    seen: BTreeMap<String, String>,
    per_type: BTreeMap<String, usize>,
}

impl IdNumbering {
    fn rename(&mut self, value: &mut Value) {
        match value {
            Value::String(s) => {
                if let Some(kind) = object_type(s) {
                    let next = self.per_type.entry(kind.to_string()).or_default();
                    let renamed = self.seen.entry(s.clone()).or_insert_with(|| {
                        *next += 1;
                        format!("{kind}#{next}")
                    });
                    *s = renamed.clone();
                }
            }
            Value::Array(items) => items.iter_mut().for_each(|v| self.rename(v)),
            Value::Object(map) => map.values_mut().for_each(|v| self.rename(v)),
            _ => {}
        }
    }
}

fn object_type(s: &str) -> Option<&str> {
    let (kind, id) = s.split_once('@')?;
    let is_type = !kind.is_empty() && kind.chars().all(|c| c.is_ascii_lowercase() || c == '-');
    let is_id = id.len() == 32 && id.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'));
    (is_type && is_id).then_some(kind)
}

/// JSON pointers to where two captures of one case differ. A message whose
/// method differs reports only its method, since its params then have
/// nothing to line up with.
pub fn differing_paths(rust: &[Value], python: &[Value]) -> Vec<String> {
    let mut paths = Vec::new();
    for i in 0..rust.len().max(python.len()) {
        match (rust.get(i), python.get(i)) {
            (Some(r), Some(p)) if r["method"] != p["method"] => {
                paths.push(format!("/{i}/method"));
            }
            (Some(r), Some(p)) => diff(r, p, &format!("/{i}"), &mut paths),
            _ => paths.push(format!("/{i}")),
        }
    }
    paths
}

fn diff(a: &Value, b: &Value, at: &str, paths: &mut Vec<String>) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
            for key in keys {
                let escaped = key.replace('~', "~0").replace('/', "~1");
                let here = format!("{at}/{escaped}");
                match (a.get(key), b.get(key)) {
                    (Some(a), Some(b)) => diff(a, b, &here, paths),
                    _ => paths.push(here),
                }
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            for i in 0..a.len().max(b.len()) {
                let here = format!("{at}/{i}");
                match (a.get(i), b.get(i)) {
                    (Some(a), Some(b)) => diff(a, b, &here, paths),
                    _ => paths.push(here),
                }
            }
        }
        (a, b) if a != b => paths.push(at.to_string()),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(kind: &str, n: u32) -> String {
        format!("{kind}@{n:032x}")
    }

    fn evaluate(guid: &str, expression: &str) -> Value {
        json!({"id": "x@1", "guid": guid, "method": "evaluateExpression",
               "params": {"expression": expression}, "metadata": {}})
    }

    fn call(guid: &str, method: &str, params: Value) -> Value {
        json!({"id": "x@2", "guid": guid, "method": method, "params": params,
               "metadata": {"wallTime": 1, "location": {"file": "a.py"}}})
    }

    #[test]
    fn received_lines_parse_and_other_lines_are_skipped() {
        let log = "\
2026-12-10T00:00:00.000Z pw:server:channel [id] 1.5 \u{25C0} RECV {\"id\":\"a@1\",\"method\":\"m\"}
2026-12-10T00:00:00.001Z pw:server:channel [id] 1.6 SEND \u{25BA} {\"id\":\"a@1\",\"result\":{}}
unrelated stderr
";

        assert_eq!(
            received_messages(log),
            Ok(vec![json!({"id": "a@1", "method": "m"})])
        );
    }

    #[test]
    fn a_received_line_that_is_not_json_is_named_by_number() {
        let log = "[id] 1.5 \u{25C0} RECV {}\n[id] 1.6 \u{25C0} RECV {\"id\":\n";

        assert_eq!(
            received_messages(log),
            Err(CaptureError::Unreadable { line: 2 })
        );
    }

    #[test]
    fn a_case_holds_only_the_messages_between_its_markers() {
        let messages = vec![
            call(&id("page", 0xaa11), "setContent", json!({})),
            evaluate(&id("frame", 0xbb22), &start_marker("count")),
            call(
                &id("frame", 0xbb22),
                "queryCount",
                json!({"selector": "li"}),
            ),
            evaluate(&id("frame", 0xbb22), end_marker()),
            call(&id("page", 0xaa11), "setContent", json!({})),
        ];

        let cases = cases(&messages).unwrap();

        assert_eq!(
            cases,
            BTreeMap::from([(
                "count".to_string(),
                vec![json!({"guid": "frame#1", "method": "queryCount",
                            "params": {"selector": "li"}})]
            )])
        );
    }

    #[test]
    fn only_the_timeout_survives_from_the_metadata() {
        let mut message = call(&id("frame", 0xbb22), "textContent", json!({}));
        message["metadata"]["timeout"] = json!(5000);
        let messages = vec![
            evaluate(&id("frame", 0xbb22), &start_marker("t")),
            message,
            evaluate(&id("frame", 0xbb22), end_marker()),
        ];

        assert_eq!(
            cases(&messages).unwrap()["t"],
            vec![
                json!({"guid": "frame#1", "method": "textContent", "params": {},
                        "timeout": 5000})
            ]
        );
    }

    #[test]
    fn a_zero_timeout_is_dropped_as_the_driver_reads_none() {
        let mut message = call(&id("frame", 0xbb22), "queryCount", json!({}));
        message["metadata"]["timeout"] = json!(0);
        let messages = vec![
            evaluate(&id("frame", 0xbb22), &start_marker("t")),
            message,
            evaluate(&id("frame", 0xbb22), end_marker()),
        ];

        assert_eq!(
            cases(&messages).unwrap()["t"],
            vec![json!({"guid": "frame#1", "method": "queryCount", "params": {}})]
        );
    }

    fn one_call(message: Value) -> Value {
        let messages = vec![
            evaluate(&id("frame", 0xbb22), &start_marker("one")),
            message,
            evaluate(&id("frame", 0xbb22), end_marker()),
        ];
        cases(&messages).unwrap()["one"][0].clone()
    }

    #[test]
    fn a_whole_number_is_written_as_an_integer() {
        let mut message = call(
            &id("frame", 0xbb22),
            "m",
            json!({"width": 800.0, "ratio": 0.5, "at": [3.0], "huge": 1e300}),
        );
        message["metadata"]["timeout"] = json!(5000.0);

        assert_eq!(
            one_call(message),
            json!({"guid": "frame#1", "method": "m",
                   "params": {"width": 800, "ratio": 0.5, "at": [3], "huge": 1e300},
                   "timeout": 5000})
        );
    }

    #[test]
    fn a_param_equal_to_the_drivers_default_is_dropped() {
        let message = call(
            &id("frame", 0xbb22),
            "goto",
            json!({"url": "u", "waitUntil": "load"}),
        );

        assert_eq!(one_call(message)["params"], json!({"url": "u"}));
    }

    #[test]
    fn a_param_other_than_the_drivers_default_is_kept() {
        let message = call(
            &id("frame", 0xbb22),
            "goto",
            json!({"url": "u", "waitUntil": "commit"}),
        );

        assert_eq!(
            one_call(message)["params"],
            json!({"url": "u", "waitUntil": "commit"})
        );
    }

    #[test]
    fn an_end_marker_with_no_case_open_is_an_error() {
        let messages = vec![evaluate(&id("frame", 0xff00), end_marker())];

        assert_eq!(cases(&messages), Err(CaptureError::StrayEnd));
    }

    #[test]
    fn object_ids_are_numbered_per_type_in_order_of_appearance() {
        let messages = vec![
            evaluate(&id("frame", 0xff00), &start_marker("ids")),
            call(
                &id("element-handle", 0xcc33),
                "evaluateExpression",
                json!({"arg": {"handles": [{"guid": id("element-handle", 0xdd44)},
                                           {"guid": id("element-handle", 0xcc33)}]}}),
            ),
            evaluate(&id("frame", 0xff00), end_marker()),
        ];

        assert_eq!(
            cases(&messages).unwrap()["ids"][0],
            json!({"guid": "element-handle#1", "method": "evaluateExpression",
                   "params": {"arg": {"handles": [{"guid": "element-handle#2"},
                                                  {"guid": "element-handle#1"}]}}})
        );
    }

    #[test]
    fn a_string_with_an_at_sign_that_is_not_an_id_is_left_alone() {
        let hex = "0123456789abcdef0123456789abcdef";
        for value in [
            "me@example".to_string(),
            format!("Ada@{hex}"),
            format!("@{hex}"),
            "frame@".to_string(),
            "cafe@f00d".to_string(),
        ] {
            let messages = vec![
                evaluate(&id("frame", 0xff00), &start_marker("text")),
                call(&id("frame", 0xff00), "fill", json!({"value": &value})),
                evaluate(&id("frame", 0xff00), end_marker()),
            ];

            assert_eq!(
                cases(&messages).unwrap()["text"][0]["params"]["value"],
                json!(&value),
                "{value}"
            );
        }
    }

    #[test]
    fn client_bookkeeping_methods_are_dropped() {
        let messages = vec![
            evaluate(&id("frame", 0xff00), &start_marker("wait")),
            call(&id("frame", 0xff00), "__waitInfo__", json!({})),
            evaluate(&id("frame", 0xff00), end_marker()),
        ];

        assert_eq!(cases(&messages).unwrap()["wait"], Vec::<Value>::new());
    }

    #[test]
    fn a_case_left_open_is_an_error() {
        let messages = vec![evaluate(&id("frame", 0xff00), &start_marker("open"))];

        assert_eq!(
            cases(&messages),
            Err(CaptureError::Unclosed("open".to_string()))
        );
    }

    #[test]
    fn a_case_opened_inside_another_leaves_the_first_unclosed() {
        let messages = vec![
            evaluate(&id("frame", 0xff00), &start_marker("first")),
            evaluate(&id("frame", 0xff00), &start_marker("second")),
            evaluate(&id("frame", 0xff00), end_marker()),
        ];

        assert_eq!(
            cases(&messages),
            Err(CaptureError::Unclosed("first".to_string()))
        );
    }

    #[test]
    fn an_error_names_the_case_or_line() {
        for (error, named) in [
            (CaptureError::Unreadable { line: 7 }, "7"),
            (CaptureError::Unclosed("open".into()), "`open`"),
            (CaptureError::Duplicate("twice".into()), "`twice`"),
        ] {
            let text = error.to_string();
            assert!(text.contains(named), "{error:?} renders as {text:?}");
        }
        assert!(!CaptureError::StrayEnd.to_string().is_empty());
    }

    #[test]
    fn a_case_recorded_twice_is_an_error() {
        let messages = vec![
            evaluate(&id("frame", 0xff00), &start_marker("twice")),
            evaluate(&id("frame", 0xff00), end_marker()),
            evaluate(&id("frame", 0xff00), &start_marker("twice")),
            evaluate(&id("frame", 0xff00), end_marker()),
        ];

        assert_eq!(
            cases(&messages),
            Err(CaptureError::Duplicate("twice".to_string()))
        );
    }

    #[test]
    fn identical_captures_have_no_differences() {
        let capture = vec![json!({"guid": "frame#1", "method": "m", "params": {"a": [1, 2]}})];

        assert_eq!(differing_paths(&capture, &capture), Vec::<String>::new());
    }

    #[test]
    fn a_differing_value_and_a_one_sided_key_are_reported_by_pointer() {
        let rust = vec![json!({"guid": "frame#1", "method": "m",
                               "params": {"value": "2", "isFunction": true}, "timeout": 30000})];
        let python = vec![json!({"guid": "frame#1", "method": "m",
                                 "params": {"valueOrLabel": "2"}, "timeout": 5000})];

        assert_eq!(
            differing_paths(&rust, &python),
            vec![
                "/0/params/isFunction",
                "/0/params/value",
                "/0/params/valueOrLabel",
                "/0/timeout",
            ]
        );
    }

    #[test]
    fn a_differing_method_hides_its_params() {
        let rust =
            vec![json!({"guid": "frame#1", "method": "querySelectorAll", "params": {"a": 1}})];
        let python = vec![json!({"guid": "frame#1", "method": "queryCount", "params": {"b": 2}})];

        assert_eq!(differing_paths(&rust, &python), vec!["/0/method"]);
    }

    #[test]
    fn a_message_only_one_client_sends_is_reported_by_index() {
        let one = json!({"guid": "frame#1", "method": "m", "params": {}});

        assert_eq!(differing_paths(&[], std::slice::from_ref(&one)), vec!["/0"]);
        assert_eq!(
            differing_paths(&[one.clone(), one.clone()], &[one]),
            vec!["/1"]
        );
    }

    #[test]
    fn array_elements_are_compared_by_position() {
        let rust = vec![json!({"guid": "frame#1", "method": "m", "params": {"o": [1, 2]}})];
        let python = vec![json!({"guid": "frame#1", "method": "m", "params": {"o": [1, 3, 4]}})];

        assert_eq!(
            differing_paths(&rust, &python),
            vec!["/0/params/o/1", "/0/params/o/2"]
        );
    }

    #[test]
    fn a_pointer_escapes_slash_and_tilde_in_keys() {
        let rust = vec![json!({"guid": "frame#1", "method": "m", "params": {"a/b~c": 1}})];
        let python = vec![json!({"guid": "frame#1", "method": "m", "params": {"a/b~c": 2}})];

        assert_eq!(differing_paths(&rust, &python), vec!["/0/params/a~1b~0c"]);
    }
}
