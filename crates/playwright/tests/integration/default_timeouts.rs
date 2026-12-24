use crate::test_server::TestServer;
use futures_util::future::{LocalBoxFuture, join_all};
use playwright_rs::protocol::{
    AriaSnapshotOptions, ClickOptions, DragToOptions, Page, PressSequentiallyOptions,
    ScreenshotOptions, WaitForFunctionOptions,
};
use playwright_rs::{FilePayload, Result};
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
    matches!(outcome, Ok(Err(e)) if crate::common::timeout_ms_in(e) == Some(f64::from(ms)))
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
    crate::common::with_page(async |page| {
        let context = page.context().expect("context");
        context.set_default_timeout(50.0).await;
        let page = context.new_page().await.expect("new page");
        let waiter = page.expect_popup(Some(5000.0)).await.expect("waiter");
        page.evaluate::<()>("() => { window.open('about:blank'); }", ())
            .await
            .expect("open a popup");
        let popup = waiter.wait().await.expect("popup");

        let outcome = click_missing(&popup).await;

        assert_timed_out_at(&outcome, 50);
    })
    .await;
}

#[tokio::test]
async fn a_context_default_timeout_set_after_a_page_opened_reaches_it() {
    crate::common::with_page(async |page| {
        let context = page.context().expect("context");
        let page = context.new_page().await.expect("new page");
        context.set_default_timeout(50.0).await;

        let outcome = click_missing(&page).await;

        assert_timed_out_at(&outcome, 50);
    })
    .await;
}

#[tokio::test]
async fn a_pages_own_default_timeout_outlives_a_later_context_default() {
    crate::common::with_page(async |page| {
        let context = page.context().expect("context");
        let page = context.new_page().await.expect("new page");
        page.set_default_timeout(50.0).await;
        context.set_default_timeout(20_000.0).await;

        let outcome = click_missing(&page).await;

        assert_timed_out_at(&outcome, 50);
    })
    .await;
}

#[tokio::test]
async fn a_pages_default_timeout_bounds_navigation_given_no_navigation_default() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.set_default_timeout(100.0).await;

        let outcome = goto_slow(page, &server).await;

        assert_timed_out_at(&outcome, 100);
    })
    .await;
}

/// The default timeout is set second, so a navigation setter that wrote the
/// default timeout instead would lose its 100 ms.
#[tokio::test]
async fn a_pages_navigation_default_outranks_its_default_timeout() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.set_default_navigation_timeout(100.0).await;
        page.set_default_timeout(20_000.0).await;

        let outcome = goto_slow(page, &server).await;

        assert_timed_out_at(&outcome, 100);
    })
    .await;
}

/// The default timeout is set second, so a navigation setter that wrote the
/// default timeout instead would lose its 100 ms.
#[tokio::test]
async fn a_contexts_navigation_default_outranks_its_default_timeout() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        let context = page.context().expect("context");
        let page = context.new_page().await.expect("new page");
        context.set_default_navigation_timeout(100.0).await;
        context.set_default_timeout(20_000.0).await;

        let outcome = goto_slow(&page, &server).await;

        assert_timed_out_at(&outcome, 100);
    })
    .await;
}

#[tokio::test]
async fn a_pages_default_timeout_reaches_the_calls_given_no_timeout() {
    crate::common::with_page(async |page| {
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
        let wrong = calls_not_timed_out_at(calls, 50).await;

        assert_eq!(wrong, Vec::<String>::new());
    })
    .await;
}

#[tokio::test]
async fn a_context_default_timeout_reaches_a_getter_on_a_page_already_open() {
    crate::common::with_page(async |page| {
        let context = page.context().expect("context");
        let page = context.new_page().await.expect("new page");
        context.set_default_timeout(50.0).await;

        let outcome =
            tokio::time::timeout(OUTER_LIMIT, page.locator("#missing").text_content()).await;

        assert_timed_out_at(&outcome, 50);
    })
    .await;
}

