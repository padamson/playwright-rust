use crate::test_server::TestServer;

// ============================================================================
// page.frames() + page.is_closed()
// ============================================================================

/// Exercises frames(), main_frame(), and is_closed() in one session.
#[tokio::test]
async fn page_frames_and_is_closed() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        // frames() returns at least the main frame; main frame URL matches page URL
        let frames = page.frames().await.expect("Failed to get frames");
        assert!(
            !frames.is_empty(),
            "frames() must return at least one frame"
        );

        let main_frame = page.main_frame().await.expect("Failed to get main frame");
        let frame_url = main_frame.url();
        let page_url = page.url();

        assert!(
            frame_url == page_url
                || frame_url.trim_end_matches('/') == page_url.trim_end_matches('/'),
            "Main frame URL '{}' should match page URL '{}'",
            frame_url,
            page_url
        );

        assert_eq!(
            frames[0].url(),
            main_frame.url(),
            "First frame in frames() must be the main frame"
        );

        // is_closed() is false while page is open, true after close()
        assert!(!page.is_closed(), "Newly created page should not be closed");
        page.close().await.expect("Failed to close page");
        assert!(page.is_closed(), "Page should be closed after close()");
    })
    .await;
}
