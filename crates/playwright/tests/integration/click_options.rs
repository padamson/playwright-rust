use crate::test_server::TestServer;
use playwright_rs::protocol::Playwright;
use playwright_rs::protocol::click::{ClickOptions, KeyboardModifier, MouseButton, Position};

#[tokio::test]
async fn click_with_button_options() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test 1: Default click (left button)
        let button = page.locator("#button");
        button.click(None).await.expect("Failed to click");

        let result = page.locator("#result").inner_text().await.unwrap();
        assert!(result.contains("left"), "Default should be left click");

        // Reset
        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test 2: Right click
        let options = ClickOptions::builder().button(MouseButton::Right).build();
        button
            .click(Some(options))
            .await
            .expect("Failed to right-click");

        let result = page.locator("#result").inner_text().await.unwrap();
        // Right click can trigger contextmenu or auxclick event
        assert!(
            result.contains("contextmenu")
                || result.contains("right")
                || result.contains("auxclick"),
            "Should register right click: {}",
            result
        );

        // Reset
        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test 3: Middle click
        let options = ClickOptions::builder().button(MouseButton::Middle).build();
        button
            .click(Some(options))
            .await
            .expect("Failed to middle-click");

        let result = page.locator("#result").inner_text().await.unwrap();
        assert!(
            result.contains("middle"),
            "Should register middle click: {}",
            result
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn click_with_modifiers() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Click with Shift modifier
        let button = page.locator("#button");
        let options = ClickOptions::builder()
            .modifiers(vec![KeyboardModifier::Shift])
            .build();
        button
            .click(Some(options))
            .await
            .expect("Failed to click with modifiers");

        let result = page.locator("#result").inner_text().await.unwrap();
        assert!(
            result.contains("shiftKey:true"),
            "Should have Shift modifier: {}",
            result
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn click_with_position() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Click at specific position
        let button = page.locator("#button");
        let options = ClickOptions::builder()
            .position(Position { x: 10.0, y: 10.0 })
            .build();
        button
            .click(Some(options))
            .await
            .expect("Failed to click with position");

        // Just verify click worked (position is relative to element)
        let result = page.locator("#result").inner_text().await.unwrap();
        assert!(
            !result.is_empty(),
            "Click with position should trigger event"
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn click_with_force() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Click button with force option (verifies option is passed correctly)
        let button = page.locator("#button");
        let options = ClickOptions::builder().force(true).build();

        let result = button.click(Some(options)).await;

        // Force click should succeed
        assert!(result.is_ok(), "Force click should succeed");

        // Verify click was registered
        let text = page.locator("#result").inner_text().await.unwrap();
        assert!(!text.is_empty(), "Click should have been registered");

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn click_with_trial() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Trial click (should not actually click)
        let button = page.locator("#button");
        let options = ClickOptions::builder().trial(true).build();
        button
            .click(Some(options))
            .await
            .expect("Failed to trial click");

        // Result should still be empty since trial doesn't actually click
        let result = page.locator("#result").inner_text().await.unwrap();
        assert!(
            result.is_empty(),
            "Trial click should not trigger event: {}",
            result
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn dblclick_with_options() {
    crate::common::with_page(async |page| {
        let server = TestServer::start().await;

        page.goto(&format!("{}/click_options.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Double-click
        let button = page.locator("#button");
        button.dblclick(None).await.expect("Failed to double-click");

        let result = page.locator("#result").inner_text().await.unwrap();
        assert!(
            result.contains("dblclick"),
            "Should register double-click: {}",
            result
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn click_options_firefox() {
    crate::common::init_tracing();
    // Cross-browser test: Firefox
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

    page.goto(&format!("{}/click_options.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let button = page.locator("#button");
    let options = ClickOptions::builder().button(MouseButton::Right).build();
    button
        .click(Some(options))
        .await
        .expect("Failed to right-click in Firefox");

    let result = page.locator("#result").inner_text().await.unwrap();
    assert!(
        result.contains("contextmenu") || result.contains("right") || result.contains("auxclick"),
        "Firefox should register right click: {}",
        result
    );

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
#[ignore = "launches WebKit; runs in CI's --run-ignored lane"]
async fn click_options_webkit() {
    crate::common::init_tracing();
    // Cross-browser test: WebKit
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

    page.goto(&format!("{}/click_options.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let button = page.locator("#button");
    let options = ClickOptions::builder().button(MouseButton::Right).build();
    button
        .click(Some(options))
        .await
        .expect("Failed to right-click in WebKit");

    let result = page.locator("#result").inner_text().await.unwrap();
    assert!(
        result.contains("contextmenu") || result.contains("right") || result.contains("auxclick"),
        "WebKit should register right click: {}",
        result
    );

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}
