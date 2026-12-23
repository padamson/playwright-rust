// expect_event() — generic event waiting on Page and BrowserContext

use crate::test_server::TestServer;
use playwright_rs::Error;

#[tokio::test]
async fn page_expect_event_dispatches_correctly() -> Result<(), Box<dyn std::error::Error>> {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        // "request" event
        let waiter = page.expect_event("request", None).await?;
        page.goto(&server.url(), None).await?;
        let value = waiter.wait().await?;
        assert!(
            matches!(value, playwright_rs::EventValue::Request(_)),
            "Expected EventValue::Request"
        );

        // "console" event
        let waiter = page.expect_event("console", None).await?;
        page.evaluate_expression("console.log('test')").await?;
        let value = waiter.wait().await?;
        assert!(
            matches!(value, playwright_rs::EventValue::ConsoleMessage(_)),
            "Expected EventValue::ConsoleMessage"
        );
        Ok(())
    })
    .await?;
    server.shutdown();
    Ok(())
}

#[tokio::test]
async fn page_expect_event_invalid_name() {
    crate::common::with_page(async |page| {
        let result = page.expect_event("nonexistent", None).await;
        assert!(
            matches!(&result, Err(Error::InvalidArgument(m)) if m.contains("'nonexistent'")),
            "{:?}",
            result.err()
        );
    })
    .await;
}

#[tokio::test]
async fn context_expect_event_dispatches_correctly() -> Result<(), Box<dyn std::error::Error>> {
    crate::common::with_page(async |page| -> Result<(), Box<dyn std::error::Error>> {
        let context = page.context()?;

        // "page" event
        let waiter = context.expect_event("page", None).await?;
        let _page = context.new_page().await?;
        let value = waiter.wait().await?;
        assert!(
            matches!(value, playwright_rs::EventValue::Page(_)),
            "Expected EventValue::Page"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
async fn context_expect_event_invalid_name() {
    crate::common::with_page(async |page| {
        let context = page.context().expect("context");
        let result = context.expect_event("nonexistent", None).await;
        assert!(
            matches!(&result, Err(Error::InvalidArgument(m)) if m.contains("'nonexistent'")),
            "{:?}",
            result.err()
        );
    })
    .await;
}
