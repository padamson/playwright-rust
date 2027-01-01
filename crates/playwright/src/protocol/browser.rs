// Browser protocol object
//
// Represents a browser instance created by BrowserType.launch()

use crate::error::Result;
use crate::protocol::har_options::HarStart;
use crate::protocol::{BrowserContext, BrowserType, Page};
use crate::server::channel::Channel;
use crate::server::channel_owner::{ChannelOwner, ChannelOwnerImpl, ParentOrConnection};
use crate::server::connection::{Connection, ConnectionExt};
use serde::Deserialize;
use serde_json::Value;
use std::any::Any;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// Type alias for the future returned by a disconnected handler.
type DisconnectedHandlerFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// Type alias for a registered disconnected event handler.
type DisconnectedHandler = Arc<dyn Fn() -> DisconnectedHandlerFuture + Send + Sync>;

/// Type alias for the future returned by a context handler.
type ContextHandlerFuture = Pin<Box<dyn Future<Output = Result<()>> + Send>>;

/// Type alias for a registered `context` event handler.
type ContextHandler = Arc<dyn Fn(BrowserContext) -> ContextHandlerFuture + Send + Sync>;

/// Options for `Browser::bind()`.
///
/// See: <https://playwright.dev/docs/api/class-browser#browser-bind>
#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BindOptions {
    /// Working directory for the server, used by CLI tooling and MCP clients.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workspace_dir: Option<String>,
    /// Arbitrary JSON metadata the server attaches to the bound session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<serde_json::Value>,
    /// Host to listen on (e.g. `"127.0.0.1"`). When unset and `port` is also
    /// unset, the server listens on a local pipe rather than a TCP port.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// Port to listen on. Pass `0` to request an OS-assigned port.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

impl BindOptions {
    /// Workspace directory the bound browser should use.
    pub fn workspace_dir(mut self, workspace_dir: impl Into<String>) -> Self {
        self.workspace_dir = Some(workspace_dir.into());
        self
    }
    /// Arbitrary metadata attached to the binding.
    pub fn metadata(mut self, metadata: serde_json::Value) -> Self {
        self.metadata = Some(metadata);
        self
    }
    /// Host to bind on.
    pub fn host(mut self, host: impl Into<String>) -> Self {
        self.host = Some(host.into());
        self
    }
    /// Port to bind on (0 picks a free port).
    pub fn port(mut self, port: u16) -> Self {
        self.port = Some(port);
        self
    }
}

/// Result of `Browser::bind()` — the endpoint other clients can connect to.
#[derive(Debug, Clone, Deserialize)]
#[non_exhaustive]
pub struct BindResult {
    /// WebSocket URL (e.g. `"ws://127.0.0.1:PORT/GUID"`) or pipe endpoint
    /// that an MCP client, `playwright-cli`, or third-party agent tool can
    /// attach to with `BrowserType::connect()`.
    pub endpoint: String,
}

/// Options for [`Browser::close_with_options`].
///
/// See: <https://playwright.dev/docs/api/class-browser#browser-close>
#[derive(Debug, Default, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct BrowserCloseOptions {
    /// The reason reported by operations the close interrupts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl BrowserCloseOptions {
    /// The reason interrupted operations report.
    pub fn reason(mut self, reason: impl Into<String>) -> Self {
        self.reason = Some(reason.into());
        self
    }
}

/// Options for `Browser::start_tracing()`.
///
/// See: <https://playwright.dev/docs/api/class-browser#browser-start-tracing>
#[derive(Debug, Default, Clone)]
#[non_exhaustive]
pub struct StartTracingOptions {
    /// If specified, tracing captures screenshots for this page.
    /// Pass `Some(page)` to associate the trace with a specific page.
    pub page: Option<Page>,
    /// Whether to capture screenshots during tracing. Default false.
    pub screenshots: Option<bool>,
    /// Trace categories to enable. If omitted, uses a default set.
    pub categories: Option<Vec<String>>,
}

impl StartTracingOptions {
    /// Page whose tracing should be captured.
    pub fn page(mut self, page: Page) -> Self {
        self.page = Some(page);
        self
    }
    /// Capture screenshots in the trace.
    pub fn screenshots(mut self, screenshots: bool) -> Self {
        self.screenshots = Some(screenshots);
        self
    }
    /// Chromium tracing categories to include.
    pub fn categories(mut self, categories: Vec<String>) -> Self {
        self.categories = Some(categories);
        self
    }
}

