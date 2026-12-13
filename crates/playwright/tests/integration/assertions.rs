use crate::test_server::TestServer;
use playwright_rs::{
    expect,
    protocol::{Browser, Page, Playwright},
};

/// A page with `script` run against the test server's root document.
async fn root_page_with(page: &Page, server: &TestServer, script: &str) {
    page.goto(&format!("{}/", server.url()), None)
        .await
        .expect("Failed to navigate");
    page.evaluate_expression(script)
        .await
        .expect("Failed to inject script");
}

/// A script that appends the element `create` evaluates to under `id`, then
/// runs `setup` on it as `el`: inline for a delay of 0, otherwise after
/// `delay_ms` so an auto-retrying assertion has something to wait for.
fn fixture(create: &str, id: &str, later: Option<(&str, u32)>) -> String {
    let later = match later {
        None => String::new(),
        Some((setup, 0)) => setup.to_string(),
        Some((setup, ms)) => format!(
            "setTimeout(() => {{ const el = document.getElementById('{id}'); {setup} }}, {ms});"
        ),
    };
    format!("const el = {create}; el.id = '{id}'; document.body.appendChild(el); {later}")
}

/// A disabled button, enabled after `enable_after_ms` when given.
fn button(id: &str, enable_after_ms: Option<u32>) -> String {
    fixture(
        "Object.assign(document.createElement('button'), { disabled: true })",
        id,
        enable_after_ms.map(|ms| ("el.disabled = false;", ms)),
    )
}

/// A checkbox in state `checked`, checked after `check_after_ms` when given.
fn checkbox(id: &str, checked: bool, check_after_ms: Option<u32>) -> String {
    fixture(
        &format!(
            "Object.assign(document.createElement('input'), {{ type: 'checkbox', checked: {checked} }})"
        ),
        id,
        check_after_ms.map(|ms| ("el.checked = true;", ms)),
    )
}

/// A text input, focused after `focus_after_ms` when given.
fn text_input(id: &str, focus_after_ms: Option<u32>) -> String {
    fixture(
        "Object.assign(document.createElement('input'), { type: 'text' })",
        id,
        focus_after_ms.map(|ms| ("el.focus();", ms)),
    )
}

// ============================================================================
// to_be_visible() Assertions
// ============================================================================

#[tokio::test]
async fn test_to_be_visible_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;

    page.goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Negation: a missing element is not visible
    let nonexistent = page.locator("#does-not-exist");
    expect(nonexistent)
        .not()
        .to_be_visible()
        .await
        .expect("Nonexistent element should NOT be visible");

    // Auto-retry: the assertion waits until the element becomes visible
    page.goto(&format!("{}/", server.url()), None)
        .await
        .expect("Failed to navigate");

    page.evaluate_expression(
        r#"
        const div = document.createElement('div');
        div.id = 'delayed-element';
        div.textContent = 'I will appear!';
        div.style.display = 'none';
        document.body.appendChild(div);

        setTimeout(() => {
            div.style.display = 'block';
        }, 100);
        "#,
    )
    .await
    .expect("Failed to inject script");

    let delayed = page.locator("#delayed-element");

    // The element is display:none until the setTimeout above flips it, so a
    // successful assertion proves to_be_visible() auto-retried. (No wall-clock
    // lower bound: the JS timer starts during the inject, so measuring elapsed
    // from here flakes on loaded CI.)
    expect(delayed)
        .to_be_visible()
        .await
        .expect("Delayed element should eventually be visible");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// to_be_hidden() Assertions
// ============================================================================

#[tokio::test]
async fn test_to_be_hidden_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;

    page.goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // A missing element counts as hidden
    let nonexistent = page.locator("#does-not-exist");
    expect(nonexistent)
        .to_be_hidden()
        .await
        .expect("Nonexistent element should be hidden");

    expect(page.locator("#btn"))
        .not()
        .to_be_hidden()
        .await
        .expect("A visible button is not hidden");

    // Auto-retry: the assertion waits until the element becomes hidden
    page.evaluate_expression(
        r#"
        const btn = document.getElementById('btn');
        setTimeout(() => {
            btn.style.display = 'none';
        }, 100);
        "#,
    )
    .await
    .expect("Failed to inject script");

    let button = page.locator("#btn");

    // Button is visible until the setTimeout hides it; a successful assertion
    // proves to_be_hidden() auto-retried. No wall-clock bound (flaky on CI).
    expect(button)
        .to_be_hidden()
        .await
        .expect("Button should eventually be hidden");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// Cross-browser Smoke Test
