use playwright_rs::Error;
use playwright_rs::protocol::{Page, Playwright, Worker};
use serde::Serialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Serialize)]
struct Point {
    x: i32,
    y: i32,
}

const POINT: Point = Point { x: 2, y: 3 };

async fn blob_worker(page: &Page) -> Worker {
    page.evaluate::<()>(
        "() => { new Worker(URL.createObjectURL(new Blob(['self.onmessage = () => {};'], \
         { type: 'application/javascript' }))); }",
        (),
    )
    .await
    .expect("start a worker");
    assert!(
        crate::common::poll_until(Duration::from_secs(5), || !page.workers().is_empty()).await,
        "the worker never reached page.workers()"
    );
    page.workers().remove(0)
}

#[tokio::test]
async fn page_evaluate_passes_a_tuple_as_an_array() {
    crate::common::with_page(async |page| {
        let result = page
            .evaluate::<String>("([a, b]) => `${a}:${b}`", (4, "x"))
            .await;

        assert_eq!(result.expect("evaluate with a tuple"), "4:x");
    })
    .await;
}

#[tokio::test]
async fn page_evaluate_rejects_an_argument_that_does_not_serialize() {
    crate::common::with_page(async |page| {
        let tuple_keys = BTreeMap::from([((1, 2), 3)]);

        let result = page.evaluate::<i32>("m => 1", &tuple_keys).await;

        match result {
            Err(Error::InvalidArgument(_)) => {}
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn evaluate_handle_rejects_an_argument_that_does_not_serialize() {
    crate::common::with_page(async |page| {
        let tuple_keys = BTreeMap::from([((1, 2), 3)]);

        let result = async {
            page.main_frame()
                .await?
                .evaluate_handle("m => 1", &tuple_keys)
                .await
        }
        .await;

        match result {
            Err(Error::InvalidArgument(_)) => {}
            other => panic!("expected InvalidArgument, got {other:?}"),
        }
    })
    .await;
}

#[tokio::test]
async fn frame_evaluate_passes_a_struct_and_returns_the_type_asked_for() {
    crate::common::with_page(async |page| {
        let frame = page.main_frame().await.expect("main frame");

        let result = frame.evaluate::<i32>("p => p.x * 10 + p.y", &POINT).await;

        assert_eq!(result.expect("frame evaluate with a struct"), 23);
    })
    .await;
}

#[tokio::test]
async fn worker_evaluate_passes_a_struct_argument() {
    crate::common::with_page(async |page| {
        let worker = blob_worker(page).await;

        let result = worker.evaluate::<i32>("p => p.x * 10 + p.y", &POINT).await;

        assert_eq!(result.expect("worker evaluate with a struct"), 23);
    })
    .await;
}

#[tokio::test]
async fn frame_evaluate_handle_passes_its_argument() {
    crate::common::with_page(async |page| {
        let value = async {
            page.main_frame()
                .await?
                .evaluate_handle("x => ({ doubled: x * 2 })", 21)
                .await?
                .json_value()
                .await
        }
        .await;

        assert_eq!(
            value.expect("evaluate_handle with an argument"),
            serde_json::json!({ "doubled": 42 })
        );
    })
    .await;
}

#[tokio::test]
async fn worker_evaluate_handle_passes_its_argument() {
    crate::common::with_page(async |page| {
        let worker = blob_worker(page).await;

        let value = async {
            worker
                .evaluate_handle("x => ({ doubled: x * 2 })", 21)
                .await?
                .json_value()
                .await
        }
        .await;

        assert_eq!(
            value.expect("worker evaluate_handle with an argument"),
            serde_json::json!({ "doubled": 42 })
        );
    })
    .await;
}

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn evaluate_arguments_reach_firefox_and_webkit() {
    crate::common::init_tracing();
    let playwright = Playwright::launch().await.expect("launch Playwright");

    for browser_type in [playwright.firefox(), playwright.webkit()] {
        let browser = browser_type.launch().await.expect("launch browser");
        let outcome = async {
            let page = browser.new_page().await?;
            let unit: i32 = page.evaluate("() => 42", ()).await?;
            let point = page.evaluate::<i32>("p => p.x * 10 + p.y", &POINT).await?;
            let tuple = page
                .evaluate::<String>("([a, b]) => `${a}:${b}`", (4, "x"))
                .await?;
            let handle = page
                .main_frame()
                .await?
                .evaluate_handle("() => ({ name: 'test' })", ())
                .await?;
            let expression = handle.evaluate::<i32>("1 + 2", ()).await?;
            Ok::<_, Error>((unit, point, tuple, expression))
        }
        .await;
        browser.close().await.ok();

        assert_eq!(
            outcome.unwrap_or_else(|e| panic!("{}: {e}", browser_type.name())),
            (42, 23, "4:x".to_string(), 3),
            "{}",
            browser_type.name()
        );
    }
}

#[tokio::test]
async fn evaluate_passes_a_deeply_nested_argument() {
    crate::common::with_page(async |page| {
        let mut argument = serde_json::json!(0);
        for _ in 0..100 {
            argument = serde_json::json!({ "children": [argument] });
        }
        let echoed: String = page
            .evaluate("value => JSON.stringify(value)", &argument)
            .await
            .expect("evaluate with a 100-deep argument");
        assert_eq!(echoed, argument.to_string());
    })
    .await;
}
