// Assertions - Auto-retry assertions for testing
//
// Provides expect() API with auto-retry logic matching Playwright's assertions.
//
// See: https://playwright.dev/docs/test-assertions

use crate::error::Result;
use crate::protocol::expect_options::{
    ExpectSubject, ExpectedText, FrameExpectOptions, css_pseudo,
};
use crate::protocol::{Locator, Page};
#[cfg(feature = "screenshot-diff")]
use std::path::Path;
use std::time::Duration;

/// Default timeout for assertions (5 seconds, matching Playwright)
const DEFAULT_ASSERTION_TIMEOUT: Duration = Duration::from_secs(5);

/// How often a screenshot assertion compares again.
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// Creates an expectation for a locator with auto-retry behavior.
///
/// Assertions will retry until they pass or timeout (default: 5 seconds).
///
/// # Example
///
/// ```no_run
/// use playwright_rs::{expect, protocol::Playwright};
/// use std::time::Duration;
///
/// #[tokio::main]
/// async fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let playwright = Playwright::launch().await?;
///     let browser = playwright.chromium().launch().await?;
///     let page = browser.new_page().await?;
///
///     // Test to_be_visible and to_be_hidden
///     page.goto("data:text/html,<button id='btn'>Click me</button><div id='hidden' style='display:none'>Hidden</div>", None).await?;
///     expect(page.locator("#btn")).to_be_visible().await?;
///     expect(page.locator("#hidden")).to_be_hidden().await?;
///
///     // Test not() negation
///     expect(page.locator("#btn")).not().to_be_hidden().await?;
///     expect(page.locator("#hidden")).not().to_be_visible().await?;
///
///     // Test with_timeout()
///     page.goto("data:text/html,<div id='element'>Visible</div>", None).await?;
///     expect(page.locator("#element"))
///         .with_timeout(Duration::from_secs(10))
///         .to_be_visible()
///         .await?;
///
///     // Test to_be_enabled and to_be_disabled
///     page.goto("data:text/html,<button id='enabled'>Enabled</button><button id='disabled' disabled>Disabled</button>", None).await?;
///     expect(page.locator("#enabled")).to_be_enabled().await?;
///     expect(page.locator("#disabled")).to_be_disabled().await?;
///
///     // Test to_be_checked and to_be_unchecked
///     page.goto("data:text/html,<input type='checkbox' id='checked' checked><input type='checkbox' id='unchecked'>", None).await?;
///     expect(page.locator("#checked")).to_be_checked().await?;
///     expect(page.locator("#unchecked")).to_be_unchecked().await?;
///
///     // Test to_be_editable
///     page.goto("data:text/html,<input type='text' id='editable'>", None).await?;
///     expect(page.locator("#editable")).to_be_editable().await?;
///
///     // Test to_be_focused
///     page.goto("data:text/html,<input type='text' id='input'>", None).await?;
///     page.evaluate::<()>("document.getElementById('input').focus()", ()).await?;
///     expect(page.locator("#input")).to_be_focused().await?;
///
///     // Test to_contain_text
///     page.goto("data:text/html,<div id='content'>Hello World</div>", None).await?;
///     expect(page.locator("#content")).to_contain_text("Hello").await?;
///     expect(page.locator("#content")).to_contain_text("World").await?;
///
///     // Test to_have_text
///     expect(page.locator("#content")).to_have_text("Hello World").await?;
///
///     // Test to_have_value
///     page.goto("data:text/html,<input type='text' id='input' value='test value'>", None).await?;
///     expect(page.locator("#input")).to_have_value("test value").await?;
///
///     // Test to_have_attribute / to_have_class / to_have_css / to_have_count
///     page.goto(
///         "data:text/html,<a id='link' class='primary' href='/x' style='color:red'>A</a><a class='primary'>B</a>",
///         None,
///     ).await?;
///     expect(page.locator("#link")).to_have_attribute("href", "/x").await?;
///     expect(page.locator("#link")).to_have_class("primary").await?;
///     expect(page.locator("#link")).to_have_css("color", "rgb(255, 0, 0)").await?;
///     expect(page.locator(".primary")).to_have_count(2).await?;
///
///     browser.close().await?;
///     Ok(())
/// }
/// ```
///
/// See: <https://playwright.dev/docs/test-assertions>
pub fn expect(locator: Locator) -> Expectation {
    Expectation::new(locator)
}

/// Expectation wraps a locator and provides assertion methods with auto-retry.
///
/// Created by [`expect`].
///
/// See: <https://playwright.dev/docs/api/class-locatorassertions>
pub struct Expectation {
    locator: Locator,
    timeout: Duration,
    poll_interval: Duration,
    negate: bool,
    use_inner_text: Option<bool>,
}

// Allow clippy::wrong_self_convention for to_* methods that consume self
// This matches Playwright's expect API pattern where assertions are chained and consumed
#[allow(clippy::wrong_self_convention)]
impl Expectation {
    /// Creates a new expectation for the given locator.
    pub(crate) fn new(locator: Locator) -> Self {
        Self {
            locator,
            timeout: DEFAULT_ASSERTION_TIMEOUT,
            poll_interval: DEFAULT_POLL_INTERVAL,
            negate: false,
            use_inner_text: None,
        }
    }

