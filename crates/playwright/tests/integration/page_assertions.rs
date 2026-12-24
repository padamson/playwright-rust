// Copyright 2026 Paul Adamson
// Licensed under the Apache License, Version 2.0

use crate::test_server::TestServer;
use playwright_rs::expect_page;

// ============================================================================
// to_have_title() and to_have_url(): match, negation, regex — single browser session
// ============================================================================

#[tokio::test]
async fn page_assertion_matches() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_launched_page(
        async |_, _browser, page| -> Result<(), Box<dyn std::error::Error>> {
            let url = server.url();
            page.goto(&url, None).await?;

            // to_have_title: exact match
            expect_page(page).to_have_title("Test Index").await?;

            // to_have_title: negation
            expect_page(page).not().to_have_title("Wrong Title").await?;

            // to_have_title: regex
            expect_page(page).to_have_title_regex("Test.*").await?;

            // to_have_url: exact match (browser adds trailing slash)
            expect_page(page).to_have_url(&format!("{}/", url)).await?;

            // to_have_url: regex
            expect_page(page)
                .to_have_url_regex("http://127\\.0\\.0\\.1:\\d+/")
                .await?;

            server.shutdown();
            Ok(())
        },
    )
    .await
}

// ============================================================================
// to_have_title() and to_have_url(): mismatch should fail — single browser session
// ============================================================================

/// Verify to_have_title and to_have_url both time out when the value doesn't match.
#[tokio::test]
async fn page_assertion_mismatches() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        page.goto(&server.url(), None).await?;

        // to_have_title: should fail when title doesn't match
        let result = expect_page(page)
            .with_timeout(std::time::Duration::from_millis(500))
            .to_have_title("Wrong Title")
            .await;
        assert!(result.is_err(), "Should fail when title doesn't match");

        // to_have_url: should fail when URL doesn't match
        let result = expect_page(page)
            .with_timeout(std::time::Duration::from_millis(500))
            .to_have_url("https://wrong.example.com")
            .await;
        assert!(result.is_err(), "Should fail when URL doesn't match");

        server.shutdown();
        Ok(())
    })
    .await
}

#[tokio::test]
async fn to_have_url_resolves_a_relative_url_against_the_base_url() {
    let server = TestServer::start().await;
    let options = playwright_rs::protocol::BrowserContextOptions::builder()
        .base_url(server.url())
        .build();
    crate::common::with_page_with(options, async |page| {
        page.goto("/hello", None).await.unwrap();
        expect_page(page).to_have_url("/hello").await.unwrap();
        expect_page(page)
            .to_have_url(&format!("{}/hello", server.url()))
            .await
            .unwrap();
    })
    .await;
    server.shutdown();
}

#[tokio::test]
async fn to_have_url_reports_the_resolved_url_it_expected() {
    let server = TestServer::start().await;
    let options = playwright_rs::protocol::BrowserContextOptions::builder()
        .base_url(server.url())
        .build();
    crate::common::with_page_with(options, async |page| {
        page.goto("/hello", None).await.unwrap();
        let outcome = expect_page(page)
            .with_timeout(std::time::Duration::from_secs(1))
            .to_have_url("/kek")
            .await;
        let resolved = format!("{}/kek", server.url());
        match outcome {
            Err(playwright_rs::Error::AssertionTimeout(message)) => {
                assert!(message.contains(&resolved), "names {resolved}: {message}")
            }
            other => panic!("expected an AssertionTimeout, got {other:?}"),
        }
    })
    .await;
    server.shutdown();
}

#[tokio::test]
async fn a_page_assertion_failure_names_the_page_what_it_expected_and_what_it_found() {
    crate::common::with_page(async |page| {
        page.set_content("<title>Found</title>", None)
            .await
            .expect("set_content");

        let outcome = expect_page(page)
            .with_timeout(std::time::Duration::from_millis(300))
            .to_have_title("Wanted")
            .await;

        let Err(playwright_rs::Error::AssertionTimeout(message)) = &outcome else {
            panic!("expected an AssertionTimeout, got {outcome:?}");
        };
        assert!(message.starts_with("Page "), "{message}");
        for token in ["'Wanted'", "\"Found\""] {
            assert!(message.contains(token), "{token} in {message}");
        }
    })
    .await;
}

#[tokio::test]
async fn whitespace_runs_in_an_expected_title_collapse() {
    crate::common::with_page(async |page| {
        page.set_content("<title>Two words</title>", None)
            .await
            .expect("set_content");

        let outcome = expect_page(page).to_have_title("  Two   words ").await;

        outcome.expect("the collapsed title");
    })
    .await;
}

#[tokio::test]
async fn a_url_pattern_is_a_javascript_regex() {
    crate::common::with_page(async |page| {
        let outcome = expect_page(page)
            .to_have_url_regex("^(?!.*login)about:")
            .await;

        outcome.expect("a lookahead");
    })
    .await;
}
