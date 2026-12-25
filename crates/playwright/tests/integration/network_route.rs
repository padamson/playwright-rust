use crate::test_server::TestServer;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

/// Helper: await a Notify with a timeout, failing the test on timeout.
async fn notified_or_timeout(notify: &Notify, ms: u64, what: &str) {
    tokio::time::timeout(Duration::from_millis(ms), notify.notified())
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn route_abort_blocks_fetch() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Set up route to abort image requests
        page.route("**/*.png", |route| async move { route.abort(None).await })
            .await
            .expect("Failed to set up route");

        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Try to fetch an image - should fail due to abort
        let result = page
            .evaluate_value(
                r#"
        fetch('/image.png')
            .then(() => 'success')
            .catch(() => 'failed')
        "#,
            )
            .await
            .expect("Failed to evaluate");

        assert_eq!(result, "failed", "Image request should have been aborted");

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn route_continue_allows_fetch() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Set up route that continues all requests
        page.route("**/*", |route| async move { route.continue_(None).await })
            .await
            .expect("Failed to set up route");

        let response = page
            .goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate")
            .expect("Expected a response");

        assert_eq!(
            response.status(),
            200,
            "Request should succeed when continued"
        );

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn route_keeps_preflighted_cross_origin_redirect() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {

    page.goto(&server.url().replace("127.0.0.1", "localhost"), None)
        .await
        .expect("Failed to navigate");
    page.route("**/never-matches", |route| async move {
        route.continue_(None).await
    })
    .await
    .expect("Failed to set up route");

    let result = page
        .evaluate_value(&format!(
            r#"
        fetch(`{}/cors-redirect?to=${{encodeURIComponent(location.origin)}}`, {{ credentials: 'include', headers: {{ 'X-App-Version': '1.2.3' }} }})
            .then(async response => `${{response.status}} ${{await response.text()}}`)
            .catch(error => `failed: ${{error}}`)
        "#,
            server.url()
        ))
        .await
        .expect("Failed to evaluate");

    assert_eq!(result, "200 file contents");

    server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn route_conditional_abort() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Conditionally abort based on URL
        page.route("**/*", |route| async move {
            let request = route.request();
            if request.url().contains("block-me") {
                route.abort(None).await
            } else {
                route.continue_(None).await
            }
        })
        .await
        .expect("Failed to set up route");

        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Request with "block-me" should fail
        let blocked = page
            .evaluate_value(
                r#"
        fetch('/block-me')
            .then(() => 'success')
            .catch(() => 'failed')
        "#,
            )
            .await
            .expect("Failed to evaluate");
        assert_eq!(
            blocked, "failed",
            "Request with 'block-me' should be blocked"
        );

        // Normal request should succeed
        let allowed = page
            .evaluate_value(
                r#"
        fetch('/allowed')
            .then(() => 'success')
            .catch(() => 'failed')
        "#,
            )
            .await
            .expect("Failed to evaluate");
        assert_eq!(allowed, "success", "Normal request should succeed");

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn route_pattern_specificity() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Set up multiple routes with different patterns
        page.route("**/*.css", |route| async move { route.abort(None).await })
            .await
            .expect("Failed to set up CSS route");

        page.route("**/*.js", |route| async move { route.abort(None).await })
            .await
            .expect("Failed to set up JS route");

        page.route(
            "**/*.html",
            |route| async move { route.continue_(None).await },
        )
        .await
        .expect("Failed to set up HTML route");

        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        // CSS should be blocked
        let css_result = page
            .evaluate_value(
                r#"
        fetch('/style.css')
            .then(() => 'success')
            .catch(() => 'failed')
        "#,
            )
            .await
            .expect("Failed to evaluate");
        assert_eq!(css_result, "failed", "CSS should be blocked");

        // JS should be blocked
        let js_result = page
            .evaluate_value(
                r#"
        fetch('/script.js')
            .then(() => 'success')
            .catch(() => 'failed')
        "#,
            )
            .await
            .expect("Failed to evaluate");
        assert_eq!(js_result, "failed", "JS should be blocked");

        server.shutdown();
    })
    .await;
}

// ============================================================================
// Glob pattern matching for route handlers
// ============================================================================

#[tokio::test]
async fn route_pattern_matching_wildcard() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Track which handlers were called
        let png_called = Arc::new(Mutex::new(false));
        let js_called = Arc::new(Mutex::new(false));
        let all_called = Arc::new(Mutex::new(false));

        let png_called_clone = png_called.clone();
        let js_called_clone = js_called.clone();
        let all_called_clone = all_called.clone();

        // Notify fires when the wildcard handler runs (covers the HTML navigation request)
        let notify = Arc::new(Notify::new());
        let notify_clone = notify.clone();

        // Register handlers for different patterns
        // Note: Last registered wins, so order matters

        // Handler for all requests (should NOT be called if more specific handler matches)
        page.route("**/*", move |route| {
            let all_called = all_called_clone.clone();
            let n = notify_clone.clone();
            async move {
                *all_called.lock().unwrap() = true;
                n.notify_one();
                route.continue_(None).await
            }
        })
        .await
        .expect("Failed to set up wildcard route");

        // Handler for PNG images (more specific, registered last, should win)
        page.route("**/*.png", move |route| {
            let png_called = png_called_clone.clone();
            async move {
                *png_called.lock().unwrap() = true;
                route.abort(None).await
            }
        })
        .await
        .expect("Failed to set up PNG route");

        // Handler for JS files
        page.route("**/*.js", move |route| {
            let js_called = js_called_clone.clone();
            async move {
                *js_called.lock().unwrap() = true;
                route.abort(None).await
            }
        })
        .await
        .expect("Failed to set up JS route");

        // Navigate - HTML should match wildcard and continue
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        notified_or_timeout(&notify, 5000, "wildcard route handler").await;

        server.shutdown();

        // Verify wildcard handler was called for HTML (most general pattern wins for this URL)
        tracing::info!(
            "Handler calls - all: {}, png: {}, js: {}",
            *all_called.lock().unwrap(),
            *png_called.lock().unwrap(),
            *js_called.lock().unwrap()
        );
    })
    .await;
}