// ============================================================================

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn test_cross_browser_smoke() {
    crate::common::init_tracing();
    // Smoke test to verify assertions work in Firefox and WebKit
    // (Rust bindings use the same protocol layer for all browsers,
    //  so we don't need exhaustive cross-browser testing for each assertion)

    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");

    // Test Firefox
    let firefox = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");
    let firefox_page = firefox.new_page().await.expect("Failed to create page");

    firefox_page
        .goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let firefox_button = firefox_page.locator("#btn");
    expect(firefox_button)
        .to_be_visible()
        .await
        .expect("Button should be visible in Firefox");

    firefox.close().await.expect("Failed to close Firefox");

    // Test WebKit
    let webkit = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");
    let webkit_page = webkit.new_page().await.expect("Failed to create page");

    webkit_page
        .goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let webkit_nonexistent = webkit_page.locator("#does-not-exist");
    expect(webkit_nonexistent)
        .to_be_hidden()
        .await
        .expect("Nonexistent element should be hidden in WebKit");

    // Test auto-retry in WebKit
    webkit_page
        .goto(&format!("{}/", server.url()), None)
        .await
        .expect("Failed to navigate");

    webkit_page
        .evaluate_expression(
            r#"
        const div = document.createElement('div');
        div.id = 'delayed-webkit';
        div.textContent = 'WebKit element';
        div.style.display = 'none';
        document.body.appendChild(div);

        setTimeout(() => {
            div.style.display = 'block';
        }, 100);
        "#,
        )
        .await
        .expect("Failed to inject script");

    let webkit_delayed = webkit_page.locator("#delayed-webkit");
    expect(webkit_delayed)
        .to_be_visible()
        .await
        .expect("Auto-retry should work in WebKit");

    webkit.close().await.expect("Failed to close WebKit");
    server.shutdown();
}

// ============================================================================
// Button State Assertions (enabled/disabled)
// ============================================================================

#[tokio::test]
async fn to_be_enabled_holds_for_an_enabled_button() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    page.goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    expect(page.locator("#btn"))
        .to_be_enabled()
        .await
        .expect("Button should be enabled");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_disabled_holds_for_a_disabled_button() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &button("disabled-btn", None)).await;

    expect(page.locator("#disabled-btn"))
        .to_be_disabled()
        .await
        .expect("Button should be disabled");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn not_to_be_enabled_holds_for_a_disabled_button() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &button("disabled-btn", None)).await;

    expect(page.locator("#disabled-btn"))
        .not()
        .to_be_enabled()
        .await
        .expect("Disabled button should NOT be enabled");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_enabled_retries_until_the_button_is_enabled() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &button("delayed-btn", Some(100))).await;

    expect(page.locator("#delayed-btn"))
        .to_be_enabled()
        .await
        .expect("Button should eventually be enabled");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// Checkbox State Assertions (checked/unchecked)
// ============================================================================

#[tokio::test]
async fn to_be_checked_holds_for_a_checked_checkbox() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &checkbox("checked-box", true, None)).await;

    expect(page.locator("#checked-box"))
        .to_be_checked()
        .await
        .expect("Checkbox should be checked");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_unchecked_holds_for_an_unchecked_checkbox() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &checkbox("unchecked-box", false, None)).await;

    expect(page.locator("#unchecked-box"))
        .to_be_unchecked()
        .await
        .expect("Checkbox should be unchecked");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_checked_retries_until_the_checkbox_is_checked() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(
        &page,
        &server,
        &checkbox("delayed-checkbox", false, Some(100)),
    )
    .await;

    expect(page.locator("#delayed-checkbox"))
        .to_be_checked()
        .await
        .expect("Checkbox should eventually be checked");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// Editable State Assertions
// ============================================================================

