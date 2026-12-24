use crate::test_server::TestServer;
use playwright_rs::protocol::{Frame, FulfillOptions, GotoOptions, Page, Playwright, WaitUntil};
use std::time::Duration;

// ============================================================================
// Page Navigation Methods
// ============================================================================

#[tokio::test]
async fn page_navigation_methods() {
    let server = TestServer::start().await;
    let button_url = format!("{}/button.html", server.url());
    // localhost is a different site from 127.0.0.1, so moving between the two
    // crosses origins and makes Chromium swap renderer processes.
    let other_site = server.url().replace("127.0.0.1", "localhost");
    let index_url = format!("{}/", other_site);
    let redirect_url = format!("{}/redirect", other_site);
    crate::common::with_page(async |page| {
        // Test 1: Basic goto navigation
        let response = page
            .goto(&button_url, None)
            .await
            .expect("Failed to navigate")
            .expect("Expected a response from /button.html");

        assert!(response.ok(), "Response should be successful");
        assert_eq!(response.status(), 200, "Status should be 200");
        assert_eq!(response.url(), button_url);
        assert_eq!(page.url(), button_url);

        tracing::info!("✓ Basic navigation successful");

        // Test 2: Get page title
        let title = page.title().await.expect("Failed to get title");
        assert_eq!(title, "Button Test");
        tracing::info!("✓ Page title: {}", title);

        // Test 3: URL tracking across navigations, through a redirect
        let response = page
            .goto(&redirect_url, None)
            .await
            .expect("Failed to navigate")
            .expect("Expected a response from /redirect");
        assert_eq!(response.url(), index_url);
        assert_eq!(page.url(), index_url);
        tracing::info!("✓ URL tracking works correctly");

        // Test 4: Navigate with options
        let options = GotoOptions::new()
            .timeout(Duration::from_secs(60))
            .wait_until(WaitUntil::DomContentLoaded);

        let response = page
            .goto(&button_url, Some(options))
            .await
            .expect("Failed to navigate with options")
            .expect("Expected a response from /button.html");

        assert!(response.ok());
        assert_eq!(page.url(), button_url);
        tracing::info!("✓ Navigation with options successful");

        // Test 5: Page reload
        let response = page
            .reload(None)
            .await
            .expect("Failed to reload page")
            .expect("Expected a response from /button.html");

        assert!(response.ok());
        assert_eq!(response.status(), 200);
        assert_eq!(page.url(), button_url);
        tracing::info!("✓ Page reload successful");

        // Test 6: Reload with options
        let options = GotoOptions::new()
            .timeout(Duration::from_secs(60))
            .wait_until(WaitUntil::Load);

        let response = page
            .reload(Some(options))
            .await
            .expect("Failed to reload page")
            .expect("Expected a response from /button.html");

        assert!(response.ok());
        assert_eq!(page.url(), button_url);
        tracing::info!("✓ Page reload with options successful");

        // Test 7: Navigate to second page, then go_back
        page.goto(&redirect_url, None)
            .await
            .expect("Failed to navigate to /redirect");
        assert_eq!(page.url(), index_url);

        let response = page
            .go_back(None)
            .await
            .expect("Failed to go back")
            .expect("Expected a response when going back");
        assert_eq!(response.status(), 200);
        assert_eq!(page.url(), button_url);
        tracing::info!("✓ go_back() navigated to previous page");

        // Test 8: go_forward to return
        let response = page
            .go_forward(None)
            .await
            .expect("Failed to go forward")
            .expect("Expected a response when going forward");
        assert_eq!(response.status(), 200);
        assert_eq!(page.url(), index_url);
        tracing::info!("✓ go_forward() navigated to next page");

        // Cleanup
        page.close().await.expect("Failed to close page");
        server.shutdown();
    })
    .await;
}

// ============================================================================
// Multiple Pages
// ============================================================================

