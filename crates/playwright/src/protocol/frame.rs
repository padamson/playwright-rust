// Frame protocol object
//
// Represents a frame within a page. Pages have a main frame, and can have child frames (iframes).
// Navigation and DOM operations happen on frames, not directly on pages.

use crate::error::{Error, Result};
use crate::protocol::evaluate_conversion::{parse_evaluate_result, serialize_evaluate_argument};
use crate::protocol::expect_options::{
    ExpectParams, ExpectSubject, FrameExpectOptions, with_expectation,
};
use crate::protocol::page::{GotoOptions, Response, WaitUntil};
use crate::protocol::serialize_argument;
use crate::protocol::timeout_settings::{timeout_or, whole_millis, with_timeout_or};
use crate::server::channel::Channel;
use crate::server::channel_owner::{ChannelOwner, ChannelOwnerImpl, ParentOrConnection};
use crate::server::connection::ConnectionExt;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::any::Any;
use std::sync::{Arc, Mutex};

/// Options for [`Frame::content_with_options`] and
/// [`Page::content_with_options`](crate::protocol::Page::content_with_options).
///
/// See: <https://playwright.dev/docs/api/class-page#page-content>
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContentOptions {
    /// Serialize open shadow roots as declarative shadow DOM
    /// (`<template shadowrootmode="open">`), which plain `content()` leaves
    /// out. Closed shadow roots are never included.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub include_shadow: Option<bool>,
}

impl ContentOptions {
    /// Include open shadow roots as declarative shadow DOM.
    pub fn include_shadow(mut self, include_shadow: bool) -> Self {
        self.include_shadow = Some(include_shadow);
        self
    }
}

/// Frame represents a frame within a page.
///
/// Every page has a main frame, and pages can have additional child frames (iframes).
/// Frame is where navigation, selector queries, and DOM operations actually happen.
///
/// In Playwright's architecture, Page delegates navigation and interaction methods to Frame.
///
/// See: <https://playwright.dev/docs/api/class-frame>
#[derive(Clone)]
pub struct Frame {
    base: ChannelOwnerImpl,
    /// The name attribute of the frame element (empty string for the main frame).
    /// Extracted from the protocol initializer.
    name: Arc<str>,
    /// GUID of the parent frame, if any (None for the main/top-level frame).
    /// Extracted from the protocol initializer.
    parent_frame_guid: Option<Arc<str>>,
    /// The owning Page, set after the Page is created and the frame is adopted.
    ///
    /// This is `None` until `set_page()` is called by the owning Page.
    /// Using `Mutex<Option<...>>` so that `set_page()` can be called on a shared `&Frame`.
    page: Arc<Mutex<Option<crate::protocol::Page>>>,
    /// What the driver has reported of the frame, which `wait_for_url` and
    /// `wait_for_load_state` wait on.
    state: Arc<tokio::sync::watch::Sender<FrameState>>,
}

/// The frame as the driver reports it: its URL, from `navigated`; the
/// lifecycle events of its current document, from `loadStates` in its
/// initializer and `loadstate`; and why it can change no more, which ends
/// every wait on it.
#[derive(Debug, Default)]
struct FrameState {
    url: String,
    reached: std::collections::BTreeSet<String>,
    ended: Option<FrameEnd>,
    /// Set by the page's `frameDetached`. Kept apart from `ended`, whose
    /// first reason stands, so that a frame of a crashed page that is then
    /// detached reports both.
    detached: bool,
}

/// Why a frame will reach no further load state.
#[derive(Debug, Clone, Copy)]
enum FrameEnd {
    Detached,
    PageClosed,
    PageCrashed,
}

impl FrameEnd {
    /// The error a wait for `what` ends with.
    fn error(self, what: &str) -> Error {
        let (target_type, reason) = match self {
            FrameEnd::Detached => ("frame", "the frame was detached"),
            FrameEnd::PageClosed => ("page", "the page was closed"),
            FrameEnd::PageCrashed => ("page", "the page crashed"),
        };
        Error::TargetClosed {
            target_type: target_type.to_string(),
            context: format!("{what} ended because {reason}"),
        }
    }
}

impl Frame {
    /// Creates a new Frame from protocol initialization.
    ///
    /// This is called by the object factory when the server sends a `__create__` message
    /// for a Frame object.
    pub fn new(
        parent: Arc<dyn ChannelOwner>,
        type_name: String,
        guid: Arc<str>,
        initializer: Value,
    ) -> Result<Self> {
        let base = ChannelOwnerImpl::new(
            ParentOrConnection::Parent(parent),
            type_name,
            guid,
            initializer.clone(),
        );

        let url = initializer
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or("about:blank")
            .to_string();

        // Extract the frame's name attribute (empty string for main frame)
        let name: Arc<str> = Arc::from(
            initializer
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or(""),
        );

        // Extract parent frame GUID if present
        let parent_frame_guid: Option<Arc<str>> = initializer
            .get("parentFrame")
            .and_then(|v| v.get("guid"))
            .and_then(|v| v.as_str())
            .map(Arc::from);

        let reached = initializer
            .get("loadStates")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|state| state.as_str().map(str::to_string))
            .collect();