/// Browser represents a browser instance.
///
/// A Browser is created when you call `BrowserType::launch()`. It provides methods
/// to create browser contexts and pages.
///
/// # Runtime binding
///
/// A `Browser` (and every protocol object descended from it — `BrowserContext`,
/// `Page`, `Frame`, `Locator`, …) is **bound to the tokio runtime that
/// launched it**. The underlying JSON-RPC channels are owned by that
/// runtime; using a `Browser` from a different runtime silently deadlocks
/// because the channels can't deliver responses back.
///
/// In particular, **do not share a `Browser` across `#[tokio::test]`
/// invocations** via `OnceCell<Browser>` or similar caching — each
/// `#[tokio::test]` spins up a fresh runtime that exits when the test
/// returns, leaving any cached `Browser` pointing at dead channels.
/// Launch a fresh `Playwright` + `Browser` per test.
///
/// Debug builds (`cfg(debug_assertions)`) panic with a clear message
/// when a cross-runtime use is detected on the wire path. Release
/// builds skip the check.
///
/// # Example
///
/// ```no_run
/// use playwright_rs::protocol::Playwright;
///
/// #[tokio::main]
/// async fn main() -> Result<(), Box<dyn std::error::Error>> {
///     let playwright = Playwright::launch().await?;
///     let chromium = playwright.chromium();
///
///     let browser = chromium.launch().await?;
///     println!("Browser: {} version {}", browser.name(), browser.version());
///     assert!(browser.is_connected());
///
///     let bt = browser.browser_type();
///     assert_eq!(bt.name(), "chromium");
///
///     let context = browser.new_context().await?;
///     let _page = context.new_page().await?;
///     assert_eq!(browser.contexts().len(), 1);
///
///     browser.on_disconnected(|| async { Ok(()) }).await?;
///
///     browser.start_tracing(None).await?;
///     let _trace_bytes = browser.stop_tracing().await?;
///
///     browser.close().await?;
///     Ok(())
/// }
/// ```
///
/// See: <https://playwright.dev/docs/api/class-browser>
#[derive(Clone)]
pub struct Browser {
    base: ChannelOwnerImpl,
    /// The parent, held here because the parent link is weak and the
    /// `BrowserType` is released once the connection closes.
    browser_type: Option<BrowserType>,
    version: String,
    name: String,
    is_connected: Arc<AtomicBool>,
    /// Registered handlers for the "disconnected" event.
    disconnected_handlers: Arc<Mutex<Vec<DisconnectedHandler>>>,
    /// Registered handlers for the "context" event (new context created).
    context_handlers: Arc<Mutex<Vec<ContextHandler>>>,
    /// The connection to close with the browser, when it serves nothing else.
    own_connection: Arc<OnceLock<Arc<Connection>>>,
}

impl Browser {
    /// Creates a new Browser from protocol initialization
    ///
    /// This is called by the object factory when the server sends a `__create__` message
    /// for a Browser object.
    ///
    /// # Arguments
    ///
    /// * `parent` - The parent BrowserType object
    /// * `type_name` - The protocol type name ("Browser")
    /// * `guid` - The unique identifier for this browser instance
    /// * `initializer` - The initialization data from the server
    ///
    /// # Errors
    ///
    /// Returns error if initializer is missing required fields (version, name)
    pub fn new(
        parent: Arc<dyn ChannelOwner>,
        type_name: String,
        guid: Arc<str>,
        initializer: Value,
    ) -> Result<Self> {
        let browser_type = parent.as_any().downcast_ref::<BrowserType>().cloned();
        let base = ChannelOwnerImpl::new(
            ParentOrConnection::Parent(parent),
            type_name,
            guid,
            initializer.clone(),
        );

        let version = initializer["version"]
            .as_str()
            .ok_or_else(|| {
                crate::error::Error::ProtocolError(
                    "Browser initializer missing 'version' field".to_string(),
                )
            })?
            .to_string();

        let name = initializer["name"]
            .as_str()
            .ok_or_else(|| {
                crate::error::Error::ProtocolError(
                    "Browser initializer missing 'name' field".to_string(),
                )
            })?
            .to_string();

        Ok(Self {
            base,
            browser_type,
            version,
            name,
            is_connected: Arc::new(AtomicBool::new(true)),
            disconnected_handlers: Arc::new(Mutex::new(Vec::new())),
            context_handlers: Arc::new(Mutex::new(Vec::new())),
            own_connection: Arc::default(),
        })
    }

    /// Makes [`close`](Self::close) close `connection`, for a browser reached
    /// through `connect`: its server ignores a request to close the browser,
    /// which other clients may be using.
    pub(crate) fn close_with_connection(&self, connection: Arc<Connection>) {
        _ = self.own_connection.set(connection);
    }

    /// Returns the browser version string.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-version>
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Returns the browser name (e.g., "chromium", "firefox", "webkit").
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-name>
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns true if the browser is connected.
    ///
    /// The browser is connected when it is launched and becomes disconnected when:
    /// - `browser.close()` is called
    /// - The browser process crashes
    /// - The browser is closed by the user
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-is-connected>
    pub fn is_connected(&self) -> bool {
        self.is_connected.load(Ordering::SeqCst)
    }