#[tokio::test]
async fn multiple_pages_independent_urls() {
    let server = TestServer::start().await;
    let index_url = format!("{}/", server.url());
    let button_url = format!("{}/button.html", server.url());
    crate::common::with_launched_page(async |_, browser, page1| {
        let page2 = browser.new_page().await.expect("Failed to create page 2");

        // Initially both at about:blank
        assert_eq!(page1.url(), "about:blank");
        assert_eq!(page2.url(), "about:blank");

        // Navigate to different URLs
        page1
            .goto(&index_url, None)
            .await
            .expect("Failed to navigate page 1");
        page2
            .goto(&button_url, None)
            .await
            .expect("Failed to navigate page 2");

        assert_eq!(page1.url(), index_url);
        assert_eq!(page2.url(), button_url);

        tracing::info!("✓ Multiple pages have independent URLs");

        // Cleanup
        page1.close().await.expect("Failed to close page 1");
        page2.close().await.expect("Failed to close page 2");
        server.shutdown();
    })
    .await;
}

// ============================================================================
// Cross-browser Smoke Test
// ============================================================================

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn cross_browser_smoke() {
    crate::common::init_tracing();
    // Smoke test to verify navigation works in Firefox and WebKit
    // (Rust bindings use the same protocol layer for all browsers,
    //  so we don't need exhaustive cross-browser testing for each method)

    let server = TestServer::start().await;
    let index_url = format!("{}/", server.url());

    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");

    // Test Firefox
    let firefox = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");

    let firefox_page = firefox.new_page().await.expect("Failed to create page");

    let response = firefox_page
        .goto(&index_url, None)
        .await
        .expect("Failed to navigate")
        .expect("Expected a response from the test server");

    assert!(response.ok(), "Response should be successful");
    assert_eq!(response.status(), 200, "Status should be 200");
    assert_eq!(response.url(), index_url);
    assert_eq!(firefox_page.url(), index_url);

    let title = firefox_page.title().await.expect("Failed to get title");
    assert_eq!(title, "Test Index");

    tracing::info!("✓ Firefox navigation successful");

    firefox_page
        .close()
        .await
        .expect("Failed to close Firefox page");
    firefox.close().await.expect("Failed to close Firefox");

    // Test WebKit
    let webkit = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");

    let webkit_page = webkit.new_page().await.expect("Failed to create page");

    let response = webkit_page
        .goto(&index_url, None)
        .await
        .expect("Failed to navigate")
        .expect("Expected a response from the test server");

    assert!(response.ok(), "Response should be successful");
    assert_eq!(response.status(), 200, "Status should be 200");
    assert_eq!(response.url(), index_url);
    assert_eq!(webkit_page.url(), index_url);

    let title = webkit_page.title().await.expect("Failed to get title");
    assert_eq!(title, "Test Index");

    tracing::info!("✓ WebKit navigation successful");

    webkit_page
        .close()
        .await
        .expect("Failed to close WebKit page");
    webkit.close().await.expect("Failed to close WebKit");
    server.shutdown();
}

// ============================================================================
// Navigation Error Methods
// ============================================================================

#[tokio::test]
async fn navigation_error_methods() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Test 1: goto() timeout error with non-routable IP.
        // 192.0.2.1 is in TEST-NET-1 (RFC 5737) — guaranteed-never-routed, so
        // navigation hangs until the timeout fires. Private-space addresses
        // (10.x, 172.16-31.x, 192.168.x) can be silently forwarded by corporate
        // or hotel gateways, which TCP-RSTs the connection instantly and breaks
        // the timeout assertion.
        let options = GotoOptions::new().timeout(Duration::from_millis(100));
        let result = page.goto("http://192.0.2.1:9999/", Some(options)).await;

        assert!(result.is_err(), "Expected timeout error");

        // Error message should be descriptive
        let error_msg = format!("{:?}", result.unwrap_err());
        assert!(
            error_msg.contains("Timeout") || error_msg.contains("timeout"),
            "Error message should mention timeout: {}",
            error_msg
        );

        tracing::info!("✓ Timeout error with descriptive message");

        // Test 2: goto() with valid timeout should succeed
        let options = GotoOptions::new().timeout(Duration::from_secs(10));
        let result = page
            .goto(&format!("{}/locators.html", server.url()), Some(options))
            .await;

        assert!(
            result.is_ok(),
            "Navigation should succeed with valid timeout"
        );

        tracing::info!("✓ Navigation with valid timeout succeeds");

        // Test 3: goto() with invalid URL should error
        let result = page.goto("not-a-valid-url", None).await;
        assert!(result.is_err(), "Expected error for invalid URL");

        tracing::info!("✓ Invalid URL produces error");

        // Test 4: reload() with very short timeout
        // First navigate back to valid page
        page.goto(&format!("{}/locators.html", server.url()), None)
            .await
            .expect("Navigation should succeed");

        let options = GotoOptions::new().timeout(Duration::from_millis(1));
        let result = page.reload(Some(options)).await;

        // May or may not timeout depending on timing, but should not crash
        let _ = result;

        tracing::info!("✓ Reload with short timeout handled gracefully");

        server.shutdown();
    })
    .await;
}