    /// Sets how long the assertion retries before it fails. The default is
    /// 5 seconds, and zero means no timeout, as in Playwright, except for
    /// `to_have_screenshot`, which then compares once.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Sets how often `to_have_screenshot` compares again. The default is
    /// 100 ms. Every other assertion runs in the Playwright server, which
    /// retries it on its own schedule.
    #[deprecated(
        since = "0.23.0",
        note = "Playwright has no poll interval: the server retries every assertion but to_have_screenshot, which from 1.0 compares again every 100 ms"
    )]
    pub fn with_poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// Sets whether the text assertions read the element's `innerText`
    /// instead of its `textContent`, which they read by default, as in
    /// Playwright. `innerText` leaves out hidden text and follows CSS such
    /// as `text-transform`. Only [`to_have_text`](Self::to_have_text),
    /// [`to_contain_text`](Self::to_contain_text), and their `_regex`
    /// forms read it.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-text>
    pub fn use_inner_text(mut self, use_inner_text: bool) -> Self {
        self.use_inner_text = Some(use_inner_text);
        self
    }

    /// Negates the assertion.
    ///
    /// Note: We intentionally use `.not()` method instead of implementing `std::ops::Not`
    /// to match Playwright's API across all language bindings (JS/Python/Java/.NET).
    #[allow(clippy::should_implement_trait)]
    pub fn not(mut self) -> Self {
        self.negate = true;
        self
    }

    /// Asserts that the element is visible.
    ///
    /// The Playwright server retries the check until the element becomes
    /// visible or the timeout expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/test-assertions#locator-assertions-to-be-visible>
    pub async fn to_be_visible(self) -> Result<()> {
        self.frame_expect(
            "to.be.visible",
            FrameExpectOptions::default(),
            "to be visible",
        )
        .await
    }

    /// Asserts that the element is hidden (not visible). An element that does
    /// not exist counts as hidden.
    ///
    /// The Playwright server retries the check until the element becomes
    /// hidden or the timeout expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/test-assertions#locator-assertions-to-be-hidden>
    pub async fn to_be_hidden(self) -> Result<()> {
        self.frame_expect(
            "to.be.hidden",
            FrameExpectOptions::default(),
            "to be hidden",
        )
        .await
    }

    /// Asserts that the element's text is `expected`, with runs of
    /// whitespace collapsed and the ends trimmed in both.
    ///
    /// The text is the element's `textContent` as Playwright reads it:
    /// hidden text counts, an open shadow root's text is added, a submit,
    /// button, or reset input reads as its value, and `<script>`, `<style>`,
    /// `<noscript>`, and anything in `<head>` (such as `<title>`) read as
    /// empty. After [`use_inner_text`](Self::use_inner_text) it is the
    /// rendered `innerText`, where a `<br>` or a block element breaks the
    /// line.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-text>
    pub async fn to_have_text(self, expected: &str) -> Result<()> {
        let message = format!("to have text '{expected}'");
        self.to_have_text_matching(ExpectedText::string(expected).normalized(), &message)
            .await
    }

    /// Asserts that the element's text matches `pattern`, run in the page as
    /// a JavaScript regular expression against the text as it is, whitespace
    /// and all. A leading inline flag group (`(?i)`, `(?s)`, `(?m)`, or a
    /// mix) becomes the expression's flags. Otherwise like
    /// [`to_have_text`](Self::to_have_text).
    ///
    /// # Errors
    ///
    /// As for [`to_have_attribute_regex`](Self::to_have_attribute_regex).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-text>
    pub async fn to_have_text_regex(self, pattern: &str) -> Result<()> {
        let message = format!("to have text matching '{pattern}'");
        self.to_have_text_matching(ExpectedText::pattern(pattern)?.normalized(), &message)
            .await
    }

    /// Asserts that the element's text contains `expected`, with runs of
    /// whitespace collapsed and the ends trimmed in both. Otherwise like
    /// [`to_have_text`](Self::to_have_text).
    ///
    /// # Errors
    ///
    /// As for [`to_have_text`](Self::to_have_text).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-contain-text>
    pub async fn to_contain_text(self, expected: &str) -> Result<()> {
        let message = format!("to contain text '{expected}'");
        let text = ExpectedText::string(expected).substring().normalized();
        self.to_have_text_matching(text, &message).await
    }

    /// Asserts that `pattern` matches somewhere in the element's text.
    /// Otherwise like [`to_have_text_regex`](Self::to_have_text_regex).
    ///
    /// # Errors
    ///
    /// As for [`to_have_attribute_regex`](Self::to_have_attribute_regex).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-contain-text>
    pub async fn to_contain_text_regex(self, pattern: &str) -> Result<()> {
        let message = format!("to contain text matching '{pattern}'");
        let text = ExpectedText::pattern(pattern)?.substring().normalized();
        self.to_have_text_matching(text, &message).await
    }

    async fn to_have_text_matching(self, text: ExpectedText, expected: &str) -> Result<()> {
        let options = FrameExpectOptions {
            use_inner_text: self.use_inner_text,
            ..FrameExpectOptions::expected_text(text)
        };
        self.frame_expect("to.have.text", options, expected).await
    }

    /// Asserts that the input, textarea, or select element (or the control
    /// a label names) has the value `expected`.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    /// The locator matching an element of another kind is also
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-value>
    pub async fn to_have_value(self, expected: &str) -> Result<()> {
        let message = format!("to have value '{expected}'");
        let options = FrameExpectOptions::expected_text(ExpectedText::string(expected));
        self.frame_expect("to.have.value", options, &message).await
    }

    /// Asserts that the element's value matches `pattern`, run in the page
    /// as a JavaScript regular expression. Otherwise like
    /// [`to_have_value`](Self::to_have_value).
    ///
    /// # Errors
    ///
    /// As for [`to_have_value`](Self::to_have_value), and for the pattern
    /// as for [`to_have_attribute_regex`](Self::to_have_attribute_regex).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-value>
    pub async fn to_have_value_regex(self, pattern: &str) -> Result<()> {
        let message = format!("to have value matching '{pattern}'");
        let options = FrameExpectOptions::expected_text(ExpectedText::pattern(pattern)?);
        self.frame_expect("to.have.value", options, &message).await
    }

    /// Asserts that the element is enabled: not a form control with the
    /// `disabled` attribute or inside a disabled `<fieldset>`, and not
    /// `aria-disabled`.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-be-enabled>
    pub async fn to_be_enabled(self) -> Result<()> {
        self.frame_expect(
            "to.be.enabled",
            FrameExpectOptions::default(),
            "to be enabled",
        )
        .await
    }

    /// Asserts that the element is disabled, the opposite of
    /// [`to_be_enabled`](Self::to_be_enabled).
    ///
    /// # Errors
    ///
    /// As for [`to_be_enabled`](Self::to_be_enabled).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-be-disabled>
    pub async fn to_be_disabled(self) -> Result<()> {
        self.frame_expect(
            "to.be.disabled",
            FrameExpectOptions::default(),
            "to be disabled",
        )
        .await
    }

    /// Asserts that the checkbox or radio button is checked.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    /// An element that cannot be checked is also
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-be-checked>
    pub async fn to_be_checked(self) -> Result<()> {
        let options = FrameExpectOptions::expected_value(&serde_json::json!({}));
        self.frame_expect("to.be.checked", options, "to be checked")
            .await
    }

    /// Asserts that the checkbox or radio button is unchecked, as
    /// Playwright's `to_be_checked(checked=False)` does.
    ///
    /// # Errors
    ///
    /// As for [`to_be_checked`](Self::to_be_checked).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-be-checked>
    pub async fn to_be_unchecked(self) -> Result<()> {
        let options = FrameExpectOptions::expected_value(&serde_json::json!({"checked": false}));
        self.frame_expect("to.be.checked", options, "to be unchecked")
            .await
    }

    /// Asserts that the element is editable: enabled, and not `readonly`
    /// or `aria-readonly`.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    /// An element that is not an input, textarea, select, contenteditable,
    /// or role that takes `aria-readonly` is also
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-be-editable>
    pub async fn to_be_editable(self) -> Result<()> {
        self.frame_expect(
            "to.be.editable",
            FrameExpectOptions::default(),
            "to be editable",
        )
        .await
    }

    /// Asserts that the element is focused (currently has focus).
    ///
    /// The Playwright server retries the check until the element becomes
    /// focused or the timeout expires. The locator is strict: if it matches
    /// more than one element, the assertion fails with a strict mode violation
    /// rather than checking the first match.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-be-focused>
    pub async fn to_be_focused(self) -> Result<()> {
        self.frame_expect(
            "to.be.focused",
            FrameExpectOptions::default(),
            "to be focused",
        )
        .await
    }

    /// Asserts that the element has the specified attribute set to the given value.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires. A missing attribute (rather than one set to an empty string)
    /// never matches.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-attribute>
    pub async fn to_have_attribute(self, name: &str, value: &str) -> Result<()> {
        let expected = format!("to have attribute '{name}' = '{value}'");
        self.to_have_attribute_matching(name, ExpectedText::string(value), &expected)
            .await
    }

    /// Asserts that the element's attribute value matches the specified regex pattern.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires, running the pattern in the page as a JavaScript regular
    /// expression. A leading inline flag group (`(?i)`, `(?s)`, `(?m)`, or a
    /// mix) becomes the expression's flags. A missing attribute never
    /// matches.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`](crate::Error::InvalidArgument) for a leading
    /// flag other than `i`, `s`, or `m`, and for Rust regex syntax JavaScript
    /// would read as something else: `\A`, `\z`, `\a`, `\p{..}`, `\P{..}`,
    /// `\x{..}`, `\u{..}`, `\b{..}`, `\U`, `\<`, `\>`, a class that opens
    /// with `]` (`[]a]`, `[^]]`), and a nested class or set operator inside
    /// a class (`[[:alpha:]]`, `[a-z&&b]`).
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) for a pattern
    /// JavaScript does not accept or a locator that matches more than one
    /// element.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-attribute>
    pub async fn to_have_attribute_regex(self, name: &str, pattern: &str) -> Result<()> {
        let expected = format!("to have attribute '{name}' matching '{pattern}'");
        self.to_have_attribute_matching(name, ExpectedText::pattern(pattern)?, &expected)
            .await
    }

    async fn to_have_attribute_matching(
        self,
        name: &str,
        text: ExpectedText,
        expected: &str,
    ) -> Result<()> {
        let options = FrameExpectOptions {
            expression_arg: Some(name.into()),
            ..FrameExpectOptions::expected_text(text)
        };
        self.frame_expect("to.have.attribute.value", options, expected)
            .await
    }

    /// Runs the assertion in the driver, which retries it until it holds or
    /// the assertion's timeout passes. `expected` says what the locator was
    /// expected to do, for the failure message.
    async fn frame_expect(
        self,
        expression: &str,
        options: FrameExpectOptions,
        expected: &str,
    ) -> Result<()> {
        self.locator
            .frame()
            .frame_expect(
                ExpectSubject::Locator(self.locator.selector()),
                expression,
                options,
                self.negate,
                self.timeout,
                expected,
            )
            .await
    }

    /// Asserts that the element's `class` attribute is exactly `expected`,
    /// whitespace included. A missing attribute reads as empty.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-class>
    pub async fn to_have_class(self, expected: &str) -> Result<()> {
        let message = format!("to have class '{expected}'");
        let options = FrameExpectOptions::expected_text(ExpectedText::string(expected));
        self.frame_expect("to.have.class", options, &message).await
    }

    /// Asserts that the element's `class` attribute matches `pattern`, run
    /// in the page as a JavaScript regular expression. Otherwise like
    /// [`to_have_class`](Self::to_have_class).
    ///
    /// # Errors
    ///
    /// As for [`to_have_attribute_regex`](Self::to_have_attribute_regex).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-class>
    pub async fn to_have_class_regex(self, pattern: &str) -> Result<()> {
        let message = format!("to have class matching '{pattern}'");
        let options = FrameExpectOptions::expected_text(ExpectedText::pattern(pattern)?);
        self.frame_expect("to.have.class", options, &message).await
    }

    /// Asserts that the element's computed CSS property `name` is `value`,
    /// as `getComputedStyle` reports it (`rgb(255, 0, 0)` for `red`).
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) when the
    /// locator matches more than one element.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-css>
    pub async fn to_have_css(self, name: &str, value: &str) -> Result<()> {
        let message = format!("to have CSS '{name}' = '{value}'");
        self.to_have_css_matching(name, ExpectedText::string(value), None, &message)
            .await
    }

    /// Asserts the computed CSS of the element's `before` or `after`
    /// pseudo-element, named bare or in CSS spelling (`"::before"`).
    /// Otherwise like [`to_have_css`](Self::to_have_css). Read another
    /// pseudo-element, such as `::marker`, with
    /// [`Locator::evaluate`](crate::protocol::Locator::evaluate) and
    /// `getComputedStyle`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`](crate::Error::InvalidArgument) for any other
    /// pseudo-element, and otherwise as for
    /// [`to_have_css`](Self::to_have_css).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-css>
    pub async fn to_have_css_pseudo(self, name: &str, value: &str, pseudo: &str) -> Result<()> {
        let pseudo = css_pseudo(pseudo)?;
        let message = format!("to have CSS '{name}' = '{value}' on ::{pseudo}");
        self.to_have_css_matching(name, ExpectedText::string(value), Some(pseudo), &message)
            .await
    }

    /// Asserts that the element's computed CSS property `name` matches
    /// `pattern`, run in the page as a JavaScript regular expression.
    /// Otherwise like [`to_have_css`](Self::to_have_css).
    ///
    /// # Errors
    ///
    /// As for [`to_have_attribute_regex`](Self::to_have_attribute_regex).
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-css>
    pub async fn to_have_css_regex(self, name: &str, pattern: &str) -> Result<()> {
        let message = format!("to have CSS '{name}' matching '{pattern}'");
        self.to_have_css_matching(name, ExpectedText::pattern(pattern)?, None, &message)
            .await
    }

    async fn to_have_css_matching(
        self,
        name: &str,
        text: ExpectedText,
        pseudo: Option<&'static str>,
        expected: &str,
    ) -> Result<()> {
        let options = FrameExpectOptions {
            expression_arg: Some(name.into()),
            pseudo,
            ..FrameExpectOptions::expected_text(text)
        };
        self.frame_expect("to.have.css", options, expected).await
    }

    /// Asserts that the locator matches exactly `count` elements.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first.
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-count>
    pub async fn to_have_count(self, count: usize) -> Result<()> {
        let options = FrameExpectOptions {
            expected_number: Some(count as f64),
            ..FrameExpectOptions::default()
        };
        let message = format!("to have count {count}");
        self.frame_expect("to.have.count", options, &message).await
    }

    /// Asserts that the accessible subtree rooted at the locator matches the expected ARIA snapshot.
    ///
    /// The `expected` string is a YAML representation of the accessibility tree.
    /// The Playwright server handles auto-retrying within the assertion timeout.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use playwright_rs::{Playwright, expect};
    /// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// # let pw = Playwright::launch().await?;
    /// # let browser = pw.chromium().launch().await?;
    /// # let page = browser.new_page().await?;
    /// expect(page.locator("body"))
    ///     .to_match_aria_snapshot("- heading \"Hello\" [level=1]\n- button \"Click me\"")
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-match-aria-snapshot>
    pub async fn to_match_aria_snapshot(self, expected: &str) -> Result<()> {
        self.frame_expect(
            "to.match.aria",
            FrameExpectOptions::expected_value(&expected.into()),
            &format!("to match aria snapshot\n{expected}"),
        )
        .await
    }

    /// Asserts that a locator's screenshot matches a baseline image.
    ///
    /// On first run (no baseline file), saves the screenshot as the new baseline.
    /// On subsequent runs, compares the screenshot pixel-by-pixel against the baseline.
    ///
    /// **Available with the `screenshot-diff` feature**, which is off by
    /// default and brings in the `image` crate.
    ///
    /// See: <https://playwright.dev/docs/test-assertions#locator-assertions-to-have-screenshot-1>
    #[cfg(feature = "screenshot-diff")]
    pub async fn to_have_screenshot(
        self,
        baseline_path: impl AsRef<Path>,
        options: Option<ScreenshotAssertionOptions>,
    ) -> Result<()> {
        let opts = options.unwrap_or_default();
        let baseline_path = baseline_path.as_ref();

        // Disable animations if requested
        if opts.animations == Some(Animations::Disabled) {
            let _ = self.locator.evaluate_js(DISABLE_ANIMATIONS_JS).await;
        }

        // Inject mask overlays if specified
        if let Some(ref mask_locators) = opts.mask {
            let mask_js = build_mask_js(mask_locators);
            let _ = self.locator.evaluate_js(&mask_js).await;
        }
        let capture = capture_options(self.timeout);

        compare_screenshot(
            &opts,
            baseline_path,
            self.timeout,
            self.poll_interval,
            self.negate,
            || async { self.locator.screenshot(capture.clone()).await },
        )
        .await
    }
}