    /// Returns the channel for sending protocol messages
    ///
    /// Used internally for sending RPC calls to the browser.
    fn channel(&self) -> &Channel {
        self.base.channel()
    }

    /// Creates a new browser context.
    ///
    /// A browser context is an isolated session within the browser instance,
    /// similar to an incognito profile. Each context has its own cookies,
    /// cache, and local storage.
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser has been closed
    /// - Communication with browser process fails
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-new-context>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name))]
    pub async fn new_context(&self) -> Result<BrowserContext> {
        #[derive(Deserialize)]
        struct NewContextResponse {
            context: GuidRef,
        }

        #[derive(Deserialize)]
        struct GuidRef {
            #[serde(deserialize_with = "crate::server::connection::deserialize_arc_str")]
            guid: Arc<str>,
        }

        let response: NewContextResponse = self
            .channel()
            .send("newContext", serde_json::json!({}))
            .await?;

        let context: BrowserContext = self
            .connection()
            .get_typed::<BrowserContext>(&response.context.guid)
            .await?;

        let selectors = self.connection().selectors();
        if let Err(e) = selectors.add_context(context.channel().clone()).await {
            tracing::warn!("Failed to register BrowserContext with Selectors: {}", e);
        }

        Ok(context)
    }

    /// Creates a new browser context with custom options.
    ///
    /// A browser context is an isolated session within the browser instance,
    /// similar to an incognito profile. Each context has its own cookies,
    /// cache, and local storage.
    ///
    /// This method allows customizing viewport, user agent, locale, timezone,
    /// and other settings.
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser has been closed
    /// - Communication with browser process fails
    /// - Invalid options provided
    /// - Storage state file cannot be read or parsed
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-new-context>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name))]
    pub async fn new_context_with_options(
        &self,
        mut options: crate::protocol::BrowserContextOptions,
    ) -> Result<BrowserContext> {
        // Response contains the GUID of the created BrowserContext
        #[derive(Deserialize)]
        struct NewContextResponse {
            context: GuidRef,
        }

        #[derive(Deserialize)]
        struct GuidRef {
            #[serde(deserialize_with = "crate::server::connection::deserialize_arc_str")]
            guid: Arc<str>,
        }

        // Handle storage_state_path: read file and convert to inline storage_state
        if let Some(path) = &options.storage_state_path {
            let file_content = tokio::fs::read_to_string(path).await.map_err(|e| {
                crate::error::Error::ProtocolError(format!(
                    "Failed to read storage state file '{}': {}",
                    path, e
                ))
            })?;

            let storage_state: crate::protocol::StorageState = serde_json::from_str(&file_content)
                .map_err(|e| {
                    crate::error::Error::ProtocolError(format!(
                        "Failed to parse storage state file '{}': {}",
                        path, e
                    ))
                })?;

            options.storage_state = Some(storage_state);
            options.storage_state_path = None; // Clear path since we've converted to inline
        }

        // `recordHar` is not a driver parameter. As in the other language
        // bindings, the HAR starts once the context exists and is written
        // when it closes.
        let option_har = options
            .record_har
            .take()
            .map(HarStart::from_record_har)
            .transpose()?;

        // Convert options to JSON
        let options_json = serde_json::to_value(options).map_err(|e| {
            crate::error::Error::ProtocolError(format!(
                "Failed to serialize context options: {}",
                e
            ))
        })?;

        // Send newContext RPC to server with options
        let response: NewContextResponse = self.channel().send("newContext", options_json).await?;

        // Retrieve and downcast the BrowserContext object from the connection registry
        let context: BrowserContext = self
            .connection()
            .get_typed::<BrowserContext>(&response.context.guid)
            .await?;

        // Register new context with the Selectors coordinator.
        let selectors = self.connection().selectors();
        if let Err(e) = selectors.add_context(context.channel().clone()).await {
            tracing::warn!("Failed to register BrowserContext with Selectors: {}", e);
        }
        if let Some(har) = option_har {
            context.start_option_har(har).await?;
        }

        Ok(context)
    }

    /// Creates a new page in a new browser context.
    ///
    /// This is a convenience method that creates a default context and then
    /// creates a page in it.
    ///
    /// The context belongs to the page: [`Page::close`] closes it, along with
    /// any popup the page opened, and it refuses a second page. To open
    /// several pages in one context, use [`new_context`](Self::new_context).
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser has been closed
    /// - Communication with browser process fails
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-new-page>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name))]
    pub async fn new_page(&self) -> Result<Page> {
        // Create a default context and then create a page in it
        let context = self.new_context().await?;
        let page = match context.new_page().await {
            Ok(page) => page,
            Err(error) => {
                // The caller has no page to close the context with.
                if let Err(e) = context.close().await {
                    tracing::warn!("Failed to close the context of a page that did not open: {e}");
                }
                return Err(error);
            }
        };
        context.set_owner_page(&page);
        Ok(page)
    }

    /// Returns all open browser contexts.
    ///
    /// A new browser starts with no contexts. Contexts are created via
    /// `new_context()` and cleaned up when they are closed.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-contexts>
    pub fn contexts(&self) -> Vec<BrowserContext> {
        let my_guid = self.guid();
        self.connection()
            .all_objects_sync()
            .into_iter()
            .filter_map(|obj| {
                let ctx = obj.as_any().downcast_ref::<BrowserContext>()?.clone();
                let parent_guid = ctx.parent().map(|p| p.guid().to_string());
                if parent_guid.as_deref() == Some(my_guid) {
                    Some(ctx)
                } else {
                    None
                }
            })
            .collect()
    }

    /// Returns the `BrowserType` that was used to launch this browser.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-browser-type>
    pub fn browser_type(&self) -> BrowserType {
        if let Some(browser_type) = &self.browser_type {
            return browser_type.clone();
        }
        self.base
            .parent()
            .expect("Browser always has a BrowserType parent")
            .as_any()
            .downcast_ref::<BrowserType>()
            .expect("Browser parent is always a BrowserType")
            .clone()
    }

    /// Registers a handler that fires when the browser is disconnected.
    ///
    /// The browser can become disconnected when it is closed, crashes, or
    /// the process is killed. The handler is called with no arguments.
    ///
    /// # Arguments
    ///
    /// * `handler` - Async closure called when the browser disconnects.
    ///
    /// # Errors
    ///
    /// Returns an error only if the mutex is poisoned (practically never).
    ///
    /// Creates a browser-level Chrome DevTools Protocol session.
    ///
    /// Unlike [`BrowserContext::new_cdp_session`](crate::protocol::BrowserContext::new_cdp_session)
    /// which is scoped to a page, this session is attached to the browser itself.
    /// Chromium only.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-new-browser-cdp-session>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name))]
    pub async fn new_browser_cdp_session(&self) -> Result<crate::protocol::CDPSession> {
        #[derive(Deserialize)]
        struct Response {
            session: GuidRef,
        }
        #[derive(Deserialize)]
        struct GuidRef {
            #[serde(deserialize_with = "crate::server::connection::deserialize_arc_str")]
            guid: Arc<str>,
        }

        let response: Response = self
            .channel()
            .send("newBrowserCDPSession", serde_json::json!({}))
            .await?;

        self.connection()
            .get_typed::<crate::protocol::CDPSession>(&response.session.guid)
            .await
    }

    /// See: <https://playwright.dev/docs/api/class-browser#browser-event-disconnected>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name))]
    pub async fn on_disconnected<F, Fut>(&self, handler: F) -> Result<()>
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        let handler = Arc::new(move || -> DisconnectedHandlerFuture { Box::pin(handler()) });
        self.disconnected_handlers.lock().unwrap().push(handler);
        Ok(())
    }

    /// Adds a listener for the `context` event, fired when a new browser
    /// context is created on this browser (including via
    /// [`new_context`](Self::new_context)). Lets framework code observe context
    /// creation without threading the `new_context()` return value through.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-event-context>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name))]
    pub async fn on_context<F, Fut>(&self, handler: F) -> Result<()>
    where
        F: Fn(BrowserContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<()>> + Send + 'static,
    {
        let handler =
            Arc::new(move |ctx: BrowserContext| -> ContextHandlerFuture { Box::pin(handler(ctx)) });
        self.context_handlers.lock().unwrap().push(handler);
        Ok(())
    }

    /// Exposes this browser over a local WebSocket or pipe endpoint so external
    /// clients (Playwright CLI, `@playwright/mcp`, other agent tooling) can
    /// attach to it.
    ///
    /// The returned [`BindResult::endpoint`] is a connect string consumable by
    /// `BrowserType::connect()` from any Playwright language binding.
    ///
    /// # Arguments
    ///
    /// * `title` — human-readable label for the session (shown in dashboards).
    /// * `options` — optional host/port, workspace directory, or metadata.
    ///   Pass `None` to listen on a local pipe.
    ///
    /// # Errors
    ///
    /// Returns error if a server is already bound to this browser, or if the
    /// requested host/port is unavailable.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-bind>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name, title = %title))]
    pub async fn bind(
        &self,
        title: &str,
        options: impl Into<Option<BindOptions>>,
    ) -> Result<BindResult> {
        let options = options.into();
        let mut params = serde_json::to_value(options.unwrap_or_default())
            .unwrap_or_else(|_| serde_json::json!({}));
        params["title"] = serde_json::json!(title);
        let result: BindResult = self.channel().send("startServer", params).await?;
        Ok(result)
    }

    /// Stops the server previously started by [`Self::bind`], disconnecting
    /// any clients attached to it.
    ///
    /// Calling `unbind()` when no server is bound is a no-op.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-unbind>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name))]
    pub async fn unbind(&self) -> Result<()> {
        self.channel()
            .send_no_result("stopServer", serde_json::json!({}))
            .await
    }

    /// Starts CDP tracing on this browser (Chromium only).
    ///
    /// Only one trace may be active at a time per browser instance.
    ///
    /// # Arguments
    ///
    /// * `options` - Optional tracing configuration (screenshots, categories, page).
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Tracing is already active
    /// - Called on a non-Chromium browser
    /// - Communication with the browser fails
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-start-tracing>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name))]
    pub async fn start_tracing(
        &self,
        options: impl Into<Option<StartTracingOptions>>,
    ) -> Result<()> {
        let options = options.into();
        #[derive(serde::Serialize)]
        struct StartTracingParams {
            #[serde(skip_serializing_if = "Option::is_none")]
            page: Option<serde_json::Value>,
            #[serde(skip_serializing_if = "Option::is_none")]
            screenshots: Option<bool>,
            #[serde(skip_serializing_if = "Option::is_none")]
            categories: Option<Vec<String>>,
        }

        let opts = options.unwrap_or_default();

        let page_ref = opts
            .page
            .as_ref()
            .map(|p| serde_json::json!({ "guid": p.guid() }));

        let params = StartTracingParams {
            page: page_ref,
            screenshots: opts.screenshots,
            categories: opts.categories,
        };

        self.channel()
            .send_no_result(
                "startTracing",
                serde_json::to_value(params).map_err(|e| {
                    crate::error::Error::ProtocolError(format!(
                        "serialize startTracing params: {e}"
                    ))
                })?,
            )
            .await
    }

    /// Stops CDP tracing and returns the raw trace data.
    ///
    /// The returned bytes can be written to a `.json` file and loaded in
    /// `chrome://tracing` or [Perfetto](https://ui.perfetto.dev).
    ///
    /// # Errors
    ///
    /// Returns error if no tracing was started or communication fails.
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-stop-tracing>
    #[tracing::instrument(level = "debug", skip_all, fields(name = %self.name, bytes_len = tracing::field::Empty))]
    pub async fn stop_tracing(&self) -> Result<Vec<u8>> {
        #[derive(Deserialize)]
        struct StopTracingResponse {
            artifact: ArtifactRef,
        }

        #[derive(Deserialize)]
        struct ArtifactRef {
            #[serde(deserialize_with = "crate::server::connection::deserialize_arc_str")]
            guid: Arc<str>,
        }

        let response: StopTracingResponse = self
            .channel()
            .send("stopTracing", serde_json::json!({}))
            .await?;

        // save_as() rather than streaming because Stream protocol is not yet implemented
        let artifact: crate::protocol::artifact::Artifact = self
            .connection()
            .get_typed::<crate::protocol::artifact::Artifact>(&response.artifact.guid)
            .await?;

        let tmp_path = std::env::temp_dir().join(format!(
            "playwright-trace-{}.json",
            response.artifact.guid.replace('@', "-")
        ));
        let tmp_str = tmp_path
            .to_str()
            .ok_or_else(|| {
                crate::error::Error::ProtocolError(
                    "Temporary path contains non-UTF-8 characters".to_string(),
                )
            })?
            .to_string();

        artifact.save_as(&tmp_str).await?;

        let bytes = tokio::fs::read(&tmp_path).await.map_err(|e| {
            crate::error::Error::ProtocolError(format!(
                "Failed to read tracing artifact from '{}': {}",
                tmp_str, e
            ))
        })?;

        let _ = tokio::fs::remove_file(&tmp_path).await;

        tracing::Span::current().record("bytes_len", bytes.len());
        Ok(bytes)
    }

    /// Closes the browser and all of its pages (if any were opened).
    ///
    /// This is a graceful operation that sends a close command to the browser
    /// and waits for it to shut down properly.
    ///
    /// A browser reached through [`BrowserType::connect`] is disconnected
    /// from instead: the contexts opened over the connection are closed, and
    /// the browser keeps running for the server's other clients. Closing it
    /// again does nothing.
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser has already been closed, unless it was reached through `connect`
    /// - Communication with browser process fails
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-close>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name))]
    pub async fn close(&self) -> Result<()> {
        self.close_with_options(BrowserCloseOptions::default())
            .await
    }

    /// Closes the browser and all of its pages, recording why.
    ///
    /// Behaves as [`close`](Self::close), and the
    /// [`reason`](BrowserCloseOptions::reason) is reported by any operation
    /// the close interrupts.
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser has already been closed, unless it was reached through `connect`
    /// - Communication with browser process fails
    ///
    /// See: <https://playwright.dev/docs/api/class-browser#browser-close>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name))]
    pub async fn close_with_options(&self, options: BrowserCloseOptions) -> Result<()> {
        if let Some(connection) = self.own_connection.get() {
            let reason = options.reason.as_deref();
            connection
                .close(reason.unwrap_or("The browser was closed"))
                .await;
            return Ok(());
        }
        self.channel().send_no_result("close", &options).await
    }
}