// ============================================================================
// Wait Until Options
// ============================================================================

#[tokio::test]
async fn wait_until_options() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Test 1: wait_until Load
        let options = GotoOptions::new().wait_until(WaitUntil::Load);
        let result = page
            .goto(&format!("{}/locators.html", server.url()), Some(options))
            .await;

        assert!(
            result.is_ok(),
            "Navigation with wait_until=Load should succeed"
        );

        tracing::info!("✓ wait_until=Load works");

        // Test 2: wait_until DomContentLoaded
        let options = GotoOptions::new().wait_until(WaitUntil::DomContentLoaded);
        let result = page
            .goto(&format!("{}/locators.html", server.url()), Some(options))
            .await;

        assert!(
            result.is_ok(),
            "Navigation with wait_until=DOMContentLoaded should succeed"
        );

        tracing::info!("✓ wait_until=DomContentLoaded works");

        // Test 3: wait_until NetworkIdle
        let options = GotoOptions::new().wait_until(WaitUntil::NetworkIdle);
        let result = page
            .goto(&format!("{}/locators.html", server.url()), Some(options))
            .await;

        assert!(
            result.is_ok(),
            "Navigation with wait_until=NetworkIdle should succeed"
        );

        tracing::info!("✓ wait_until=NetworkIdle works");

        // Test 4: wait_for_load_state with Load
        page.wait_for_load_state(Some(WaitUntil::Load))
            .await
            .expect("wait_for_load_state(Load) should succeed");
        tracing::info!("✓ wait_for_load_state(Load) works");

        // Test 5: wait_for_load_state with DomContentLoaded
        page.wait_for_load_state(Some(WaitUntil::DomContentLoaded))
            .await
            .expect("wait_for_load_state(DomContentLoaded) should succeed");
        tracing::info!("✓ wait_for_load_state(DomContentLoaded) works");

        // Test 6: wait_for_load_state with None (defaults to "load")
        page.wait_for_load_state(None)
            .await
            .expect("wait_for_load_state(None) should succeed");
        tracing::info!("✓ wait_for_load_state(None) works");

        // Test 7: wait_for_url with exact match (already at the URL)
        let current_url = format!("{}/locators.html", server.url());
        page.wait_for_url(&current_url, None)
            .await
            .expect("wait_for_url should succeed for current URL");
        tracing::info!("✓ wait_for_url(exact) works");

        // Test 8: wait_for_url with glob pattern
        page.wait_for_url(&format!("{}/**", server.url()), None)
            .await
            .expect("wait_for_url with glob should succeed");
        tracing::info!("✓ wait_for_url(glob) works");

        // Test 9: wait_for_url timeout for non-matching URL
        let options = GotoOptions::new().timeout(Duration::from_millis(100));
        let result = page
            .wait_for_url("http://never-matches.example.com/", Some(options))
            .await;
        assert!(
            result.is_err(),
            "Expected timeout error for non-matching URL"
        );
        tracing::info!("✓ wait_for_url timeout works");

        server.shutdown();
    })
    .await;
}

