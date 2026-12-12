use crate::test_server::TestServer;
use playwright_rs::protocol::Page;
use playwright_rs::{Error, Result};
use std::time::Duration;
use tokio::time::error::Elapsed;

type Outcome<T> = std::result::Result<Result<T>, Elapsed>;

/// Bounds each call, so a default that never arrived fails the test by name
/// instead of waiting out the 30 s it fell back to.
const OUTER_LIMIT: Duration = Duration::from_secs(10);

async fn click_missing(page: &Page) -> Outcome<()> {
    tokio::time::timeout(OUTER_LIMIT, page.locator("#missing").click(None)).await
}

#[track_caller]
fn assert_timed_out_at(outcome: &Outcome<()>, ms: u32) {
    let limit = format!("Timeout {ms}ms exceeded");
    assert!(
        matches!(outcome, Ok(Err(Error::Timeout(message))) if message.contains(&limit)),
        "{outcome:?}"
    );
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
