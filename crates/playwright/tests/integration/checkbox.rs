use crate::test_server::TestServer;
use playwright_rs::protocol::Playwright;

#[tokio::test]
async fn check_unchecked_checkbox() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: Check an unchecked checkbox
        let checkbox = page.locator("#checkbox");

        // Verify it's initially unchecked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(!is_checked);

        // Check the checkbox
        checkbox
            .check(None)
            .await
            .expect("Failed to check checkbox");

        // Verify it's now checked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(is_checked);

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn check_is_idempotent() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        let checkbox = page.locator("#checked-checkbox");

        // Verify it's already checked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(is_checked);

        // Check it again (should be no-op)
        checkbox
            .check(None)
            .await
            .expect("Failed to check checkbox");

        // Verify it's still checked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(is_checked);

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn uncheck_checked_checkbox() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        let checkbox = page.locator("#checked-checkbox");

        // Verify it's initially checked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(is_checked);

        // Uncheck the checkbox
        checkbox
            .uncheck(None)
            .await
            .expect("Failed to uncheck checkbox");

        // Verify it's now unchecked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(!is_checked);

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn uncheck_is_idempotent() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        let checkbox = page.locator("#checkbox");

        // Verify it's initially unchecked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(!is_checked);

        // Uncheck it again (should be no-op)
        checkbox
            .uncheck(None)
            .await
            .expect("Failed to uncheck checkbox");

        // Verify it's still unchecked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(!is_checked);

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn check_radio_button() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: Check a radio button
        let radio = page.locator("#radio1");

        // Verify it's initially unchecked
        let is_checked = radio.is_checked().await.expect("Failed to check state");
        assert!(!is_checked);

        // Check the radio button
        radio.check(None).await.expect("Failed to check radio");

        // Verify it's now checked
        let is_checked = radio.is_checked().await.expect("Failed to check state");
        assert!(is_checked);

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn hover() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/hover.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: Hover shows hidden element
        let button = page.locator("#hover-button");
        let tooltip = page.locator("#tooltip");

        // Verify tooltip is initially hidden
        let is_visible = tooltip
            .is_visible()
            .await
            .expect("Failed to check visibility");
        assert!(!is_visible);

        // Hover over the button
        button.hover(None).await.expect("Failed to hover");

        // Verify tooltip is now visible
        let is_visible = tooltip
            .is_visible()
            .await
            .expect("Failed to check visibility");
        assert!(is_visible);

        server.shutdown();
    })
    .await;
}

