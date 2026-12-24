use playwright_rs::Error;
use playwright_rs::protocol::{AriaSnapshotMode, AriaSnapshotOptions};
use playwright_rs::{expect, expect_page};

#[tokio::test]
async fn to_match_aria_snapshot_basic() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1><button>Click me</button>", None)
            .await
            .expect("Failed to set content");

        let body = page.locator("body");
        expect(body)
            .to_match_aria_snapshot("- heading \"Hello\" [level=1]\n- button \"Click me\"")
            .await
            .expect("ARIA snapshot should match heading and button");
    })
    .await;
}

#[tokio::test]
async fn to_match_aria_snapshot_negation() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1><button>Click me</button>", None)
            .await
            .expect("Failed to set content");

        let body = page.locator("body");
        // A snapshot that does NOT match should pass with .not()
        expect(body)
            .not()
            .to_match_aria_snapshot("- heading \"Goodbye\" [level=1]")
            .await
            .expect("ARIA snapshot for wrong heading should NOT match");
    })
    .await;
}

#[tokio::test]
async fn to_match_aria_snapshot_mismatch_fails() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1>", None)
            .await
            .expect("Failed to set content");

        let body = page.locator("body");
        let result = expect(body)
            .with_timeout(std::time::Duration::from_millis(500))
            .to_match_aria_snapshot("- heading \"Goodbye\" [level=1]")
            .await;

        // A genuine mismatch must surface as an assertion variant, never as a
        // generic ProtocolError. The connection layer classifies on the content of
        // the driver's `errorDetails`; the 1.61 driver attaches that object to
        // every `expect` error, so an infrastructure failure (empty details) is a
        // ProtocolError while a real mismatch/timeout populates a field. This pins
        // the end-to-end wire path the error_parsing unit tests can't reach.
        assert!(
            matches!(
                result,
                Err(Error::AssertionFailed(_) | Error::AssertionTimeout(_))
            ),
            "Mismatched ARIA snapshot should be an assertion error, got: {result:?}"
        );
    })
    .await;
}

#[tokio::test]
async fn page_aria_snapshot_matches_body_locator() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1><button>Click me</button>", None)
            .await
            .expect("Failed to set content");

        // Page::aria_snapshot() should produce the same YAML as the
        // explicit locator("body").aria_snapshot() form it shorthand-wraps.
        let from_page = page
            .aria_snapshot(None)
            .await
            .expect("Page::aria_snapshot should succeed");
        let from_locator = page
            .locator("body")
            .aria_snapshot(None)
            .await
            .expect("Locator::aria_snapshot should succeed");

        assert_eq!(
            from_page, from_locator,
            "Page::aria_snapshot must equal page.locator(\"body\").aria_snapshot()"
        );

        // Sanity-check the snapshot mentions both the heading and the button.
        assert!(
            from_page.contains("Hello"),
            "Snapshot should mention heading text: {from_page}"
        );
        assert!(
            from_page.contains("Click me"),
            "Snapshot should mention button text: {from_page}"
        );
    })
    .await;
}

#[tokio::test]
async fn aria_snapshot_options_plumb_through() {
    crate::common::with_page(async |page| {
        page.set_content(
            "<main><h1>Title</h1><nav><a href='#'>Home</a><a href='#'>About</a></nav></main>",
            None,
        )
        .await
        .expect("Failed to set content");

        let body = page.locator("body");

        let default_snapshot = body
            .aria_snapshot(None)
            .await
            .expect("default aria_snapshot should succeed");

        let ai_snapshot = body
            .aria_snapshot(Some(
                AriaSnapshotOptions::default().mode(AriaSnapshotMode::Ai),
            ))
            .await
            .expect("aria_snapshot(mode=Ai) should succeed");

        let depth_snapshot = body
            .aria_snapshot(Some(AriaSnapshotOptions::default().depth(1)))
            .await
            .expect("aria_snapshot(depth=1) should succeed");

        assert!(
            !default_snapshot.is_empty(),
            "default snapshot should be non-empty"
        );
        assert!(!ai_snapshot.is_empty(), "ai snapshot should be non-empty");
        assert!(
            !depth_snapshot.is_empty(),
            "depth-limited snapshot should be non-empty"
        );

        // depth=1 should be shorter than the full default snapshot.
        assert!(
            depth_snapshot.len() <= default_snapshot.len(),
            "depth=1 ({} bytes) should be no longer than default ({} bytes)",
            depth_snapshot.len(),
            default_snapshot.len()
        );
    })
    .await;
}

#[tokio::test]
async fn page_to_match_aria_snapshot() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1><button>Click me</button>", None)
            .await
            .expect("Failed to set content");

        // Page-level assertion (the 1.60 PageAssertions.toMatchAriaSnapshot),
        // matching the whole document rooted at :root.
        expect_page(page)
            .to_match_aria_snapshot("- heading \"Hello\" [level=1]\n- button \"Click me\"")
            .await
            .expect("page ARIA snapshot should match");

        expect_page(page)
            .not()
            .with_timeout(std::time::Duration::from_millis(500))
            .to_match_aria_snapshot("- heading \"Goodbye\" [level=1]")
            .await
            .expect("page ARIA snapshot should not match wrong content");
    })
    .await;
}