#[tokio::test]
async fn a_pages_default_timeout_reaches_an_element_handles_waits() {
    crate::common::with_page(async |page| {
        page.set_content(r#"<div id="hidden" style="display: none">x</div>"#, None)
            .await
            .expect("set content");
        let hidden = page
            .query_selector("#hidden")
            .await
            .expect("query")
            .expect("the element is in the DOM");
        page.set_default_timeout(50.0).await;
        let untimed = ScreenshotOptions::builder().build();

        let calls: Vec<(&str, LocalBoxFuture<Result<()>>)> = vec![
            ("screenshot", call(hidden.screenshot(None))),
            ("screenshot with options", call(hidden.screenshot(untimed))),
            (
                "scroll_into_view_if_needed",
                call(hidden.scroll_into_view_if_needed()),
            ),
            (
                "wait_for_element_state",
                call(hidden.wait_for_element_state("visible", None)),
            ),
            (
                "wait_for_element_state given NaN",
                call(hidden.wait_for_element_state("visible", Some(f64::NAN))),
            ),
        ];
        let wrong = calls_not_timed_out_at(calls, 50).await;

        assert_eq!(wrong, Vec::<String>::new());
    })
    .await;
}

/// A screenshot waits for the page's fonts, and a font served by a socket
/// that never answers keeps them loading for as long as the socket lives.
async fn stall_fonts(page: &Page) -> std::net::TcpListener {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let font = format!("http://{}/font.woff2", silent.local_addr().expect("addr"));
    page.evaluate::<()>(
        "(url) => { const face = new FontFace('never', `url(${url})`); \
         document.fonts.add(face); face.load().catch(() => {}); }",
        font,
    )
    .await
    .expect("start loading a font");
    silent
}

#[tokio::test]
async fn a_pages_default_timeout_bounds_a_page_screenshot() {
    crate::common::with_page(async |page| {
        let _silent = stall_fonts(page).await;
        page.set_default_timeout(50.0).await;
        let untimed = ScreenshotOptions::builder().build();
        let nan = ScreenshotOptions::builder().timeout(f64::NAN).build();

        let calls: Vec<(&str, LocalBoxFuture<Result<()>>)> = vec![
            ("screenshot", call(page.screenshot(None))),
            ("screenshot with options", call(page.screenshot(untimed))),
            ("screenshot given NaN", call(page.screenshot(nan))),
        ];
        let wrong = calls_not_timed_out_at(calls, 50).await;

        assert_eq!(wrong, Vec::<String>::new());
    })
    .await;
}

/// The locator form spends part of its timeout finding the element, so the
/// driver's message names what was left, not the whole 50 ms.
#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn a_screenshot_assertions_timeout_bounds_its_capture() {
    crate::common::with_page(async |page| {
        let _silent = stall_fonts(page).await;
        let dir = tempfile::TempDir::new().expect("temp dir");
        let limit = Duration::from_millis(50);
        let of_page = playwright_rs::expect_page(page).with_timeout(limit);
        let of_locator = playwright_rs::expect(page.locator("body")).with_timeout(limit);

        let (on_page, on_locator) = tokio::join!(
            tokio::time::timeout(
                OUTER_LIMIT,
                of_page.to_have_screenshot(dir.path().join("page.png"), None)
            ),
            tokio::time::timeout(
                OUTER_LIMIT,
                of_locator.to_have_screenshot(dir.path().join("body.png"), None)
            ),
        );

        assert_timed_out_at(&on_page, 50);
        assert!(
            matches!(on_locator, Ok(Err(playwright_rs::Error::Timeout(_)))),
            "{on_locator:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn a_per_call_timeout_that_is_not_a_duration_gives_way_to_the_default() {
    crate::common::with_page(async |page| {
        page.set_default_timeout(50.0).await;
        let missing = page.locator("#missing");
        let click = |ms: f64| call(missing.click(ClickOptions::builder().timeout(ms).build()));
        let nan_drag = DragToOptions::builder().timeout(f64::NAN).build();
        let nan_wait = WaitForFunctionOptions::default().timeout(f64::NAN);
        let nan_aria = AriaSnapshotOptions::default().timeout(f64::NAN);

        let calls: Vec<(&str, LocalBoxFuture<Result<()>>)> = vec![
            ("click given NaN", click(f64::NAN)),
            ("click given negative infinity", click(f64::NEG_INFINITY)),
            ("click given a negative", click(-1.0)),
            (
                "drag_and_drop given NaN",
                call(page.drag_and_drop("#missing", "#gone", nan_drag)),
            ),
            (
                "wait_for_function given NaN",
                call(page.wait_for_function("() => false", nan_wait)),
            ),
            (
                "aria_snapshot given NaN",
                call(missing.aria_snapshot(nan_aria)),
            ),
        ];
        let wrong = calls_not_timed_out_at(calls, 50).await;

        assert_eq!(wrong, Vec::<String>::new());
    })
    .await;
}

#[tokio::test]
async fn a_timeout_of_positive_infinity_means_no_timeout() {
    crate::common::with_page(async |page| {
        page.set_content(
            "<button id='first' hidden>first</button><button id='second' hidden>second</button>",
            None,
        )
        .await
        .expect("set content");
        let show_later =
            "(id) => { setTimeout(() => document.getElementById(id).hidden = false, 300); }";
        page.set_default_timeout(50.0).await;

        page.evaluate::<()>(show_later, "first")
            .await
            .expect("schedule");
        let forever = ClickOptions::builder().timeout(f64::INFINITY).build();
        let per_call =
            tokio::time::timeout(OUTER_LIMIT, page.locator("#first").click(forever)).await;

        page.set_default_timeout(f64::INFINITY).await;
        page.evaluate::<()>(show_later, "second")
            .await
            .expect("schedule");
        let by_default =
            tokio::time::timeout(OUTER_LIMIT, page.locator("#second").click(None)).await;

        assert!(matches!(per_call, Ok(Ok(()))), "per call: {per_call:?}");
        assert!(matches!(by_default, Ok(Ok(()))), "default: {by_default:?}");
    })
    .await;
}

/// Runs the calls together, each under [`OUTER_LIMIT`], and names each one
/// that did not end with the driver's timeout at `ms`.
async fn calls_not_timed_out_at(
    calls: Vec<(&str, LocalBoxFuture<'_, Result<()>>)>,
    ms: u32,
) -> Vec<String> {
    let (names, pending): (Vec<_>, Vec<_>) = calls.into_iter().unzip();
    let outcomes = join_all(
        pending
            .into_iter()
            .map(|call| tokio::time::timeout(OUTER_LIMIT, call)),
    )
    .await;
    names
        .iter()
        .zip(&outcomes)
        .filter(|(_, outcome)| !timed_out_at(outcome, ms))
        .map(|(name, outcome)| format!("{name}: {outcome:?}"))
        .collect()
}

fn call<'a, T>(f: impl Future<Output = Result<T>> + 'a) -> LocalBoxFuture<'a, Result<()>> {
    Box::pin(async move { f.await.map(drop) })
}
