use crate::conformance_capture::{
    PAGE, Server, cases, differing_paths, end_marker, received_messages, start_marker,
};
use playwright_rs::protocol::{Page, Playwright, Viewport};
use playwright_rs::{PLAYWRIGHT_VERSION, expect, expect_page};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const FIXTURE: &str = include_str!("../fixtures/conformance/playwright-python.json");

struct Departure {
    case: &'static str,
    why: &'static str,
    /// What playwright-rust sends, so a change that still differs from
    /// python fails as surely as one that matches it.
    rust: Vec<Value>,
}

const DEFAULT_TIMEOUT: &str = "a hard-coded 30 s instead of the page's default timeout";

/// Where playwright-rust is known to send something other than
/// playwright-python. Fixing one fails the test until its entry goes.
fn departures() -> Vec<Departure> {
    let getter = |method: &str, params: Value| {
        vec![json!({"guid": "frame#1", "method": method, "params": params, "timeout": 30000})]
    };
    let on_box = json!({"selector": "#box", "strict": true});
    let attribute = json!({"name": "data-kind", "selector": "#link", "strict": true});
    vec![
        Departure {
            case: "bounding_box",
            why: "queries without waiting or strict mode, with a hard-coded 30 s, and \
                  never disposes the handle",
            rust: vec![
                json!({"guid": "frame#1", "method": "querySelector",
                       "params": {"selector": "#box"}}),
                json!({"guid": "handle#1", "method": "boundingBox", "params": {},
                       "timeout": 30000}),
            ],
        },
        Departure {
            case: "get_attribute",
            why: DEFAULT_TIMEOUT,
            rust: getter("getAttribute", attribute),
        },
        Departure {
            case: "inner_html",
            why: DEFAULT_TIMEOUT,
            rust: getter("innerHTML", on_box.clone()),
        },
        Departure {
            case: "inner_text",
            why: DEFAULT_TIMEOUT,
            rust: getter("innerText", on_box.clone()),
        },
        Departure {
            case: "is_visible",
            why: "a hard-coded 30 s where python sends no timeout",
            rust: getter("isVisible", on_box.clone()),
        },
        Departure {
            case: "select_option",
            why: "a string goes as value, matching only an option's value, not valueOrLabel",
            rust: vec![json!({"guid": "frame#1", "method": "selectOption",
                              "params": {"options": [{"value": "2"}], "selector": "#pick",
                                         "strict": true},
                              "timeout": 5000})],
        },
        Departure {
            case: "text_content",
            why: DEFAULT_TIMEOUT,
            rust: getter("textContent", on_box),
        },
    ]
}

fn fixture() -> Value {
    serde_json::from_str(FIXTURE).expect("the fixture is JSON")
}

#[test]
fn the_python_fixture_was_captured_against_the_pinned_driver() {
    assert_eq!(
        fixture()["driver"],
        PLAYWRIGHT_VERSION,
        "regenerate it with `cargo run -p xtask -- capture-conformance`"
    );
}

#[test]
fn each_departure_names_a_distinct_case() {
    let fixture = fixture();
    let mut seen = BTreeSet::new();
    let (mut stale, mut repeated) = (Vec::new(), Vec::new());
    for departure in departures() {
        if fixture["cases"].get(departure.case).is_none() {
            stale.push(departure.case);
        }
        if !seen.insert(departure.case) {
            repeated.push(departure.case);
        }
    }

    assert_eq!(
        (stale, repeated),
        (vec![], vec![]),
        "(no such case, listed twice)"
    );
}