impl ChannelOwner for Browser {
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
        // Use compare_exchange so handlers fire exactly once across both the
        // "disconnected" event path and the __dispose__ path.
        if self
            .is_connected
            .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            let handlers = self.disconnected_handlers.lock().unwrap().clone();
            crate::task::spawn(async move {
                for handler in handlers {
                    if let Err(e) = handler().await {
                        tracing::warn!("Browser disconnected handler error (from dispose): {}", e);
                    }
                }
            });
        }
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
        if method == "disconnected" {
            // Use compare_exchange to fire handlers exactly once (guards against
            // both the "disconnected" event and the __dispose__ path firing them).
            if self
                .is_connected
                .compare_exchange(true, false, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                let handlers = self.disconnected_handlers.lock().unwrap().clone();
                crate::task::spawn(async move {
                    for handler in handlers {
                        if let Err(e) = handler().await {
                            tracing::warn!("Browser disconnected handler error: {}", e);
                        }
                    }
                });
            }
        } else if method == "context" {
            let handlers = self.context_handlers.lock().unwrap().clone();
            if !handlers.is_empty()
                && let Some(guid) = params
                    .get("context")
                    .and_then(|c| c.get("guid"))
                    .and_then(|g| g.as_str())
            {
                let guid = guid.to_string();
                let connection = self.connection();
                crate::task::spawn(async move {
                    use crate::server::connection::ConnectionExt;
                    if let Ok(ctx) = connection.get_typed::<BrowserContext>(&guid).await {
                        for handler in handlers {
                            if let Err(e) = handler(ctx.clone()).await {
                                tracing::warn!("Browser context handler error: {}", e);
                            }
                        }
                    }
                });
            }
        }
        self.base.on_event(method, params)
    }

    fn was_collected(&self) -> bool {
        self.base.was_collected()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl std::fmt::Debug for Browser {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Browser")
            .field("guid", &self.guid())
            .field("name", &self.name)
            .field("version", &self.version)
            .finish()
    }
}

