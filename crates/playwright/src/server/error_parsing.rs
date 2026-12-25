//! Classification of Playwright protocol error responses into `Error` values.
//!
//! Pure functions split out from the async connection machinery so they can be
//! unit-tested (and mutation-tested) without a live server.

use crate::error::Error;
use crate::server::connection::{ErrorPayload, ExpectErrorDetails};

/// Detects if an error message indicates a browser installation issue
fn is_browser_installation_error(message: &str) -> bool {
    message.contains("Looks like Playwright")
        || message.contains("Executable doesn't exist")
        || message.contains("not installed")
        || message.contains("Please run")
}

/// Extracts browser name from error message
fn extract_browser_name(message: &str) -> &str {
    // Check in priority order (specific to generic)
    if message.contains("chromium") {
        "chromium"
    } else if message.contains("firefox") {
        "firefox"
    } else if message.contains("webkit") {
        "webkit"
    } else {
        // If we can't detect the browser, use a generic message
        "browsers"
    }
}

pub(crate) fn parse_protocol_error(
    payload: ErrorPayload,
    details: Option<serde_json::Value>,
    log: &[String],
) -> Error {
    // Auto-retrying assertions (`Frame.expect`) report a mismatch or timeout via
    // structured `errorDetails`. The 1.61 driver attaches `errorDetails` to
    // EVERY error thrown from `expect`, though — including infrastructure
    // failures such as the target closing mid-retry — for which it is an empty
    // `{}`. Only a genuine assertion result populates a field, so classify on
    // content: an empty details object is a real error and falls through to the
    // generic handling below.
    //
    // The details arrive as raw JSON and are parsed best-effort: a shape we can't
    // interpret (e.g. a future driver's wire change) is treated as no details, so
    // the error still surfaces (as a protocol error) rather than being lost.
    if let Some(details) =
        details.and_then(|v| serde_json::from_value::<ExpectErrorDetails>(v).ok())
        && (details.timed_out.is_some()
            || details.custom_error_message.is_some()
            || details.received.is_some())
    {
        // The driver reports a target that closed mid-assertion as a custom
        // message on the assertion, but it is no assertion failure.
        if let Some(message) = details.custom_error_message.as_deref()
            && message.contains(TARGET_CLOSED)
        {
            return Error::ProtocolError(message.to_string());
        }
        // Once a check has run, the message is that check's result, and only
        // the call log's last line says that the target closed.
        if log.last().is_some_and(|line| line.ends_with(TARGET_CLOSED)) {
            return Error::ProtocolError(TARGET_CLOSED.to_string());
        }
        let timed_out = details.timed_out.unwrap_or(false);
        let message = assertion_message(details, log).unwrap_or(payload.message);
        return if timed_out {
            Error::AssertionTimeout(message)
        } else {
            Error::AssertionFailed(message)
        };
    }

    // Detect browser installation errors
    // Playwright server sends errors with messages like:
    // "Looks like Playwright Test or Playwright was just installed or updated."
    // or "browserType.launch: Executable doesn't exist at /path/to/chromium"

    let message = &payload.message;

    // Check for browser installation errors
    if is_browser_installation_error(message) {
        let browser_name = extract_browser_name(message);

        return Error::BrowserNotInstalled {
            browser_name: browser_name.to_string(),
            message: message.clone(),
            playwright_version: crate::PLAYWRIGHT_VERSION.to_string(),
        };
    }

    let message = format!(
        "{}{} \n {}",
        payload.message,
        format_call_log(log),
        payload.stack.unwrap_or_default()
    );

    // Action/navigation timeouts (e.g. `locator.click` exceeding its timeout)
    // arrive as a plain error with `name: "TimeoutError"`, distinct from the
    // `errorDetails`-carrying timeouts `expect` reports above.
    if payload.name.as_deref() == Some("TimeoutError") {
        return Error::Timeout(message);
    }

    // Default: return as protocol error
    Error::ProtocolError(message)
}

/// The call log as Playwright's other clients append it to an error message;
/// empty when no line has text.
fn format_call_log(log: &[String]) -> String {
    if log.iter().all(String::is_empty) {
        return String::new();
    }
    format!("\nCall log:\n{}\n", log.join("\n"))
}