#[tokio::test]
async fn aria_snapshot_boxes() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hi</h1>", None)
            .await
            .expect("set content");
        let opts = AriaSnapshotOptions::default().boxes(true);
        let snap = page
            .locator("body")
            .aria_snapshot(Some(opts))
            .await
            .expect("aria snapshot with boxes");
        assert!(
            snap.contains("[box="),
            "boxes option should append bounding boxes, got:\n{snap}"
        );
    })
    .await;
}

#[tokio::test]
async fn aria_snapshot_json_returns_the_tree_as_json() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1><button>Click me</button>", None)
            .await
            .expect("set content");

        let snapshot = page
            .locator("body")
            .aria_snapshot_json(None)
            .await
            .expect("aria snapshot as JSON");

        // The YAML form of the same tree is what `aria_snapshot` returns; this
        // one is structured, so a caller can walk it instead of parsing text.
        assert!(
            snapshot.is_object() || snapshot.is_array(),
            "expected structured JSON, got {snapshot}"
        );
        let rendered = snapshot.to_string();
        assert!(rendered.contains("heading"), "{rendered}");
        assert!(rendered.contains("Click me"), "{rendered}");
    })
    .await;
}

/// Each option has to reach the driver, which drops parameters it does not
/// recognize rather than rejecting them, so assert on what each one changes.
#[tokio::test]
async fn aria_snapshot_json_options_reach_the_driver() {
    crate::common::with_page(async |page| {
        page.set_content("<h1>Hello</h1><button>Click me</button>", None)
            .await
            .expect("set content");

        let default = page
            .aria_snapshot_json(None)
            .await
            .expect("default snapshot")
            .to_string();
        assert!(!default.contains("\"ref\""), "{default}");
        assert!(!default.contains("\"box\""), "{default}");

        // AI mode hands back element refs for a model to act on.
        let ai = page
            .aria_snapshot_json(AriaSnapshotOptions::default().mode(AriaSnapshotMode::Ai))
            .await
            .expect("ai snapshot")
            .to_string();
        assert!(ai.contains("\"ref\""), "{ai}");

        // Boxes add each element's geometry.
        let boxes = page
            .aria_snapshot_json(AriaSnapshotOptions::default().boxes(true))
            .await
            .expect("boxes snapshot")
            .to_string();
        assert!(boxes.contains("\"box\""), "{boxes}");
        assert!(boxes.contains("\"width\""), "{boxes}");
    })
    .await;
}

#[tokio::test]
async fn get_by_ref_finds_what_an_ai_snapshot_names() {
    crate::common::with_page(async |page| {
        page.set_content("<button>One</button><button>Two</button>", None)
            .await
            .expect("set_content");

        let snapshot = page
            .aria_snapshot(AriaSnapshotOptions::default().mode(AriaSnapshotMode::Ai))
            .await
            .expect("ai snapshot");
        assert!(snapshot.contains(r#"button "One" [ref=e2]"#), "{snapshot}");
        assert!(snapshot.contains(r#"button "Two" [ref=e3]"#), "{snapshot}");
        expect(page.get_by_ref("e2"))
            .to_have_text("One")
            .await
            .expect("e2 is One");
        expect(page.get_by_ref("e3"))
            .to_have_text("Two")
            .await
            .expect("e3 is Two");
    })
    .await;
}

#[tokio::test]
async fn aria_snapshot_includes_the_required_state() {
    crate::common::with_page(async |page| {
        page.set_content(
            r#"<input type="checkbox" title="Check" checked required>
           <button disabled aria-required="true">Click</button>
           <input type="email" aria-label="Email" required aria-required="false">
           <textarea aria-label="Notes" required></textarea>
           <select aria-label="Country" required></select>
           <div role="textbox" aria-label="Custom" aria-required="TrUe"></div>
           <input aria-label="Optional" aria-required="false">"#,
            None,
        )
        .await
        .expect("Failed to set content");

        let snapshot = page
            .locator("body")
            .aria_snapshot(None)
            .await
            .expect("aria_snapshot");
        assert_eq!(
            snapshot,
            "- checkbox \"Check\" [checked] [required]\n\
         - button \"Click\" [disabled]\n\
         - textbox \"Email\" [required]\n\
         - textbox \"Notes\" [required]\n\
         - combobox \"Country\" [required]\n\
         - textbox \"Custom\" [required]\n\
         - textbox \"Optional\""
        );
        expect_page(page)
            .to_match_aria_snapshot(
                "- textbox \"Email\" [required]\n\
             - textbox \"Custom\" [required=true]\n\
             - textbox \"Optional\" [required=false]",
            )
            .await
            .expect("required matches as a flag and as a value");
    })
    .await;
}
