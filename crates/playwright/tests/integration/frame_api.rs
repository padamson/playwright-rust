use crate::test_server::TestServer;
use playwright_rs::server::channel_owner::ChannelOwner;

// ============================================================================
// frame.locator()
// ============================================================================

/// Main frame locator: create a locator and use it to click a button
#[tokio::test]
async fn frame_locator() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        page.goto(&format!("{}/button.html", server.url()), None)
            .await?;

        let frame = page.main_frame().await?;

        // Frame::locator should create a Locator scoped to this frame.
        // Use the specific id selector to avoid strict-mode errors (button.html has 2 buttons).
        let btn = frame.locator("#btn");
        let text = btn.text_content().await?;
        assert_eq!(text, Some("Click me".to_string()));

        server.shutdown();
        Ok(())
    })
    .await
}

// ============================================================================
// frame.get_by_text()
// ============================================================================

/// Main frame get_by_text: find element by text content
#[tokio::test]
async fn frame_get_by_text() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        page.goto(&format!("{}/button.html", server.url()), None)
            .await?;

        let frame = page.main_frame().await?;

        // Frame::get_by_text should find elements containing the exact text.
        // button.html has two buttons: "Click me" and "Click me 2".
        // Use exact match for the first button's full text.
        let btn = frame.get_by_text("Click me", true);
        let text = btn.text_content().await?;
        assert_eq!(text, Some("Click me".to_string()));

        server.shutdown();
        Ok(())
    })
    .await
}

// ============================================================================
// frame.name()
// ============================================================================

/// Main frame name should be an empty string
#[tokio::test]
async fn frame_name() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let frame = page.main_frame().await?;

        // The main frame's name is an empty string in Playwright
        assert_eq!(frame.name(), "");

        Ok(())
    })
    .await
}

// ============================================================================
// frame.page()
// ============================================================================

/// frame.page() returns the owning Page
#[tokio::test]
async fn frame_page() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let frame = page.main_frame().await?;

        // frame.page() should return the owning Page
        let frame_page = frame.page().expect("Frame should have an owning page");
        // Both page and frame_page refer to the same underlying page
        assert_eq!(frame_page.url(), page.url());

        Ok(())
    })
    .await
}

// ============================================================================
// frame.is_detached()
// ============================================================================

/// Main frame is_detached() returns false
#[tokio::test]
async fn frame_is_detached() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let frame = page.main_frame().await?;

        // The main frame of an active page is not detached
        assert!(!frame.is_detached());

        Ok(())
    })
    .await
}

// ============================================================================
// frame.parent_frame()
// ============================================================================

/// Main frame has no parent frame
#[tokio::test]
async fn frame_parent_frame() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let frame = page.main_frame().await?;

        // The main frame has no parent frame (it IS the top-level frame)
        assert!(frame.parent_frame().is_none());

        Ok(())
    })
    .await
}

// ============================================================================
// frame.get_by_* combined test
// ============================================================================

// ============================================================================
// frame.evaluate_handle()
// ============================================================================

#[tokio::test]
async fn frame_evaluate_handle_to_an_element_converts_with_as_element() {
    crate::common::with_page(async |page| {
        let has_a_box = async {
            page.goto("data:text/html,<body><h1>Hello</h1></body>", None)
                .await?;
            let element = page
                .main_frame()
                .await?
                .evaluate_handle("document.body", ())
                .await?
                .as_element();
            match element {
                Some(element) => Ok(element.bounding_box().await?.is_some()),
                None => Ok::<_, playwright_rs::Error>(false),
            }
        }
        .await;

        assert!(matches!(has_a_box, Ok(true)), "got {has_a_box:?}");
    })
    .await;
}

// ============================================================================
// frame.child_frames()
// ============================================================================

/// Main frame has no child frames on a simple page
#[tokio::test]
async fn frame_child_frames_empty_on_simple_page() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        page.goto(
            "data:text/html,<html><body><p>No iframes here</p></body></html>",
            None,
        )
        .await?;

        let frame = page.main_frame().await?;

        // A simple page with no iframes should have zero child frames
        let children = frame.child_frames();
        assert!(
            children.is_empty(),
            "Main frame on a simple page should have no child frames, got {}",
            children.len()
        );

        Ok(())
    })
    .await
}

/// Main frame child_frames() returns child frames when iframes are present
#[tokio::test]
async fn frame_child_frames_with_iframes() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        // iframe-test.html has 2 iframes (/iframe-content.html and /iframe-content2.html)
        // Set up waiter for frameattached before navigating so both iframes are tracked
        let frame_waiter = page.expect_event("frameattached", Some(5000.0)).await?;
        page.goto(&format!("{}/iframe-test.html", server.url()), None)
            .await?;
        frame_waiter
            .wait()
            .await
            .expect("frameattached did not fire");

        // Wait for iframes to fully load
        page.wait_for_load_state(None).await?;

        let frame = page.main_frame().await?;
        let children = frame.child_frames();

        assert!(
            !children.is_empty(),
            "Main frame should have child frames when iframes are present"
        );
        assert_eq!(
            children.len(),
            2,
            "iframe-test.html has 2 iframes, got {}",
            children.len()
        );

        // Each child frame should have a non-empty URL (pointing to the iframe content)
        for child in &children {
            let url = child.url();
            assert!(!url.is_empty(), "Child frame URL should not be empty");
            assert!(
                url.contains("iframe-content") || url.contains("about:blank"),
                "Child frame URL '{}' should contain iframe-content",
                url
            );
        }

        server.shutdown();
        Ok(())
    })
    .await
}