/// CSS to disable all animations and transitions
#[cfg(feature = "screenshot-diff")]
const DISABLE_ANIMATIONS_JS: &str = r#"
(() => {
    const style = document.createElement('style');
    style.textContent = '*, *::before, *::after { animation-duration: 0s !important; animation-delay: 0s !important; transition-duration: 0s !important; transition-delay: 0s !important; }';
    style.setAttribute('data-playwright-no-animations', '');
    document.head.appendChild(style);
})()
"#;

/// Build JavaScript to overlay mask regions with pink (#FF00FF) rectangles
#[cfg(feature = "screenshot-diff")]
fn build_mask_js(locators: &[Locator]) -> String {
    let selectors: Vec<String> = locators
        .iter()
        .map(|l| {
            let sel = l.selector().replace('\'', "\\'");
            format!(
                r#"
                (function() {{
                    var els = document.querySelectorAll('{}');
                    els.forEach(function(el) {{
                        var rect = el.getBoundingClientRect();
                        var overlay = document.createElement('div');
                        overlay.setAttribute('data-playwright-mask', '');
                        overlay.style.cssText = 'position:fixed;z-index:2147483647;background:#FF00FF;pointer-events:none;'
                            + 'left:' + rect.left + 'px;top:' + rect.top + 'px;width:' + rect.width + 'px;height:' + rect.height + 'px;';
                        document.body.appendChild(overlay);
                    }});
                }})();
                "#,
                sel
            )
        })
        .collect();
    selectors.join("\n")
}