/// The driver's message for a closed page, context, or browser, when the
/// close gave no reason of its own.
const TARGET_CLOSED: &str = "Target page, context or browser has been closed";

/// What a failed `expect` found, in the order playwright-python prints it:
/// the driver's own message, the value received, the aria snapshot, and the
/// call log. `None` when the driver sent none of them.
fn assertion_message(details: ExpectErrorDetails, log: &[String]) -> Option<String> {
    let mut parts = Vec::new();
    parts.extend(details.custom_error_message);
    if let Some(received) = details.received {
        if let Some(value) = received.get("value") {
            parts.push(format!(
                "Actual value: {}",
                crate::protocol::parse_value(value, None)
            ));
        }
        if let Some(snapshot) = received.get("ariaSnapshot").and_then(|s| s.as_str()) {
            parts.push(format!("Aria snapshot:\n{snapshot}"));
        }
    }
    if !log.is_empty() {
        parts.push(format!("Call log:\n{}", log.join("\n")));
    }
    (!parts.is_empty()).then(|| parts.join("\n"))
}

/// Verdict carried in an `expect` **result body**, if any.
///
/// Playwright 1.61+ reports a failed assertion as a protocol error carrying
/// `errorDetails` and returns no result on success: the server applies `isNot`
/// itself, so a successful call already means the assertion held, and there is
/// no verdict to read. A `<= 1.60` server instead answers with a
/// `{ matches: bool }` *result* and no error, leaving `isNot` for the client to
/// apply — discarding that body makes a failed assertion return `Ok(())`.
///
/// Only reachable via `BrowserType::connect` to a version-mismatched remote,
/// which does no version negotiation. Belt-and-suspenders: a stale server
/// should fail loudly rather than pass silently.
///
/// Returns `None` when the body carries no boolean `matches` (the 1.61+ shape),
/// or `Some(assertion_held)` for a legacy body.
pub(crate) fn legacy_expect_verdict(result: &serde_json::Value, is_not: bool) -> Option<bool> {
    let matches = result.get("matches")?.as_bool()?;
    // The old protocol reports whether the *expression* matched; the client
    // applies negation. A negated assertion holds precisely when it did not.
    Some(matches != is_not)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(payload: ErrorPayload, details: Option<serde_json::Value>) -> Error {
        parse_protocol_error(payload, details, &[])
    }

    fn payload(message: &str) -> ErrorPayload {
        ErrorPayload {
            message: message.to_string(),
            name: None,
            stack: None,
        }
    }

    fn details(
        timed_out: Option<bool>,
        custom: Option<&str>,
        received: Option<serde_json::Value>,
    ) -> serde_json::Value {
        serde_json::to_value(ExpectErrorDetails {
            timed_out,
            custom_error_message: custom.map(str::to_string),
            received,
        })
        .unwrap()
    }

    #[test]
    fn expect_details_timed_out_maps_to_assertion_timeout() {
        let err = parse(
            payload("timeout"),
            Some(details(Some(true), Some("nope"), None)),
        );
        assert!(matches!(err, Error::AssertionTimeout(msg) if msg == "nope"));
    }

    #[test]
    fn expect_details_timed_out_alone_maps_to_assertion_timeout() {
        // A timeout before any intermediate result: `timedOut` set, no custom
        // message, no `received`. Must still classify as a timeout.
        let err = parse(payload("timed out"), Some(details(Some(true), None, None)));
        assert!(matches!(err, Error::AssertionTimeout(msg) if msg == "timed out"));
    }

    #[test]
    fn expect_details_without_timeout_maps_to_assertion_failed() {
        let err = parse(
            payload("base"),
            Some(details(Some(false), Some("nope"), None)),
        );
        assert!(matches!(err, Error::AssertionFailed(msg) if msg == "nope"));
    }

    #[test]
    fn a_received_value_is_reported_parsed() {
        let err = parse(
            payload("Expect failed"),
            Some(details(
                None,
                None,
                Some(serde_json::json!({ "value": { "s": "/Path/Two" } })),
            )),
        );

        assert!(
            matches!(&err, Error::AssertionFailed(msg) if msg == r#"Actual value: "/Path/Two""#),
            "{err:?}"
        );
    }

    #[test]
    fn the_message_carries_each_part_the_driver_sent_in_order() {
        let err = parse_protocol_error(
            payload("Expect failed"),
            Some(details(
                Some(true),
                Some("nope"),
                Some(serde_json::json!({ "value": { "n": 1 }, "ariaSnapshot": "- heading" })),
            )),
            &[
                "  - waiting for locator('#a')".to_string(),
                "    unexpected value 1".to_string(),
            ],
        );

        let expected = "nope\nActual value: 1\nAria snapshot:\n- heading\n\
                        Call log:\n  - waiting for locator('#a')\n    unexpected value 1";
        assert!(
            matches!(&err, Error::AssertionTimeout(msg) if msg == expected),
            "{err:?}"
        );
    }

    #[test]
    fn a_closed_target_is_a_protocol_error_not_an_assertion() {
        let closed = "Target page, context or browser has been closed";

        let err = parse(
            payload("Expect failed"),
            Some(details(None, Some(closed), None)),
        );

        assert!(
            matches!(&err, Error::ProtocolError(msg) if msg == closed),
            "{err:?}"
        );
    }

    #[test]
    fn a_target_closed_after_a_first_check_is_a_protocol_error() {
        let received = serde_json::json!({ "ariaSnapshot": "- link" });
        let details = details(None, Some("element(s) not found"), Some(received));

        let err = parse_protocol_error(
            payload("Expect failed"),
            Some(details),
            &[
                "  - waiting for locator('#a')".to_string(),
                "  - Target page, context or browser has been closed".to_string(),
            ],
        );

        assert!(
            matches!(&err, Error::ProtocolError(msg) if msg == TARGET_CLOSED),
            "{err:?}"
        );
    }

    #[test]
    fn a_value_that_quotes_the_closed_message_is_still_an_assertion() {
        let err = parse_protocol_error(
            payload("Expect failed"),
            Some(details(Some(true), Some("nope"), None)),
            &[
                "    unexpected value \"Target page, context or browser has been closed\""
                    .to_string(),
            ],
        );

        assert!(matches!(err, Error::AssertionTimeout(_)), "{err:?}");
    }

    #[test]
    fn expect_details_with_only_received_maps_to_assertion_failed() {
        // `received` present but no timeout / custom message → assertion failure,
        // not a timeout.
        let err = parse(
            payload("mismatch"),
            Some(details(None, None, Some(serde_json::json!({ "value": 1 })))),
        );
        assert!(matches!(err, Error::AssertionFailed(_)));
    }

    #[test]
    fn timeout_error_name_maps_to_timeout() {
        let mut payload = payload("locator.click: Timeout 30000ms exceeded.");
        payload.name = Some("TimeoutError".to_string());
        let err = parse(payload, None);
        assert!(
            matches!(err, Error::Timeout(msg) if msg.starts_with("locator.click: Timeout 30000ms exceeded."))
        );
    }

    #[test]
    fn a_timeout_carries_the_call_log_between_message_and_stack() {
        let err = parse_protocol_error(
            ErrorPayload {
                message: "Timeout 50ms exceeded.".to_string(),
                name: Some("TimeoutError".to_string()),
                stack: Some("TimeoutError: at click".to_string()),
            },
            None,
            &[
                "  - waiting for locator('#a')".to_string(),
                "    - locator resolved to <a>".to_string(),
            ],
        );

        let expected = "Timeout 50ms exceeded.\nCall log:\n  - waiting for locator('#a')\n    \
                        - locator resolved to <a>\n \n TimeoutError: at click";
        assert!(
            matches!(&err, Error::Timeout(msg) if msg == expected),
            "{err:?}"
        );
    }

    #[test]
    fn a_protocol_error_carries_the_call_log_between_message_and_stack() {
        let err = parse_protocol_error(
            ErrorPayload {
                message: "Cannot navigate to invalid URL".to_string(),
                name: Some("Error".to_string()),
                stack: Some("Error: at goto".to_string()),
            },
            None,
            &[r#"  - navigating to "nope", waiting until "load""#.to_string()],
        );

        let expected = "Cannot navigate to invalid URL\nCall log:\n  - navigating to \"nope\", \
                        waiting until \"load\"\n \n Error: at goto";
        assert!(
            matches!(&err, Error::ProtocolError(msg) if msg == expected),
            "{err:?}"
        );
    }

    #[test]
    fn a_log_of_empty_lines_adds_nothing() {
        let err = parse_protocol_error(payload("boom"), None, &[String::new(), String::new()]);
        assert!(
            matches!(&err, Error::ProtocolError(msg) if msg == "boom \n "),
            "{err:?}"
        );
    }

    #[test]
    fn no_details_is_a_plain_protocol_error() {
        let err = parse(payload("boom"), None);
        assert!(matches!(err, Error::ProtocolError(_)));
    }

    #[test]
    fn empty_expect_details_is_a_protocol_error_not_an_assertion() {
        let err = parse(
            payload("Target page, context or browser has been closed"),
            Some(serde_json::json!({})),
        );
        assert!(matches!(err, Error::ProtocolError(_)));
    }

    #[test]
    fn unparseable_expect_details_degrade_to_a_protocol_error() {
        // A future driver could send an `errorDetails` shape we can't interpret
        // (here `timedOut` as a number). It must not be lost — the error still
        // surfaces, as a protocol error, rather than hanging the caller.
        let err = parse(payload("boom"), Some(serde_json::json!({ "timedOut": 1 })));
        assert!(matches!(err, Error::ProtocolError(_)));
    }

    #[test]
    fn no_details_still_detects_browser_install_errors() {
        let err = parse(payload("Executable doesn't exist for chromium"), None);
        assert!(matches!(err, Error::BrowserNotInstalled { .. }));
    }

    #[test]
    fn each_install_error_phrase_is_detected_independently() {
        // Each phrase alone must trip detection, so an `||` -> `&&` regression
        // (which would require two phrases at once) breaks at least one case.
        assert!(is_browser_installation_error(
            "Looks like Playwright was just installed"
        ));
        assert!(is_browser_installation_error(
            "Executable doesn't exist at /x"
        ));
        assert!(is_browser_installation_error(
            "the browser is not installed"
        ));
        assert!(is_browser_installation_error(
            "Please run playwright install"
        ));
        assert!(!is_browser_installation_error("an unrelated failure"));
    }

    #[test]
    fn browser_name_extracted_per_engine() {
        assert_eq!(extract_browser_name("launching firefox failed"), "firefox");
        assert_eq!(extract_browser_name("webkit missing"), "webkit");
        assert_eq!(extract_browser_name("chromium gone"), "chromium");
        assert_eq!(extract_browser_name("something generic"), "browsers");
    }

    // --- legacy_expect_verdict: <= 1.60 servers report the outcome in the body

    #[test]
    fn legacy_body_reports_a_plain_assertion_holding_or_failing() {
        let matched = serde_json::json!({ "matches": true });
        let missed = serde_json::json!({ "matches": false });
        assert_eq!(legacy_expect_verdict(&matched, false), Some(true));
        assert_eq!(legacy_expect_verdict(&missed, false), Some(false));
    }

    #[test]
    fn legacy_body_applies_is_not_client_side() {
        // A negated assertion holds precisely when the expression did NOT match.
        let matched = serde_json::json!({ "matches": true });
        let missed = serde_json::json!({ "matches": false });
        assert_eq!(legacy_expect_verdict(&matched, true), Some(false));
        assert_eq!(legacy_expect_verdict(&missed, true), Some(true));
    }

    #[test]
    fn modern_body_carries_no_verdict_to_read() {
        // 1.61+ success: nothing (or an empty object) comes back, and a failure
        // would have arrived as an error instead. Nothing to second-guess.
        for body in [
            serde_json::Value::Null,
            serde_json::json!({}),
            serde_json::json!({ "other": 1 }),
        ] {
            assert_eq!(legacy_expect_verdict(&body, false), None);
            assert_eq!(legacy_expect_verdict(&body, true), None);
        }
    }

    #[test]
    fn non_boolean_matches_is_not_a_verdict() {
        // Drifted or hostile shape: degrade to "no verdict" rather than guess.
        for body in [
            serde_json::json!({ "matches": "true" }),
            serde_json::json!({ "matches": 1 }),
            serde_json::json!({ "matches": serde_json::Value::Null }),
        ] {
            assert_eq!(legacy_expect_verdict(&body, false), None);
        }
    }
}