// ============================================================================
// Cross-browser Smoke Test
// ============================================================================

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn navigation_errors_cross_browser_smoke() {
    crate::common::init_tracing();
    // Smoke test to verify navigation errors work in Firefox and WebKit
    // (Rust bindings use the same protocol layer for all browsers,
    //  so we don't need exhaustive cross-browser testing for each method)

    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");

    // Test Firefox
    let firefox = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");
    let firefox_page = firefox.new_page().await.expect("Failed to create page");

    let options = GotoOptions::new().timeout(Duration::from_millis(100));
    let result = firefox_page
        .goto("http://192.0.2.1:9999/", Some(options))
        .await;

    assert!(result.is_err(), "Expected timeout error in Firefox");

    tracing::info!("✓ Firefox timeout error works");

    firefox.close().await.expect("Failed to close Firefox");

    // Test WebKit
    let webkit = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");
    let webkit_page = webkit.new_page().await.expect("Failed to create page");

    let options = GotoOptions::new().timeout(Duration::from_millis(100));
    let result = webkit_page
        .goto("http://192.0.2.1:9999/", Some(options))
        .await;

    assert!(result.is_err(), "Expected timeout error in WebKit");

    tracing::info!("✓ WebKit timeout error works");

    webkit.close().await.expect("Failed to close WebKit");
}

// Test for page.url() hash navigation behavior (Issue #26)
//
// Verifies that page.url() correctly reflects URL changes when navigating
// via anchor links (hash fragments).

/// Test that page.url() returns URL with hash after anchor navigation
#[tokio::test]
async fn url_includes_hash_after_anchor_click() {
    let server = TestServer::start().await;
    let base_url = server.url();

    crate::common::with_page(async |page| {
        // Navigate to test page with anchors
        let url = format!("{}/anchors.html", base_url);
        page.goto(&url, None).await.expect("Failed to navigate");

        // Verify initial URL (without hash)
        assert_eq!(page.url(), url);
        tracing::info!("Initial URL: {}", page.url());

        // Click anchor link to navigate to #section1
        let anchor = page.locator("#link-to-section1");
        let nav_waiter = page
            .expect_event("framenavigated", Some(5000.0))
            .await
            .expect("Failed to create framenavigated waiter");
        anchor.click(None).await.expect("Failed to click anchor");
        nav_waiter
            .wait()
            .await
            .expect("framenavigated did not fire after anchor click");

        // Verify URL now includes the hash
        let expected_url = format!("{}#section1", url);
        let actual_url = page.url();
        tracing::info!("URL after anchor click: {}", actual_url);

        assert_eq!(
            actual_url, expected_url,
            "Expected URL '{}' but got '{}'",
            expected_url, actual_url
        );

        // Click another anchor to navigate to #section2
        let anchor2 = page.locator("#link-to-section2");
        let nav_waiter2 = page
            .expect_event("framenavigated", Some(5000.0))
            .await
            .expect("Failed to create framenavigated waiter");
        anchor2
            .click(None)
            .await
            .expect("Failed to click second anchor");
        nav_waiter2
            .wait()
            .await
            .expect("framenavigated did not fire after second anchor click");

        // Verify URL updated to new hash
        let expected_url2 = format!("{}#section2", url);
        let actual_url2 = page.url();
        tracing::info!("URL after second anchor click: {}", actual_url2);

        assert_eq!(
            actual_url2, expected_url2,
            "Expected URL '{}' but got '{}'",
            expected_url2, actual_url2
        );

        // Cleanup
        page.close().await.expect("Failed to close page");
        server.shutdown();
    })
    .await;
}

/// Test that page.url() reflects JavaScript location.hash changes
#[tokio::test]
async fn url_includes_hash_after_js_navigation() {
    let server = TestServer::start().await;
    let base_url = server.url();

    crate::common::with_page(async |page| {
        // Navigate to test page
        let url = format!("{}/anchors.html", base_url);
        page.goto(&url, None).await.expect("Failed to navigate");

        // Verify initial URL (without hash)
        assert_eq!(page.url(), url);

        // Use JavaScript to change the hash
        let nav_waiter = page
            .expect_event("framenavigated", Some(5000.0))
            .await
            .expect("Failed to create framenavigated waiter");
        page.evaluate_expression("window.location.hash = '#js-section'")
            .await
            .expect("Failed to execute JavaScript");
        nav_waiter
            .wait()
            .await
            .expect("framenavigated did not fire after JS hash change");

        // Verify URL includes the hash set via JavaScript
        let expected_url = format!("{}#js-section", url);
        let actual_url = page.url();
        tracing::info!("URL after JS hash change: {}", actual_url);

        assert_eq!(
            actual_url, expected_url,
            "Expected URL '{}' but got '{}'",
            expected_url, actual_url
        );

        // Cleanup
        page.close().await.expect("Failed to close page");
        server.shutdown();
    })
    .await;
}