#[tokio::test]
async fn test_editable_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;

    page.goto(&format!("{}/", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Test 1: to_be_editable() with normal input
    page.evaluate_expression(
        r#"
        const input = document.createElement('input');
        input.type = 'text';
        input.id = 'editable-input';
        document.body.appendChild(input);
        "#,
    )
    .await
    .expect("Failed to inject script");

    let editable_input = page.locator("#editable-input");
    expect(editable_input)
        .to_be_editable()
        .await
        .expect("Input should be editable");

    // Test 2: .not().to_be_editable() with readonly input
    page.evaluate_expression(
        r#"
        const input = document.createElement('input');
        input.type = 'text';
        input.id = 'readonly-input';
        input.readOnly = true;
        document.body.appendChild(input);
        "#,
    )
    .await
    .expect("Failed to inject script");

    let readonly_input = page.locator("#readonly-input");
    expect(readonly_input)
        .not()
        .to_be_editable()
        .await
        .expect("Readonly input should NOT be editable");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// Focus State Assertions
// ============================================================================

#[tokio::test]
async fn to_be_focused_holds_for_the_focused_input() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &text_input("focused-input", Some(0))).await;

    expect(page.locator("#focused-input"))
        .to_be_focused()
        .await
        .expect("Input should be focused");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn not_to_be_focused_holds_for_an_unfocused_input() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &text_input("unfocused-input", None)).await;

    expect(page.locator("#unfocused-input"))
        .not()
        .to_be_focused()
        .await
        .expect("Input should NOT be focused");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_focused_retries_until_the_input_is_focused() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(
        &page,
        &server,
        &text_input("delayed-focused-input", Some(100)),
    )
    .await;

    expect(page.locator("#delayed-focused-input"))
        .to_be_focused()
        .await
        .expect("Input should eventually be focused");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_focused_times_out_when_never_focused() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    root_page_with(&page, &server, &text_input("never-focused-input", None)).await;

    let result = expect(page.locator("#never-focused-input"))
        .with_timeout(std::time::Duration::from_millis(500))
        .to_be_focused()
        .await;

    assert!(
        matches!(result, Err(playwright_rs::Error::AssertionTimeout(_))),
        "An unfocused input should time out as an assertion, got: {result:?}"
    );

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_be_focused_is_strict_when_several_elements_match() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;
    let two_inputs = format!(
        "{{ {} }} {{ {} }}",
        text_input("first-input", Some(0)),
        text_input("second-input", None)
    );
    root_page_with(&page, &server, &two_inputs).await;

    let result = expect(page.locator("input"))
        .with_timeout(std::time::Duration::from_millis(500))
        .to_be_focused()
        .await;

    assert!(
        matches!(&result, Err(playwright_rs::Error::AssertionFailed(message)) if message.contains("strict mode violation")),
        "Two matching inputs should be a strict mode violation, got: {result:?}"
    );

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// Cross-browser Smoke Test
// ============================================================================

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn test_state_assertions_cross_browser_smoke() {
    // Smoke test to verify assertions work in Firefox and WebKit
    // (Rust bindings use the same protocol layer for all browsers,
    //  so we don't need exhaustive cross-browser testing for each assertion)

    crate::common::init_tracing();
    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");

    // Test Firefox
    let firefox = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");
    let firefox_page = firefox.new_page().await.expect("Failed to create page");

    firefox_page
        .goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let firefox_button = firefox_page.locator("#btn");
    expect(firefox_button)
        .to_be_enabled()
        .await
        .expect("Should work in Firefox");

    firefox.close().await.expect("Failed to close Firefox");

    // Test WebKit
    let webkit = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");
    let webkit_page = webkit.new_page().await.expect("Failed to create page");

    webkit_page
        .goto(&format!("{}/button.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let webkit_button = webkit_page.locator("#btn");
    expect(webkit_button)
        .to_be_enabled()
        .await
        .expect("Should work in WebKit");

    webkit.close().await.expect("Failed to close WebKit");
    server.shutdown();
}

// ============================================================================
// to_have_text() Assertions
// ============================================================================

#[tokio::test]
async fn test_to_have_text_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;

    page.goto(&format!("{}/text.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Test 1: Exact text match
    let heading = page.locator("h1");
    expect(heading.clone())
        .to_have_text("Welcome to Playwright")
        .await
        .expect("Heading should have exact text");

    // Test 2: Text with whitespace trimming
    let paragraph = page.locator("#whitespace");
    expect(paragraph)
        .to_have_text("Text with whitespace")
        .await
        .expect("Should match trimmed text");

    // Test 3: Wrong text should timeout (failure case)
    let result = expect(heading.clone())
        .with_timeout(std::time::Duration::from_millis(500))
        .to_have_text("Wrong Text")
        .await;
    assert!(result.is_err(), "Should fail for wrong text");

    // Test 4: Regex pattern should match
    expect(heading.clone())
        .to_have_text_regex(r"Welcome to .*")
        .await
        .expect("Should match regex pattern");

    // Test 5: Auto-retry behavior (delayed text change)
    page.goto(&format!("{}/", server.url()), None)
        .await
        .expect("Failed to navigate");

    page.evaluate_expression(
        r#"
        const div = document.createElement('div');
        div.id = 'changing-text';
        div.textContent = 'Initial text';
        document.body.appendChild(div);

        setTimeout(() => {
            div.textContent = 'Changed text';
        }, 100);
        "#,
    )
    .await
    .expect("Failed to inject script");

    let div = page.locator("#changing-text");

    // Text changes via setTimeout; a successful assertion proves to_have_text()
    // auto-retried. No wall-clock bound (flaky on CI).
    expect(div)
        .to_have_text("Changed text")
        .await
        .expect("Should eventually have changed text");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn text_content_keeps_hidden_text_and_inner_text_leaves_it_out() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content(
        r#"<div id="t">shown<span style="display:none"> hidden</span></div>"#,
        None,
    )
    .await
    .expect("set_content");
    let text = page.locator("#t");

    let text_content = expect(text.clone()).to_have_text("shown hidden").await;
    let inner_text = expect(text)
        .use_inner_text(true)
        .to_have_text("shown")
        .await;

    browser.close().await.expect("Failed to close browser");
    text_content.expect("textContent");
    inner_text.expect("innerText");
}

#[tokio::test]
async fn line_breaks_in_inner_text_match_a_one_line_expectation() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content(
        r#"<div id="steps">Scan<br>→<br>Group<br>→<br>Name</div>"#,
        None,
    )
    .await
    .expect("set_content");
    let steps = page.locator("#steps");

    let have = expect(steps.clone())
        .use_inner_text(true)
        .to_have_text("Scan → Group → Name")
        .await;
    let contain = expect(steps)
        .use_inner_text(true)
        .to_contain_text("Group   →\nName")
        .await;

    browser.close().await.expect("Failed to close browser");
    have.expect("to_have_text");
    contain.expect("to_contain_text");
}

#[tokio::test]
async fn a_br_adds_nothing_to_text_content() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content(r#"<div id="steps">Scan<br>→<br>Group</div>"#, None)
        .await
        .expect("set_content");

    let outcome = expect(page.locator("#steps"))
        .to_have_text("Scan→Group")
        .await;

    browser.close().await.expect("Failed to close browser");
    outcome.expect("textContent joins the words");
}

#[tokio::test]
async fn a_text_pattern_sees_the_text_unnormalized() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content(r#"<pre id="spaced">Hello    world</pre>"#, None)
        .await
        .expect("set_content");
    let spaced = page.locator("#spaced");

    let collapsed = expect(spaced.clone()).to_have_text("Hello world").await;
    let raw = expect(spaced).to_have_text_regex("^Hello {4}world$").await;

    browser.close().await.expect("Failed to close browser");
    collapsed.expect("the string form collapses the run");
    raw.expect("the pattern sees the run");
}

#[tokio::test]
async fn a_negated_text_assertion_fails_on_the_normalized_text() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content(r#"<pre id="spaced">Hello    world</pre>"#, None)
        .await
        .expect("set_content");

    let negated = expect(page.locator("#spaced"))
        .not()
        .with_timeout(std::time::Duration::from_millis(500))
        .to_contain_text("Hello world")
        .await;

    browser.close().await.expect("Failed to close browser");
    assert!(
        matches!(negated, Err(playwright_rs::Error::AssertionTimeout(_))),
        "{negated:?}"
    );
}

// ============================================================================
// to_contain_text() Assertions
// ============================================================================

#[tokio::test]
async fn test_to_contain_text_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;

    page.goto(&format!("{}/text.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Test 1: Substring match
    let paragraph = page.locator("#long-text");
    expect(paragraph.clone())
        .to_contain_text("middle of the text")
        .await
        .expect("Should contain substring");

    // Test 2: Non-existent substring should fail
    let result = expect(paragraph.clone())
        .with_timeout(std::time::Duration::from_millis(500))
        .to_contain_text("nonexistent text")
        .await;
    assert!(result.is_err(), "Should fail for missing substring");

    // Test 3: Regex pattern for substring
    expect(paragraph)
        .to_contain_text_regex(r"middle of .* text")
        .await
        .expect("Should contain regex pattern");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

// ============================================================================
// to_have_value() Assertions
// ============================================================================

#[tokio::test]
async fn test_to_have_value_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;
    let server = TestServer::start().await;

    page.goto(&format!("{}/text.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    // Test 1: Input with value should match
    let input = page.locator("#name-input");
    expect(input.clone())
        .to_have_value("John Doe")
        .await
        .expect("Input should have value");

    // Test 2: Empty input should have empty value
    let empty_input = page.locator("#empty-input");
    expect(empty_input)
        .to_have_value("")
        .await
        .expect("Empty input should have empty value");

    // Test 3: Regex pattern for input value
    expect(input)
        .to_have_value_regex(r"John .*")
        .await
        .expect("Should match value regex pattern");

    // Test 4: Auto-retry behavior (delayed value change)
    page.goto(&format!("{}/", server.url()), None)
        .await
        .expect("Failed to navigate");

    page.evaluate_expression(
        r#"
        const input = document.createElement('input');
        input.id = 'changing-input';
        input.value = 'initial';
        document.body.appendChild(input);

        setTimeout(() => {
            input.value = 'updated';
        }, 100);
        "#,
    )
    .await
    .expect("Failed to inject script");

    let changing_input = page.locator("#changing-input");
    expect(changing_input)
        .to_have_value("updated")
        .await
        .expect("Should eventually have updated value");

    browser.close().await.expect("Failed to close browser");
    server.shutdown();
}

#[tokio::test]
async fn to_have_value_on_an_element_that_is_no_form_control_fails_without_waiting() {
    let (_pw, browser, page) = link_page().await;

    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        expect(page.locator("#link"))
            .with_timeout(std::time::Duration::from_secs(30))
            .to_have_value("x"),
    )
    .await;

    browser.close().await.expect("Failed to close browser");
    assert!(
        matches!(&outcome, Ok(Err(playwright_rs::Error::AssertionFailed(message))) if message.contains("'#link'")),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_zero_timeout_waits_as_long_as_it_takes() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content("<button id='late' disabled>late</button>", None)
        .await
        .expect("set_content");

    page.evaluate_expression("setTimeout(() => late.disabled = false, 1000)")
        .await
        .expect("arm the timer");
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        expect(page.locator("#late"))
            .with_timeout(std::time::Duration::ZERO)
            .to_be_enabled(),
    )
    .await;

    browser.close().await.expect("Failed to close browser");
    assert!(matches!(outcome, Ok(Ok(()))), "{outcome:?}");
}

#[tokio::test]
async fn a_state_the_element_cannot_hold_fails_without_waiting() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content("<div id='plain'>plain</div>", None)
        .await
        .expect("set_content");
    let plain = || expect(page.locator("#plain")).with_timeout(std::time::Duration::from_secs(30));

    let checked =
        tokio::time::timeout(std::time::Duration::from_secs(10), plain().to_be_checked()).await;
    let editable =
        tokio::time::timeout(std::time::Duration::from_secs(10), plain().to_be_editable()).await;

    browser.close().await.expect("Failed to close browser");
    for (name, outcome) in [("checked", checked), ("editable", editable)] {
        assert!(
            matches!(&outcome, Ok(Err(playwright_rs::Error::AssertionFailed(message))) if message.contains("'#plain'")),
            "{name}: {outcome:?}"
        );
    }
}

// ============================================================================
// to_have_attribute / to_have_class / to_have_css / to_have_count
// ============================================================================

#[tokio::test]
async fn test_to_have_attribute_assertions() {
    let (_pw, browser, page) = link_page().await;

    let link = page.locator("#link");

    expect(link.clone())
        .not()
        .to_have_attribute("href", "/other")
        .await
        .expect("href should NOT equal /other");

    let result = expect(link)
        .with_timeout(std::time::Duration::from_millis(300))
        .to_have_attribute("nonexistent", "")
        .await;
    assert!(
        matches!(&result, Err(playwright_rs::Error::AssertionTimeout(_))),
        "a missing attribute must not match an empty string: {result:?}"
    );

    browser.close().await.expect("Failed to close browser");
}

async fn link_page() -> (Playwright, Browser, Page) {
    let (pw, browser, page) = crate::common::setup().await;
    page.set_content("<a id='link' href='/Path/Two'>Link</a>", None)
        .await
        .expect("set content");
    (pw, browser, page)
}

#[tokio::test]
async fn an_attribute_pattern_is_a_javascript_regex_with_lifted_flags() {
    let (_pw, browser, page) = link_page().await;

    let mut outcomes = Vec::new();
    for pattern in ["(?i)^/path/two$", r"^/(?=Path)\w+/Two$", ""] {
        let outcome = expect(page.locator("#link"))
            .to_have_attribute_regex("href", pattern)
            .await;
        outcomes.push((pattern, outcome));
    }
    browser.close().await.ok();

    for (pattern, outcome) in outcomes {
        assert!(outcome.is_ok(), "{pattern}: {outcome:?}");
    }
}

#[tokio::test]
async fn an_invalid_attribute_pattern_fails_without_waiting() {
    let (_pw, browser, page) = link_page().await;

    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        expect(page.locator("#link"))
            .with_timeout(std::time::Duration::from_secs(20))
            .to_have_attribute_regex("href", "(unclosed"),
    )
    .await;
    browser.close().await.ok();

    assert!(
        matches!(&outcome, Ok(Err(playwright_rs::Error::AssertionFailed(message))) if message.contains("SyntaxError")),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_sub_millisecond_timeout_still_times_out() {
    let (_pw, browser, page) = crate::common::setup().await;

    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(2),
        expect(page.locator("#missing"))
            .with_timeout(std::time::Duration::from_micros(500))
            .to_be_visible(),
    )
    .await;
    browser.close().await.ok();

    assert!(
        matches!(&outcome, Ok(Err(playwright_rs::Error::AssertionTimeout(_)))),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_failed_assertion_names_the_locator_what_it_expected_and_what_it_found() {
    let (_pw, browser, page) = link_page().await;

    let outcome = expect(page.locator("#link"))
        .with_timeout(std::time::Duration::from_millis(300))
        .to_have_attribute("href", "/path/two")
        .await;
    browser.close().await.ok();

    let Err(playwright_rs::Error::AssertionTimeout(message)) = &outcome else {
        panic!("expected an assertion timeout: {outcome:?}");
    };
    for token in ["'#link'", "'href'", "'/path/two'", r#""/Path/Two""#] {
        assert!(message.contains(token), "{token} missing from {message}");
    }
}

#[tokio::test]
async fn a_page_closed_during_an_assertion_is_no_assertion_failure() {
    let (_pw, browser, page) = link_page().await;

    let (outcome, closed) = tokio::join!(
        expect(page.locator("#missing"))
            .with_timeout(std::time::Duration::from_secs(10))
            .to_be_visible(),
        page.close(),
    );
    browser.close().await.ok();

    closed.expect("close the page");
    assert!(
        matches!(&outcome, Err(playwright_rs::Error::ProtocolError(_))),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn test_to_have_class_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;

    page.goto(
        "data:text/html,<div id='a' class='primary'>A</div><div id='b' class='primary large'>B</div>",
        None,
    )
    .await
    .expect("Failed to navigate");

    expect(page.locator("#a"))
        .to_have_class("primary")
        .await
        .expect("Single class should match");

    expect(page.locator("#b"))
        .to_have_class("primary large")
        .await
        .expect("Multi-class string should match exactly");

    expect(page.locator("#b"))
        .not()
        .to_have_class("primary")
        .await
        .expect("Multi-class element should NOT equal single-class string");

    expect(page.locator("#b"))
        .to_have_class_regex(r"\blarge\b")
        .await
        .expect("Class regex should match");

    browser.close().await.expect("Failed to close browser");
}

#[tokio::test]
async fn a_class_attribute_is_compared_whitespace_and_all() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content("<div id='padded' class=' primary '>A</div>", None)
        .await
        .expect("set_content");

    let outcome = expect(page.locator("#padded"))
        .to_have_class(" primary ")
        .await;

    browser.close().await.expect("Failed to close browser");
    outcome.expect("the untrimmed class");
}

#[tokio::test]
async fn a_missing_class_attribute_reads_as_empty() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content("<div id='plain'>A</div>", None)
        .await
        .expect("set_content");

    let outcome = expect(page.locator("#plain")).to_have_class("").await;

    browser.close().await.expect("Failed to close browser");
    outcome.expect("an empty class");
}

#[tokio::test]
async fn test_to_have_css_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;

    page.goto(
        "data:text/html,<div id='styled' style='color: rgb(255, 0, 0); font-weight: 700;'>X</div>",
        None,
    )
    .await
    .expect("Failed to navigate");

    let el = page.locator("#styled");

    expect(el.clone())
        .to_have_css("color", "rgb(255, 0, 0)")
        .await
        .expect("Color should match computed style");

    expect(el.clone())
        .to_have_css("font-weight", "700")
        .await
        .expect("Font weight should be normalized to numeric");

    expect(el.clone())
        .to_have_css_regex("color", r"^rgb")
        .await
        .expect("CSS regex should match");

    let result = expect(el)
        .with_timeout(std::time::Duration::from_millis(300))
        .to_have_css("color", "rgb(0, 255, 0)")
        .await;
    assert!(result.is_err(), "Wrong CSS value should time out");

    browser.close().await.expect("Failed to close browser");
}

#[tokio::test]
async fn test_to_have_count_assertions() {
    let (_pw, browser, page) = crate::common::setup().await;

    page.goto(
        "data:text/html,<ul><li class='item'>A</li><li class='item'>B</li><li class='item'>C</li></ul>",
        None,
    )
    .await
    .expect("Failed to navigate");

    expect(page.locator(".item"))
        .to_have_count(3)
        .await
        .expect("Should have 3 items");

    expect(page.locator(".missing"))
        .to_have_count(0)
        .await
        .expect("Missing selector should have count 0");

    expect(page.locator(".item"))
        .not()
        .to_have_count(5)
        .await
        .expect("Should NOT have count 5");

    // Auto-retry: list grows after a delay
    page.evaluate_expression(
        r#"
        setTimeout(() => {
            const li = document.createElement('li');
            li.className = 'item';
            li.textContent = 'D';
            document.querySelector('ul').appendChild(li);
        }, 150);
        "#,
    )
    .await
    .expect("Failed to inject script");

    expect(page.locator(".item"))
        .to_have_count(4)
        .await
        .expect("Should auto-retry until count reaches 4");

    browser.close().await.expect("Failed to close browser");
}

// ============================================================================
// Cross-browser Smoke Test
// ============================================================================

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn test_text_assertions_cross_browser_smoke() {
    // Smoke test to verify assertions work in Firefox and WebKit
    // (Rust bindings use the same protocol layer for all browsers,
    //  so we don't need exhaustive cross-browser testing for each assertion)

    crate::common::init_tracing();
    let server = TestServer::start().await;
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");

    // Test Firefox
    let firefox = playwright
        .firefox()
        .launch()
        .await
        .expect("Failed to launch Firefox");
    let firefox_page = firefox.new_page().await.expect("Failed to create page");

    firefox_page
        .goto(&format!("{}/text.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let firefox_heading = firefox_page.locator("h1");
    expect(firefox_heading)
        .to_have_text("Welcome to Playwright")
        .await
        .expect("Should work in Firefox");

    firefox.close().await.expect("Failed to close Firefox");

    // Test WebKit
    let webkit = playwright
        .webkit()
        .launch()
        .await
        .expect("Failed to launch WebKit");
    let webkit_page = webkit.new_page().await.expect("Failed to create page");

    webkit_page
        .goto(&format!("{}/text.html", server.url()), None)
        .await
        .expect("Failed to navigate");

    let webkit_paragraph = webkit_page.locator("#long-text");
    expect(webkit_paragraph.clone())
        .to_contain_text("middle of the text")
        .await
        .expect("to_contain_text should work in WebKit");

    let webkit_input = webkit_page.locator("#name-input");
    expect(webkit_input)
        .to_have_value("John Doe")
        .await
        .expect("to_have_value should work in WebKit");

    webkit.close().await.expect("Failed to close WebKit");
    server.shutdown();
}

// ============================================================================
// to_have_screenshot() Assertions
// ============================================================================

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_to_have_screenshot_creates_baseline() {
    let (_pw, browser, page) = crate::common::setup().await;

    page.set_content(
        "<h1 style='color:red;font-family:monospace'>Hello Screenshot</h1>",
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("baseline.png");

    // First run: no baseline exists, should create it
    let locator = page.locator("h1");
    expect(locator)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("First run should create baseline");

    assert!(baseline_path.exists(), "Baseline file should be created");
    let baseline_bytes = std::fs::read(&baseline_path).expect("Failed to read baseline");
    assert!(baseline_bytes.len() > 100, "Baseline should be a valid PNG");
    // PNG magic bytes
    assert_eq!(&baseline_bytes[..4], &[0x89, 0x50, 0x4E, 0x47]);
    tracing::info!("✓ Baseline created ({} bytes)", baseline_bytes.len());

    browser.close().await.expect("Failed to close browser");
}

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_to_have_screenshot_matches_baseline() {
    let (_pw, browser, page) = crate::common::setup().await;

    page.set_content(
        "<div id='test' style='width:100px;height:100px;background:blue;font-family:monospace'>Test</div>",
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("match.png");

    let locator = page.locator("#test");

    // Create baseline
    expect(locator.clone())
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Should create baseline");

    // Second run: same content should match
    expect(locator)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Second run should match baseline");

    tracing::info!("✓ Screenshot matches baseline");

    browser.close().await.expect("Failed to close browser");
}

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_to_have_screenshot_detects_difference() {
    let (_pw, browser, page) = crate::common::setup().await;

    // Create baseline with blue background
    page.set_content(
        "<div id='test' style='width:100px;height:100px;background:blue;font-family:monospace'>Test</div>",
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("diff.png");

    let locator = page.locator("#test");
    expect(locator)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Should create baseline");

    // Change content to red
    page.set_content(
        "<div id='test' style='width:100px;height:100px;background:red;font-family:monospace'>Test</div>",
        None,
    )
    .await
    .expect("Failed to set content");

    let locator = page.locator("#test");
    let result = expect(locator)
        .with_timeout(std::time::Duration::from_millis(500))
        .to_have_screenshot(&baseline_path, None)
        .await;

    assert!(result.is_err(), "Should detect screenshot difference");

    // Verify diff and actual images were saved
    let actual_path = temp_dir.path().join("diff-actual.png");
    let diff_path = temp_dir.path().join("diff-diff.png");
    assert!(actual_path.exists(), "Actual screenshot should be saved");
    assert!(diff_path.exists(), "Diff image should be saved");
    tracing::info!("✓ Screenshot difference detected, diff saved");

    browser.close().await.expect("Failed to close browser");
}

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_to_have_screenshot_max_diff_pixels() {
    let (_pw, browser, page) = crate::common::setup().await;

    // Create baseline
    page.set_content(
        "<div id='test' style='width:50px;height:50px;background:blue;font-family:monospace'></div>",
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("tolerance.png");

    let locator = page.locator("#test");
    expect(locator)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Should create baseline");

    // Slightly different (add a small red border)
    page.evaluate_expression("document.querySelector('#test').style.borderTop = '1px solid red'")
        .await
        .expect("Failed to modify");

    // With generous tolerance, should pass
    let locator = page.locator("#test");
    let options = playwright_rs::ScreenshotAssertionOptions::builder()
        .max_diff_pixels(5000)
        .build();
    expect(locator)
        .to_have_screenshot(&baseline_path, Some(options))
        .await
        .expect("Should pass with max_diff_pixels tolerance");
    tracing::info!("✓ max_diff_pixels tolerance works");

    browser.close().await.expect("Failed to close browser");
}

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_to_have_screenshot_update_snapshots() {
    let (_pw, browser, page) = crate::common::setup().await;

    // Create baseline with blue
    page.set_content(
        "<div id='test' style='width:50px;height:50px;background:blue;font-family:monospace'></div>",
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("update.png");

    let locator = page.locator("#test");
    expect(locator)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Should create baseline");

    // Change to red and update
    page.set_content(
        "<div id='test' style='width:50px;height:50px;background:red;font-family:monospace'></div>",
        None,
    )
    .await
    .expect("Failed to set content");

    let locator = page.locator("#test");
    let options = playwright_rs::ScreenshotAssertionOptions::builder()
        .update_snapshots(true)
        .build();
    expect(locator)
        .to_have_screenshot(&baseline_path, Some(options))
        .await
        .expect("Should update baseline");

    assert!(baseline_path.exists(), "Baseline should still exist");
    tracing::info!("✓ update_snapshots works");

    browser.close().await.expect("Failed to close browser");
}

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_to_have_screenshot_animations_disabled() {
    let (_pw, browser, page) = crate::common::setup().await;

    // Page with CSS animation
    page.set_content(
        r#"<style>
            @keyframes spin { from { transform: rotate(0deg); } to { transform: rotate(360deg); } }
            #spinner { width:50px; height:50px; background:green; animation: spin 1s infinite; font-family:monospace; }
        </style>
        <div id="spinner">Spin</div>"#,
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("animation.png");

    let locator = page.locator("#spinner");
    let options = playwright_rs::ScreenshotAssertionOptions::builder()
        .animations(playwright_rs::Animations::Disabled)
        .build();

    // Should create baseline with animations frozen
    expect(locator.clone())
        .to_have_screenshot(&baseline_path, Some(options.clone()))
        .await
        .expect("Should create baseline with animations disabled");

    // Second run should match (animations still disabled)
    expect(locator)
        .to_have_screenshot(&baseline_path, Some(options))
        .await
        .expect("Should match with animations disabled");

    tracing::info!("✓ animations: disabled works");

    browser.close().await.expect("Failed to close browser");
}

#[cfg(feature = "screenshot-diff")]
#[tokio::test]
async fn test_expect_page_to_have_screenshot() {
    let (_pw, browser, page) = crate::common::setup().await;

    page.set_content(
        "<body style='margin:0;background:white;font-family:monospace'><h1>Page Screenshot</h1></body>",
        None,
    )
    .await
    .expect("Failed to set content");

    let temp_dir = tempfile::TempDir::new().expect("Failed to create temp dir");
    let baseline_path = temp_dir.path().join("page.png");

    // Page-level screenshot assertion
    playwright_rs::expect_page(&page)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Should create page baseline");

    assert!(baseline_path.exists(), "Page baseline should be created");

    // Second run should match
    playwright_rs::expect_page(&page)
        .to_have_screenshot(&baseline_path, None)
        .await
        .expect("Page screenshot should match");

    tracing::info!("✓ expect_page().to_have_screenshot() works");

    browser.close().await.expect("Failed to close browser");
}

#[tokio::test]
async fn test_to_have_css_pseudo() {
    let (_pw, browser, page) = crate::common::setup().await;
    page.set_content(
        "<style>#x::before { content: 'x'; color: rgb(1, 2, 3); }</style><div id='x'>d</div>",
        None,
    )
    .await
    .expect("set content");
    expect(page.locator("#x"))
        .to_have_css_pseudo("color", "rgb(1, 2, 3)", "::before")
        .await
        .expect("pseudo-element CSS should match");
    expect(page.locator("#x"))
        .to_have_css_pseudo("color", "rgb(1, 2, 3)", "before")
        .await
        .expect("the bare name Playwright's docs use should match too");
    assert!(
        expect(page.locator("#x"))
            .not()
            .with_timeout(std::time::Duration::from_millis(100))
            .to_have_css_pseudo("color", "rgb(1, 2, 3)", "before")
            .await
            .is_err()
    );
    browser.close().await.expect("close");
}

#[tokio::test]
#[ignore = "launches Firefox and WebKit; runs in CI's --run-ignored lane"]
async fn test_to_have_css_pseudo_bare_name_in_firefox_and_webkit() {
    let playwright = Playwright::launch()
        .await
        .expect("Failed to launch Playwright");
    for browser_type in [playwright.firefox(), playwright.webkit()] {
        let browser = browser_type.launch().await.expect("launch");
        let page = browser.new_page().await.expect("new page");
        page.set_content(
            "<style>#x::before { content: 'x'; color: rgb(1, 2, 3); }</style><div id='x'>d</div>",
            None,
        )
        .await
        .expect("set content");
        expect(page.locator("#x"))
            .to_have_css_pseudo("color", "rgb(1, 2, 3)", "before")
            .await
            .unwrap_or_else(|e| panic!("{}: {e}", browser_type.name()));
        browser.close().await.expect("close");
    }
}