/// Child frames have parent_frame() pointing back to main frame
#[tokio::test]
async fn frame_child_frames_parent_reference() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let frame_waiter = page.expect_event("frameattached", Some(5000.0)).await?;
        page.goto(&format!("{}/iframe-test.html", server.url()), None)
            .await?;
        frame_waiter
            .wait()
            .await
            .expect("frameattached did not fire");

        page.wait_for_load_state(None).await?;

        let frame = page.main_frame().await?;
        let children = frame.child_frames();
        assert_eq!(children.len(), 2, "the fixture has two iframes");

        // Verify child frames report the main frame as their parent
        for child in &children {
            let parent = child.parent_frame();
            assert!(parent.is_some(), "Child frame should have a parent frame");
            assert_eq!(
                parent.unwrap().guid(),
                frame.guid(),
                "Child frame's parent_frame() GUID should match the main frame's GUID"
            );
        }

        server.shutdown();
        Ok(())
    })
    .await
}

/// Frame get_by_* methods work on main frame
#[tokio::test]
async fn frame_get_by_methods() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        // Navigate to a page with various elements
        page.goto(
            "data:text/html,<html><body>\
            <input type='text' placeholder='Enter email' data-testid='email-input' />\
            <label for='name'>Full Name</label>\
            <input id='name' type='text' />\
            <img src='data:,' alt='Logo Image' />\
            <span title='Tooltip Text'>item</span>\
            <button role='button'>Submit</button>\
        </body></html>",
            None,
        )
        .await?;

        let frame = page.main_frame().await?;

        // get_by_placeholder
        let by_placeholder = frame.get_by_placeholder("Enter email", true);
        assert_eq!(by_placeholder.count().await?, 1);

        // get_by_label
        let by_label = frame.get_by_label("Full Name", true);
        assert_eq!(by_label.count().await?, 1);

        // get_by_alt_text
        let by_alt = frame.get_by_alt_text("Logo Image", true);
        assert_eq!(by_alt.count().await?, 1);

        // get_by_title
        let by_title = frame.get_by_title("Tooltip Text", true);
        assert_eq!(by_title.count().await?, 1);

        // get_by_test_id
        let by_test_id = frame.get_by_test_id("email-input");
        assert_eq!(by_test_id.count().await?, 1);

        // get_by_role
        use playwright_rs::protocol::locator::AriaRole;
        let by_role = frame.get_by_role(AriaRole::Button, None);
        assert_eq!(by_role.count().await?, 1);

        server.shutdown();
        Ok(())
    })
    .await
}

/// A frame reached through the frame tree, rather than from `page.main_frame()`,
/// still knows its page, so locators built from it work.
#[tokio::test]
async fn a_child_frame_knows_its_page() {
    let server = crate::test_server::TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/iframe-test.html", server.url()), None)
            .await
            .expect("navigate");

        let main = page.main_frame().await.expect("main frame");
        let children = main.child_frames();
        assert_eq!(children.len(), 2, "the fixture has two iframes");

        for child in &children {
            assert!(
                child.page().is_some(),
                "a child frame should carry its page back-reference"
            );
        }

        // The whole point of the back-reference: locators built from the frame.
        let heading = children
            .iter()
            .find(|frame| frame.url().ends_with("/iframe-content.html"))
            .expect("the first iframe")
            .locator("h1")
            .text_content()
            .await
            .expect("read the heading through a child frame's locator");
        assert_eq!(heading, Some("Inside Frame".to_string()));

        // And back up: the parent of a child is the main frame, also wired.
        let parent = children[0].parent_frame().expect("a parent frame");
        assert!(parent.page().is_some(), "the parent should be wired too");

        server.shutdown();
    })
    .await;
}

/// `page.on_load` is the document's load, not each frame's, so a page full
/// of iframes still raises it exactly once.
#[tokio::test]
async fn iframes_do_not_raise_the_page_load_event() {
    use std::sync::{Arc, Mutex};

    let server = crate::test_server::TestServer::start().await;
    crate::common::with_page(async |page| {
        let loads = Arc::new(Mutex::new(0usize));
        let sink = Arc::clone(&loads);
        page.on_load(move || {
            let sink = Arc::clone(&sink);
            async move {
                *sink.lock().expect("load counter") += 1;
                Ok(())
            }
        })
        .await
        .expect("subscribe to load");

        // The fixture has two iframes, each of which reports its own load state.
        page.goto(&format!("{}/iframe-test.html", server.url()), None)
            .await
            .expect("navigate");
        crate::common::poll_until(std::time::Duration::from_secs(5), || {
            *loads.lock().expect("load counter") >= 1
        })
        .await;
        // Give any stray frame loads a chance to be counted before asserting.
        crate::common::poll_until(std::time::Duration::from_millis(500), || false).await;

        assert_eq!(
            *loads.lock().expect("load counter"),
            1,
            "only the main frame's load is the page's load"
        );

        server.shutdown();
    })
    .await;
}