// Cross-browser tests

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn check_firefox() {
    crate::common::init_tracing();
    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");
    let browser = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");
    let page = browser.new_page().await.expect("Failed to create page");

    page.goto(&format!("{}/checkbox.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let checkbox = page.locator("#checkbox");
    checkbox
        .check(None)
        .await
        .expect("Failed to check checkbox");

    let is_checked = checkbox.is_checked().await.expect("Failed to check state");
    assert!(is_checked);

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
#[ignore = "launches WebKit; runs in CI's --run-ignored lane"]
async fn hover_webkit() {
    crate::common::init_tracing();
    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");
    let browser = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");
    let page = browser.new_page().await.expect("Failed to create page");

    page.goto(&format!("{}/hover.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let button = page.locator("#hover-button");
    button.hover(None).await.expect("Failed to hover");

    // Verify hover worked (tooltip should be visible)
    let tooltip = page.locator("#tooltip");
    let is_visible = tooltip
        .is_visible()
        .await
        .expect("Failed to check visibility");
    assert!(is_visible);

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn set_checked_true_on_checkbox() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: set_checked(true) should check the checkbox
        let checkbox = page.locator("#checkbox");

        // Verify it starts unchecked
        let initially_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(!initially_checked, "Checkbox should start unchecked");

        // Set to checked
        checkbox
            .set_checked(true, None)
            .await
            .expect("Failed to set checked");

        // Verify it's now checked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(
            is_checked,
            "Checkbox should be checked after set_checked(true)"
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn set_checked_false_on_checkbox() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: set_checked(false) should uncheck the checkbox
        let checkbox = page.locator("#checkbox");

        // First check it
        checkbox.check(None).await.expect("Failed to check");
        let initially_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(initially_checked, "Checkbox should be checked");

        // Set to unchecked
        checkbox
            .set_checked(false, None)
            .await
            .expect("Failed to set unchecked");

        // Verify it's now unchecked
        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(
            !is_checked,
            "Checkbox should be unchecked after set_checked(false)"
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn set_checked_idempotent() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: set_checked() should be idempotent
        let checkbox = page.locator("#checkbox");

        // Set to checked twice
        checkbox
            .set_checked(true, None)
            .await
            .expect("Failed to set checked");
        checkbox
            .set_checked(true, None)
            .await
            .expect("Failed to set checked again");

        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(is_checked, "Checkbox should still be checked");

        // Set to unchecked twice
        checkbox
            .set_checked(false, None)
            .await
            .expect("Failed to set unchecked");
        checkbox
            .set_checked(false, None)
            .await
            .expect("Failed to set unchecked again");

        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(!is_checked, "Checkbox should still be unchecked");

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn set_checked_on_radio_button() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: set_checked() works on radio buttons
        let radio1 = page.locator("#radio1");
        let radio2 = page.locator("#radio2");

        // Set radio1 to checked
        radio1
            .set_checked(true, None)
            .await
            .expect("Failed to set radio1 checked");

        let radio1_checked = radio1
            .is_checked()
            .await
            .expect("Failed to check radio1 state");
        assert!(radio1_checked, "Radio1 should be checked");

        // Set radio2 to checked (should uncheck radio1)
        radio2
            .set_checked(true, None)
            .await
            .expect("Failed to set radio2 checked");

        let radio1_checked = radio1
            .is_checked()
            .await
            .expect("Failed to check radio1 state");
        let radio2_checked = radio2
            .is_checked()
            .await
            .expect("Failed to check radio2 state");
        assert!(!radio1_checked, "Radio1 should be unchecked");
        assert!(radio2_checked, "Radio2 should be checked");

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn set_checked_with_options() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/checkbox.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test: set_checked() accepts CheckOptions
        let checkbox = page.locator("#checkbox");

        // Use timeout option (10 seconds in milliseconds)
        let options = playwright_rs::protocol::CheckOptions::builder()
            .timeout(10000.0)
            .build();

        checkbox
            .set_checked(true, Some(options))
            .await
            .expect("Failed to set checked with options");

        let is_checked = checkbox.is_checked().await.expect("Failed to check state");
        assert!(is_checked, "Checkbox should be checked");

        server.shutdown();
    })
    .await;
}

// Cross-browser tests

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn set_checked_firefox() {
    crate::common::init_tracing();
    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");
    let browser = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");
    let page = browser.new_page().await.expect("Failed to create page");

    page.goto(&format!("{}/checkbox.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Test set_checked on Firefox
    let checkbox = page.locator("#checkbox");

    checkbox
        .set_checked(true, None)
        .await
        .expect("Failed to set checked");
    let is_checked = checkbox.is_checked().await.expect("Failed to check state");
    assert!(is_checked, "Checkbox should be checked in Firefox");

    checkbox
        .set_checked(false, None)
        .await
        .expect("Failed to set unchecked");
    let is_checked = checkbox.is_checked().await.expect("Failed to check state");
    assert!(!is_checked, "Checkbox should be unchecked in Firefox");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
#[ignore = "launches WebKit; runs in CI's --run-ignored lane"]
async fn set_checked_webkit() {
    crate::common::init_tracing();
    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");
    let browser = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");
    let page = browser.new_page().await.expect("Failed to create page");

    page.goto(&format!("{}/checkbox.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Test set_checked on WebKit
    let checkbox = page.locator("#checkbox");

    checkbox
        .set_checked(true, None)
        .await
        .expect("Failed to set checked");
    let is_checked = checkbox.is_checked().await.expect("Failed to check state");
    assert!(is_checked, "Checkbox should be checked in WebKit");

    checkbox
        .set_checked(false, None)
        .await
        .expect("Failed to set unchecked");
    let is_checked = checkbox.is_checked().await.expect("Failed to check state");
    assert!(!is_checked, "Checkbox should be unchecked in WebKit");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}