#[tokio::test]
async fn route_pattern_priority() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Track handler calls
        let first_called = Arc::new(Mutex::new(0));
        let second_called = Arc::new(Mutex::new(0));

        let first_called_clone = first_called.clone();
        let second_called_clone = second_called.clone();

        // Notify fires when the second (last-registered) handler runs
        let notify = Arc::new(Notify::new());
        let notify_clone = notify.clone();

        // Register first handler
        page.route("**/*", move |route| {
            let first_called = first_called_clone.clone();
            async move {
                *first_called.lock().unwrap() += 1;
                route.continue_(None).await
            }
        })
        .await
        .expect("Failed to set up first route");

        // Register second handler with same pattern (should win due to last-registered-wins)
        page.route("**/*", move |route| {
            let second_called = second_called_clone.clone();
            let n = notify_clone.clone();
            async move {
                *second_called.lock().unwrap() += 1;
                n.notify_one();
                route.continue_(None).await
            }
        })
        .await
        .expect("Failed to set up second route");

        // Navigate
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        notified_or_timeout(&notify, 5000, "second route handler").await;

        server.shutdown();

        // Last registered handler should be called
        assert_eq!(
            *first_called.lock().unwrap(),
            0,
            "First handler should NOT be called (last registered wins)"
        );
        assert!(
            *second_called.lock().unwrap() > 0,
            "Second handler should be called (last registered wins)"
        );
    })
    .await;
}

#[tokio::test]
async fn route_conditional_matching() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Test: Handler can inspect URL and conditionally abort
        let abort_count = Arc::new(Mutex::new(0));
        let continue_count = Arc::new(Mutex::new(0));

        let abort_count_clone = abort_count.clone();
        let continue_count_clone = continue_count.clone();

        let notify = Arc::new(Notify::new());
        let notify_clone = notify.clone();

        page.route("**/*", move |route| {
            let abort_count = abort_count_clone.clone();
            let continue_count = continue_count_clone.clone();
            let n = notify_clone.clone();
            async move {
                let request = route.request();
                let url = request.url();

                if url.contains("image") || url.contains(".png") || url.contains(".jpg") {
                    *abort_count.lock().unwrap() += 1;
                    route.abort(None).await
                } else {
                    *continue_count.lock().unwrap() += 1;
                    n.notify_one();
                    route.continue_(None).await
                }
            }
        })
        .await
        .expect("Failed to set up conditional route");

        // Navigate (should continue)
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        notified_or_timeout(&notify, 5000, "conditional route continue handler").await;

        server.shutdown();

        assert!(
            *continue_count.lock().unwrap() > 0,
            "Continue should be called for HTML"
        );
    })
    .await;
}

#[tokio::test]
async fn route_extension_patterns() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Test file extension glob patterns
        let html_called = Arc::new(Mutex::new(false));
        let html_called_clone = html_called.clone();

        let notify = Arc::new(Notify::new());
        let notify_clone = notify.clone();

        // Pattern: match .html files (but server returns / without extension)
        // So use a pattern that matches URLs ending with /
        page.route("**/", move |route| {
            let html_called = html_called_clone.clone();
            let n = notify_clone.clone();
            async move {
                *html_called.lock().unwrap() = true;
                n.notify_one();
                route.continue_(None).await
            }
        })
        .await
        .expect("Failed to set up root path route");

        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        notified_or_timeout(&notify, 5000, "extension pattern route handler").await;

        server.shutdown();

        assert!(
            *html_called.lock().unwrap(),
            "Extension/path pattern should work"
        );
    })
    .await;
}

#[tokio::test]
async fn route_matches_a_url_relative_to_the_base_url() {
    let server = TestServer::start().await;
    let options = playwright_rs::protocol::BrowserContextOptions::builder()
        .base_url(format!("{}/foobar/", server.url()))
        .build();
    crate::common::with_page_with(options, async |page| {
        page.route("./kek/index.html", |route| async move {
            let body = playwright_rs::protocol::FulfillOptions::builder()
                .body_string("base-url-matched-route")
                .build();
            route.fulfill(body).await
        })
        .await
        .unwrap();

        let response = page
            .goto("./kek/index.html", None)
            .await
            .unwrap()
            .expect("a response");
        assert_eq!(
            response.url(),
            format!("{}/foobar/kek/index.html", server.url())
        );
        assert_eq!(response.text().await.unwrap(), "base-url-matched-route");
    })
    .await;
    server.shutdown();
}
