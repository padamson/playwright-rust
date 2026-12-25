use crate::engine_checks;

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn page_and_context() {
    engine_checks::page_and_context("firefox").await;
}

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn input() {
    engine_checks::input("firefox").await;
}

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn assertions_and_timeouts() {
    engine_checks::assertions_and_timeouts("firefox").await;
}

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn scripts_and_screenshots() {
    engine_checks::scripts_and_screenshots("firefox").await;
}

#[tokio::test]
#[ignore = "launches Firefox; runs in CI's --run-ignored lane"]
async fn network_and_events() {
    engine_checks::network_and_events("firefox").await;
}