/// Test cross-browser: Hash navigation works on Chromium, Firefox, and WebKit
#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn url_hash_cross_browser() {
    crate::common::init_tracing();

    let server = TestServer::start().await;
    let base_url = server.url();

    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");

    // Test on all three browser engines
    for browser_name in ["chromium", "firefox", "webkit"] {
        tracing::info!("Testing hash navigation on {}", browser_name);

        let browser = match browser_name {
            "chromium" => playwright.chromium().launch().await,
            "firefox" => playwright.firefox().launch().await,
            "webkit" => playwright.webkit().launch().await,
            _ => unreachable!(),
        }
        .unwrap_or_else(|_| panic!("Failed to launch {}", browser_name));

        let page = browser.new_page().await.expect("Failed to create page");

        // Navigate to test page
        let url = format!("{}/anchors.html", base_url);
        page.goto(&url, None).await.expect("Failed to navigate");

        // Click anchor link
        let anchor = page.locator("#link-to-section1");
        let nav_waiter = page
            .expect_event("framenavigated", Some(5000.0))
            .await
            .expect("Failed to create framenavigated waiter");
        anchor.click(None).await.expect("Failed to click anchor");
        nav_waiter
            .wait()
            .await
            .expect("framenavigated did not fire after anchor click");

        // Verify URL includes hash on this browser
        let expected_url = format!("{}#section1", url);
        let actual_url = page.url();

        assert_eq!(
            actual_url, expected_url,
            "Hash navigation failed on {}: expected '{}' but got '{}'",
            browser_name, expected_url, actual_url
        );

        tracing::info!("✓ {} hash navigation works", browser_name);

        // Cleanup
        page.close().await.expect("Failed to close page");
        browser.close().await.expect("Failed to close browser");
    }

    server.shutdown();
}

// ============================================================================
// History Navigation Edge Cases
// ============================================================================

#[tokio::test]
async fn page_go_back_no_history() {
    crate::common::with_page(async |page| {
        // go_back on fresh page should return None
        let result = page.go_back(None).await.expect("go_back should not error");
        assert!(result.is_none(), "Expected None when no history to go back");
        tracing::info!("✓ go_back() returns None on fresh page");

        // go_forward on fresh page should return None
        let result = page
            .go_forward(None)
            .await
            .expect("go_forward should not error");
        assert!(
            result.is_none(),
            "Expected None when no history to go forward"
        );
        tracing::info!("✓ go_forward() returns None on fresh page");

        // Cleanup
        page.close().await.expect("Failed to close page");
    })
    .await;
}

/// Test that workaround using evaluate_value still works
#[tokio::test]
async fn url_workaround_with_evaluate() {
    let server = TestServer::start().await;
    let base_url = server.url();

    crate::common::with_page(async |page| {
        // Navigate to test page
        let url = format!("{}/anchors.html", base_url);
        page.goto(&url, None).await.expect("Failed to navigate");

        // Click anchor link
        let anchor = page.locator("#link-to-section1");
        let nav_waiter = page
            .expect_event("framenavigated", Some(5000.0))
            .await
            .expect("Failed to create framenavigated waiter");
        anchor.click(None).await.expect("Failed to click anchor");
        nav_waiter
            .wait()
            .await
            .expect("framenavigated did not fire after anchor click");

        // Workaround: Use evaluate_value to get current URL
        let url_via_evaluate = page
            .evaluate_value("window.location.href")
            .await
            .expect("Failed to evaluate window.location.href");

        let expected_url = format!("{}#section1", url);

        // The workaround should always work
        assert_eq!(
            url_via_evaluate, expected_url,
            "Workaround failed: expected '{}' but got '{}'",
            expected_url, url_via_evaluate
        );

        tracing::info!("✓ Workaround using evaluate_value works");

        // Cleanup
        page.close().await.expect("Failed to close page");
        server.shutdown();
    })
    .await;
}

