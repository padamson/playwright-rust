// Copyright 2026 Paul Adamson
// Licensed under the Apache License, Version 2.0
//
// Covers back-reference properties: dialog.page(), download.page(),
// response.request(), response.frame(), request.frame().
// Also verifies Response struct field encapsulation.

use crate::test_server::TestServer;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::Notify;

// ============================================================================
// Response accessors, request(), and frame() — single browser session
// ============================================================================

/// Verify Response field encapsulation plus response.request() and response.frame()
#[tokio::test]
async fn response_accessors_and_back_references() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let server = TestServer::start().await;

        let response = page
            .goto(&server.url(), None)
            .await?
            .expect("goto should return a response");

        // Field encapsulation: all accessors work
        assert!(response.url().starts_with("http://"));
        assert_eq!(response.status(), 200);
        assert!(response.ok());
        let _status_text = response.status_text();
        let _headers = response.headers();

        // response.request() back-reference
        let request = response
            .request()
            .expect("response.request() should return the owning Request");
        assert!(request.url().starts_with("http://"));
        assert_eq!(request.method(), "GET");

        // response.frame() back-reference
        let frame = response
            .frame()
            .expect("response.frame() should return the owning Frame");
        assert!(frame.url().starts_with("http://"));

        server.shutdown();
        Ok(())
    })
    .await
}

// ============================================================================
// dialog.page()
// ============================================================================

/// Verify dialog.page() returns the Page that owns the dialog
#[tokio::test]
async fn dialog_page_back_reference() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let page_url_from_dialog = Arc::new(Mutex::new(None));
        let url_clone = page_url_from_dialog.clone();

        let dialog_notify = Arc::new(Notify::new());
        let dialog_notify2 = dialog_notify.clone();

        page.on_dialog(move |dialog| {
            let url_capture = url_clone.clone();
            let notify = dialog_notify2.clone();
            async move {
                if let Some(dialog_page) = dialog.page() {
                    *url_capture.lock().unwrap() = Some(dialog_page.url().to_string());
                }
                let result = dialog.accept(None).await;
                notify.notify_one();
                result
            }
        })
        .await?;

        let _ = page.goto("about:blank", None).await;

        page.evaluate_expression(
            r#"
        const button = document.createElement('button');
        button.onclick = () => alert('test');
        button.textContent = 'Alert';
        document.body.appendChild(button);
        "#,
        )
        .await?;

        let locator = page.locator("button");
        locator.click(None).await?;

        tokio::time::timeout(Duration::from_millis(5000), dialog_notify.notified())
            .await
            .expect("on_dialog did not fire");

        let url = page_url_from_dialog.lock().unwrap().take();
        assert_eq!(url, Some("about:blank".to_string()));

        Ok(())
    })
    .await?;
    Ok(())
}

// ============================================================================
// download.page()
// ============================================================================

/// Verify download.page() returns the Page that triggered the download
#[tokio::test]
async fn download_page_back_reference() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let page_url_from_download = Arc::new(Mutex::new(None));
        let url_clone = page_url_from_download.clone();

        page.on_download(move |download| {
            let url_capture = url_clone.clone();
            async move {
                let download_page = download.page();
                *url_capture.lock().unwrap() = Some(download_page.url().to_string());
                Ok(())
            }
        })
        .await?;

        let _ = page.goto("about:blank", None).await;

        page.evaluate_expression(
            r#"
        const a = document.createElement('a');
        a.href = 'data:text/plain;charset=utf-8,Hello';
        a.download = 'test.txt';
        a.id = 'dl';
        a.textContent = 'Download';
        document.body.appendChild(a);
        "#,
        )
        .await?;

        let download_waiter = page.expect_event("download", Some(5000.0)).await?;

        let locator = page.locator("#dl");
        locator.click(None).await?;

        download_waiter
            .wait()
            .await
            .expect("download event did not fire");

        let url = page_url_from_download.lock().unwrap().take();
        assert_eq!(url, Some("about:blank".to_string()));

        Ok(())
    })
    .await?;
    Ok(())
}

// ============================================================================
// request.frame()
// ============================================================================

/// Verify request.frame() returns the Frame that initiated the request
#[tokio::test]
async fn request_frame_back_reference() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let server = TestServer::start().await;

        let has_frame = Arc::new(Mutex::new(false));
        let has_frame_clone = has_frame.clone();

        let request_notify = Arc::new(Notify::new());
        let request_notify2 = request_notify.clone();

        page.on_request(move |request| {
            let flag = has_frame_clone.clone();
            let notify = request_notify2.clone();
            async move {
                if request.frame().is_some() {
                    *flag.lock().unwrap() = true;
                }
                notify.notify_one();
                Ok(())
            }
        })
        .await?;

        let _ = page.goto(&server.url(), None).await;

        tokio::time::timeout(Duration::from_millis(5000), request_notify.notified())
            .await
            .expect("on_request did not fire");

        assert!(
            *has_frame.lock().unwrap(),
            "request.frame() should return Some(Frame)"
        );

        server.shutdown();
        Ok(())
    })
    .await
}