// `Animations` lives in the always-available screenshot module (shared with
// `ScreenshotOptions`); the screenshot-diff assertions reuse it.
#[cfg(feature = "screenshot-diff")]
use crate::protocol::Animations;

/// Options for screenshot assertions
///
/// See: <https://playwright.dev/docs/api/class-locatorassertions#locator-assertions-to-have-screenshot-1>
#[cfg(feature = "screenshot-diff")]
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct ScreenshotAssertionOptions {
    /// Maximum number of different pixels allowed (default: 0)
    pub max_diff_pixels: Option<u32>,
    /// Maximum ratio of different pixels (0.0 to 1.0)
    pub max_diff_pixel_ratio: Option<f64>,
    /// Per-pixel color distance threshold (0.0 to 1.0, default: 0.2)
    pub threshold: Option<f64>,
    /// Disable CSS animations before capturing
    pub animations: Option<Animations>,
    /// Locators to mask with pink (#FF00FF) overlay
    pub mask: Option<Vec<Locator>>,
    /// Force update baseline even if it exists
    pub update_snapshots: Option<bool>,
}

#[cfg(feature = "screenshot-diff")]
impl ScreenshotAssertionOptions {
    /// Create a new builder for ScreenshotAssertionOptions
    pub fn builder() -> ScreenshotAssertionOptionsBuilder {
        ScreenshotAssertionOptionsBuilder::default()
    }
}