// Note: Browser is exercised by integration tests rather than unit tests,
// because it requires a real Connection with an object registry, protocol
// messages from the server, and BrowserType::launch() to create the object.
// See crates/playwright/tests/integration/browser.rs.

#[cfg(test)]
mod close_options_tests {
    use super::*;
    use crate::protocol_spec::{BROWSER, command_parameters, keys};
    use serde_json::json;

    #[test]
    fn close_options_send_only_a_set_reason_under_the_driver_spelling() {
        assert_eq!(
            serde_json::to_value(BrowserCloseOptions::default()).unwrap(),
            json!({})
        );
        let sent = serde_json::to_value(BrowserCloseOptions::default().reason("done")).unwrap();
        assert_eq!(sent, json!({"reason": "done"}));
        assert!(keys(&sent).is_subset(&command_parameters(BROWSER, "close")));
    }
}

#[cfg(test)]
pub(crate) mod close_tests {
    use super::*;
    use crate::server::connection::Connection;
    use crate::server::connection::tests::{CapturingSender, IdleReceiver, create, message};
    use serde_json::json;
    use std::time::Duration;

    // Guards against a wait after the reply, which the crate used to add on
    // Windows when `CI` was set. The driver replies once a browser it launched
    // has exited, so there is nothing left to wait for. Only the Windows CI
    // job would catch that form of it again.
    #[tokio::test]
    async fn close_returns_as_soon_as_the_driver_replies() {
        let (wire_tx, mut wire_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_server_tx, message_rx) = tokio::sync::mpsc::channel(1);
        let connection = Arc::new(Connection::new(
            CapturingSender(wire_tx),
            IdleReceiver,
            message_rx,
        ));
        for created in [
            create(
                "",
                "BrowserType",
                "chromium",
                json!({ "name": "chromium", "executablePath": "/chromium" }),
            ),
            create(
                "chromium",
                "Browser",
                "browser",
                json!({ "name": "chromium", "version": "1.0" }),
            ),
        ] {
            connection.dispatch(message(created)).await.unwrap();
        }
        let browser: Browser = connection.get_typed("browser").await.unwrap();

        let closing = crate::task::spawn(async move { browser.close().await });
        let request = tokio::time::timeout(Duration::from_secs(5), wire_rx.recv())
            .await
            .expect("close is sent")
            .expect("the wire is open");
        assert_eq!(request["method"], "close");
        let reply = json!({ "id": request["id"], "result": {} });
        connection.dispatch(message(reply)).await.unwrap();

        tokio::time::timeout(Duration::from_millis(400), closing)
            .await
            .expect("close waits for nothing after the reply")
            .expect("close does not panic")
            .expect("close succeeds");
    }

