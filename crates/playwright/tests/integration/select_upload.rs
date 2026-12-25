use crate::test_server::TestServer;
use playwright_rs::protocol::SelectOption;
use std::fs;
use std::io::Write;

// ============================================================================
// select_option() Tests
// ============================================================================

#[tokio::test]
async fn select_option_methods() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/select.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test 1: Select option by value
        let select = page.locator("#single-select");
        let selected = select
            .select_option("banana", None)
            .await
            .expect("Failed to select option");
        assert_eq!(selected, vec!["banana"]);

        // Test 2: Select option by label
        let selected = select
            .select_option(SelectOption::Label("Banana".to_string()), None)
            .await
            .expect("Failed to select option by label");
        assert_eq!(selected, vec!["banana"]);

        // Test 3: Select option by index (0-based, index 3 = "Cherry")
        let selected = select
            .select_option(SelectOption::Index(3), None)
            .await
            .expect("Failed to select option by index");
        assert_eq!(selected, vec!["cherry"]);

        // Test 4: Select option by index when options have no value attribute
        let select_no_value = page.locator("#select-by-index");
        let selected = select_no_value
            .select_option(SelectOption::Index(1), None)
            .await
            .expect("Failed to select by index");
        // When no value attribute, the text content becomes the value
        assert_eq!(selected, vec!["Second"]);
    })
    .await;
    server.shutdown();
}

// ============================================================================
// select_option_multiple() Tests
// ============================================================================

#[tokio::test]
async fn select_multiple_options() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/select.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        // Test 1: Select multiple options with string values
        let select = page.locator("#multi-select");
        let selected = select
            .select_option_multiple(&["red", "blue"], None)
            .await
            .expect("Failed to select multiple options");
        assert_eq!(selected, vec!["red", "blue"]);

        // Test 2: Select multiple options using SelectOption variants (mixed types)
        let options = vec![
            SelectOption::Value("red".to_string()),
            SelectOption::Label("Blue".to_string()),
        ];
        let selected = select
            .select_option_multiple(&options, None)
            .await
            .expect("Failed to select multiple options with mixed types");
        assert_eq!(selected, vec!["red", "blue"]);
    })
    .await;
    server.shutdown();
}

// ============================================================================
// File Upload Tests
// ============================================================================

#[tokio::test]
async fn file_upload_methods() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/upload.html", server.url()), None)
            .await
            .expect("Failed to navigate");

        let temp_dir = tempfile::tempdir().expect("create temp dir");

        // Test 1: Upload single file
        let test_file = temp_dir.path().join("playwright_test_file.txt");
        let mut file = fs::File::create(&test_file).expect("Failed to create test file");
        file.write_all(b"Test file content")
            .expect("Failed to write to test file");

        let input = page.locator("#single-file");
        input
            .set_input_files(&test_file, None)
            .await
            .expect("Failed to set input file");

        // Verify file was uploaded by checking the displayed info
        let info = page.locator("#file-info");
        let text = info.text_content().await.expect("Failed to get text");
        assert!(text.unwrap().contains("playwright_test_file.txt"));

        // Test 2: Upload multiple files
        let test_file1 = temp_dir.path().join("playwright_test_file1.txt");
        let test_file2 = temp_dir.path().join("playwright_test_file2.txt");

        let mut file1 = fs::File::create(&test_file1).expect("Failed to create test file 1");
        file1
            .write_all(b"Test file 1 content")
            .expect("Failed to write to test file 1");

        let mut file2 = fs::File::create(&test_file2).expect("Failed to create test file 2");
        file2
            .write_all(b"Test file 2 content")
            .expect("Failed to write to test file 2");

        let multi_input = page.locator("#multi-file");
        multi_input
            .set_input_files_multiple(&[&test_file1, &test_file2], None)
            .await
            .expect("Failed to set multiple input files");

        // Verify files were uploaded
        let info = page.locator("#file-info");
        let text = info.text_content().await.expect("Failed to get text");
        let text_content = text.unwrap();
        assert!(text_content.contains("playwright_test_file1.txt"));
        assert!(text_content.contains("playwright_test_file2.txt"));

        // Test 3: Clear file input by passing empty array
        input
            .set_input_files_multiple(&[], None)
            .await
            .expect("Failed to clear input files");

        // Cleanup
    })
    .await;
    server.shutdown();
}