/// Builder for ScreenshotAssertionOptions
#[cfg(feature = "screenshot-diff")]
#[derive(Debug, Clone, Default)]
pub struct ScreenshotAssertionOptionsBuilder {
    max_diff_pixels: Option<u32>,
    max_diff_pixel_ratio: Option<f64>,
    threshold: Option<f64>,
    animations: Option<Animations>,
    mask: Option<Vec<Locator>>,
    update_snapshots: Option<bool>,
}

#[cfg(feature = "screenshot-diff")]
impl ScreenshotAssertionOptionsBuilder {
    /// Maximum number of different pixels allowed
    pub fn max_diff_pixels(mut self, pixels: u32) -> Self {
        self.max_diff_pixels = Some(pixels);
        self
    }

    /// Maximum ratio of different pixels (0.0 to 1.0)
    pub fn max_diff_pixel_ratio(mut self, ratio: f64) -> Self {
        self.max_diff_pixel_ratio = Some(ratio);
        self
    }

    /// Per-pixel color distance threshold (0.0 to 1.0)
    pub fn threshold(mut self, threshold: f64) -> Self {
        self.threshold = Some(threshold);
        self
    }

    /// Disable CSS animations and transitions before capturing
    pub fn animations(mut self, animations: Animations) -> Self {
        self.animations = Some(animations);
        self
    }

    /// Locators to mask with pink (#FF00FF) overlay
    pub fn mask(mut self, locators: Vec<Locator>) -> Self {
        self.mask = Some(locators);
        self
    }

    /// Force update baseline even if it exists
    pub fn update_snapshots(mut self, update: bool) -> Self {
        self.update_snapshots = Some(update);
        self
    }

    /// Build the ScreenshotAssertionOptions
    pub fn build(self) -> ScreenshotAssertionOptions {
        ScreenshotAssertionOptions {
            max_diff_pixels: self.max_diff_pixels,
            max_diff_pixel_ratio: self.max_diff_pixel_ratio,
            threshold: self.threshold,
            animations: self.animations,
            mask: self.mask,
            update_snapshots: self.update_snapshots,
        }
    }
}

/// Creates an expectation for a page: its title, URL, accessibility tree,
/// or screenshot.
///
/// See: <https://playwright.dev/docs/api/class-pageassertions>
pub fn expect_page(page: &Page) -> PageExpectation {
    PageExpectation::new(page.clone())
}

/// An expectation for a page: its title, URL, accessibility tree, or
/// screenshot.
///
/// Created by [`expect_page`].
///
/// See: <https://playwright.dev/docs/api/class-pageassertions>
#[allow(clippy::wrong_self_convention)]
pub struct PageExpectation {
    page: Page,
    timeout: Duration,
    negate: bool,
}