    /// A route pattern the scripted driver answers with an error.
    pub(crate) const REFUSED_PATTERN: &str = "**/refused";

    /// A browser on a connection whose driver creates the contexts and pages
    /// asked for and answers anything else with nothing, and the calls that
    /// `close`, `runBeforeUnload`, `setTestIdAttributeName`, `harClose`
    /// and `continue` made, as `method guid`. A HAR's id is the path it was opened from.
    pub(crate) async fn driven_browser() -> (
        Arc<Connection>,
        Browser,
        tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        browser_driven_by(true).await
    }

    /// [`driven_browser`], whose driver answers `newPage` with an error unless
    /// it `opens_pages`.
    async fn browser_driven_by(
        opens_pages: bool,
    ) -> (
        Arc<Connection>,
        Browser,
        tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) {
        let (wire_tx, mut wire_rx) = tokio::sync::mpsc::unbounded_channel();
        let (server_tx, message_rx) = tokio::sync::mpsc::channel(16);
        let connection = Arc::new(Connection::new(
            CapturingSender(wire_tx),
            IdleReceiver,
            message_rx,
        ));
        for created in [
            create(
                "",
                "BrowserType",
                "chromium",
                json!({ "name": "chromium", "executablePath": "/chromium" }),
            ),
            create(
                "chromium",
                "Browser",
                "browser",
                json!({ "name": "chromium", "version": "1.0" }),
            ),
            create("", "LocalUtils", "localUtils", json!({})),
        ] {
            connection.dispatch(message(created)).await.unwrap();
        }
        let browser: Browser = connection.get_typed("browser").await.unwrap();
        let running = Arc::clone(&connection);
        crate::task::spawn(async move { running.run().await });

        let (calls_tx, calls) = tokio::sync::mpsc::unbounded_channel();
        crate::task::spawn(async move {
            while let Some(request) = wire_rx.recv().await {
                let method = request["method"].as_str().unwrap();
                let mut replies = vec![];
                let mut result = json!({});
                let refused = match method {
                    "newPage" if !opens_pages => Some("no page"),
                    "setNetworkInterceptionPatterns"
                        if request["params"].to_string().contains(REFUSED_PATTERN) =>
                    {
                        Some("no route")
                    }
                    _ => None,
                };
                if let Some(message) = refused {
                    let error = json!({ "error": { "name": "Error", "message": message } });
                    let reply = json!({ "id": request["id"], "error": error });
                    server_tx.send(reply).await.unwrap();
                    continue;
                }
                match method {
                    "newContext" => {
                        replies.push(create("browser", "BrowserContext", "context", json!({})));
                        result = json!({ "context": { "guid": "context" } });
                    }
                    "newPage" => {
                        let frame = json!({ "url": "about:blank", "loadStates": [] });
                        let page = json!({ "mainFrame": { "guid": "frame" } });
                        replies.push(create("context", "Frame", "frame", frame));
                        replies.push(create("context", "Page", "page", page));
                        result = json!({ "page": { "guid": "page" } });
                    }
                    "harOpen" => result = json!({ "harId": request["params"]["file"] }),
                    "close"
                    | "runBeforeUnload"
                    | "setTestIdAttributeName"
                    | "harClose"
                    | "continue" => {
                        let call = format!("{method} {}", request["guid"].as_str().unwrap());
                        calls_tx.send((call, request["params"].clone())).unwrap();
                    }
                    _ => {}
                }
                replies.push(json!({ "id": request["id"], "result": result }));
                for reply in replies {
                    server_tx.send(reply).await.unwrap();
                }
            }
        });
        (connection, browser, calls)
    }

