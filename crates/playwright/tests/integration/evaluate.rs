use crate::test_server::TestServer;
use serde::{Deserialize, Serialize};

// ============================================================================
// Helper structs for typed evaluate() results
// ============================================================================

/// Struct for object results with properties
#[derive(Debug, Serialize, Deserialize, PartialEq)]
struct ObjectResult {
    x: i32,
    y: i32,
}

/// Exercises evaluate_value() in a single browser session:
/// arithmetic, string, boolean, and fetch result.
#[tokio::test]
async fn evaluate_value_methods() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        // evaluate_value() — simple arithmetic
        let result = page
            .evaluate_value("1 + 1")
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, "2");

        // evaluate_value() — string literal
        let result = page
            .evaluate_value("'hello'")
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, "hello");

        // evaluate_value() — boolean true
        let result = page
            .evaluate_value("true")
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, "true");

        // evaluate_value() — boolean false
        let result = page
            .evaluate_value("false")
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, "false");

        // evaluate_value() — fetch result (should succeed without routing)
        let result = page
            .evaluate_value(
                r#"
        fetch('/image.png')
            .then(() => 'success')
            .catch(() => 'failed')
        "#,
            )
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, "success");

        server.shutdown();
    })
    .await;
}

/// Exercises evaluate() and evaluate_expression() in a single browser session:
/// numeric argument, string argument, object argument, no argument,
/// expression with no return value, array argument, and boolean argument.
#[tokio::test]
async fn evaluate_with_arguments() {
    let server = TestServer::start().await;
    crate::common::with_page(async |page| {
        page.goto(&format!("{}/", server.url()), None)
            .await
            .expect("Failed to navigate");

        // evaluate() with numeric argument — returns i64
        let arg = 5;
        let result: i64 = page
            .evaluate("(x) => x * 2", &arg)
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, 10, "Expected numeric result 10");

        // evaluate() with string argument — returns String
        let arg = "hello";
        let result: String = page
            .evaluate("(s) => s.toUpperCase()", &arg)
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, "HELLO", "Expected uppercase string result");

        // evaluate() with object argument — using a struct
        let arg = ObjectResult { x: 10, y: 5 };
        let result: i32 = page
            .evaluate("(obj) => obj.x + obj.y", &arg)
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, 15, "Expected sum of object properties");

        // evaluate() without argument (passing ()) — returns i64
        let result: i64 = page
            .evaluate("() => 42", ())
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, 42, "Expected numeric result 42");

        // evaluate_expression() — no return value
        let result = page.evaluate_expression("console.log('test')").await;
        assert!(result.is_ok(), "evaluate_expression should succeed");

        // evaluate() with array argument — returns i64
        let arg = vec![1, 2, 3, 4];
        let result: i64 = page
            .evaluate("(arr) => arr.reduce((a, b) => a + b, 0)", &arg)
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, 10, "Expected sum of array elements");

        // evaluate() with boolean argument — returns bool
        let arg = true;
        let result: bool = page
            .evaluate("(b) => !b", &arg)
            .await
            .expect("Failed to evaluate");
        assert_eq!(result, !arg, "Expected inverted boolean result");

        server.shutdown();
    })
    .await;
}

#[tokio::test]
async fn a_regex_comes_back_as_its_literal() {
    crate::common::with_page(async |page| {
        let regex: String = page
            .evaluate("() => /ab+c/gi", ())
            .await
            .expect("evaluate a regex");
        assert_eq!(regex, "/ab+c/gi");
    })
    .await;
}

#[tokio::test]
async fn a_lone_surrogate_arrives_as_a_replacement_character() {
    crate::common::with_page(async |page| {
        let text: String = page
            .evaluate("() => 'a\\uD800b'", ())
            .await
            .expect("evaluate a string with a lone surrogate");
        assert_eq!(text, "a\u{FFFD}b");
        let after: i32 = page
            .evaluate("() => 1 + 1", ())
            .await
            .expect("the connection survives");
        assert_eq!(after, 2);
    })
    .await;
}

async fn evaluate_nested(
    page: &playwright_rs::protocol::Page,
    depth: usize,
) -> playwright_rs::Result<serde_json::Value> {
    tokio::time::timeout(
        std::time::Duration::from_secs(10),
        page.evaluate::<serde_json::Value>(
            "depth => { let v = 0; for (let i = 0; i < depth; i++) v = { child: v }; return v; }",
            depth,
        ),
    )
    .await
    .unwrap_or_else(|_| panic!("evaluate of a {depth}-deep result never returned"))
}

#[tokio::test]
async fn a_result_too_deep_to_read_fails_only_its_own_call() {
    crate::common::with_page(async |page| {
    let mut expected = serde_json::json!(0);
    for _ in 0..40 {
        expected = serde_json::json!({ "child": expected });
    }

    let shallow = evaluate_nested(page, 40).await.expect("a 40-deep result");
    let deep = evaluate_nested(page, 100).await;
    let after = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        page.evaluate::<i32>("() => 1 + 1", ()),
    )
    .await
    .expect("a later call returns");

    assert_eq!(shallow, expected);
    assert!(
        matches!(&deep, Err(playwright_rs::Error::ProtocolError(m)) if m.contains("recursion limit exceeded")),
        "{deep:?}"
    );
    assert_eq!(after.expect("a later call"), 2);
    })
    .await;
}