impl PageExpectation {
    fn new(page: Page) -> Self {
        Self {
            page,
            timeout: DEFAULT_ASSERTION_TIMEOUT,
            negate: false,
        }
    }

    /// Sets how long the assertion retries before it fails. The default is
    /// 5 seconds, and zero means no timeout, as in Playwright, except for
    /// `to_have_screenshot`, which then compares once.
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Negates the assertion.
    #[allow(clippy::should_implement_trait)]
    pub fn not(mut self) -> Self {
        self.negate = true;
        self
    }

    /// Asserts that the page's title is `expected`, with runs of whitespace
    /// collapsed and the ends trimmed in both.
    ///
    /// The Playwright server retries the check until it holds or the timeout
    /// expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first.
    ///
    /// See: <https://playwright.dev/docs/api/class-pageassertions#page-assertions-to-have-title>
    pub async fn to_have_title(self, expected: &str) -> Result<()> {
        let message = format!("to have title '{expected}'");
        let options =
            FrameExpectOptions::expected_text(ExpectedText::string(expected).normalized());
        self.frame_expect("to.have.title", options, &message).await
    }

    /// Asserts that the page's title matches `pattern`, run in the page as a
    /// JavaScript regular expression. Otherwise like
    /// [`to_have_title`](Self::to_have_title).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`](crate::Error::InvalidArgument) for Rust
    /// regex syntax JavaScript would read as something else, as listed for
    /// [`Expectation::to_have_attribute_regex`].
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) for a pattern
    /// JavaScript does not accept.
    ///
    /// See: <https://playwright.dev/docs/api/class-pageassertions#page-assertions-to-have-title>
    pub async fn to_have_title_regex(self, pattern: &str) -> Result<()> {
        let message = format!("to have title matching '{pattern}'");
        let options =
            FrameExpectOptions::expected_text(ExpectedText::pattern(pattern)?.normalized());
        self.frame_expect("to.have.title", options, &message).await
    }

    /// Asserts that the page's accessibility tree matches the expected ARIA snapshot.
    ///
    /// The page-level counterpart of the locator assertion
    /// `to_match_aria_snapshot` (from [`expect`]); it matches the page's
    /// `<body>`, as in Playwright. The `expected` string is a YAML representation of the
    /// accessibility tree, and the Playwright server auto-retries within the
    /// assertion timeout.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use playwright_rs::{Playwright, expect_page};
    /// # async fn example() -> Result<(), Box<dyn std::error::Error>> {
    /// # let pw = Playwright::launch().await?;
    /// # let browser = pw.chromium().launch().await?;
    /// # let page = browser.new_page().await?;
    /// expect_page(&page)
    ///     .to_match_aria_snapshot("- heading \"Welcome\" [level=1]")
    ///     .await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first.
    ///
    /// See: <https://playwright.dev/docs/api/class-pageassertions#page-assertions-to-match-aria-snapshot>
    pub async fn to_match_aria_snapshot(self, expected: &str) -> Result<()> {
        self.frame_expect(
            "to.match.aria",
            FrameExpectOptions::expected_value(&expected.into()),
            &format!("to match aria snapshot\n{expected}"),
        )
        .await
    }

    /// Asserts that the page's URL is `expected`.
    ///
    /// A relative URL such as `"/hello"` resolves against the context's
    /// `base_url` first, and the expected URL is normalized as a URL, as in
    /// Playwright; the comparison is then exact, not a glob. The Playwright
    /// server retries the check until it holds or the timeout expires.
    ///
    /// # Errors
    ///
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first.
    ///
    /// See: <https://playwright.dev/docs/api/class-pageassertions#page-assertions-to-have-url>
    pub async fn to_have_url(self, expected: &str) -> Result<()> {
        let context = self.page.context().ok();
        let expected = crate::protocol::glob::construct_url_based_on_base_url(
            context.as_ref().and_then(|context| context.base_url()),
            expected,
        );
        let message = format!("to have URL '{expected}'");
        let options = FrameExpectOptions::expected_text(ExpectedText::string(&expected));
        self.frame_expect("to.have.url", options, &message).await
    }

    /// Asserts that the page's URL matches `pattern`, run in the page as a
    /// JavaScript regular expression. Otherwise like
    /// [`to_have_url`](Self::to_have_url).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`](crate::Error::InvalidArgument) for Rust
    /// regex syntax JavaScript would read as something else, as listed for
    /// [`Expectation::to_have_attribute_regex`].
    /// [`Error::AssertionTimeout`](crate::Error::AssertionTimeout) when the
    /// timeout passes first, and
    /// [`Error::AssertionFailed`](crate::Error::AssertionFailed) for a pattern
    /// JavaScript does not accept.
    ///
    /// See: <https://playwright.dev/docs/api/class-pageassertions#page-assertions-to-have-url>
    pub async fn to_have_url_regex(self, pattern: &str) -> Result<()> {
        let message = format!("to have URL matching '{pattern}'");
        let options = FrameExpectOptions::expected_text(ExpectedText::pattern(pattern)?);
        self.frame_expect("to.have.url", options, &message).await
    }

    /// Runs the assertion in the driver against the page's main frame, which
    /// retries it until it holds or the assertion's timeout passes.
    async fn frame_expect(
        self,
        expression: &str,
        options: FrameExpectOptions,
        expected: &str,
    ) -> Result<()> {
        self.page
            .main_frame_wired()
            .frame_expect(
                ExpectSubject::Page,
                expression,
                options,
                self.negate,
                self.timeout,
                expected,
            )
            .await
    }

    /// Asserts that the page screenshot matches a baseline image.
    ///
    /// **Available with the `screenshot-diff` feature**, which is off by
    /// default and brings in the `image` crate.
    ///
    /// See: <https://playwright.dev/docs/test-assertions#page-assertions-to-have-screenshot-1>
    #[cfg(feature = "screenshot-diff")]
    pub async fn to_have_screenshot(
        self,
        baseline_path: impl AsRef<Path>,
        options: Option<ScreenshotAssertionOptions>,
    ) -> Result<()> {
        let opts = options.unwrap_or_default();
        let baseline_path = baseline_path.as_ref();

        // Disable animations if requested
        if opts.animations == Some(Animations::Disabled) {
            let _ = self.page.evaluate_expression(DISABLE_ANIMATIONS_JS).await;
        }

        // Inject mask overlays if specified
        if let Some(ref mask_locators) = opts.mask {
            let mask_js = build_mask_js(mask_locators);
            let _ = self.page.evaluate_expression(&mask_js).await;
        }

        let capture = capture_options(self.timeout);

        compare_screenshot(
            &opts,
            baseline_path,
            self.timeout,
            DEFAULT_POLL_INTERVAL,
            self.negate,
            || async { self.page.screenshot(capture.clone()).await },
        )
        .await
    }
}