fn five_seconds() -> GotoOptions {
    GotoOptions::new().timeout(Duration::from_secs(5))
}

#[tokio::test]
async fn wait_for_url_resolves_a_relative_url_against_the_base_url() {
    let server = TestServer::start().await;
    let options = playwright_rs::protocol::BrowserContextOptions::builder()
        .base_url(format!("{}/foobar/", server.url()))
        .build();
    crate::common::with_page_with(options, async |page| {
        page.goto("/kek/index.html", None).await.unwrap();
        page.wait_for_url("/kek/index.html", five_seconds())
            .await
            .unwrap();
        assert_eq!(page.url(), format!("{}/kek/index.html", server.url()));
    })
    .await;
    server.shutdown();
}

#[tokio::test]
async fn wait_for_url_does_not_resolve_a_glob_that_starts_with_a_wildcard() {
    let server = TestServer::start().await;
    let options = playwright_rs::protocol::BrowserContextOptions::builder()
        .base_url(format!("{}/foobar/", server.url()))
        .build();
    crate::common::with_page_with(options, async |page| {
        page.goto("./kek/index.html", None).await.unwrap();
        page.wait_for_url("**/foobar/kek/index.html", five_seconds())
            .await
            .unwrap();
    })
    .await;
    server.shutdown();
}

const STALLED_PAGE: &str = "http://load-state.test/page.html";
const STYLED: &str = r#"<link rel="stylesheet" href="/slow.css"><p>styled</p>"#;
/// Long enough to be over before a test checks the page.
const BRIEF: Duration = Duration::from_millis(1500);
/// Long enough that no test sees it end.
const FOREVER: Duration = Duration::from_secs(30);

async fn route_html(page: &Page, path: &str, html: &'static str) {
    page.route(&format!("**/{path}"), move |route| async move {
        let body = FulfillOptions::builder()
            .content_type("text/html")
            .body_string(html)
            .build();
        route.fulfill(body).await
    })
    .await
    .unwrap();
}

/// Serves `html` at [`STALLED_PAGE`], and `late` after `stall`.
async fn route_stalled_page(page: &Page, html: &'static str, late: &str, stall: Duration) {
    route_html(page, "page.html", html).await;
    page.route(&format!("**/{late}"), move |route| async move {
        tokio::time::sleep(stall).await;
        route
            .fulfill(FulfillOptions::builder().body_string("").build())
            .await
    })
    .await
    .unwrap();
}

async fn goto_committed(page: &Page) {
    page.goto(
        STALLED_PAGE,
        GotoOptions::new().wait_until(WaitUntil::Commit),
    )
    .await
    .unwrap();
}

async fn ready_state(page: &Page) -> String {
    page.evaluate_value("document.readyState").await.unwrap()
}

async fn within_ten_seconds<T>(why: &str, wait: impl std::future::Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .unwrap_or_else(|_| panic!("{why}"))
}

/// The message of the `Timeout` a wait ended with.
fn timeout_message(outcome: playwright_rs::Result<()>) -> String {
    match outcome {
        Err(playwright_rs::Error::Timeout(message)) => message,
        other => panic!("expected Timeout, got {other:?}"),
    }
}

/// Asserts that the spawned wait ends, and with `TargetClosed`.
async fn assert_ends_target_closed(
    why: &str,
    wait: tokio::task::JoinHandle<playwright_rs::Result<()>>,
) {
    let outcome = within_ten_seconds(why, wait).await.unwrap();
    assert!(
        matches!(outcome, Err(playwright_rs::Error::TargetClosed { .. })),
        "{why}: {outcome:?}"
    );
}

/// The iframe of a page whose iframe has committed but never loads.
async fn stalled_iframe(page: &Page) -> Frame {
    route_stalled_page(
        page,
        r#"<iframe src="/child.html"></iframe>"#,
        "slow.css",
        FOREVER,
    )
    .await;
    route_html(page, "child.html", STYLED).await;
    goto_committed(page).await;
    child_frame(page).await
}

