// Copyright 2026 Paul Adamson
// Licensed under the Apache License, Version 2.0
//
// Covers what a closed page leaves behind. A handler registered on a page is
// dropped with the page, so a token the handler holds tells whether the page
// has been released: nothing in the crate may keep a closed page alive.

use crate::common::poll_until;
use playwright_rs::protocol::Page;
use std::sync::Arc;
use std::time::Duration;

/// A token, with a copy of it held by a console handler registered on `page`.
async fn token_held_by_a_handler_of(page: &Page) -> Arc<()> {
    let token = Arc::new(());
    let held = Arc::clone(&token);
    page.on_console(move |_| {
        let _held = Arc::clone(&held);
        async { Ok(()) }
    })
    .await
    .expect("the console handler registers");
    token
}

async fn is_released(token: &Arc<()>) -> bool {
    poll_until(Duration::from_secs(5), || Arc::strong_count(token) == 1).await
}

#[tokio::test]
async fn a_closed_page_is_released() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_launched_page(
        async |_, browser, _| -> Result<(), Box<dyn std::error::Error>> {
            let context = browser.new_context().await?;
            let page = context.new_page().await?;
            let token = token_held_by_a_handler_of(&page).await;

            context.close().await?;
            drop((page, context));

            let released = is_released(&token).await;
            assert!(released, "the closed page is still held");
            Ok(())
        },
    )
    .await
}

#[tokio::test]
async fn a_closed_page_that_logged_to_the_console_is_released()
-> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_launched_page(
        async |_, browser, _| -> Result<(), Box<dyn std::error::Error>> {
            let context = browser.new_context().await?;
            let page = context.new_page().await?;
            let token = token_held_by_a_handler_of(&page).await;

            let logged = page.expect_console_message(Some(5000.0)).await?;
            page.evaluate_expression("console.log('kept')").await?;
            logged.wait().await?;
            let messages = page.console_messages();
            assert_eq!(messages.len(), 1);
            assert_eq!(messages[0].text(), "kept");
            assert!(
                messages[0].page().is_some(),
                "a logged message still names its page"
            );
            drop(messages);

            context.close().await?;
            drop((page, context));

            let released = is_released(&token).await;
            assert!(released, "the closed page is still held by its console log");
            Ok(())
        },
    )
    .await
}