    /// What closing `page` with `options` sends.
    async fn sent_by_closing(
        page: &Page,
        options: crate::protocol::PageCloseOptions,
        calls: &mut tokio::sync::mpsc::UnboundedReceiver<(String, Value)>,
    ) -> (String, Value) {
        tokio::time::timeout(Duration::from_secs(5), page.close_with_options(options))
            .await
            .expect("the page closes")
            .unwrap();
        calls.try_recv().expect("closing the page sends a call")
    }

    #[tokio::test]
    async fn closing_a_page_of_its_own_closes_its_context() {
        let (_, browser, mut calls) = driven_browser().await;
        let page = browser.new_page().await.unwrap();
        let options = crate::protocol::PageCloseOptions::default().reason("done");

        let sent = sent_by_closing(&page, options, &mut calls).await;

        assert_eq!(sent, ("close context".into(), json!({ "reason": "done" })));
        assert!(page.is_closed());
        assert!(calls.try_recv().is_err(), "closing the context is enough");
    }

    #[tokio::test]
    async fn closing_a_context_its_page_already_closed_does_nothing() {
        let (_, browser, mut calls) = driven_browser().await;
        let page = browser.new_page().await.unwrap();
        let context = page.context().unwrap();
        sent_by_closing(&page, Default::default(), &mut calls).await;

        context.close().await.unwrap();

        let sent = calls.try_recv();
        assert!(sent.is_err(), "{sent:?}");
    }