/// What each capture of a screenshot assertion is taken with: the assertion's
/// timeout, so a capture that stalls ends when the assertion would.
#[cfg(feature = "screenshot-diff")]
fn capture_options(timeout: Duration) -> Option<crate::protocol::ScreenshotOptions> {
    let ms = crate::protocol::timeout_settings::capture_timeout(timeout)?;
    Some(
        crate::protocol::ScreenshotOptions::builder()
            .timeout(ms)
            .build(),
    )
}

/// Core screenshot comparison logic shared by Locator and Page assertions.
#[cfg(feature = "screenshot-diff")]
async fn compare_screenshot<F, Fut>(
    opts: &ScreenshotAssertionOptions,
    baseline_path: &Path,
    timeout: Duration,
    poll_interval: Duration,
    negate: bool,
    take_screenshot: F,
) -> Result<()>
where
    F: Fn() -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>>>,
{
    let threshold = opts.threshold.unwrap_or(0.2);
    let max_diff_pixels = opts.max_diff_pixels;
    let max_diff_pixel_ratio = opts.max_diff_pixel_ratio;
    let update_snapshots = opts.update_snapshots.unwrap_or(false);

    // Take initial screenshot
    let actual_bytes = take_screenshot().await?;

    // If baseline doesn't exist or update_snapshots is set, save and return
    if !baseline_path.exists() || update_snapshots {
        if let Some(parent) = baseline_path.parent() {
            tokio::fs::create_dir_all(parent).await.map_err(|e| {
                crate::error::Error::ProtocolError(format!(
                    "Failed to create baseline directory: {}",
                    e
                ))
            })?;
        }
        tokio::fs::write(baseline_path, &actual_bytes)
            .await
            .map_err(|e| {
                crate::error::Error::ProtocolError(format!(
                    "Failed to write baseline screenshot: {}",
                    e
                ))
            })?;
        return Ok(());
    }

    // Load baseline
    let baseline_bytes = tokio::fs::read(baseline_path).await.map_err(|e| {
        crate::error::Error::ProtocolError(format!("Failed to read baseline screenshot: {}", e))
    })?;

    let start = std::time::Instant::now();

    loop {
        let screenshot_bytes = if start.elapsed().is_zero() {
            actual_bytes.clone()
        } else {
            take_screenshot().await?
        };

        let comparison = compare_images(&baseline_bytes, &screenshot_bytes, threshold)?;

        let within_tolerance =
            is_within_tolerance(&comparison, max_diff_pixels, max_diff_pixel_ratio);

        let matches = if negate {
            !within_tolerance
        } else {
            within_tolerance
        };

        if matches {
            return Ok(());
        }

        if start.elapsed() >= timeout {
            if negate {
                return Err(crate::error::Error::AssertionTimeout(format!(
                    "Expected screenshots NOT to match, but they matched after {:?}",
                    timeout
                )));
            }

            // Save actual and diff images for debugging
            let baseline_stem = baseline_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("screenshot");
            let baseline_ext = baseline_path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("png");
            let baseline_dir = baseline_path.parent().unwrap_or(Path::new("."));

            let actual_path =
                baseline_dir.join(format!("{}-actual.{}", baseline_stem, baseline_ext));
            let diff_path = baseline_dir.join(format!("{}-diff.{}", baseline_stem, baseline_ext));

            let _ = tokio::fs::write(&actual_path, &screenshot_bytes).await;

            if let Ok(diff_bytes) =
                generate_diff_image(&baseline_bytes, &screenshot_bytes, threshold)
            {
                let _ = tokio::fs::write(&diff_path, diff_bytes).await;
            }

            return Err(crate::error::Error::AssertionTimeout(format!(
                "Screenshot mismatch: {} pixels differ ({:.2}% of total). \
                 Max allowed: {}. Threshold: {:.2}. \
                 Actual saved to: {}. Diff saved to: {}. \
                 Timed out after {:?}",
                comparison.diff_count,
                comparison.diff_ratio * 100.0,
                max_diff_pixels
                    .map(|p| p.to_string())
                    .or_else(|| max_diff_pixel_ratio.map(|r| format!("{:.2}%", r * 100.0)))
                    .unwrap_or_else(|| "0".to_string()),
                threshold,
                actual_path.display(),
                diff_path.display(),
                timeout,
            )));
        }

        tokio::time::sleep(poll_interval).await;
    }
}

/// Result of comparing two images pixel-by-pixel
#[cfg(feature = "screenshot-diff")]
struct ImageComparison {
    diff_count: u32,
    diff_ratio: f64,
}