#[tokio::test]
async fn each_case_sends_what_playwright_python_sends() {
    let python: BTreeMap<String, Vec<Value>> =
        serde_json::from_value(fixture()["cases"].clone()).expect("cases by name");
    let rust = capture().await;
    let departures = departures();

    assert_eq!(
        rust.keys().collect::<Vec<_>>(),
        python.keys().collect::<Vec<_>>(),
        "the Rust and Python case lists differ; add the case to both, then \
         `cargo run -p xtask -- capture-conformance`"
    );
    let mut problems = Vec::new();
    for (name, python) in &python {
        let rust = &rust[name];
        let from_python = differing_paths(rust, python);
        let problem = match departures.iter().find(|d| d.case == name) {
            Some(d) if !differing_paths(rust, &d.rust).is_empty() => {
                format!(
                    "{name} no longer sends what its departure records ({})",
                    d.why
                )
            }
            Some(_) if from_python.is_empty() => {
                format!("{name} now matches python; delete its departure")
            }
            None if !from_python.is_empty() => {
                format!("{name} differs from python at {from_python:?}")
            }
            _ => continue,
        };
        problems.push(format!(
            "{problem}\n  rust:   {}\n  python: {}",
            Value::from(rust.clone()),
            Value::from(python.clone()),
        ));
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

async fn capture() -> BTreeMap<String, Vec<Value>> {
    crate::common::init_tracing();
    let dir = tempfile::tempdir().expect("temp dir");
    let log = dir.path().join("server.log");
    let (node, package) = crate::common::driver_node_and_package();
    let server = Server::start(&node, &package, &log)
        .await
        .unwrap_or_else(|e| panic!("{e}"));

    let result: playwright_rs::Result<()> = async {
        let playwright = Playwright::launch().await?;
        let browser = playwright
            .chromium()
            .connect(&server.endpoint, None)
            .await?;
        let ran = run_cases(&browser.new_page().await?).await;
        browser.close().await.ok();
        playwright.shutdown().await.ok();
        ran
    }
    .await;
    server.stop().await;
    result.expect("run the cases");

    let log = std::fs::read_to_string(&log).expect("read the server log");
    let messages = received_messages(&log).unwrap_or_else(|e| panic!("{e}"));
    cases(&messages).unwrap_or_else(|e| panic!("{e}"))
}

async fn case(page: &Page, name: &str) -> playwright_rs::Result<()> {
    page.set_content(PAGE, None).await?;
    page.evaluate_expression(&start_marker(name)).await
}

async fn end(page: &Page) -> playwright_rs::Result<()> {
    page.evaluate_expression(end_marker()).await
}

/// Keep in step with `crates/xtask/conformance.py`, which runs the same
/// cases through playwright-python. The timeouts are set so that a call
/// which ignores them sends its own.
async fn run_cases(page: &Page) -> playwright_rs::Result<()> {
    page.set_default_timeout(5000.0).await;
    page.set_default_navigation_timeout(7000.0).await;

    case(page, "bounding_box").await?;
    page.locator("#box").bounding_box().await?;
    end(page).await?;

    case(page, "click").await?;
    page.locator("#go").click(None).await?;
    end(page).await?;

    case(page, "count").await?;
    page.locator("li").count().await?;
    end(page).await?;

    case(page, "evaluate_value").await?;
    page.evaluate_value("document.title").await?;
    end(page).await?;

    case(page, "expect_page_to_have_title").await?;
    expect_page(page).to_have_title("").await?;
    end(page).await?;

    case(page, "expect_page_to_have_title_regex").await?;
    expect_page(page).to_have_title_regex("^$").await?;
    end(page).await?;

    case(page, "expect_page_to_have_url").await?;
    expect_page(page).to_have_url("about:blank").await?;
    end(page).await?;

    case(page, "expect_page_to_have_url_regex").await?;
    expect_page(page).to_have_url_regex("^about:").await?;
    end(page).await?;

    case(page, "expect_page_to_match_aria_snapshot").await?;
    expect_page(page)
        .to_match_aria_snapshot(r#"- button "go""#)
        .await?;
    end(page).await?;

    case(page, "expect_to_be_checked").await?;
    expect(page.locator("#on")).to_be_checked().await?;
    end(page).await?;

    case(page, "expect_to_be_disabled").await?;
    expect(page.locator("#off")).to_be_disabled().await?;
    end(page).await?;

    case(page, "expect_to_be_editable").await?;
    expect(page.locator("#field")).to_be_editable().await?;
    end(page).await?;

    case(page, "expect_to_be_enabled").await?;
    expect(page.locator("#go")).to_be_enabled().await?;
    end(page).await?;

    case(page, "expect_to_contain_text").await?;
    expect(page.locator("#box")).to_contain_text("bo").await?;
    end(page).await?;

    case(page, "expect_to_contain_text_regex").await?;
    expect(page.locator("#box"))
        .to_contain_text_regex("o")
        .await?;
    end(page).await?;

    case(page, "expect_to_be_hidden").await?;
    expect(page.locator("#hidden")).to_be_hidden().await?;
    end(page).await?;

    case(page, "expect_to_be_visible").await?;
    expect(page.locator("#box")).to_be_visible().await?;
    end(page).await?;

    case(page, "expect_to_have_attribute").await?;
    expect(page.locator("#link"))
        .to_have_attribute("data-kind", "link")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_class").await?;
    expect(page.locator("#box")).to_have_class("box").await?;
    end(page).await?;

    case(page, "expect_to_have_class_regex").await?;
    expect(page.locator("#box"))
        .to_have_class_regex("^bo")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_css").await?;
    expect(page.locator("#box"))
        .to_have_css("width", "10px")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_css_pseudo").await?;
    expect(page.locator("#box"))
        .to_have_css_pseudo("content", "none", "before")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_css_regex").await?;
    expect(page.locator("#box"))
        .to_have_css_regex("width", "px$")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_count").await?;
    expect(page.locator("li")).to_have_count(2).await?;
    end(page).await?;

    case(page, "expect_to_have_inner_text").await?;
    expect(page.locator("#box"))
        .use_inner_text(true)
        .to_have_text("box")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_text").await?;
    expect(page.locator("#box")).to_have_text("box").await?;
    end(page).await?;

    case(page, "expect_to_have_text_regex").await?;
    expect(page.locator("#box"))
        .to_have_text_regex("^bo")
        .await?;
    end(page).await?;

    case(page, "expect_to_have_value").await?;
    expect(page.locator("#field")).to_have_value("").await?;
    end(page).await?;

    case(page, "expect_to_have_value_regex").await?;
    expect(page.locator("#field"))
        .to_have_value_regex("^$")
        .await?;
    end(page).await?;

    case(page, "expect_to_be_unchecked").await?;
    expect(page.locator("#unset")).to_be_unchecked().await?;
    end(page).await?;

    case(page, "expect_not_to_be_checked").await?;
    expect(page.locator("#unset")).not().to_be_checked().await?;
    end(page).await?;

    case(page, "get_attribute").await?;
    page.locator("#link").get_attribute("data-kind").await?;
    end(page).await?;

    case(page, "inner_html").await?;
    page.locator("#box").inner_html().await?;
    end(page).await?;

    case(page, "inner_text").await?;
    page.locator("#box").inner_text().await?;
    end(page).await?;

    case(page, "is_visible").await?;
    page.locator("#box").is_visible().await?;
    end(page).await?;

    case(page, "keyboard_press").await?;
    page.keyboard().press("Tab", None).await?;
    end(page).await?;

    case(page, "press").await?;
    page.locator("#field").press("Enter", None).await?;
    end(page).await?;

    case(page, "select_option").await?;
    page.locator("#pick").select_option("2", None).await?;
    end(page).await?;

    case(page, "set_viewport_size").await?;
    page.set_viewport_size(Viewport {
        width: 800,
        height: 600,
    })
    .await?;
    end(page).await?;

    case(page, "text_content").await?;
    page.locator("#box").text_content().await?;
    end(page).await?;

    // Last, since it leaves about:blank.
    case(page, "goto").await?;
    page.goto("data:text/html,<p>x</p>", None).await?;
    end(page).await
}
