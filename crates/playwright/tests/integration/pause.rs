#[tokio::test]
async fn pause_returns_at_once_in_headless() {
    crate::common::with_page(async |page| {
        tokio::time::timeout(std::time::Duration::from_secs(10), page.pause())
            .await
            .expect("pause waited in a headless browser")
            .expect("pause");
    })
    .await;
}
