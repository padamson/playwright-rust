use std::sync::Arc;

use tokio::sync::Mutex;

use crate::test_server::TestServer;

/// Exercises on_request, on_response, on_request_finished, and on_request_failed events
/// for a simple page load and an iframe-containing page load.
#[tokio::test]
async fn page_network_events() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        // Simple page load: on_request, on_response, on_request_finished, and on_request_failed
        let events = Arc::new(Mutex::new(vec![]));

        let events2 = events.clone();
        page.on_request(move |request| {
            let events = events2.clone();
            async move {
                events
                    .lock()
                    .await
                    .push(format!("{} {}", request.method(), request.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set request handler");

        let events2 = events.clone();
        page.on_response(move |response| {
            let events = events2.clone();
            async move {
                events
                    .lock()
                    .await
                    .push(format!("{} {}", response.status(), response.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set response handler");

        let events2 = events.clone();
        page.on_request_finished(move |response| {
            let events = events2.clone();
            async move {
                events.lock().await.push(format!("DONE {}", response.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set request finished handler");

        let events2 = events.clone();
        page.on_request_failed(move |response| {
            let events = events2.clone();
            async move {
                events.lock().await.push(format!("FAIL {}", response.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set request failed handler");

        page.goto(&server.url(), None)
            .await
            .expect("Failed to navigate");

        let mut binding = events.lock().await;
        let events: &mut Vec<_> = binding.as_mut();

        // Since events are dispatched via `tokio::spawn`, we cannot guarantee the order of events.
        // So we sort them before asserting.
        // See more in file `crates/playwright/src/protocol/browser_context/dispatch.rs`:
        // * BrowserContext::dispatch_request_event
        // * BrowserContext::dispatch_response_event
        events.sort();

        assert_eq!(events.len(), 3);
        assert_eq!(Some(&format!("200 {}/", server.url())), events.first());
        assert_eq!(Some(&format!("DONE {}/", server.url())), events.get(1));
        assert_eq!(Some(&format!("GET {}/", server.url())), events.get(2));

        drop(binding);

        // iframe page: on_request and on_response fire for both the parent and the embedded frame
        let iframe_events = Arc::new(Mutex::new(vec![]));

        let events2 = iframe_events.clone();
        page.on_request(move |request| {
            let events = events2.clone();
            async move {
                events.lock().await.push(format!("GET {}", request.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set request handler");

        let events2 = iframe_events.clone();
        page.on_response(move |response| {
            let events = events2.clone();
            async move {
                events
                    .lock()
                    .await
                    .push(format!("{} {}", response.status(), response.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set response handler");

        page.goto(&format!("{}/frame.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        let mut binding = iframe_events.lock().await;
        let iframe_events: &mut Vec<_> = binding.as_mut();

        // Since events are dispatched via `tokio::spawn`, we cannot guarantee the order of events.
        // So we sort them before asserting.
        // See more in file `crates/playwright/src/protocol/browser_context/dispatch.rs`:
        // * BrowserContext::dispatch_request_event
        // * BrowserContext::dispatch_response_event
        iframe_events.sort();

        assert_eq!(4, iframe_events.len());
        assert_eq!(
            &vec![
                format!("200 {}/button.html", server.url()),
                format!("200 {}/frame.html", server.url()),
                format!("GET {}/button.html", server.url()),
                format!("GET {}/frame.html", server.url()),
            ],
            iframe_events
        );

        drop(binding);
    })
    .await;
    server.shutdown();
}

#[tokio::test]
async fn request_failed_event() {
    crate::common::with_page(async |page| {
        let events = Arc::new(Mutex::new(vec![]));

        let events2 = events.clone();
        page.on_request_failed(move |request| {
            let events = events2.clone();
            async move {
                events
                    .lock()
                    .await
                    .push(format!("FAIL {} {}", request.method(), request.url()));
                Ok(())
            }
        })
        .await
        .expect("Failed to set request failed handler");

        // Navigate to a non-routable address to trigger a request failure
        let result = page.goto("http://localhost:1", None).await;
        assert!(result.is_err(), "Navigation to bad port should fail");

        let events = events.lock().await;
        assert!(
            !events.is_empty(),
            "Should have received at least one requestFailed event"
        );
        assert!(
            events[0].starts_with("FAIL GET"),
            "Failed event should contain method: {}",
            events[0]
        );
    })
    .await;
}