#[cfg(feature = "screenshot-diff")]
fn is_within_tolerance(
    comparison: &ImageComparison,
    max_diff_pixels: Option<u32>,
    max_diff_pixel_ratio: Option<f64>,
) -> bool {
    if let Some(max_pixels) = max_diff_pixels {
        if comparison.diff_count > max_pixels {
            return false;
        }
    } else if let Some(max_ratio) = max_diff_pixel_ratio {
        if comparison.diff_ratio > max_ratio {
            return false;
        }
    } else {
        // No tolerance specified — require exact match
        if comparison.diff_count > 0 {
            return false;
        }
    }
    true
}

/// Compare two PNG images pixel-by-pixel with a color distance threshold
#[cfg(feature = "screenshot-diff")]
fn compare_images(
    baseline_bytes: &[u8],
    actual_bytes: &[u8],
    threshold: f64,
) -> Result<ImageComparison> {
    use image::GenericImageView;

    let baseline_img = image::load_from_memory(baseline_bytes).map_err(|e| {
        crate::error::Error::ProtocolError(format!("Failed to decode baseline image: {}", e))
    })?;
    let actual_img = image::load_from_memory(actual_bytes).map_err(|e| {
        crate::error::Error::ProtocolError(format!("Failed to decode actual image: {}", e))
    })?;

    let (bw, bh) = baseline_img.dimensions();
    let (aw, ah) = actual_img.dimensions();

    // Different dimensions = all pixels differ
    if bw != aw || bh != ah {
        let total = bw.max(aw) * bh.max(ah);
        return Ok(ImageComparison {
            diff_count: total,
            diff_ratio: 1.0,
        });
    }

    let total_pixels = bw * bh;
    if total_pixels == 0 {
        return Ok(ImageComparison {
            diff_count: 0,
            diff_ratio: 0.0,
        });
    }

    let threshold_sq = threshold * threshold;
    let mut diff_count: u32 = 0;

    for y in 0..bh {
        for x in 0..bw {
            let bp = baseline_img.get_pixel(x, y);
            let ap = actual_img.get_pixel(x, y);

            // Compute normalized color distance (each channel 0.0-1.0)
            let dr = (bp[0] as f64 - ap[0] as f64) / 255.0;
            let dg = (bp[1] as f64 - ap[1] as f64) / 255.0;
            let db = (bp[2] as f64 - ap[2] as f64) / 255.0;
            let da = (bp[3] as f64 - ap[3] as f64) / 255.0;

            let dist_sq = (dr * dr + dg * dg + db * db + da * da) / 4.0;

            if dist_sq > threshold_sq {
                diff_count += 1;
            }
        }
    }

    Ok(ImageComparison {
        diff_count,
        diff_ratio: diff_count as f64 / total_pixels as f64,
    })
}

/// Generate a diff image highlighting differences in red
#[cfg(feature = "screenshot-diff")]
fn generate_diff_image(
    baseline_bytes: &[u8],
    actual_bytes: &[u8],
    threshold: f64,
) -> Result<Vec<u8>> {
    use image::{GenericImageView, ImageBuffer, Rgba};

    let baseline_img = image::load_from_memory(baseline_bytes).map_err(|e| {
        crate::error::Error::ProtocolError(format!("Failed to decode baseline image: {}", e))
    })?;
    let actual_img = image::load_from_memory(actual_bytes).map_err(|e| {
        crate::error::Error::ProtocolError(format!("Failed to decode actual image: {}", e))
    })?;

    let (bw, bh) = baseline_img.dimensions();
    let (aw, ah) = actual_img.dimensions();
    let width = bw.max(aw);
    let height = bh.max(ah);

    let threshold_sq = threshold * threshold;

    let mut diff_img: ImageBuffer<Rgba<u8>, Vec<u8>> = ImageBuffer::new(width, height);

    for y in 0..height {
        for x in 0..width {
            if x >= bw || y >= bh || x >= aw || y >= ah {
                // Out of bounds for one image — mark as diff
                diff_img.put_pixel(x, y, Rgba([255, 0, 0, 255]));
                continue;
            }

            let bp = baseline_img.get_pixel(x, y);
            let ap = actual_img.get_pixel(x, y);

            let dr = (bp[0] as f64 - ap[0] as f64) / 255.0;
            let dg = (bp[1] as f64 - ap[1] as f64) / 255.0;
            let db = (bp[2] as f64 - ap[2] as f64) / 255.0;
            let da = (bp[3] as f64 - ap[3] as f64) / 255.0;

            let dist_sq = (dr * dr + dg * dg + db * db + da * da) / 4.0;

            if dist_sq > threshold_sq {
                // Different — red highlight
                diff_img.put_pixel(x, y, Rgba([255, 0, 0, 255]));
            } else {
                // Same — semi-transparent grayscale of actual
                let gray = ((ap[0] as u16 + ap[1] as u16 + ap[2] as u16) / 3) as u8;
                diff_img.put_pixel(x, y, Rgba([gray, gray, gray, 100]));
            }
        }
    }

    let mut output = std::io::Cursor::new(Vec::new());
    diff_img
        .write_to(&mut output, image::ImageFormat::Png)
        .map_err(|e| {
            crate::error::Error::ProtocolError(format!("Failed to encode diff image: {}", e))
        })?;

    Ok(output.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_expectation_defaults() {
        // Verify default timeout and poll interval constants
        assert_eq!(DEFAULT_ASSERTION_TIMEOUT, Duration::from_secs(5));
        assert_eq!(DEFAULT_POLL_INTERVAL, Duration::from_millis(100));
    }
}