    #[tokio::test]
    async fn a_context_that_closed_itself_gets_no_selector_updates() {
        let (connection, browser, mut calls) = driven_browser().await;
        let context = browser.new_context().await.unwrap();
        let selectors = context.connection().selectors();
        selectors.set_test_id_attribute("data-open").await.unwrap();
        let (sent, _) = calls.try_recv().expect("an open context is updated");
        assert_eq!(sent, "setTestIdAttributeName context");

        let closed = json!({ "guid": "context", "method": "close", "params": {} });
        connection.dispatch(message(closed)).await.unwrap();
        selectors
            .set_test_id_attribute("data-closed")
            .await
            .unwrap();

        let sent = calls.try_recv();
        assert!(sent.is_err(), "{sent:?}");
    }

    #[tokio::test]
    async fn closing_a_page_of_a_shared_context_closes_only_the_page() {
        let (_, browser, mut calls) = driven_browser().await;
        let context = browser.new_context().await.unwrap();
        let page = context.new_page().await.unwrap();

        let sent = sent_by_closing(&page, Default::default(), &mut calls).await;

        assert_eq!(sent, ("close page".into(), json!({})));
        assert!(!context.is_closed());
    }

    #[tokio::test]
    async fn closing_a_popup_leaves_its_openers_context_open() {
        let (connection, browser, mut calls) = driven_browser().await;
        let opener = browser.new_page().await.unwrap();
        let popup = json!({ "mainFrame": { "guid": "frame" } });
        let created = create("context", "Page", "popup", popup);
        connection.dispatch(message(created)).await.unwrap();
        let popup: Page = connection.get_typed("popup").await.unwrap();

        let sent = sent_by_closing(&popup, Default::default(), &mut calls).await;

        assert_eq!(sent, ("close popup".into(), json!({})));
        assert!(!opener.is_closed());
    }

    #[tokio::test]
    async fn a_page_of_its_own_still_runs_its_beforeunload_handlers() {
        let (_, browser, mut calls) = driven_browser().await;
        let page = browser.new_page().await.unwrap();
        let options = crate::protocol::PageCloseOptions::default().run_before_unload(true);

        let sent = sent_by_closing(&page, options, &mut calls).await;

        assert_eq!(sent, ("runBeforeUnload page".into(), json!({})));
        assert!(!page.is_closed());
    }

    #[tokio::test]
    async fn closing_a_page_that_already_closed_itself_closes_its_context() {
        let (connection, browser, mut calls) = driven_browser().await;
        let page = browser.new_page().await.unwrap();
        for method in ["close", "__dispose__"] {
            let event = json!({ "guid": "page", "method": method, "params": {} });
            connection.dispatch(message(event)).await.unwrap();
        }
        assert!(page.is_closed());

        let sent = sent_by_closing(&page, Default::default(), &mut calls).await;

        assert_eq!(sent, ("close context".into(), json!({})));
    }

    #[tokio::test]
    async fn a_page_that_fails_to_open_leaves_no_context_behind() {
        let (_, browser, mut calls) = browser_driven_by(false).await;

        let error = browser.new_page().await.unwrap_err();

        assert!(error.to_string().contains("no page"), "{error:?}");
        let sent = calls.try_recv().expect("the context is closed");
        assert_eq!(sent, ("close context".into(), json!({})));
    }

    #[tokio::test]
    async fn a_context_made_for_one_page_refuses_another() {
        let (_, browser, _calls) = driven_browser().await;
        let page = browser.new_page().await.unwrap();

        let second = page.context().unwrap().new_page().await;

        assert!(
            matches!(&second, Err(crate::error::Error::InvalidArgument(m)) if m.contains("new_context")),
            "{second:?}"
        );
    }
}
