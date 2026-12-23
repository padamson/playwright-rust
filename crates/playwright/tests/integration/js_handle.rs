use crate::test_server::TestServer;
use playwright_rs::protocol::{ElementHandle, JSHandle, Page};
use playwright_rs::server::channel_owner::ChannelOwner;
use std::collections::HashMap;
use std::sync::Arc;

/// Exercises JSHandle methods in a single browser session:
/// json_value, get_property, evaluate, dispose, get_properties.
#[tokio::test]
async fn jshandle_methods() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        let frame = page.main_frame().await.expect("Failed to get main frame");

        // json_value() returns the JSON-serializable value of a handle
        let handle: std::sync::Arc<JSHandle> = frame
            .evaluate_handle("() => ({ name: 'test', value: 42 })", ())
            .await
            .expect("Failed to get JSHandle");

        let value = handle.json_value().await.expect("Failed to get json_value");
        assert_eq!(value["name"], "test");
        assert_eq!(value["value"], 42);

        // get_property() returns a JSHandle for the named property
        let name_handle: Arc<JSHandle> = handle
            .get_property("name")
            .await
            .expect("Failed to get property");
        let name_value = name_handle
            .json_value()
            .await
            .expect("Failed to get json_value of property");
        assert_eq!(name_value, "test");

        // evaluate() evaluates JS with the handle as first argument
        let math_handle: std::sync::Arc<JSHandle> = frame
            .evaluate_handle("() => ({ x: 10, y: 5 })", ())
            .await
            .expect("Failed to get math JSHandle");
        let result: i64 = math_handle
            .evaluate("(obj) => obj.x + obj.y", ())
            .await
            .expect("Failed to evaluate with handle");
        assert_eq!(result, 15);

        // dispose() releases the handle without error
        let disposable: std::sync::Arc<JSHandle> = frame
            .evaluate_handle("() => ({ name: 'disposable' })", ())
            .await
            .expect("Failed to get disposable JSHandle");
        disposable
            .dispose()
            .await
            .expect("Failed to dispose JSHandle");

        // get_properties() returns a map of all enumerable properties
        let obj_handle: std::sync::Arc<JSHandle> = frame
            .evaluate_handle("() => ({ a: 1, b: 2, c: 3 })", ())
            .await
            .expect("Failed to get JSHandle");
        let props: HashMap<String, Arc<JSHandle>> = obj_handle
            .get_properties()
            .await
            .expect("Failed to get properties");
        assert!(props.contains_key("a"), "Should contain key 'a'");
        assert!(props.contains_key("b"), "Should contain key 'b'");
        assert!(props.contains_key("c"), "Should contain key 'c'");
        assert_eq!(props.len(), 3, "Should have exactly 3 properties");
        let a_value = props["a"]
            .json_value()
            .await
            .expect("Failed to get json_value of 'a'");
        assert_eq!(a_value, serde_json::json!(1));

        server.shutdown();
    })
    .await;
}

async fn name_handle(page: &Page) -> Arc<JSHandle> {
    let frame = page.main_frame().await.expect("main frame");
    frame
        .evaluate_handle("() => ({ name: 'test' })", ())
        .await
        .expect("handle")
}

#[tokio::test]
async fn jshandle_evaluate_passes_its_argument_after_the_handle() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let result = handle
            .evaluate::<String>("(h, x) => h.name + x", &"!")
            .await;

        assert_eq!(result.expect("evaluate with an argument"), "test!");
    })
    .await;
}

#[tokio::test]
async fn jshandle_evaluate_without_an_argument_passes_null_after_the_handle() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let result = handle
            .evaluate::<serde_json::Value>("(h, x) => [h.name, x]", ())
            .await;

        assert_eq!(
            result.expect("evaluate without an argument"),
            serde_json::json!(["test", null])
        );
    })
    .await;
}

#[tokio::test]
async fn jshandle_evaluate_handle_passes_its_argument_after_the_handle() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let value = async {
            handle
                .evaluate_handle("(h, x) => ({ name: h.name, extra: x })", &"!")
                .await?
                .json_value()
                .await
        }
        .await;

        assert_eq!(
            value.expect("evaluate_handle with an argument"),
            serde_json::json!({ "name": "test", "extra": "!" })
        );
    })
    .await;
}

#[tokio::test]
async fn jshandle_evaluate_handle_without_an_argument_passes_null_after_the_handle() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let value = async {
            handle
                .evaluate_handle("(h, x) => ({ name: h.name, extra: x })", ())
                .await?
                .json_value()
                .await
        }
        .await;

        assert_eq!(
            value.expect("evaluate_handle without an argument"),
            serde_json::json!({ "name": "test", "extra": null })
        );
    })
    .await;
}

#[tokio::test]
async fn jshandle_evaluate_takes_a_plain_expression() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let result = handle.evaluate::<i32>("1 + 2", ()).await;

        assert_eq!(result.expect("evaluate of an expression"), 3);
    })
    .await;
}

#[tokio::test]
async fn jshandle_evaluate_handle_takes_a_plain_expression() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let value = async {
            handle
                .evaluate_handle("1 + 2", ())
                .await?
                .json_value()
                .await
        }
        .await;

        assert_eq!(
            value.expect("evaluate_handle of an expression"),
            serde_json::json!(3)
        );
    })
    .await;
}

#[tokio::test]
async fn as_element_of_a_plain_object_is_none() {
    crate::common::with_page(async |page| {
        let handle = name_handle(page).await;

        let element = handle.as_element();

        assert!(element.is_none(), "got {element:?}");
    })
    .await;
}

#[tokio::test]
async fn as_element_of_a_disposed_element_handle_is_the_element() {
    crate::common::with_page(async |page| {
        let element = async {
            let handle = page
                .main_frame()
                .await?
                .evaluate_handle("document.body", ())
                .await?;
            handle.dispose().await?;
            let guid = |e: &ElementHandle| e.guid().to_string();
            Ok::<_, playwright_rs::Error>((
                handle.guid().to_string(),
                handle.as_element().as_deref().map(guid),
            ))
        }
        .await;

        let (handle_guid, element_guid) = element.expect("a disposed handle");
        assert_eq!(element_guid, Some(handle_guid));
    })
    .await;
}
