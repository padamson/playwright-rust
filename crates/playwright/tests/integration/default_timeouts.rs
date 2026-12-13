use crate::test_server::TestServer;
use futures_util::future::{LocalBoxFuture, join_all};
use playwright_rs::protocol::{DragToOptions, Page, PressSequentiallyOptions};
use playwright_rs::{Error, FilePayload, Result};
use std::fmt::Debug;
use std::future::Future;
use std::path::PathBuf;
use std::time::Duration;
use tokio::time::error::Elapsed;

type Outcome<T> = std::result::Result<Result<T>, Elapsed>;

/// Bounds each call, so a default that never arrived fails the test by name
/// instead of waiting out the 30 s it fell back to.
const OUTER_LIMIT: Duration = Duration::from_secs(10);

async fn click_missing(page: &Page) -> Outcome<()> {
    tokio::time::timeout(OUTER_LIMIT, page.locator("#missing").click(None)).await
}

fn timed_out_at<T>(outcome: &Outcome<T>, ms: u32) -> bool {
    let limit = format!("Timeout {ms}ms exceeded");
    matches!(outcome, Ok(Err(Error::Timeout(message))) if message.contains(&limit))
}

#[track_caller]
fn assert_timed_out_at<T: Debug>(outcome: &Outcome<T>, ms: u32) {
    assert!(timed_out_at(outcome, ms), "{outcome:?}");
}

/// `/slow.html` answers after 500 ms, so under a shorter limit the
/// navigation can only end by timing out.
async fn goto_slow(page: &Page, server: &TestServer) -> Outcome<()> {
    let url = format!("{}/slow.html", server.url());
    tokio::time::timeout(OUTER_LIMIT, async { page.goto(&url, None).await.map(drop) }).await
}

#[tokio::test]
async fn a_popup_takes_its_contexts_default_timeout() {
    let (_pw, browser, context) = crate::common::setup_context().await;
    context.set_default_timeout(50.0).await;
    let page = context.new_page().await.expect("new page");
    let waiter = page.expect_popup(Some(5000.0)).await.expect("waiter");
    page.evaluate::<()>("() => { window.open('about:blank'); }", ())
        .await
        .expect("open a popup");
    let popup = waiter.wait().await.expect("popup");

    let outcome = click_missing(&popup).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 50);
}

#[tokio::test]
async fn a_context_default_timeout_set_after_a_page_opened_reaches_it() {
    let (_pw, browser, context) = crate::common::setup_context().await;
    let page = context.new_page().await.expect("new page");
    context.set_default_timeout(50.0).await;

    let outcome = click_missing(&page).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 50);
}

#[tokio::test]
async fn a_pages_own_default_timeout_outlives_a_later_context_default() {
    let (_pw, browser, context) = crate::common::setup_context().await;
    let page = context.new_page().await.expect("new page");
    page.set_default_timeout(50.0).await;
    context.set_default_timeout(20_000.0).await;

    let outcome = click_missing(&page).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 50);
}

#[tokio::test]
async fn a_pages_default_timeout_bounds_navigation_given_no_navigation_default() {
    let server = TestServer::start().await;
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_default_timeout(100.0).await;

    let outcome = goto_slow(&page, &server).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 100);
}

/// The default timeout is set second, so a navigation setter that wrote the
/// default timeout instead would lose its 100 ms.
#[tokio::test]
async fn a_pages_navigation_default_outranks_its_default_timeout() {
    let server = TestServer::start().await;
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_default_navigation_timeout(100.0).await;
    page.set_default_timeout(20_000.0).await;

    let outcome = goto_slow(&page, &server).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 100);
}

/// The default timeout is set second, so a navigation setter that wrote the
/// default timeout instead would lose its 100 ms.
#[tokio::test]
async fn a_contexts_navigation_default_outranks_its_default_timeout() {
    let server = TestServer::start().await;
    let (_pw, browser, context) = crate::common::setup_context().await;
    let page = context.new_page().await.expect("new page");
    context.set_default_navigation_timeout(100.0).await;
    context.set_default_timeout(20_000.0).await;

    let outcome = goto_slow(&page, &server).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 100);
}

#[tokio::test]
async fn a_pages_default_timeout_reaches_the_calls_given_no_timeout() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_default_timeout(50.0).await;
    let missing = page.locator("#missing");
    let file = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let payload = || FilePayload::new("a.txt", "text/plain", b"a".to_vec());
    let typing = PressSequentiallyOptions::builder().delay(1.0).build();
    let forced = DragToOptions::builder().force(true).build();
    let files = [&file];
    let payloads = [payload()];

    let calls: Vec<(&str, LocalBoxFuture<Result<()>>)> = vec![
        ("text_content", call(missing.text_content())),
        ("inner_text", call(missing.inner_text())),
        ("inner_html", call(missing.inner_html())),
        ("get_attribute", call(missing.get_attribute("id"))),
        ("is_enabled", call(missing.is_enabled())),
        ("is_disabled", call(missing.is_disabled())),
        ("is_checked", call(missing.is_checked())),
        ("is_editable", call(missing.is_editable())),
        ("focus", call(missing.focus())),
        ("blur", call(missing.blur())),
        ("input_value", call(missing.input_value(None))),
        ("select_option", call(missing.select_option("x", None))),
        (
            "dispatch_event",
            call(missing.dispatch_event("click", None)),
        ),
        ("aria_snapshot", call(missing.aria_snapshot(None))),
        ("aria_snapshot_json", call(missing.aria_snapshot_json(None))),
        (
            "set_input_files",
            call(missing.set_input_files(&file, None)),
        ),
        (
            "set_input_files_multiple",
            call(missing.set_input_files_multiple(&files, None)),
        ),
        (
            "set_input_files_payload",
            call(missing.set_input_files_payload(payload(), None)),
        ),
        (
            "set_input_files_payload_multiple",
            call(missing.set_input_files_payload_multiple(&payloads, None)),
        ),
        (
            "press_sequentially",
            call(missing.press_sequentially("x", None)),
        ),
        (
            "press_sequentially with options",
            call(missing.press_sequentially("x", typing)),
        ),
        (
            "drag_and_drop",
            call(page.drag_and_drop("#missing", "#gone", None)),
        ),
        (
            "drag_and_drop with options",
            call(page.drag_and_drop("#missing", "#gone", forced)),
        ),
    ];
    let (names, pending): (Vec<_>, Vec<_>) = calls.into_iter().unzip();
    let outcomes = join_all(
        pending
            .into_iter()
            .map(|call| tokio::time::timeout(OUTER_LIMIT, call)),
    )
    .await;
    browser.close().await.ok();

    let wrong: Vec<String> = names
        .iter()
        .zip(&outcomes)
        .filter(|(_, outcome)| !timed_out_at(outcome, 50))
        .map(|(name, outcome)| format!("{name}: {outcome:?}"))
        .collect();
    assert_eq!(wrong, Vec::<String>::new());
}

#[tokio::test]
async fn a_context_default_timeout_reaches_a_getter_on_a_page_already_open() {
    let (_pw, browser, context) = crate::common::setup_context().await;
    let page = context.new_page().await.expect("new page");
    context.set_default_timeout(50.0).await;

    let outcome = tokio::time::timeout(OUTER_LIMIT, page.locator("#missing").text_content()).await;
    browser.close().await.ok();

    assert_timed_out_at(&outcome, 50);
}

fn call<'a, T>(f: impl Future<Output = Result<T>> + 'a) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move { f.await.map(drop) })
}