/// The frame at `/child.html`, once the page's iframe has committed to it.
async fn child_frame(page: &Page) -> Frame {
    let main = page.main_frame().await.unwrap();
    let child = || {
        main.child_frames()
            .into_iter()
            .find(|frame| frame.url().ends_with("/child.html"))
    };
    let committed = crate::common::poll_until(Duration::from_secs(5), || child().is_some()).await;
    assert!(committed, "the iframe reaches /child.html");
    child().unwrap()
}

#[tokio::test]
async fn wait_for_url_waits_for_the_load_event_by_default() {
    crate::common::with_page(async |page| {
        route_stalled_page(page, STYLED, "slow.css", BRIEF).await;

        goto_committed(page).await;
        page.wait_for_url(STALLED_PAGE, five_seconds())
            .await
            .unwrap();

        assert_eq!(ready_state(page).await, "complete");
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_waits_for_the_load_state_it_is_given() {
    crate::common::with_page(async |page| {
        route_stalled_page(page, STYLED, "slow.css", FOREVER).await;

        goto_committed(page).await;
        page.wait_for_url(
            STALLED_PAGE,
            five_seconds().wait_until(WaitUntil::DomContentLoaded),
        )
        .await
        .unwrap();

        assert_eq!(ready_state(page).await, "interactive");
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_times_out_on_the_default_navigation_timeout() {
    crate::common::with_page(async |page| {
        page.set_default_navigation_timeout(500.0).await;

        let outcome = within_ten_seconds(
            "gives up on the navigation timeout, not the 30 s default",
            page.wait_for_url("**/never.html", None),
        )
        .await;
        let message = timeout_message(outcome);
        assert!(message.contains("500ms"), "names the timeout: {message}");
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_times_out_while_the_page_is_still_loading() {
    crate::common::with_page(async |page| {
        route_stalled_page(page, STYLED, "slow.css", FOREVER).await;
        page.set_default_navigation_timeout(500.0).await;

        goto_committed(page).await;
        let outcome = within_ten_seconds(
            "the load wait shares the navigation timeout",
            page.wait_for_url(STALLED_PAGE, None),
        )
        .await;
        let message = timeout_message(outcome);
        assert!(
            message.contains("wait_for_url")
                && message.contains(STALLED_PAGE)
                && message.contains("500ms"),
            "names the call, its URL, and the timeout it was given: {message}"
        );
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_with_a_zero_navigation_timeout_waits_without_a_deadline() {
    crate::common::with_page(async |page| {
        route_stalled_page(page, STYLED, "slow.css", BRIEF).await;
        page.set_default_navigation_timeout(0.0).await;

        goto_committed(page).await;
        within_ten_seconds(
            "the page loads once its stylesheet arrives",
            page.wait_for_url(STALLED_PAGE, None),
        )
        .await
        .unwrap();

        assert_eq!(ready_state(page).await, "complete");
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_ends_when_the_page_closes() {
    crate::common::with_page(async |page| {
        page.set_default_navigation_timeout(0.0).await;

        let waiting = tokio::spawn({
            let page = page.clone();
            async move { page.wait_for_url("**/never.html", None).await }
        });
        page.close().await.unwrap();

        assert_ends_target_closed("a closed page ends the wait", waiting).await;
    })
    .await;
}

#[tokio::test]
async fn wait_for_load_state_returns_at_once_for_a_page_that_has_loaded() {
    crate::common::with_page(async |page| {
        tokio::time::timeout(Duration::from_secs(2), page.wait_for_load_state(None))
            .await
            .expect("a new page has already loaded")
            .unwrap();
    })
    .await;
}

#[tokio::test]
async fn wait_for_load_state_waits_for_the_network_to_go_idle() {
    crate::common::with_page(async |page| {
        let html = r#"<script>
        addEventListener("load", () => fetch("/slow.json").then(() => window.fetched = true));
    </script>"#;
        route_stalled_page(page, html, "slow.json", BRIEF).await;

        page.goto(STALLED_PAGE, None).await.unwrap();
        within_ten_seconds(
            "the network goes idle once the fetch answers",
            page.wait_for_load_state(Some(WaitUntil::NetworkIdle)),
        )
        .await
        .unwrap();

        let fetched = page
            .evaluate_value("window.fetched === true")
            .await
            .unwrap();
        assert_eq!(fetched, "true");
    })
    .await;
}

#[tokio::test]
async fn wait_for_load_state_commit_returns_before_the_document_is_parsed() {
    crate::common::with_page(async |page| {
        let html = r#"<script src="/slow.js"></script><p>parsed</p>"#;
        route_stalled_page(page, html, "slow.js", FOREVER).await;

        goto_committed(page).await;
        within_ten_seconds(
            "a committed page has reached commit",
            page.wait_for_load_state(Some(WaitUntil::Commit)),
        )
        .await
        .unwrap();

        assert_eq!(ready_state(page).await, "loading");
    })
    .await;
}

#[tokio::test]
async fn wait_for_load_state_times_out_on_the_default_navigation_timeout() {
    crate::common::with_page(async |page| {
        route_stalled_page(page, STYLED, "slow.css", FOREVER).await;
        page.set_default_navigation_timeout(500.0).await;

        goto_committed(page).await;
        let outcome = within_ten_seconds(
            "gives up on the navigation timeout, not the 30 s default",
            page.wait_for_load_state(None),
        )
        .await;
        let message = timeout_message(outcome);
        assert!(message.contains("500ms"), "names the timeout: {message}");
    })
    .await;
}

#[tokio::test]
async fn wait_for_load_state_ends_when_the_page_closes() {
    crate::common::with_page(async |page| {
        route_stalled_page(page, STYLED, "slow.css", FOREVER).await;
        page.set_default_navigation_timeout(0.0).await;

        goto_committed(page).await;
        let waiting = tokio::spawn({
            let page = page.clone();
            async move { page.wait_for_load_state(None).await }
        });
        page.close().await.unwrap();

        assert_ends_target_closed("a closed page ends the wait", waiting).await;
    })
    .await;
}

#[tokio::test]
async fn wait_for_load_state_ends_when_the_frame_is_detached() {
    crate::common::with_page(async |page| {
        page.set_default_navigation_timeout(0.0).await;
        let child = stalled_iframe(page).await;

        let waiting = tokio::spawn(async move { child.wait_for_load_state(None).await });
        page.evaluate_expression("document.querySelector('iframe').remove()")
            .await
            .unwrap();

        assert_ends_target_closed("a detached frame ends the wait", waiting).await;
    })
    .await;
}

#[tokio::test]
async fn a_removed_iframe_is_detached() {
    crate::common::with_page(async |page| {
        let child = stalled_iframe(page).await;

        page.evaluate_expression("document.querySelector('iframe').remove()")
            .await
            .unwrap();

        let detached =
            crate::common::poll_until(Duration::from_secs(5), || child.is_detached()).await;
        assert!(detached, "is_detached holds once the iframe is removed");
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_returns_for_a_loaded_frame_at_the_url_after_it_is_detached() {
    crate::common::with_page(async |page| {
        route_html(page, "page.html", r#"<iframe src="/child.html"></iframe>"#).await;
        route_html(page, "child.html", "<p>child</p>").await;
        page.goto(STALLED_PAGE, None).await.unwrap();
        let child = child_frame(page).await;
        child.wait_for_load_state(None).await.unwrap();

        page.evaluate_expression("document.querySelector('iframe').remove()")
            .await
            .unwrap();
        let detached =
            crate::common::poll_until(Duration::from_secs(5), || child.is_detached()).await;
        assert!(detached, "the iframe is detached");

        let outcome = within_ten_seconds(
            "the wait returns",
            child.wait_for_url("**/child.html", None),
        )
        .await;
        assert!(outcome.is_ok(), "{outcome:?}");
    })
    .await;
}

#[tokio::test]
async fn wait_for_url_refuses_a_malformed_glob_at_once() {
    crate::common::with_page(async |page| {
        let outcome = page
            .wait_for_url("http://localhost/search?q={", five_seconds())
            .await;
        match outcome {
            Err(playwright_rs::Error::InvalidArgument(message)) => {
                assert!(
                    message.contains("search?q={"),
                    "names the pattern: {message}"
                )
            }
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    })
    .await;
}