        Ok(Self {
            base,
            name,
            parent_frame_guid,
            page: Arc::new(Mutex::new(None)),
            state: Arc::new(tokio::sync::watch::Sender::new(FrameState {
                url,
                reached,
                ..FrameState::default()
            })),
        })
    }

    /// Sets the owning Page for this frame.
    ///
    /// Called by `Page::main_frame()` after the frame is retrieved from the registry.
    /// This allows `frame.page()` and `frame.locator()` to work.
    pub(crate) fn set_page(&self, page: crate::protocol::Page) {
        if let Ok(mut guard) = self.page.lock() {
            *guard = Some(page);
        }
    }

    /// Returns the owning Page for this frame.
    ///
    /// A frame reached through the frame tree (`child_frames`,
    /// `parent_frame`) or delivered by an event resolves its page on first
    /// use and caches it. `None` means the page is no longer in the object
    /// registry, which is to say it was closed.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-page>
    pub fn page(&self) -> Option<crate::protocol::Page> {
        if let Some(page) = self.page.lock().ok().and_then(|guard| guard.clone()) {
            return Some(page);
        }
        // Only the page wires its own main frame, so a frame reached through
        // the frame tree (`child_frames`, `parent_frame`) or delivered by an
        // event arrives without the back-reference. Find the owning page in
        // the registry instead of making every such accessor remember, and
        // cache it so the walk happens once per frame.
        let page = self.resolve_page()?;
        self.set_page(page.clone());
        Some(page)
    }

    /// The timeout sent for an action given none: the page's default, which
    /// `set_default_timeout` on the page or its context sets.
    pub(crate) fn default_timeout_ms(&self) -> f64 {
        self.page()
            .map_or(crate::DEFAULT_TIMEOUT_MS, |page| page.default_timeout_ms())
    }

    /// The timeout a navigation given none waits for: the page's default
    /// navigation timeout, else its default timeout.
    pub(crate) fn default_navigation_timeout_ms(&self) -> f64 {
        self.page().map_or(crate::DEFAULT_TIMEOUT_MS, |page| {
            page.default_navigation_timeout_ms()
        })
    }

    /// The page that owns this frame's tree: walk up to the root frame, then
    /// find the page whose main frame it is.
    fn resolve_page(&self) -> Option<crate::protocol::Page> {
        let root_guid = self.root().guid().to_string();

        self.base
            .connection()
            .all_objects_sync()
            .into_iter()
            .filter(|object| object.type_name() == "Page")
            .find(|object| {
                object.initializer()["mainFrame"]["guid"].as_str() == Some(root_guid.as_str())
            })?
            .as_any()
            .downcast_ref::<crate::protocol::Page>()
            .cloned()
    }

    /// Returns the `name` attribute value of the frame element used to create this frame.
    ///
    /// For the main (top-level) frame this is always an empty string.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-name>
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the parent `Frame`, or `None` if this is the top-level (main) frame.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-parent-frame>
    pub fn parent_frame(&self) -> Option<crate::protocol::Frame> {
        // Read straight from the registry snapshot, as `child_frames` does.
        // The parent is already there: a frame's initializer names it, so it
        // was created first. The previous `block_in_place` + `block_on`
        // resolution panicked outright on a current-thread runtime, which is
        // what `#[tokio::test]` gives you by default.
        self.frame_by_guid(self.parent_frame_guid.as_deref()?)
    }

    /// The registered `Frame` with this guid, from the registry snapshot.
    pub(crate) fn frame_by_guid(&self, guid: &str) -> Option<crate::protocol::Frame> {
        self.base
            .connection()
            .all_objects_sync()
            .into_iter()
            .find(|object| object.type_name() == "Frame" && object.guid() == guid)?
            .as_any()
            .downcast_ref::<crate::protocol::Frame>()
            .cloned()
    }

    /// Returns `true` if the frame has been detached from its page.
    ///
    /// A frame becomes detached when the corresponding `<iframe>` element is removed
    /// from the DOM or when the owning page is closed.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-is-detached>
    pub fn is_detached(&self) -> bool {
        self.state.borrow().detached
    }

    /// Returns all child frames embedded in this frame.
    ///
    /// Child frames are created by `<iframe>` elements within this frame.
    /// For the main frame this may include multiple iframes.
    ///
    /// # Implementation Note
    ///
    /// This iterates all objects in the connection registry to find `Frame` objects
    /// whose `parentFrame` initializer field matches this frame's GUID. This matches
    /// the relationship Playwright establishes when creating child frames.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-child-frames>
    pub fn child_frames(&self) -> Vec<crate::protocol::Frame> {
        let my_guid = self.guid().to_string();
        let conn = self.base.connection();

        // Use the synchronous registry snapshot — no async needed since the
        // underlying storage is a parking_lot::Mutex (sync-safe to lock).
        conn.all_objects_sync()
            .into_iter()
            .filter_map(|obj| {
                // Only consider Frame-typed objects
                if obj.type_name() != "Frame" {
                    return None;
                }
                // Check the initializer's parentFrame.guid field
                let parent_guid = obj
                    .initializer()
                    .get("parentFrame")
                    .and_then(|v| v.get("guid"))
                    .and_then(|v| v.as_str())?;

                if parent_guid == my_guid {
                    obj.as_any()
                        .downcast_ref::<crate::protocol::Frame>()
                        .cloned()
                } else {
                    None
                }
            })
            .collect()
    }

    /// Evaluates a JavaScript expression and returns a handle to the result.
    ///
    /// Unlike [`evaluate`](Frame::evaluate) which serializes the return value to JSON,
    /// `evaluate_handle` returns a handle to the in-browser object. This is useful when
    /// the return value is a non-serializable DOM element or complex JS object.
    /// A handle to a DOM element converts with
    /// [`JSHandle::as_element`](crate::protocol::JSHandle::as_element).
    ///
    /// # Arguments
    ///
    /// * `expression` - JavaScript expression to evaluate in the frame context
    /// * `arg` - Any `Serialize` value, passed to the function as its
    ///   argument: `()` for none, a tuple for several (it arrives as an
    ///   array).
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use playwright_rs::protocol::Playwright;
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let playwright = Playwright::launch().await?;
    /// let browser = playwright.chromium().launch().await?;
    /// let page = browser.new_page().await?;
    /// page.goto("https://example.com", None).await?;
    /// let frame = page.main_frame().await?;
    ///
    /// let body = frame
    ///     .evaluate_handle("document.body", ())
    ///     .await?
    ///     .as_element()
    ///     .expect("document.body is an element");
    /// let screenshot = body.screenshot(None).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - The JavaScript expression throws an error
    /// - `arg` does not serialize (`Error::InvalidArgument`)
    /// - The result handle GUID cannot be found in the registry
    /// - Communication with the browser fails
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-evaluate-handle>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn evaluate_handle(
        &self,
        expression: &str,
        arg: impl Serialize,
    ) -> Result<Arc<crate::protocol::JSHandle>> {
        crate::protocol::JSHandle::evaluate_expression_handle(&self.base, expression, arg).await
    }

    /// Evaluates a JavaScript expression and returns a [`JSHandle`](crate::protocol::JSHandle) to the result.
    ///
    /// # Errors
    ///
    /// The same as [`evaluate_handle`](Self::evaluate_handle).
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-evaluate-handle>
    #[deprecated(
        since = "0.22.0",
        note = "use `evaluate_handle(expression, ())`, which returns the same `Arc<JSHandle>`"
    )]
    pub async fn evaluate_handle_js(
        &self,
        expression: &str,
    ) -> Result<std::sync::Arc<crate::protocol::JSHandle>> {
        self.evaluate_handle(expression, ()).await
    }

    /// Shared engine for the `wait_for_function` family.
    ///
    /// `selector` binds the matched element as the expression's first
    /// argument (locator form); `None` waits on page-global state. The
    /// protocol omits the result handle when a selector is supplied, hence
    /// the `Option` — only the selector-less form is expected to carry one.
    ///
    /// No `isFunction` is sent: absent, the driver auto-detects a function
    /// expression; any client-side guess misreads bare arrows like
    /// `el => ...`, which then evaluate to a truthy function object and
    /// resolve the wait immediately.
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub(crate) async fn wait_for_function_internal(
        &self,
        expression: &str,
        selector: Option<&str>,
        options: impl Into<Option<crate::protocol::WaitForFunctionOptions>>,
    ) -> Result<Option<std::sync::Arc<crate::protocol::JSHandle>>> {
        let options = options.into().unwrap_or_default();

        // Always send a timeout: the driver treats an absent one as "no
        // deadline at all", not as its own default. An unset option falls
        // back to the page's configured default, like every other wait.
        let timeout = timeout_or(options.timeout, || self.default_timeout_ms());

        let mut params = serde_json::json!({
            "expression": expression,
            "arg": {"value": {"v": "undefined"}, "handles": []},
            "timeout": timeout,
        });
        if let Some(interval) = options.polling_interval {
            params["pollingInterval"] = serde_json::json!(interval);
        }
        if let Some(selector) = selector {
            params["selector"] = serde_json::json!(selector);
            params["strict"] = serde_json::json!(true);
        }

        #[derive(Deserialize)]
        struct HandleRef {
            guid: String,
        }
        #[derive(Deserialize)]
        struct WaitForFunctionResponse {
            handle: Option<HandleRef>,
        }

        let response: WaitForFunctionResponse =
            self.channel().send("waitForFunction", params).await?;

        let Some(handle_ref) = response.handle else {
            return Ok(None);
        };

        let handle =
            crate::protocol::JSHandle::wait_for(&self.base.connection(), &handle_ref.guid).await?;
        Ok(Some(std::sync::Arc::new(handle)))
    }

    /// Waits until `expression` returns a truthy value, then resolves to its
    /// result as a [`JSHandle`](crate::protocol::JSHandle).
    ///
    /// # Errors
    ///
    /// Returns an error if the expression does not become truthy within the
    /// timeout (default: the page's, which is 30 s unless set). The timeout
    /// is enforced by the driver, so it surfaces as a protocol error carrying
    /// the driver's "Timeout ...ms exceeded" message.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-wait-for-function>
    pub async fn wait_for_function(
        &self,
        expression: &str,
        options: impl Into<Option<crate::protocol::WaitForFunctionOptions>>,
    ) -> Result<std::sync::Arc<crate::protocol::JSHandle>> {
        self.wait_for_function_internal(expression, None, options)
            .await?
            .ok_or_else(|| {
                crate::error::Error::ProtocolError(
                    "waitForFunction returned no handle for a selector-less wait".to_string(),
                )
            })
    }

    /// Evaluates `expression` with a registered binding bound as its
    /// argument, in the wire form of a function value.
    ///
    /// The page-side deserializer turns `{fn}` into a caller that routes
    /// through the bindings controller back to the client. Owned by Frame so
    /// the send/parse pipeline stays in one place with the other evaluate
    /// variants.
    pub(crate) async fn evaluate_with_fn_arg<R: serde::de::DeserializeOwned>(
        &self,
        expression: &str,
        binding_name: &str,
    ) -> Result<R> {
        let params = serde_json::json!({
            "expression": expression,
            "arg": { "value": { "fn": binding_name }, "handles": [] },
        });

        #[derive(Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        let result: EvaluateResult = self.channel().send("evaluateExpression", params).await?;
        parse_evaluate_result(&result.value)
    }

    /// Creates a [`Locator`](crate::protocol::Locator) scoped to this frame.
    ///
    /// The locator is lazy — it does not query the DOM until an action is performed on it.
    ///
    /// # Arguments
    ///
    /// * `selector` - A CSS selector or other Playwright selector strategy
    ///
    /// # Panics
    ///
    /// Panics only if the frame's page cannot be resolved, which means the
    /// page was closed and its objects disposed.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-locator>
    pub fn locator(&self, selector: impl Into<String>) -> crate::protocol::Locator {
        let page = self
            .page()
            .expect("Frame::locator(): the frame's page is gone (was it closed?)");
        crate::protocol::Locator::new(Arc::new(self.clone()), selector.into(), page)
    }

    /// Creates a [`FrameLocator`](crate::protocol::FrameLocator) for an
    /// iframe inside this frame.
    ///
    /// Pass `None` to search every frame in this frame's subtree instead of
    /// naming the iframe.
    ///
    /// # Panics
    ///
    /// Panics only if the frame's page is gone, like
    /// [`locator`](Self::locator).
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-frame-locator>
    pub fn frame_locator<'a>(
        &self,
        selector: impl Into<Option<&'a str>>,
    ) -> crate::protocol::FrameLocator {
        let page = self
            .page()
            .expect("Frame::frame_locator(): the frame's page is gone (was it closed?)");
        let frame = Arc::new(self.clone());
        match selector.into() {
            Some(selector) => crate::protocol::FrameLocator::new(frame, selector.to_string(), page),
            None => crate::protocol::FrameLocator::any_frame(frame, page),
        }
    }

    /// Returns a locator that matches elements containing the given text.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-text>
    pub fn get_by_text(&self, text: &str, exact: bool) -> crate::protocol::Locator {
        self.locator(crate::protocol::locator::get_by_text_selector(text, exact))
    }

    /// Returns a locator that matches elements by their associated label text.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-label>
    pub fn get_by_label(&self, text: &str, exact: bool) -> crate::protocol::Locator {
        self.locator(crate::protocol::locator::get_by_label_selector(text, exact))
    }

    /// Returns a locator that matches elements by their placeholder text.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-placeholder>
    pub fn get_by_placeholder(&self, text: &str, exact: bool) -> crate::protocol::Locator {
        self.locator(crate::protocol::locator::get_by_placeholder_selector(
            text, exact,
        ))
    }

    /// Returns a locator that matches elements by their alt text.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-alt-text>
    pub fn get_by_alt_text(&self, text: &str, exact: bool) -> crate::protocol::Locator {
        self.locator(crate::protocol::locator::get_by_alt_text_selector(
            text, exact,
        ))
    }

    /// Returns a locator that matches elements by their title attribute.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-title>
    pub fn get_by_title(&self, text: &str, exact: bool) -> crate::protocol::Locator {
        self.locator(crate::protocol::locator::get_by_title_selector(text, exact))
    }

    /// Returns a locator that matches elements by their test ID attribute.
    ///
    /// By default, uses the `data-testid` attribute. Call
    /// `playwright.selectors().set_test_id_attribute()` to change the attribute name.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-test-id>
    pub fn get_by_test_id(&self, test_id: &str) -> crate::protocol::Locator {
        use crate::server::channel_owner::ChannelOwner;
        let attr = self.connection().selectors().test_id_attribute();
        self.locator(crate::protocol::locator::get_by_test_id_selector_with_attr(
            test_id, &attr,
        ))
    }

    /// Returns a locator that matches elements by their ARIA role.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-get-by-role>
    pub fn get_by_role(
        &self,
        role: crate::protocol::locator::AriaRole,
        options: Option<crate::protocol::locator::GetByRoleOptions>,
    ) -> crate::protocol::Locator {
        self.locator(crate::protocol::locator::get_by_role_selector(
            role, options,
        ))
    }

    /// Returns the channel for sending protocol messages
    fn channel(&self) -> &Channel {
        self.base.channel()
    }

    /// Returns the current URL of the frame.
    ///
    /// This returns the last committed URL. Initially, frames are at "about:blank".
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-url>
    pub fn url(&self) -> String {
        self.state.borrow().url.clone()
    }

    /// Navigates the frame to the specified URL.
    ///
    /// This is the actual protocol method for navigation. Page.goto() delegates to this.
    ///
    /// Returns `None` when navigating to URLs that don't produce responses (e.g., data URLs,
    /// about:blank). This matches Playwright's behavior across all language bindings.
    ///
    /// # Arguments
    ///
    /// * `url` - The URL to navigate to
    /// * `options` - Optional navigation options (timeout, wait_until)
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-goto>
    #[tracing::instrument(level = "info", skip_all, fields(guid = %self.guid(), url = %url, status = tracing::field::Empty))]
    pub async fn goto(
        &self,
        url: &str,
        options: impl Into<Option<GotoOptions>>,
    ) -> Result<Option<Response>> {
        let options = options.into();
        // Build params manually using json! macro
        let mut params = serde_json::json!({
            "url": url,
        });

        // Add optional parameters
        if let Some(opts) = options {
            if let Some(timeout) = opts.timeout {
                params["timeout"] = serde_json::json!(timeout.as_millis() as u64);
            } else {
                // Default timeout required in Playwright 1.56.1+
                params["timeout"] = serde_json::json!(crate::DEFAULT_TIMEOUT_MS);
            }
            if let Some(wait_until) = opts.wait_until {
                params["waitUntil"] = serde_json::json!(wait_until.as_str());
            }
        } else {
            // No options provided, set default timeout (required in Playwright 1.56.1+)
            params["timeout"] = serde_json::json!(crate::DEFAULT_TIMEOUT_MS);
        }

        // Send goto RPC to Frame
        // The server returns { "response": { "guid": "..." } } or null
        #[derive(Deserialize)]
        struct GotoResponse {
            response: Option<ResponseReference>,
        }

        #[derive(Deserialize)]
        struct ResponseReference {
            #[serde(deserialize_with = "crate::server::connection::deserialize_arc_str")]
            guid: Arc<str>,
        }

        let goto_result: GotoResponse = self.channel().send("goto", params).await?;

        // If navigation returned a response, get the Response object from the connection
        if let Some(response_ref) = goto_result.response {
            // The Response's __create__ may arrive just after the response.
            let response_arc = self
                .connection()
                .wait_for_object(&response_ref.guid)
                .await?;

            // Extract Response data from the initializer, and store the Arc for RPC calls
            // (body(), rawHeaders(), headerValue()) that need to contact the server.
            let initializer = response_arc.initializer();

            // Extract response data from initializer
            let status = initializer["status"].as_u64().ok_or_else(|| {
                crate::error::Error::ProtocolError("Response missing status".to_string())
            })? as u16;

            // Convert headers from array format to HashMap
            let headers = initializer["headers"]
                .as_array()
                .ok_or_else(|| {
                    crate::error::Error::ProtocolError("Response missing headers".to_string())
                })?
                .iter()
                .filter_map(|h| {
                    let name = h["name"].as_str()?;
                    let value = h["value"].as_str()?;
                    Some((name.to_string(), value.to_string()))
                })
                .collect();

            tracing::Span::current().record("status", status);
            Ok(Some(Response::new(
                initializer["url"]
                    .as_str()
                    .ok_or_else(|| {
                        crate::error::Error::ProtocolError("Response missing url".to_string())
                    })?
                    .to_string(),
                status,
                initializer["statusText"].as_str().unwrap_or("").to_string(),
                headers,
                Some(response_arc),
            )))
        } else {
            // Navigation returned null (e.g., data URLs, about:blank)
            // This is a valid result, not an error
            Ok(None)
        }
    }

    /// Returns the frame's title.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-title>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn title(&self) -> Result<String> {
        #[derive(Deserialize)]
        struct TitleResponse {
            value: String,
        }

        let response: TitleResponse = self.channel().send("title", serde_json::json!({})).await?;
        Ok(response.value)
    }

    /// The tools this frame's page registers through the experimental WebMCP
    /// browser API. See [`WebMCP`](crate::protocol::WebMCP) for the launch
    /// flags it needs.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-webmcp>
    pub fn webmcp(&self) -> crate::protocol::WebMCP {
        crate::protocol::WebMCP::new(self.clone())
    }

    /// Returns the full HTML content of the frame, including the DOCTYPE.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-content>
    pub async fn content(&self) -> Result<String> {
        self.content_with_options(ContentOptions::default()).await
    }

    /// Returns the full HTML content of the frame, as [`content`](Self::content)
    /// does, with options such as including shadow roots.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-content>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn content_with_options(&self, options: ContentOptions) -> Result<String> {
        #[derive(Deserialize)]
        struct ContentResponse {
            value: String,
        }

        let response: ContentResponse = self.channel().send("content", options).await?;
        Ok(response.value)
    }

    /// Sets the content of the frame.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-set-content>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn set_content(
        &self,
        html: &str,
        options: impl Into<Option<GotoOptions>>,
    ) -> Result<()> {
        let options = options.into();
        let mut params = serde_json::json!({
            "html": html,
        });

        if let Some(opts) = options {
            if let Some(timeout) = opts.timeout {
                params["timeout"] = serde_json::json!(timeout.as_millis() as u64);
            } else {
                params["timeout"] = serde_json::json!(crate::DEFAULT_TIMEOUT_MS);
            }
            if let Some(wait_until) = opts.wait_until {
                params["waitUntil"] = serde_json::json!(wait_until.as_str());
            }
        } else {
            params["timeout"] = serde_json::json!(crate::DEFAULT_TIMEOUT_MS);
        }

        self.channel().send_no_result("setContent", params).await
    }

    /// Waits for the frame to reach `state`, `load` if none is given, and
    /// returns at once if it already has. The timeout is the page's default
    /// navigation timeout, where `0` means none.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Timeout`] if the state is not reached in time, and
    /// [`Error::TargetClosed`] if the frame is detached or its page closes
    /// first.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-wait-for-load-state>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn wait_for_load_state(&self, state: Option<WaitUntil>) -> Result<()> {
        let state = state.unwrap_or(WaitUntil::Load);
        let timeout = whole_millis(self.default_navigation_timeout_ms());
        if self
            .reach_load_state(state, deadline(timeout), "wait_for_load_state")
            .await?
        {
            Ok(())
        } else {
            Err(Error::Timeout(format!(
                "wait_for_load_state({}) timed out after {}ms",
                state.as_str(),
                timeout.as_millis()
            )))
        }
    }

    /// Whether the frame reaches `state` before `deadline`, waiting on the
    /// load states the driver reports, as Playwright's clients do.
    async fn reach_load_state(
        &self,
        state: WaitUntil,
        deadline: Option<tokio::time::Instant>,
        caller: &str,
    ) -> Result<bool> {
        let wanted = state.as_str();
        let mut states = self.state.subscribe();
        let settled = async {
            states
                .wait_for(|s| s.ended.is_some() || s.reached.contains(wanted))
                .await
                .map(|s| s.ended.filter(|_| !s.reached.contains(wanted)))
        };
        match until(deadline, settled).await {
            None => Ok(false),
            Some(Ok(None)) => Ok(true),
            Some(Ok(Some(end))) => Err(end.error(&format!("{caller}({wanted})"))),
            // The frame holds the sender, so the channel outlives the frame.
            Some(Err(_)) => Err(FrameEnd::PageClosed.error(&format!("{caller}({wanted})"))),
        }
    }

    /// Marks the frame detached, ending every wait on it. The driver says so
    /// with the page's `frameDetached` event; a frame has no event of its own.
    pub(crate) fn mark_detached(&self) {
        self.state.send_modify(|state| {
            state.detached = true;
            state.ended.get_or_insert(FrameEnd::Detached);
        });
    }

    /// Ends every wait on the frame because its page crashed.
    pub(crate) fn mark_page_crashed(&self) {
        self.end(FrameEnd::PageCrashed);
    }

    /// Records why the frame can change no more. The first reason stands: a
    /// detached frame is disposed later, and is still detached.
    fn end(&self, why: FrameEnd) {
        self.state.send_modify(|state| {
            state.ended.get_or_insert(why);
        });
    }

    /// The top frame of this frame's tree, the page's main frame.
    fn root(&self) -> Frame {
        let mut root = self.clone();
        while let Some(parent) = root.parent_frame() {
            root = parent;
        }
        root
    }

    /// Waits for the frame to navigate to a URL matching the given glob pattern,
    /// then for the load state in `options.wait_until`, `load` if none is given.
    /// The timeout, unless `options` gives one, is the page's default
    /// navigation timeout.
    ///
    /// The pattern is matched as Playwright matches it: resolved against the
    /// context's `base_url` first, so `"/done"` names a page on the base URL's
    /// origin, and normalized as a URL, so `"http://localhost:3000"` matches
    /// `http://localhost:3000/`. Every string is a glob: `*` and `**` are
    /// wildcards, `{a,b}` is alternation, and `\` makes the next character
    /// literal, so a URL that contains `{`, `}` or `\` needs them escaped.
    ///
    /// # Errors
    ///
    /// Returns [`Error::InvalidArgument`]
    /// at once for a malformed pattern (an unmatched or nested brace), and
    /// [`Error::Timeout`] if no matching URL, or
    /// its load state, is reached in time.
    ///
    /// The protocol has no `waitForURL`, so this runs in the client, as in
    /// Playwright's other clients: it watches the URL the frame's `navigated`
    /// events report, then waits on the load states the driver reports.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-wait-for-url>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid(), url = %url))]
    pub async fn wait_for_url(
        &self,
        url: &str,
        options: impl Into<Option<GotoOptions>>,
    ) -> Result<()> {
        let options = options.into();
        let timeout = options
            .as_ref()
            .and_then(|o| o.timeout)
            .unwrap_or_else(|| whole_millis(self.default_navigation_timeout_ms()));
        let deadline = deadline(timeout);
        let wait_until = options
            .as_ref()
            .and_then(|o| o.wait_until)
            .unwrap_or(WaitUntil::Load);

        // Playwright reads every string as a glob; regex patterns are not
        // supported here. Compiled once, since it is tried on every URL the
        // frame reports. The driver throws on a malformed glob, so this
        // refuses one rather than waiting out the timeout.
        let base_url = self
            .page()
            .and_then(|page| page.context().ok()?.base_url().map(str::to_string));
        let Some(matcher) = crate::protocol::glob::GlobMatcher::for_url(base_url.as_deref(), url)
        else {
            return Err(crate::error::Error::InvalidArgument(format!(
                "wait_for_url: invalid glob pattern \"{url}\""
            )));
        };

        let timed_out = || {
            Error::Timeout(format!(
                "wait_for_url({url}) timed out after {}ms, current URL: {}",
                timeout.as_millis(),
                self.url()
            ))
        };

        let mut state = self.state.subscribe();
        let matched = async {
            state
                .wait_for(|s| s.ended.is_some() || matcher.matches(&s.url))
                .await
                .map(|s| s.ended.filter(|_| !matcher.matches(&s.url)))
        };
        match until(deadline, matched).await {
            None => return Err(timed_out()),
            Some(Ok(None)) => {}
            Some(Ok(Some(end))) => return Err(end.error(&format!("wait_for_url({url})"))),
            Some(Err(_)) => return Err(FrameEnd::PageClosed.error(&format!("wait_for_url({url})"))),
        }
        match self
            .reach_load_state(wait_until, deadline, "wait_for_url")
            .await?
        {
            true => Ok(()),
            false => Err(timed_out()),
        }
    }

    /// Returns the first element matching the selector, or None if not found.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-query-selector>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn query_selector(
        &self,
        selector: &str,
    ) -> Result<Option<Arc<crate::protocol::ElementHandle>>> {
        let response: serde_json::Value = self
            .channel()
            .send(
                "querySelector",
                serde_json::json!({
                    "selector": selector
                }),
            )
            .await?;

        // Check if response is empty (no element found)
        if response.as_object().map(|o| o.is_empty()).unwrap_or(true) {
            return Ok(None);
        }

        // Try different possible field names
        let element_value = if let Some(elem) = response.get("element") {
            elem
        } else if let Some(elem) = response.get("handle") {
            elem
        } else {
            // Maybe the response IS the guid object itself
            &response
        };

        if element_value.is_null() {
            return Ok(None);
        }

        self.element_handle_from(element_value).await.map(Some)
    }

    /// The `ElementHandle` a driver response names as `{ guid: "elementHandle@123" }`,
    /// from the connection's object registry.
    async fn element_handle_from(
        &self,
        element: &serde_json::Value,
    ) -> Result<Arc<crate::protocol::ElementHandle>> {
        let guid = element["guid"].as_str().ok_or_else(|| {
            crate::error::Error::ProtocolError("Element GUID missing".to_string())
        })?;
        let handle: crate::protocol::ElementHandle = self
            .base
            .connection()
            .get_typed::<crate::protocol::ElementHandle>(guid)
            .await?;
        Ok(Arc::new(handle))
    }

    /// Returns all elements matching the selector.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-query-selector-all>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn query_selector_all(
        &self,
        selector: &str,
    ) -> Result<Vec<Arc<crate::protocol::ElementHandle>>> {
        #[derive(Deserialize)]
        struct QueryAllResponse {
            elements: Vec<serde_json::Value>,
        }

        let response: QueryAllResponse = self
            .channel()
            .send(
                "querySelectorAll",
                serde_json::json!({
                    "selector": selector
                }),
            )
            .await?;

        // Convert GUID responses to ElementHandle objects
        let connection = self.base.connection();
        let mut handles = Vec::new();

        for element_value in response.elements {
            let guid = element_value["guid"].as_str().ok_or_else(|| {
                crate::error::Error::ProtocolError("Element GUID missing".to_string())
            })?;

            let handle: crate::protocol::ElementHandle = connection
                .get_typed::<crate::protocol::ElementHandle>(guid)
                .await?;

            handles.push(Arc::new(handle));
        }

        Ok(handles)
    }

    // Locator delegate methods
    // These are called by Locator to perform actual queries

    /// Returns the number of elements matching the selector.
    pub(crate) async fn locator_count(&self, selector: &str) -> Result<usize> {
        #[derive(Deserialize)]
        struct QueryCountResponse {
            value: usize,
        }

        let response: QueryCountResponse = self
            .channel()
            .send("queryCount", serde_json::json!({ "selector": selector }))
            .await?;

        Ok(response.value)
    }

    /// Returns the text content of the element.
    pub(crate) async fn locator_text_content(&self, selector: &str) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct TextContentResponse {
            value: Option<String>,
        }

        let response: TextContentResponse = self
            .channel()
            .send(
                "textContent",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns the inner text of the element.
    pub(crate) async fn locator_inner_text(&self, selector: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct InnerTextResponse {
            value: String,
        }

        let response: InnerTextResponse = self
            .channel()
            .send(
                "innerText",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns the inner HTML of the element.
    pub(crate) async fn locator_inner_html(&self, selector: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct InnerHTMLResponse {
            value: String,
        }

        let response: InnerHTMLResponse = self
            .channel()
            .send(
                "innerHTML",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns the value of the specified attribute.
    pub(crate) async fn locator_get_attribute(
        &self,
        selector: &str,
        name: &str,
    ) -> Result<Option<String>> {
        #[derive(Deserialize)]
        struct GetAttributeResponse {
            value: Option<String>,
        }

        let response: GetAttributeResponse = self
            .channel()
            .send(
                "getAttribute",
                serde_json::json!({
                    "selector": selector,
                    "name": name,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the element is visible.
    pub(crate) async fn locator_is_visible(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct IsVisibleResponse {
            value: bool,
        }

        let response: IsVisibleResponse = self
            .channel()
            .send(
                "isVisible",
                serde_json::json!({
                    "selector": selector,
                    "strict": true
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the element is enabled.
    pub(crate) async fn locator_is_enabled(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct IsEnabledResponse {
            value: bool,
        }

        let response: IsEnabledResponse = self
            .channel()
            .send(
                "isEnabled",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the checkbox or radio button is checked.
    pub(crate) async fn locator_is_checked(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct IsCheckedResponse {
            value: bool,
        }

        let response: IsCheckedResponse = self
            .channel()
            .send(
                "isChecked",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the element is editable.
    pub(crate) async fn locator_is_editable(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct IsEditableResponse {
            value: bool,
        }

        let response: IsEditableResponse = self
            .channel()
            .send(
                "isEditable",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the element is hidden.
    pub(crate) async fn locator_is_hidden(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct IsHiddenResponse {
            value: bool,
        }

        let response: IsHiddenResponse = self
            .channel()
            .send(
                "isHidden",
                serde_json::json!({
                    "selector": selector,
                    "strict": true
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the element is disabled.
    pub(crate) async fn locator_is_disabled(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct IsDisabledResponse {
            value: bool,
        }

        let response: IsDisabledResponse = self
            .channel()
            .send(
                "isDisabled",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await?;

        Ok(response.value)
    }

    /// Returns whether the element is focused (currently has focus).
    ///
    /// This implementation checks if the element is the activeElement in the DOM
    /// using JavaScript evaluation, since Playwright doesn't expose isFocused() at
    /// the protocol level.
    pub(crate) async fn locator_is_focused(&self, selector: &str) -> Result<bool> {
        #[derive(Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        // `evalOnSelectorAll` resolves the selector on the server, so every
        // Playwright selector works (`internal:role=…`, `>> nth=1`, text
        // selectors), not only plain CSS. Not `evalOnSelector`: that throws when
        // nothing matches, and a missing element is simply not focused, which
        // lets `to_be_focused` keep retrying until it appears. The first match
        // is the one checked, as before.
        let params = serde_json::json!({
            "selector": selector,
            "expression": "ee => ee.length > 0 && ee[0] === document.activeElement",
            "isFunction": true,
            "arg": {
                "value": {"v": "null"},
                "handles": []
            }
        });

        let result: EvaluateResult = self.channel().send("evalOnSelectorAll", params).await?;

        // Playwright protocol returns booleans as {"b": true} or {"b": false}
        if let serde_json::Value::Object(map) = &result.value
            && let Some(b) = map.get("b").and_then(|v| v.as_bool())
        {
            return Ok(b);
        }

        // Fallback: check if the string representation is "true"
        Ok(result.value.to_string().to_lowercase().contains("true"))
    }

    // Action delegate methods

    /// Clicks the element matching the selector.
    pub(crate) async fn locator_click(
        &self,
        selector: &str,
        options: Option<crate::protocol::ClickOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel()
            .send_no_result("click", params)
            .await
            .map_err(|e| match e {
                Error::Timeout(msg) => {
                    Error::Timeout(format!("{} (selector: '{}')", msg, selector))
                }
                other => other,
            })
    }

    /// Double clicks the element matching the selector.
    pub(crate) async fn locator_dblclick(
        &self,
        selector: &str,
        options: Option<crate::protocol::ClickOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("dblclick", params).await
    }

    /// Fills the element with text.
    pub(crate) async fn locator_fill(
        &self,
        selector: &str,
        text: &str,
        options: Option<crate::protocol::FillOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "value": text,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("fill", params).await
    }

    /// Clears the element's value.
    pub(crate) async fn locator_clear(
        &self,
        selector: &str,
        options: Option<crate::protocol::FillOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "value": "",
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("fill", params).await
    }

    /// Presses a key on the element.
    pub(crate) async fn locator_press(
        &self,
        selector: &str,
        key: &str,
        options: Option<crate::protocol::PressOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "key": key,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("press", params).await
    }

    /// Sets focus on the element matching the selector.
    pub(crate) async fn locator_focus(&self, selector: &str) -> Result<()> {
        self.channel()
            .send_no_result(
                "focus",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await
    }

    /// Removes focus from the element matching the selector.
    pub(crate) async fn locator_blur(&self, selector: &str) -> Result<()> {
        self.channel()
            .send_no_result(
                "blur",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()
                }),
            )
            .await
    }

    /// Types text into the element character by character.
    ///
    /// Uses the Playwright protocol `"type"` message (the legacy name for pressSequentially).
    pub(crate) async fn locator_press_sequentially(
        &self,
        selector: &str,
        text: &str,
        options: Option<crate::protocol::PressSequentiallyOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "text": text,
            "strict": true,
            "timeout": self.default_timeout_ms()
        });
        if let Some(delay) = options.and_then(|o| o.delay) {
            params["delay"] = serde_json::json!(delay);
        }

        self.channel().send_no_result("type", params).await
    }

    /// Returns the inner text of all elements matching the selector.
    pub(crate) async fn locator_all_inner_texts(&self, selector: &str) -> Result<Vec<String>> {
        #[derive(serde::Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        // The Playwright protocol's evalOnSelectorAll requires an `arg` field.
        // We pass a null argument since our expression doesn't use one.
        let params = serde_json::json!({
            "selector": selector,
            "expression": "ee => ee.map(e => e.innerText)",
            "isFunction": true,
            "arg": {
                "value": {"v": "null"},
                "handles": []
            }
        });

        let result: EvaluateResult = self.channel().send("evalOnSelectorAll", params).await?;

        Self::parse_string_array(result.value)
    }

    /// Returns the text content of all elements matching the selector.
    pub(crate) async fn locator_all_text_contents(&self, selector: &str) -> Result<Vec<String>> {
        #[derive(serde::Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        // The Playwright protocol's evalOnSelectorAll requires an `arg` field.
        // We pass a null argument since our expression doesn't use one.
        let params = serde_json::json!({
            "selector": selector,
            "expression": "ee => ee.map(e => e.textContent || '')",
            "isFunction": true,
            "arg": {
                "value": {"v": "null"},
                "handles": []
            }
        });

        let result: EvaluateResult = self.channel().send("evalOnSelectorAll", params).await?;

        Self::parse_string_array(result.value)
    }

    /// Performs a touch-tap on the element matching the selector.
    ///
    /// Sends touch events rather than mouse events. Requires the browser context to be
    /// created with `has_touch: true`.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-tap>
    pub(crate) async fn locator_tap(
        &self,
        selector: &str,
        options: Option<crate::protocol::TapOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("tap", params).await
    }

    /// Drags the source element onto the target element.
    ///
    /// Both selectors must resolve to elements in this frame.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-drag-to>
    pub(crate) async fn locator_drag_to(
        &self,
        source_selector: &str,
        target_selector: &str,
        options: Option<crate::protocol::DragToOptions>,
    ) -> Result<()> {
        let options = with_timeout_or(options, || self.default_timeout_ms());
        let mut params = serde_json::json!({
            "source": source_selector,
            "target": target_selector,
            "strict": true
        });
        if let Some(obj) = params.as_object_mut()
            && let serde_json::Value::Object(opts) = options.to_json()
        {
            obj.extend(opts);
        }

        self.channel().send_no_result("dragAndDrop", params).await
    }

    /// Drops files and/or data onto the element matched by `selector`.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-drop>
    pub(crate) async fn locator_drop(
        &self,
        selector: &str,
        options: crate::protocol::DropOptions,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true,
        });

        let opts_json = options.to_json();
        if let Some(obj) = params.as_object_mut()
            && let Some(opts_obj) = opts_json.as_object()
        {
            obj.extend(opts_obj.clone());
        }

        self.channel().send_no_result("drop", params).await
    }

    /// Waits for the element to satisfy a state condition.
    ///
    /// Uses Playwright's `waitForSelector` RPC. The element state defaults to `visible`
    /// if not specified.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-wait-for>
    pub(crate) async fn locator_wait_for(
        &self,
        selector: &str,
        options: Option<crate::protocol::WaitForOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            // Default: wait for visible with default timeout
            params["state"] = serde_json::json!("visible");
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        // waitForSelector returns an ElementHandle or null — we discard the return value
        let _: serde_json::Value = self.channel().send("waitForSelector", params).await?;
        Ok(())
    }

    /// Waits up to `timeout` for the one element `selector` matches to be
    /// attached, and returns its handle: what a locator does before an action
    /// it carries out on an element handle, so the element need not exist
    /// yet when the action is called. The caller owns the handle and should
    /// dispose of it.
    pub(crate) async fn locator_wait_for_element(
        &self,
        selector: &str,
        timeout: f64,
    ) -> Result<Arc<crate::protocol::ElementHandle>> {
        let response: serde_json::Value = self
            .channel()
            .send(
                "waitForSelector",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "state": "attached",
                    "timeout": timeout,
                }),
            )
            .await?;
        let element = response.get("element").ok_or_else(|| {
            crate::error::Error::ProtocolError("waitForSelector returned no element".to_string())
        })?;
        self.element_handle_from(element).await
    }

    /// Evaluates a JavaScript expression in the scope of the element matching the selector.
    ///
    /// The element is passed as the first argument to the expression. This is equivalent
    /// to Playwright's `evalOnSelector` protocol call with `strict: true`.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-evaluate>
    pub(crate) async fn locator_evaluate<R: serde::de::DeserializeOwned>(
        &self,
        selector: &str,
        expression: &str,
        arg: impl serde::Serialize,
    ) -> Result<R> {
        let params = serde_json::json!({
            "selector": selector,
            "expression": expression,
            "isFunction": true,
            "arg": serialize_evaluate_argument(&arg)?,
            "strict": true
        });

        #[derive(Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        let result: EvaluateResult = self.channel().send("evalOnSelector", params).await?;
        parse_evaluate_result(&result.value)
    }

    /// Evaluates a JavaScript expression in the scope of all elements matching the selector.
    ///
    /// The array of all matching elements is passed as the first argument to the expression.
    /// This is equivalent to Playwright's `evalOnSelectorAll` protocol call.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-evaluate-all>
    pub(crate) async fn locator_evaluate_all<R: serde::de::DeserializeOwned>(
        &self,
        selector: &str,
        expression: &str,
        arg: impl serde::Serialize,
    ) -> Result<R> {
        let params = serde_json::json!({
            "selector": selector,
            "expression": expression,
            "isFunction": true,
            "arg": serialize_evaluate_argument(&arg)?
        });

        #[derive(Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        let result: EvaluateResult = self.channel().send("evalOnSelectorAll", params).await?;
        parse_evaluate_result(&result.value)
    }

    /// Parses a Playwright protocol array value into a Vec<String>.
    ///
    /// The Playwright protocol returns arrays as:
    /// `{"a": [{"s": "value1"}, {"s": "value2"}, ...]}`
    fn parse_string_array(value: serde_json::Value) -> Result<Vec<String>> {
        // Playwright protocol wraps arrays in {"a": [...]}
        let array = if let Some(arr) = value.get("a").and_then(|v| v.as_array()) {
            arr.clone()
        } else if let Some(arr) = value.as_array() {
            arr.clone()
        } else {
            return Ok(Vec::new());
        };

        let mut result = Vec::with_capacity(array.len());
        for item in &array {
            // Each string item is wrapped as {"s": "value"} in Playwright protocol
            let s = if let Some(s) = item.get("s").and_then(|v| v.as_str()) {
                s.to_string()
            } else if let Some(s) = item.as_str() {
                s.to_string()
            } else if item.is_null() {
                String::new()
            } else {
                item.to_string()
            };
            result.push(s);
        }
        Ok(result)
    }

    pub(crate) async fn locator_check(
        &self,
        selector: &str,
        options: Option<crate::protocol::CheckOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("check", params).await
    }

    pub(crate) async fn locator_uncheck(
        &self,
        selector: &str,
        options: Option<crate::protocol::CheckOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("uncheck", params).await
    }

    pub(crate) async fn locator_hover(
        &self,
        selector: &str,
        options: Option<crate::protocol::HoverOptions>,
    ) -> Result<()> {
        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        self.channel().send_no_result("hover", params).await
    }

    pub(crate) async fn locator_input_value(&self, selector: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct InputValueResponse {
            value: String,
        }

        let response: InputValueResponse = self
            .channel()
            .send(
                "inputValue",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms()  // Required in Playwright 1.56.1+
                }),
            )
            .await?;

        Ok(response.value)
    }

    pub(crate) async fn locator_select_option(
        &self,
        selector: &str,
        value: crate::protocol::SelectOption,
        options: Option<crate::protocol::SelectOptions>,
    ) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct SelectOptionResponse {
            values: Vec<String>,
        }

        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true,
            "options": [value.to_json()]
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            // No options provided, add default timeout (required in Playwright 1.56.1+)
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        let response: SelectOptionResponse = self.channel().send("selectOption", params).await?;

        Ok(response.values)
    }

    pub(crate) async fn locator_select_option_multiple(
        &self,
        selector: &str,
        values: Vec<crate::protocol::SelectOption>,
        options: Option<crate::protocol::SelectOptions>,
    ) -> Result<Vec<String>> {
        #[derive(Deserialize)]
        struct SelectOptionResponse {
            values: Vec<String>,
        }

        let values_array: Vec<_> = values.iter().map(|v| v.to_json()).collect();

        let mut params = serde_json::json!({
            "selector": selector,
            "strict": true,
            "options": values_array
        });

        if let Some(opts) = options {
            let opts_json = opts.to_json();
            if let Some(obj) = params.as_object_mut()
                && let Some(opts_obj) = opts_json.as_object()
            {
                obj.extend(opts_obj.clone());
            }
        } else {
            // No options provided, add default timeout (required in Playwright 1.56.1+)
            params["timeout"] = serde_json::json!(self.default_timeout_ms());
        }

        let response: SelectOptionResponse = self.channel().send("selectOption", params).await?;

        Ok(response.values)
    }

    pub(crate) async fn locator_set_input_files(
        &self,
        selector: &str,
        file: &std::path::PathBuf,
    ) -> Result<()> {
        use base64::{Engine as _, engine::general_purpose};
        use std::io::Read;

        // Read file contents
        let mut file_handle = std::fs::File::open(file)?;
        let mut buffer = Vec::new();
        file_handle.read_to_end(&mut buffer)?;

        // Base64 encode the file contents
        let base64_content = general_purpose::STANDARD.encode(&buffer);

        // Get file name
        let file_name = file
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| crate::error::Error::InvalidArgument("Invalid file path".to_string()))?;

        self.channel()
            .send_no_result(
                "setInputFiles",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms(),  // Required in Playwright 1.56.1+
                    "payloads": [{
                        "name": file_name,
                        "buffer": base64_content
                    }]
                }),
            )
            .await
    }

    pub(crate) async fn locator_set_input_files_multiple(
        &self,
        selector: &str,
        files: &[&std::path::PathBuf],
    ) -> Result<()> {
        use base64::{Engine as _, engine::general_purpose};
        use std::io::Read;

        // If empty array, clear the files
        if files.is_empty() {
            return self
                .channel()
                .send_no_result(
                    "setInputFiles",
                    serde_json::json!({
                        "selector": selector,
                        "strict": true,
                        "timeout": self.default_timeout_ms(),  // Required in Playwright 1.56.1+
                        "payloads": []
                    }),
                )
                .await;
        }

        // Read and encode each file
        let mut file_objects = Vec::new();
        for file_path in files {
            let mut file_handle = std::fs::File::open(file_path)?;
            let mut buffer = Vec::new();
            file_handle.read_to_end(&mut buffer)?;

            let base64_content = general_purpose::STANDARD.encode(&buffer);
            let file_name = file_path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| {
                    crate::error::Error::InvalidArgument("Invalid file path".to_string())
                })?;

            file_objects.push(serde_json::json!({
                "name": file_name,
                "buffer": base64_content
            }));
        }

        self.channel()
            .send_no_result(
                "setInputFiles",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms(),  // Required in Playwright 1.56.1+
                    "payloads": file_objects
                }),
            )
            .await
    }

    pub(crate) async fn locator_set_input_files_payload(
        &self,
        selector: &str,
        file: crate::protocol::FilePayload,
    ) -> Result<()> {
        use base64::{Engine as _, engine::general_purpose};

        // Base64 encode the file contents
        let base64_content = general_purpose::STANDARD.encode(&file.buffer);

        self.channel()
            .send_no_result(
                "setInputFiles",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms(),
                    "payloads": [{
                        "name": file.name,
                        "mimeType": file.mime_type,
                        "buffer": base64_content
                    }]
                }),
            )
            .await
    }

    pub(crate) async fn locator_set_input_files_payload_multiple(
        &self,
        selector: &str,
        files: &[crate::protocol::FilePayload],
    ) -> Result<()> {
        use base64::{Engine as _, engine::general_purpose};

        // If empty array, clear the files
        if files.is_empty() {
            return self
                .channel()
                .send_no_result(
                    "setInputFiles",
                    serde_json::json!({
                        "selector": selector,
                        "strict": true,
                        "timeout": self.default_timeout_ms(),
                        "payloads": []
                    }),
                )
                .await;
        }

        // Encode each file
        let file_objects: Vec<_> = files
            .iter()
            .map(|file| {
                let base64_content = general_purpose::STANDARD.encode(&file.buffer);
                serde_json::json!({
                    "name": file.name,
                    "mimeType": file.mime_type,
                    "buffer": base64_content
                })
            })
            .collect();

        self.channel()
            .send_no_result(
                "setInputFiles",
                serde_json::json!({
                    "selector": selector,
                    "strict": true,
                    "timeout": self.default_timeout_ms(),
                    "payloads": file_objects
                }),
            )
            .await
    }

    /// Returns the ARIA accessibility tree snapshot for the element matching the selector.
    ///
    /// The snapshot is returned as a YAML-formatted string describing the accessible roles,
    /// names, and properties of the element and its descendants.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-aria-snapshot>
    pub(crate) async fn locator_aria_snapshot(
        &self,
        selector: &str,
        options: Option<&crate::protocol::AriaSnapshotOptions>,
    ) -> Result<String> {
        let timeout = timeout_or(options.and_then(|o| o.timeout), || {
            self.default_timeout_ms()
        });
        self.aria_snapshot_raw(selector, timeout, options).await
    }

    pub(crate) async fn aria_snapshot_raw(
        &self,
        selector: &str,
        timeout: f64,
        options: Option<&crate::protocol::AriaSnapshotOptions>,
    ) -> Result<String> {
        #[derive(Deserialize)]
        struct AriaSnapshotResponse {
            snapshot: String,
        }

        let mut params = serde_json::json!({
            "selector": selector,
            "timeout": timeout,
        });
        if let Some(opts) = options {
            if let Some(mode) = opts.mode {
                params["mode"] = serde_json::Value::String(mode.as_str().to_string());
            }
            if let Some(depth) = opts.depth {
                params["depth"] = serde_json::Value::from(depth);
            }
            if let Some(boxes) = opts.boxes {
                params["boxes"] = serde_json::Value::Bool(boxes);
            }
        }

        let response: AriaSnapshotResponse = self.channel().send("ariaSnapshot", params).await?;
        Ok(response.snapshot)
    }

    pub(crate) async fn locator_aria_snapshot_json(
        &self,
        selector: &str,
        options: Option<&crate::protocol::AriaSnapshotOptions>,
    ) -> Result<serde_json::Value> {
        let timeout = timeout_or(options.and_then(|o| o.timeout), || {
            self.default_timeout_ms()
        });
        self.aria_snapshot_json_raw(selector, timeout, options)
            .await
    }

    pub(crate) async fn aria_snapshot_json_raw(
        &self,
        selector: &str,
        timeout: f64,
        options: Option<&crate::protocol::AriaSnapshotOptions>,
    ) -> Result<serde_json::Value> {
        #[derive(Deserialize)]
        struct AriaSnapshotJsonResponse {
            snapshot: serde_json::Value,
        }

        let mut params = serde_json::json!({
            "selector": selector,
            "timeout": timeout,
        });
        if let Some(opts) = options {
            if let Some(mode) = opts.mode {
                params["mode"] = serde_json::Value::String(mode.as_str().to_string());
            }
            if let Some(depth) = opts.depth {
                params["depth"] = serde_json::Value::from(depth);
            }
            if let Some(boxes) = opts.boxes {
                params["boxes"] = serde_json::Value::Bool(boxes);
            }
        }

        let response: AriaSnapshotJsonResponse =
            self.channel().send("ariaSnapshotJSON", params).await?;
        Ok(response.snapshot)
    }

    /// Resolves a selector to a best-practices canonical form (preferring
    /// test-ids, ARIA roles, then accessible text). Used by
    /// [`Locator::normalize`].
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-normalize>
    pub(crate) async fn frame_resolve_selector(&self, selector: &str) -> Result<String> {
        #[derive(Deserialize)]
        struct ResolveSelectorResponse {
            #[serde(rename = "resolvedSelector")]
            resolved_selector: String,
        }

        let response: ResolveSelectorResponse = self
            .channel()
            .send(
                "resolveSelector",
                serde_json::json!({
                    "selector": selector,
                }),
            )
            .await?;

        Ok(response.resolved_selector)
    }

    /// Highlights the element matching the selector in the browser (debug tool).
    ///
    /// Draws a colored overlay over the matched element for a short period.
    /// This is a visual debugging tool and does not affect test assertions.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-highlight>
    pub(crate) async fn locator_highlight(
        &self,
        selector: &str,
        style: Option<&str>,
    ) -> Result<()> {
        let mut params = serde_json::json!({ "selector": selector });
        if let Some(style) = style {
            params["style"] = serde_json::Value::String(style.to_string());
        }
        self.channel().send_no_result("highlight", params).await
    }

    /// Evaluates JavaScript expression in the frame context (without return value).
    ///
    /// This is used internally by Page.evaluate().
    pub(crate) async fn frame_evaluate_expression(&self, expression: &str) -> Result<()> {
        let params = serde_json::json!({
            "expression": expression,
            "arg": {
                "value": {"v": "null"},
                "handles": []
            }
        });

        let _: serde_json::Value = self.channel().send("evaluateExpression", params).await?;
        Ok(())
    }

    /// Evaluates JavaScript expression and returns the result as a String.
    ///
    /// The return value is automatically converted to a string representation.
    ///
    /// # Arguments
    ///
    /// * `expression` - JavaScript code to evaluate
    ///
    /// # Returns
    ///
    /// The result as a String
    pub(crate) async fn frame_evaluate_expression_value(&self, expression: &str) -> Result<String> {
        let params = serde_json::json!({
            "expression": expression,
            "arg": {
                "value": {"v": "null"},
                "handles": []
            }
        });

        #[derive(Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        let result: EvaluateResult = self.channel().send("evaluateExpression", params).await?;

        // Playwright protocol returns values in a wrapped format:
        // - String: {"s": "value"}
        // - Number: {"n": 123}
        // - Boolean: {"b": true}
        // - Null: {"v": "null"}
        // - Undefined: {"v": "undefined"}
        match &result.value {
            Value::Object(map) => {
                if let Some(s) = map.get("s").and_then(|v| v.as_str()) {
                    // String value
                    Ok(s.to_string())
                } else if let Some(n) = map.get("n") {
                    // Number value
                    Ok(n.to_string())
                } else if let Some(b) = map.get("b").and_then(|v| v.as_bool()) {
                    // Boolean value
                    Ok(b.to_string())
                } else if let Some(v) = map.get("v").and_then(|v| v.as_str()) {
                    // null or undefined
                    Ok(v.to_string())
                } else {
                    // Unknown format, return JSON
                    Ok(result.value.to_string())
                }
            }
            _ => {
                // Fallback for unexpected formats
                Ok(result.value.to_string())
            }
        }
    }

    /// Evaluates a JavaScript expression in the frame context with an
    /// argument, deserializing the result into `R`.
    ///
    /// # Arguments
    ///
    /// * `expression` - JavaScript code to evaluate
    /// * `arg` - Any `Serialize` value, passed to the function as its
    ///   argument: `()` for none, a tuple for several (it arrives as an
    ///   array).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidArgument`](crate::error::Error::InvalidArgument) if
    /// `arg` does not serialize, and [`Error::Json`](crate::error::Error::Json)
    /// if the result does not deserialize into `R`.
    ///
    /// # Example
    ///
    /// ```no_run
    /// use serde_json::json;
    /// use playwright_rs::protocol::Playwright;
    ///
    /// #[tokio::main]
    /// async fn main() -> Result<(), Box<dyn std::error::Error>> {
    ///     let playwright = Playwright::launch().await?;
    ///     let browser = playwright.chromium().launch().await?;
    ///     let page = browser.new_page().await?;
    ///     let frame = page.main_frame().await?;
    ///
    ///     let two: i32 = frame.evaluate("1 + 1", ()).await?;
    ///     assert_eq!(two, 2);
    ///
    ///     let arg = json!({"x": 5, "y": 3});
    ///     let sum = frame.evaluate::<i32>("(arg) => arg.x + arg.y", &arg).await?;
    ///     assert_eq!(sum, 8);
    ///     Ok(())
    /// }
    /// ```
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-evaluate>
    #[tracing::instrument(level = "info", skip_all, fields(guid = %self.guid()))]
    pub async fn evaluate<R: serde::de::DeserializeOwned>(
        &self,
        expression: &str,
        arg: impl serde::Serialize,
    ) -> Result<R> {
        let params = serde_json::json!({
            "expression": expression,
            "arg": serialize_evaluate_argument(&arg)?
        });

        #[derive(Deserialize)]
        struct EvaluateResult {
            value: serde_json::Value,
        }

        let result: EvaluateResult = self.channel().send("evaluateExpression", params).await?;
        parse_evaluate_result(&result.value)
    }

    /// Adds a `<style>` tag into the page with the desired content.
    ///
    /// # Arguments
    ///
    /// * `options` - Style tag options (content, url, or path)
    ///
    /// At least one of `content`, `url`, or `path` must be specified.
    ///
    /// # Example
    ///
    /// ```no_run
    /// # use playwright_rs::protocol::{Playwright, AddStyleTagOptions};
    /// # #[tokio::main]
    /// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// # let playwright = Playwright::launch().await?;
    /// # let browser = playwright.chromium().launch().await?;
    /// # let context = browser.new_context().await?;
    /// # let page = context.new_page().await?;
    /// # let frame = page.main_frame().await?;
    /// use playwright_rs::protocol::AddStyleTagOptions;
    ///
    /// // With inline CSS
    /// frame.add_style_tag(
    ///     AddStyleTagOptions::builder()
    ///         .content("body { background-color: red; }")
    ///         .build()
    /// ).await?;
    ///
    /// // With URL
    /// frame.add_style_tag(
    ///     AddStyleTagOptions::builder()
    ///         .url("https://example.com/style.css")
    ///         .build()
    /// ).await?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-add-style-tag>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn add_style_tag(
        &self,
        options: crate::protocol::page::AddStyleTagOptions,
    ) -> Result<Arc<crate::protocol::ElementHandle>> {
        // Validate that at least one option is provided
        options.validate()?;

        // Build protocol parameters
        let mut params = serde_json::json!({});

        if let Some(content) = &options.content {
            params["content"] = serde_json::json!(content);
        }

        if let Some(url) = &options.url {
            params["url"] = serde_json::json!(url);
        }

        if let Some(path) = &options.path {
            // Read file content and send as content
            let css_content = tokio::fs::read_to_string(path).await.map_err(|e| {
                Error::InvalidArgument(format!("Failed to read CSS file '{}': {}", path, e))
            })?;
            params["content"] = serde_json::json!(css_content);
        }

        #[derive(Deserialize)]
        struct AddStyleTagResponse {
            element: serde_json::Value,
        }

        let response: AddStyleTagResponse = self.channel().send("addStyleTag", params).await?;

        let guid = response.element["guid"].as_str().ok_or_else(|| {
            Error::ProtocolError("Element GUID missing in addStyleTag response".to_string())
        })?;

        let connection = self.base.connection();
        let handle: crate::protocol::ElementHandle = connection
            .get_typed::<crate::protocol::ElementHandle>(guid)
            .await?;

        Ok(Arc::new(handle))
    }

    /// Dispatches a DOM event on the element matching the selector.
    ///
    /// Unlike clicking or typing, `dispatch_event` directly sends the event without
    /// performing any actionability checks. It still waits for the element to be present
    /// in the DOM.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-dispatch-event>
    pub(crate) async fn locator_dispatch_event(
        &self,
        selector: &str,
        type_: &str,
        event_init: Option<serde_json::Value>,
    ) -> Result<()> {
        // Serialize eventInit using Playwright's protocol argument format.
        // If None, use {"value": {"v": "undefined"}, "handles": []}.
        let event_init_serialized = match event_init {
            Some(v) => serialize_argument(&v),
            None => serde_json::json!({"value": {"v": "undefined"}, "handles": []}),
        };

        let params = serde_json::json!({
            "selector": selector,
            "type": type_,
            "eventInit": event_init_serialized,
            "strict": true,
            "timeout": self.default_timeout_ms()
        });

        self.channel().send_no_result("dispatchEvent", params).await
    }

    /// Returns the bounding box of the element matching the selector, or None if not visible.
    ///
    /// The bounding box is returned in pixels. If the element is not visible (e.g.,
    /// `display: none`), returns `None`.
    ///
    /// Implemented via ElementHandle because `boundingBox` is an ElementHandle-level
    /// protocol method, not a Frame-level method.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-bounding-box>
    pub(crate) async fn locator_bounding_box(
        &self,
        selector: &str,
    ) -> Result<Option<crate::protocol::locator::BoundingBox>> {
        let element = self.query_selector(selector).await?;
        match element {
            Some(handle) => handle.bounding_box().await,
            None => Ok(None),
        }
    }

    /// Scrolls the element into view if it is not already visible in the viewport.
    ///
    /// Implemented via ElementHandle because `scrollIntoViewIfNeeded` is an
    /// ElementHandle-level protocol method, not a Frame-level method.
    ///
    /// See: <https://playwright.dev/docs/api/class-locator#locator-scroll-into-view-if-needed>
    pub(crate) async fn locator_scroll_into_view_if_needed(&self, selector: &str) -> Result<()> {
        let element = self.query_selector(selector).await?;
        match element {
            Some(handle) => handle.scroll_into_view_if_needed().await,
            None => Err(crate::error::Error::ElementNotFound(format!(
                "Element not found: {}",
                selector
            ))),
        }
    }

    /// Calls the Playwright server's `expect` method on the Frame channel,
    /// which retries the assertion until it holds or `timeout` passes.
    ///
    /// `options` carries what the expression compares against, and is left
    /// at its default for a state expression such as `to.be.focused`. A
    /// failure's message opens with `subject` and `expected`, what the
    /// assertion expected, as playwright-python's does.
    pub(crate) async fn frame_expect(
        &self,
        subject: ExpectSubject<'_>,
        expression: &str,
        options: FrameExpectOptions,
        is_not: bool,
        timeout: std::time::Duration,
        expected: &str,
    ) -> Result<()> {
        self.expect_verdict(subject, expression, options, is_not, timeout)
            .await
            .map_err(|error| with_expectation(error, subject, is_not, expected))
    }

    async fn expect_verdict(
        &self,
        subject: ExpectSubject<'_>,
        expression: &str,
        options: FrameExpectOptions,
        is_not: bool,
        timeout: std::time::Duration,
    ) -> Result<()> {
        let params = ExpectParams::new(subject, expression, options, is_not, timeout);

        // Playwright 1.61 changed the `expect` channel method: it returns no
        // result on success and reports a failed assertion as a protocol error
        // carrying top-level `errorDetails` (surfaced by the connection layer as
        // `AssertionFailed` / `AssertionTimeout`). The server applies `isNot`
        // itself, so a successful call always means the assertion held. A genuine
        // infrastructure error arrives with an empty `errorDetails` and is
        // classified as a protocol error, propagating unchanged.
        let result: serde_json::Value = self.channel().send("expect", params).await?;

        // Belt-and-suspenders for a version-mismatched remote. `connect` opens a
        // raw WebSocket to a user-supplied endpoint with no version negotiation,
        // so a <= 1.60 server can answer here — and it reports a mismatch as a
        // `{ matches: false }` *result* with no error. Discarding the body would
        // turn a failed assertion into `Ok(())`: silently green, the worst
        // failure mode a test library has. Modern servers carry no verdict to
        // read, so this is inert against the bundled driver.
        if crate::server::error_parsing::legacy_expect_verdict(&result, is_not) == Some(false) {
            return Err(crate::error::Error::AssertionFailed(
                "Reported by a pre-1.61 Playwright server, which does not send \
                 assertion details; connect to a version-matched server for a \
                 fuller diagnostic."
                    .into(),
            ));
        }
        Ok(())
    }

    /// Adds a `<script>` tag into the frame with the desired content.
    ///
    /// # Arguments
    ///
    /// * `options` - Script tag options (content, url, or path)
    ///
    /// At least one of `content`, `url`, or `path` must be specified.
    ///
    /// See: <https://playwright.dev/docs/api/class-frame#frame-add-script-tag>
    #[tracing::instrument(level = "debug", skip_all, fields(guid = %self.guid()))]
    pub async fn add_script_tag(
        &self,
        options: crate::protocol::page::AddScriptTagOptions,
    ) -> Result<Arc<crate::protocol::ElementHandle>> {
        // Validate that at least one option is provided
        options.validate()?;

        // Build protocol parameters
        let mut params = serde_json::json!({});

        if let Some(content) = &options.content {
            params["content"] = serde_json::json!(content);
        }

        if let Some(url) = &options.url {
            params["url"] = serde_json::json!(url);
        }

        if let Some(path) = &options.path {
            // Read file content and send as content
            let js_content = tokio::fs::read_to_string(path).await.map_err(|e| {
                Error::InvalidArgument(format!("Failed to read JS file '{}': {}", path, e))
            })?;
            params["content"] = serde_json::json!(js_content);
        }

        if let Some(type_) = &options.type_ {
            params["type"] = serde_json::json!(type_);
        }

        #[derive(Deserialize)]
        struct AddScriptTagResponse {
            element: serde_json::Value,
        }

        let response: AddScriptTagResponse = self.channel().send("addScriptTag", params).await?;

        let guid = response.element["guid"].as_str().ok_or_else(|| {
            Error::ProtocolError("Element GUID missing in addScriptTag response".to_string())
        })?;

        let connection = self.base.connection();
        let handle: crate::protocol::ElementHandle = connection
            .get_typed::<crate::protocol::ElementHandle>(guid)
            .await?;

        Ok(Arc::new(handle))
    }
}

impl ChannelOwner for Frame {
    fn guid(&self) -> &str {
        self.base.guid()
    }

    fn type_name(&self) -> &str {
        self.base.type_name()
    }

    fn parent(&self) -> Option<Arc<dyn ChannelOwner>> {
        self.base.parent()
    }

    fn connection(&self) -> Arc<dyn crate::server::connection::ConnectionLike> {
        self.base.connection()
    }

    fn initializer(&self) -> &Value {
        self.base.initializer()
    }

    fn channel(&self) -> &Channel {
        self.base.channel()
    }

    fn dispose(&self, reason: crate::server::channel_owner::DisposeReason) {
        // Clear the Page back-reference: Page holds this Frame strongly, so
        // keeping a strong Page here would form an Arc cycle and leak both
        // after disposal.
        if let Ok(mut guard) = self.page.lock() {
            *guard = None;
        }
        self.end(FrameEnd::PageClosed);
        self.base.dispose(reason)
    }

    fn adopt(&self, child: Arc<dyn ChannelOwner>) {
        self.base.adopt(child)
    }

    fn add_child(&self, guid: Arc<str>, child: Arc<dyn ChannelOwner>) {
        self.base.add_child(guid, child)
    }

    fn remove_child(&self, guid: &str) {
        self.base.remove_child(guid)
    }

    fn on_event(&self, method: &str, params: Value) {
        match method {
            "navigated" => {
                // Update frame's URL when navigation occurs (including hash changes)
                if let Some(url_value) = params.get("url")
                    && let Some(url_str) = url_value.as_str()
                {
                    self.state
                        .send_modify(|state| state.url = url_str.to_string());
                }
                // Forward frameNavigated event to page-level handlers
                let self_clone = self.clone();
                crate::task::spawn(async move {
                    if let Some(page) = self_clone.page() {
                        page.trigger_framenavigated_event(self_clone).await;
                    }
                });
            }
            "loadstate" => {
                let add = params.get("add").and_then(Value::as_str);
                let remove = params.get("remove").and_then(Value::as_str);
                self.state.send_modify(|state| {
                    if let Some(add) = add {
                        state.reached.insert(add.to_string());
                    } else if let Some(remove) = remove {
                        state.reached.remove(remove);
                    }
                });
                // `loadstate` is per frame, but `page.on_load` is the
                // document's own load, so only the main frame may raise it.
                // Every iframe would otherwise fire it too, and a waiter
                // would resolve on whichever frame loaded first.
                if let Some(add) = params.get("add").and_then(|v| v.as_str())
                    && add == "load"
                    && self.parent_frame_guid.is_none()
                {
                    let self_clone = self.clone();
                    crate::task::spawn(async move {
                        if let Some(page) = self_clone.page() {
                            page.trigger_load_event().await;
                        }
                    });
                }
            }
            _ => {
                // Other frame events not yet handled
            }
        }
    }

    fn was_collected(&self) -> bool {
        self.base.was_collected()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// `wait`'s output, or `None` if `deadline` passes first.
async fn until<T>(
    deadline: Option<tokio::time::Instant>,
    wait: impl std::future::Future<Output = T>,
) -> Option<T> {
    match deadline {
        Some(deadline) => tokio::time::timeout_at(deadline, wait).await.ok(),
        None => Some(wait.await),
    }
}

/// When a wait given `timeout` gives up: never, for a zero timeout, which
/// Playwright reads as none, or for one too long to count to.
fn deadline(timeout: std::time::Duration) -> Option<tokio::time::Instant> {
    if timeout.is_zero() {
        return None;
    }
    tokio::time::Instant::now().checked_add(timeout)
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frame").field("guid", &self.guid()).finish()
    }
}

#[cfg(test)]
mod content_options_tests {
    use super::*;
    use crate::protocol_spec::{FRAME, command_parameters, keys};
    use serde_json::json;

    #[test]
    fn content_options_send_only_what_is_set_under_the_driver_spelling() {
        assert_eq!(
            serde_json::to_value(ContentOptions::default()).unwrap(),
            json!({})
        );
        let sent = serde_json::to_value(ContentOptions::default().include_shadow(true)).unwrap();
        assert_eq!(sent, json!({"includeShadow": true}));
        assert!(keys(&sent).is_subset(&command_parameters(FRAME, "content")));
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::deadline;
    use std::time::Duration;

    #[test]
    fn a_zero_timeout_has_no_deadline() {
        assert_eq!(deadline(Duration::ZERO), None);
    }

    #[test]
    fn a_timeout_too_long_to_add_has_no_deadline() {
        assert_eq!(deadline(Duration::MAX), None);
    }

    #[test]
    fn a_timeout_ends_that_long_from_now() {
        let before = tokio::time::Instant::now();
        let end = deadline(Duration::from_secs(5)).expect("a deadline");
        assert!(end >= before + Duration::from_secs(5));
        assert!(end <= tokio::time::Instant::now() + Duration::from_secs(5));
    }
}
