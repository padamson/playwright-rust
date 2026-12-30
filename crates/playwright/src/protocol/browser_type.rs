// Copyright 2026 Paul Adamson
// Licensed under the Apache License, Version 2.0
//
// BrowserType - Represents a browser type (Chromium, Firefox, WebKit)
//
// Reference:
// - Python: playwright-python/playwright/_impl/_browser_type.py
// - Protocol: protocol.yml (BrowserType interface)

use crate::api::{ConnectOptions, ConnectOverCdpOptions, LaunchOptions};
use crate::error::Result;
use crate::protocol::har_options::HarStart;
use crate::protocol::{Browser, BrowserContext, BrowserContextOptions};
use crate::server::channel::Channel;
use crate::server::channel_owner::{ChannelOwner, ChannelOwnerImpl, ParentOrConnection};
use crate::server::connection::{ConnectionExt, ConnectionLike};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;

/// BrowserType represents a browser engine (Chromium, Firefox, or WebKit).
///
/// Each Playwright instance provides three BrowserType objects accessible via:
/// - `playwright.chromium()`
/// - `playwright.firefox()`
/// - `playwright.webkit()`
///
/// BrowserType provides three main modes:
/// 1. **Launch**: Creates a new browser instance
/// 2. **Launch Persistent Context**: Creates browser + context with persistent storage
/// 3. **Connect**: Connects to an existing remote browser instance
///
/// # Example
///
/// ```no_run
/// # use playwright_rs::protocol::Playwright;
/// # use playwright_rs::api::LaunchOptions;
/// # use playwright_rs::protocol::BrowserContextOptions;
/// # #[tokio::main]
/// # async fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let playwright = Playwright::launch().await?;
/// let chromium = playwright.chromium();
///
/// // Verify browser type info
/// assert_eq!(chromium.name(), "chromium");
/// assert!(!chromium.executable_path().is_empty());
///
/// // === Standard Launch ===
/// // Launch with default options
/// let browser1 = chromium.launch().await?;
/// assert_eq!(browser1.name(), "chromium");
/// assert!(!browser1.version().is_empty());
/// browser1.close().await?;
///
/// // === Remote Connection ===
/// // Connect to a remote browser (e.g., started with `npx playwright launch-server`)
/// // let browser3 = chromium.connect("ws://localhost:3000", None).await?;
/// // browser3.close().await?;
///
/// // === CDP Connection (Chromium only) ===
/// // Connect to a Chrome instance with remote debugging enabled
/// // let browser4 = chromium.connect_over_cdp("http://localhost:9222", None).await?;
/// // browser4.close().await?;
///
/// // === Persistent Context Launch ===
/// // Launch with persistent storage (cookies, local storage, etc.)
/// let context = chromium
///     .launch_persistent_context("/tmp/user-data")
///     .await?;
/// let page = context.new_page().await?;
/// page.goto("https://example.com", None).await?;
/// context.close().await?; // Closes browser too
///
/// // === App Mode (Standalone Window) ===
/// // Launch as a standalone application window
/// let app_options = BrowserContextOptions::builder()
///     .args(vec!["--app=https://example.com".to_string()])
///     .headless(true) // Set to true for CI, but app mode is typically headed
///     .build();
///
/// let app_context = chromium
///     .launch_persistent_context_with_options("/tmp/app-data", app_options)
///     .await?;
/// // Browser opens directly to URL without address bar
/// app_context.close().await?;
/// # Ok(())
/// # }
/// ```
///
/// See: <https://playwright.dev/docs/api/class-browsertype>
#[derive(Clone)]
pub struct BrowserType {
    /// Base ChannelOwner implementation
    base: ChannelOwnerImpl,
    /// Browser name ("chromium", "firefox", or "webkit")
    name: String,
    /// Path to browser executable
    executable_path: String,
}

impl BrowserType {
    /// Creates a new BrowserType object from protocol initialization.
    ///
    /// Called by the object factory when server sends __create__ message.
    ///
    /// # Arguments
    /// * `parent` - Parent (Connection for root objects, or another ChannelOwner)
    /// * `type_name` - Protocol type name ("BrowserType")
    /// * `guid` - Unique GUID from server (e.g., "browserType@chromium")
    /// * `initializer` - Initial state with name and executablePath
    pub fn new(
        parent: ParentOrConnection,
        type_name: String,
        guid: Arc<str>,
        initializer: Value,
    ) -> Result<Self> {
        let base = ChannelOwnerImpl::new(parent, type_name, guid, initializer.clone());

        // Extract fields from initializer
        let name = initializer["name"]
            .as_str()
            .ok_or_else(|| {
                crate::error::Error::ProtocolError(
                    "BrowserType initializer missing 'name'".to_string(),
                )
            })?
            .to_string();

        let executable_path = initializer["executablePath"]
            .as_str()
            .unwrap_or_default() // executablePath might be optional/empty for remote connection objects
            .to_string();

        Ok(Self {
            base,
            name,
            executable_path,
        })
    }

    /// Returns the browser name ("chromium", "firefox", or "webkit").
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Returns the path to the browser executable.
    pub fn executable_path(&self) -> &str {
        &self.executable_path
    }

    /// Launches a browser instance with default options.
    ///
    /// This is equivalent to calling `launch_with_options(LaunchOptions::default())`.
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser executable not found
    /// - Launch timeout (default three minutes, [`DEFAULT_LAUNCH_TIMEOUT_MS`](crate::DEFAULT_LAUNCH_TIMEOUT_MS))
    /// - Browser process fails to start
    ///
    /// See: <https://playwright.dev/docs/api/class-browsertype#browser-type-launch>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name()))]
    pub async fn launch(&self) -> Result<Browser> {
        self.launch_with_options(LaunchOptions::default()).await
    }

    /// Launches a browser instance with custom options.
    ///
    /// # Arguments
    ///
    /// * `options` - Launch options (headless, args, etc.)
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser executable not found
    /// - Launch timeout
    /// - Invalid options
    /// - Browser process fails to start
    ///
    /// See: <https://playwright.dev/docs/api/class-browsertype#browser-type-launch>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name()))]
    pub async fn launch_with_options(&self, options: LaunchOptions) -> Result<Browser> {
        // Normalize options for protocol transmission
        let params = options.normalize();

        // Send launch RPC to server
        let response: LaunchResponse = self.base.channel().send("launch", params).await?;

        // Get browser object from registry and downcast
        let browser: Browser = self
            .connection()
            .get_typed::<Browser>(&response.browser.guid)
            .await?;

        Ok(browser)
    }

    /// Launches a browser with persistent storage using default options.
    ///
    /// Returns a persistent browser context. Closing this context will automatically
    /// close the browser.
    ///
    /// This method is useful for:
    /// - Preserving authentication state across sessions
    /// - Testing with real user profiles
    /// - Creating standalone applications with app mode
    /// - Simulating real user behavior with cookies and storage
    ///
    /// # Arguments
    ///
    /// * `user_data_dir` - Path to a user data directory (stores cookies, local storage)
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser executable not found
    /// - Launch timeout (default three minutes, [`DEFAULT_LAUNCH_TIMEOUT_MS`](crate::DEFAULT_LAUNCH_TIMEOUT_MS))
    /// - Browser process fails to start
    /// - User data directory cannot be created
    ///
    /// See: <https://playwright.dev/docs/api/class-browsertype#browser-type-launch-persistent-context>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name()))]
    pub async fn launch_persistent_context(
        &self,
        user_data_dir: impl Into<String>,
    ) -> Result<BrowserContext> {
        self.launch_persistent_context_with_options(user_data_dir, BrowserContextOptions::default())
            .await
    }

    /// Launches a browser with persistent storage and custom options.
    ///
    /// Returns a persistent browser context with the specified configuration.
    /// Closing this context will automatically close the browser.
    ///
    /// This method accepts both launch options (headless, args, etc.) and context
    /// options (viewport, locale, etc.) in a single BrowserContextOptions struct.
    ///
    /// # Arguments
    ///
    /// * `user_data_dir` - Path to a user data directory (stores cookies, local storage)
    /// * `options` - Combined launch and context options
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Browser executable not found
    /// - Launch timeout
    /// - Invalid options
    /// - Browser process fails to start
    /// - User data directory cannot be created
    ///
    /// See: <https://playwright.dev/docs/api/class-browsertype#browser-type-launch-persistent-context>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name()))]
    pub async fn launch_persistent_context_with_options(
        &self,
        user_data_dir: impl Into<String>,
        mut options: BrowserContextOptions,
    ) -> Result<BrowserContext> {
        // `recordHar` is not a driver parameter. As in the other language
        // bindings, the HAR starts once the context exists and is written
        // when it closes.
        let option_har = options
            .record_har
            .take()
            .map(HarStart::from_record_har)
            .transpose()?;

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

        // Convert options to JSON with userDataDir
        let mut params = serde_json::to_value(&options).map_err(|e| {
            crate::error::Error::ProtocolError(format!(
                "Failed to serialize context options: {}",
                e
            ))
        })?;

        // Add userDataDir to params
        params["userDataDir"] = serde_json::json!(user_data_dir.into());

        // Set default timeout if not specified (required in Playwright 1.56.1+)
        if params.get("timeout").is_none() {
            params["timeout"] = serde_json::json!(crate::DEFAULT_LAUNCH_TIMEOUT_MS);
        }

        // Convert bool ignoreDefaultArgs to ignoreAllDefaultArgs
        // (matches playwright-python's parameter normalization)
        if let Some(ignore) = params.get("ignoreDefaultArgs")
            && let Some(b) = ignore.as_bool()
        {
            if b {
                params["ignoreAllDefaultArgs"] = serde_json::json!(true);
            }
            if let Some(obj) = params.as_object_mut() {
                obj.remove("ignoreDefaultArgs");
            }
        }

        // Send launchPersistentContext RPC to server
        let response: LaunchPersistentContextResponse = self
            .base
            .channel()
            .send("launchPersistentContext", params)
            .await?;

        // Get context object from registry and downcast
        let context: BrowserContext = self
            .connection()
            .get_typed::<BrowserContext>(&response.context.guid)
            .await?;

        // Register with Selectors coordinator
        let selectors = self.connection().selectors();
        if let Err(e) = selectors.add_context(context.channel().clone()).await {
            tracing::warn!("Failed to register BrowserContext with Selectors: {}", e);
        }
        if let Some(har) = option_har {
            context.start_option_har(har).await?;
        }

        Ok(context)
    }
    /// Connects to an existing browser instance.
    ///
    /// The server must run the major and minor version of Playwright that
    /// this crate bundles ([`PLAYWRIGHT_VERSION`](crate::PLAYWRIGHT_VERSION)),
    /// as Playwright requires of every client. An older server can ignore
    /// options this crate sends.
    ///
    /// # Arguments
    /// * `ws_endpoint` - A WebSocket endpoint to connect to.
    /// * `options` - Connection options.
    ///
    /// # Errors
    /// Returns error if the connection or its handshake fails, or if the two
    /// together outlast the `timeout` option.
    ///
    /// See: <https://playwright.dev/docs/api/class-browsertype#browser-type-connect>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name(), url = %crate::loggable::endpoint(ws_endpoint)))]
    pub async fn connect(
        &self,
        ws_endpoint: &str,
        options: impl Into<Option<ConnectOptions>>,
    ) -> Result<Browser> {
        let options = options.into().unwrap_or_default();

        // Get timeout (default 30 seconds, 0 = no timeout)
        let timeout_ms = options.timeout.unwrap_or(30000.0);

        let connecting = Self::connect_to_server(ws_endpoint, options.headers);
        if timeout_ms > 0.0 {
            let timeout = std::time::Duration::from_millis(timeout_ms as u64);
            tokio::time::timeout(timeout, connecting)
                .await
                .map_err(|_| {
                    crate::error::Error::Timeout(format!(
                        "Connection to {} timed out after {} ms",
                        crate::loggable::endpoint(ws_endpoint),
                        timeout_ms
                    ))
                })?
        } else {
            connecting.await
        }
    }

    /// [`connect`](Self::connect) with no time limit. Dropping it closes the
    /// connection.
    async fn connect_to_server(
        ws_endpoint: &str,
        headers: Option<std::collections::HashMap<String, String>>,
    ) -> Result<Browser> {
        use crate::server::connection::Connection;
        use crate::server::transport::WebSocketTransport;

        // 1. Connect to WebSocket
        tracing::debug!(
            "Connecting to remote browser at {}",
            crate::loggable::endpoint(ws_endpoint)
        );

        let (transport, message_rx) = WebSocketTransport::connect(ws_endpoint, headers).await?;
        let (sender, receiver) = transport.into_parts();

        // 2. Create Connection
        let connection = Arc::new(Connection::new(sender, receiver, message_rx));

        // 3. Start message loop
        let conn_for_loop = Arc::clone(&connection);
        crate::task::spawn_detached(async move {
            conn_for_loop.run().await;
        });
        let unfinished = CloseUnfinished(Some(Arc::clone(&connection)));

        // 4. Initialize Playwright
        // This exchanges the "initialize" message and returns the root Playwright object
        let playwright_obj = connection.initialize().await?;

        // 5. Get pre-launched browser from initializer
        // The server sends a "preLaunchedBrowser" field in the Playwright object's initializer
        let initializer = playwright_obj.initializer();

        let browser_guid = initializer["preLaunchedBrowser"]["guid"]
            .as_str()
            .ok_or_else(|| {
                 crate::error::Error::ProtocolError(
                     "Remote server did not return a pre-launched browser. Ensure server was launched in server mode.".to_string()
                 )
            })?;

        // 6. Get the existing Browser object and downcast
        let browser: Browser = connection.get_typed::<Browser>(browser_guid).await?;

        unfinished.finish();
        browser.close_with_connection(connection);
        Ok(browser)
    }

    /// Connects to a browser over the Chrome DevTools Protocol.
    ///
    /// This method is only supported for Chromium. It connects to an existing Chrome
    /// instance that exposes a CDP endpoint (e.g., `--remote-debugging-port`), or to
    /// CDP-compatible services like browserless.
    ///
    /// Unlike `connect()`, which uses Playwright's proprietary WebSocket protocol,
    /// this method connects directly via CDP. The Playwright server manages the CDP
    /// connection internally.
    ///
    /// # Arguments
    /// * `endpoint_url` - A CDP endpoint URL (e.g., `http://localhost:9222` or
    ///   `ws://localhost:9222/devtools/browser/...`), or a browser channel name
    ///   such as `chrome` or `msedge` to connect to that browser with remote
    ///   debugging enabled in its default user data directory. On Linux the
    ///   driver looks for that directory in `CHROME_USER_DATA_DIR` when set,
    ///   then under `CHROME_CONFIG_HOME`, `XDG_CONFIG_HOME`, or `~/.config`.
    /// * `options` - Optional connection options.
    ///
    /// # Errors
    /// Returns error if:
    /// - Called on a non-Chromium browser type
    /// - Connection to the CDP endpoint fails
    /// - Connection timeout
    ///
    /// See: <https://playwright.dev/docs/api/class-browsertype#browser-type-connect-over-cdp>
    #[tracing::instrument(level = "info", skip_all, fields(name = %self.name(), url = %crate::loggable::endpoint(endpoint_url)))]
    pub async fn connect_over_cdp(
        &self,
        endpoint_url: &str,
        options: impl Into<Option<ConnectOverCdpOptions>>,
    ) -> Result<Browser> {
        let options = options.into();
        // connect_over_cdp is Chromium-only
        if self.name() != "chromium" {
            return Err(crate::error::Error::ProtocolError(
                "Connecting over CDP is only supported in Chromium.".to_string(),
            ));
        }

        let options = options.unwrap_or_default();

        // Convert headers from HashMap to array of {name, value} objects
        let headers_array = options.headers.map(|h| {
            h.into_iter()
                .map(|(name, value)| HeaderEntry { name, value })
                .collect::<Vec<_>>()
        });

        let params = ConnectOverCdpParams {
            endpoint_url: endpoint_url.to_string(),
            headers: headers_array,
            slow_mo: options.slow_mo,
            no_defaults: options.no_defaults,
            artifacts_dir: options.artifacts_dir,
            timeout: options.timeout.unwrap_or(crate::DEFAULT_LAUNCH_TIMEOUT_MS),
        };

        // Send connectOverCDP RPC to the local Playwright server
        let response: ConnectOverCdpResponse = self
            .base
            .channel()
            .send("connectOverCDP", params)
            .await
            .map_err(|e| crate::loggable::connect_error(e, endpoint_url))?;

        // Get browser object from registry and downcast
        let browser: Browser = self
            .connection()
            .get_typed::<Browser>(&response.browser.guid)
            .await?;

        Ok(browser)
    }
}

/// Closes a connection whose handshake fails or is abandoned, which nothing
/// else can reach.
struct CloseUnfinished(Option<Arc<crate::server::connection::Connection>>);

impl CloseUnfinished {
    fn finish(mut self) {
        self.0 = None;
    }
}

impl Drop for CloseUnfinished {
    fn drop(&mut self) {
        if let Some(connection) = &self.0 {
            connection.start_close("connecting did not finish");
        }
    }
}

/// Response from BrowserType.launch() protocol call
#[derive(Debug, Deserialize, Serialize)]
struct LaunchResponse {
    browser: BrowserRef,
}

/// Response from BrowserType.launchPersistentContext() protocol call
#[derive(Debug, Deserialize, Serialize)]
struct LaunchPersistentContextResponse {
    context: ContextRef,
}

/// Reference to a Browser object in the protocol
#[derive(Debug, Deserialize, Serialize)]
struct BrowserRef {
    #[serde(
        serialize_with = "crate::server::connection::serialize_arc_str",
        deserialize_with = "crate::server::connection::deserialize_arc_str"
    )]
    guid: Arc<str>,
}

/// Reference to a BrowserContext object in the protocol
#[derive(Debug, Deserialize, Serialize)]
struct ContextRef {
    #[serde(
        serialize_with = "crate::server::connection::serialize_arc_str",
        deserialize_with = "crate::server::connection::deserialize_arc_str"
    )]
    guid: Arc<str>,
}

/// Parameters for BrowserType.connectOverCDP() protocol call
#[derive(Debug, Serialize)]
struct ConnectOverCdpParams {
    #[serde(rename = "endpointURL")]
    endpoint_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    headers: Option<Vec<HeaderEntry>>,
    #[serde(rename = "slowMo", skip_serializing_if = "Option::is_none")]
    slow_mo: Option<f64>,
    #[serde(rename = "noDefaults", skip_serializing_if = "Option::is_none")]
    no_defaults: Option<bool>,
    #[serde(rename = "artifactsDir", skip_serializing_if = "Option::is_none")]
    artifacts_dir: Option<String>,
    timeout: f64,
}

/// A single HTTP header as {name, value} for the connectOverCDP protocol
#[derive(Debug, Serialize)]
struct HeaderEntry {
    name: String,
    value: String,
}

/// Response from BrowserType.connectOverCDP() protocol call
#[derive(Debug, Deserialize)]
struct ConnectOverCdpResponse {
    browser: BrowserRef,
    #[serde(rename = "defaultContext")]
    #[allow(dead_code)]
    default_context: Option<ContextRef>,
}

impl ChannelOwner for BrowserType {
    fn guid(&self) -> &str {
        self.base.guid()
    }

    fn type_name(&self) -> &str {
        self.base.type_name()
    }

    fn parent(&self) -> Option<Arc<dyn ChannelOwner>> {
        self.base.parent()
    }

    fn connection(&self) -> Arc<dyn ConnectionLike> {
        self.base.connection()
    }

    fn initializer(&self) -> &Value {
        self.base.initializer()
    }

    fn channel(&self) -> &Channel {
        self.base.channel()
    }

    fn dispose(&self, reason: crate::server::channel_owner::DisposeReason) {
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
        self.base.on_event(method, params)
    }

    fn was_collected(&self) -> bool {
        self.base.was_collected()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

impl std::fmt::Debug for BrowserType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BrowserType")
            .field("guid", &self.guid())
            .field("name", &self.name)
            .field("executable_path", &self.executable_path)
            .finish()
    }
}

// Note: BrowserType testing is done via integration tests since it requires:
// - A real Connection with object registry
// - Protocol messages from the server
// See: crates/playwright-core/tests/connection_integration.rs

#[cfg(test)]
mod connect_over_cdp_params_tests {
    use super::ConnectOverCdpParams;

    #[test]
    fn serializes_artifacts_dir_as_camelcase_when_set() {
        let params = ConnectOverCdpParams {
            endpoint_url: "http://localhost:9222".to_string(),
            headers: None,
            slow_mo: None,
            no_defaults: None,
            artifacts_dir: Some("/tmp/artifacts".to_string()),
            timeout: 30000.0,
        };
        let v = serde_json::to_value(&params).unwrap();
        assert_eq!(v["artifactsDir"], "/tmp/artifacts");
        assert_eq!(v["endpointURL"], "http://localhost:9222");
    }

    #[test]
    fn omits_artifacts_dir_when_unset() {
        let params = ConnectOverCdpParams {
            endpoint_url: "http://localhost:9222".to_string(),
            headers: None,
            slow_mo: None,
            no_defaults: None,
            artifacts_dir: None,
            timeout: 30000.0,
        };
        let v = serde_json::to_value(&params).unwrap();
        assert!(v.get("artifactsDir").is_none());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{BrowserContext, Page};
    use crate::server::connection::Connection;
    use crate::server::connection::tests::{CapturingSender, IdleReceiver, create, message};
    use serde_json::json;
    use std::time::Duration;

    /// The method and the browser args that `launch` puts on the wire.
    async fn sent_by<T>(launch: impl AsyncFnOnce(BrowserType) -> Result<T>) -> (Value, Value) {
        let (wire_tx, mut wire_rx) = tokio::sync::mpsc::unbounded_channel();
        let (_server_tx, message_rx) = tokio::sync::mpsc::channel(1);
        let connection = Arc::new(Connection::new(
            CapturingSender(wire_tx),
            IdleReceiver,
            message_rx,
        ));
        let created = create(
            "",
            "BrowserType",
            "chromium",
            json!({ "name": "chromium", "executablePath": "/chromium" }),
        );
        connection.dispatch(message(created)).await.unwrap();
        let chromium: BrowserType = connection.get_typed("chromium").await.unwrap();

        let request = tokio::select! {
            request = wire_rx.recv() => request.expect("the wire is open"),
            outcome = launch(chromium) => panic!("the launch ended early: {:?}", outcome.err()),
            () = tokio::time::sleep(Duration::from_secs(5)) => panic!("no launch was sent"),
        };
        (request["method"].clone(), request["params"]["args"].clone())
    }

    // Each of these guards against args the caller did not ask for, which the
    // crate used to add on Windows when `CI` was set. Only the Windows CI job
    // would catch that form of it again.

    #[tokio::test]
    async fn launch_sends_only_the_callers_args() {
        let without = sent_by(async |chromium| chromium.launch().await).await;
        let options = LaunchOptions::default().args(vec!["--mute-audio".into()]);
        let with = sent_by(async |chromium| chromium.launch_with_options(options).await).await;

        assert_eq!(without, (json!("launch"), Value::Null));
        assert_eq!(with, (json!("launch"), json!(["--mute-audio"])));
    }

    #[tokio::test]
    async fn launch_persistent_context_sends_only_the_callers_args() {
        let without =
            sent_by(async |chromium| chromium.launch_persistent_context("/data").await).await;
        let options = BrowserContextOptions::builder()
            .args(vec!["--mute-audio".into()])
            .build();
        let with = sent_by(async |chromium| {
            chromium
                .launch_persistent_context_with_options("/data", options)
                .await
        })
        .await;

        assert_eq!(without, (json!("launchPersistentContext"), Value::Null));
        assert_eq!(
            with,
            (json!("launchPersistentContext"), json!(["--mute-audio"]))
        );
    }

    /// How a client's WebSocket ended, as the server saw it.
    #[derive(Debug, PartialEq)]
    enum Left {
        WithCloseFrame,
        Abruptly,
    }

    /// What [`serve`] does with the client's `initialize`.
    enum Handshake {
        ServesABrowser,
        ServesNoBrowser,
        NeverAnswers(tokio::sync::oneshot::Sender<()>),
    }

    /// A browser server for one client, and how that client left. Like
    /// Playwright's, it answers `close` on the browser and does nothing else
    /// about it. It leaves every other call unanswered.
    async fn serve(mut handshake: Handshake) -> (String, tokio::task::JoinHandle<Left>) {
        use futures_util::{SinkExt, StreamExt};
        use tokio_tungstenite::tungstenite::Message as Frame;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("ws://{}", listener.local_addr().unwrap());
        let serving = crate::task::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut client = tokio_tungstenite::accept_async(stream).await.unwrap();
            while let Some(frame) = client.next().await {
                let request: Value = match frame {
                    Ok(Frame::Text(text)) => serde_json::from_str(&text).unwrap(),
                    Ok(Frame::Close(_)) => return Left::WithCloseFrame,
                    Ok(_) => continue,
                    Err(_) => return Left::Abruptly,
                };
                let mut replies = vec![];
                let mut result = json!({});
                match request["method"].as_str().unwrap() {
                    "initialize" => {
                        if let Handshake::NeverAnswers(asked) = handshake {
                            asked.send(()).unwrap();
                            handshake = Handshake::ServesNoBrowser;
                            continue;
                        }
                        let kinds = ["chromium", "firefox", "webkit"];
                        let mut playwright = json!({});
                        for kind in kinds {
                            replies.push(create(
                                "",
                                "BrowserType",
                                kind,
                                json!({ "name": kind, "executablePath": "/browser" }),
                            ));
                            playwright[kind] = json!({ "guid": kind });
                        }
                        if matches!(handshake, Handshake::ServesABrowser) {
                            replies.push(create(
                                "chromium",
                                "Browser",
                                "browser",
                                json!({ "name": "chromium", "version": "1.0" }),
                            ));
                            let frame = json!({ "url": "about:blank", "loadStates": [] });
                            let page = json!({ "mainFrame": { "guid": "frame" } });
                            replies.push(create("browser", "BrowserContext", "context", json!({})));
                            replies.push(create("context", "Frame", "frame", frame));
                            replies.push(create("context", "Page", "page", page));
                            playwright["preLaunchedBrowser"] = json!({ "guid": "browser" });
                        }
                        replies.push(create("", "Playwright", "playwright", playwright));
                        result = json!({ "playwright": { "guid": "playwright" } });
                    }
                    "close" if request["guid"] == "browser" => {}
                    _ => continue,
                }
                replies.push(json!({ "id": request["id"], "result": result }));
                for reply in replies {
                    client.send(Frame::text(reply.to_string())).await.unwrap();
                }
            }
            Left::Abruptly
        });
        (endpoint, serving)
    }

    /// A `BrowserType` to call `connect` on, whose own connection is idle.
    async fn chromium() -> BrowserType {
        let (wire_tx, _) = tokio::sync::mpsc::unbounded_channel();
        let (_, message_rx) = tokio::sync::mpsc::channel(1);
        let connection = Arc::new(Connection::new(
            CapturingSender(wire_tx),
            IdleReceiver,
            message_rx,
        ));
        let created = create(
            "",
            "BrowserType",
            "chromium",
            json!({ "name": "chromium", "executablePath": "/chromium" }),
        );
        connection.dispatch(message(created)).await.unwrap();
        connection.get_typed("chromium").await.unwrap()
    }

    async fn soon<T>(what: &str, future: impl Future<Output = T>) -> T {
        tokio::time::timeout(Duration::from_secs(5), future)
            .await
            .unwrap_or_else(|_| panic!("{what} within 5 s"))
    }

    #[tokio::test]
    async fn a_handshake_that_outlasts_the_connect_timeout_fails_and_disconnects() {
        let (asked, _asked) = tokio::sync::oneshot::channel();
        let (endpoint, serving) = serve(Handshake::NeverAnswers(asked)).await;
        let options = ConnectOptions::new().timeout(200.0);

        let connecting = chromium().await;
        let connected = soon("connect ends", connecting.connect(&endpoint, options)).await;

        let error = connected.map(|_| ()).unwrap_err();
        assert!(
            matches!(&error, crate::error::Error::Timeout(m) if m.contains("200 ms")),
            "{error:?}"
        );
        let left = soon("the server sees the client leave", serving).await;
        assert_eq!(left.unwrap(), Left::WithCloseFrame);
    }

    #[tokio::test]
    async fn connecting_logs_and_reports_no_secret_from_the_endpoint() {
        let (asked, _asked) = tokio::sync::oneshot::channel();
        let (server, _serving) = serve(Handshake::NeverAnswers(asked)).await;
        let host = server.strip_prefix("ws://").unwrap();
        let endpoint =
            format!("ws://user-secret:pass-secret@{host}/path-secret?token=query-secret");
        let options = ConnectOptions::new().timeout(200.0);

        let log = crate::loggable::tests::logged(async {
            let connected = chromium().await.connect(&endpoint, options).await;
            let error = connected.map(|_| ()).unwrap_err().to_string();
            assert!(error.contains(host), "{error}");
            assert!(!error.contains("secret"), "{error}");
        })
        .await;

        assert!(log.contains(host), "{log}");
        assert!(!log.contains("secret"), "{log}");
    }

    #[tokio::test]
    async fn connecting_over_cdp_logs_no_secret_from_the_endpoint() {
        let endpoint = "wss://user-secret:pass-secret@host.test/path-secret?token=query-secret";

        let log = crate::loggable::tests::logged(async {
            sent_by(async |chromium| chromium.connect_over_cdp(endpoint, None).await).await;
        })
        .await;

        assert!(log.contains("wss://host.test"), "{log}");
        assert!(!log.contains("secret"), "{log}");
    }

    #[tokio::test]
    async fn a_handshake_may_take_as_long_as_the_connect_timeout_allows() {
        for timeout in [0.0, 60_000.0] {
            let (asked, was_asked) = tokio::sync::oneshot::channel();
            let (endpoint, _serving) = serve(Handshake::NeverAnswers(asked)).await;
            let options = ConnectOptions::new().timeout(timeout);
            let chromium = chromium().await;
            let connecting =
                crate::task::spawn(async move { chromium.connect(&endpoint, options).await });
            soon("the handshake starts", was_asked).await.unwrap();

            tokio::time::pause();
            tokio::time::advance(Duration::from_secs(59)).await;
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }

            assert!(!connecting.is_finished(), "timeout {timeout} ended early");
            tokio::time::resume();
        }
    }

    #[tokio::test]
    async fn closing_a_connected_browser_disconnects_from_its_server() {
        let (endpoint, serving) = serve(Handshake::ServesABrowser).await;
        let browser = chromium().await.connect(&endpoint, None).await.unwrap();
        let (fired, mut disconnected) = tokio::sync::mpsc::unbounded_channel();
        browser
            .on_disconnected(move || {
                fired.send(()).unwrap();
                async { Ok(()) }
            })
            .await
            .unwrap();

        soon("close returns", browser.close()).await.unwrap();

        assert!(!browser.is_connected());
        let left = soon("the server sees the client leave", serving).await;
        assert_eq!(left.unwrap(), Left::WithCloseFrame);
        soon("on_disconnected fires", disconnected.recv()).await;
    }

    #[tokio::test]
    async fn closing_a_connected_browser_closes_its_contexts_and_pages() {
        let (endpoint, _serving) = serve(Handshake::ServesABrowser).await;
        let browser = chromium().await.connect(&endpoint, None).await.unwrap();
        let connection = browser.connection();
        let context: BrowserContext = connection.get_typed("context").await.unwrap();
        let page: Page = connection.get_typed("page").await.unwrap();
        let (fired, mut order) = tokio::sync::mpsc::unbounded_channel();
        let report = |what: &'static str| {
            let fired = fired.clone();
            move || {
                fired.send(what).unwrap();
                async { Ok(()) }
            }
        };
        browser.on_disconnected(report("browser")).await.unwrap();
        context.on_close(report("context")).await.unwrap();
        page.on_close(report("page")).await.unwrap();

        soon("close returns", browser.close()).await.unwrap();

        assert!(page.is_closed());
        assert!(context.is_closed());
        for expected in ["page", "context", "browser"] {
            let fired = soon("every handler fires", order.recv()).await;
            assert_eq!(fired, Some(expected));
        }
    }

    #[tokio::test]
    async fn a_page_being_closed_still_reports_it_when_its_browser_closes() {
        let (endpoint, _serving) = serve(Handshake::ServesABrowser).await;
        let browser = chromium().await.connect(&endpoint, None).await.unwrap();
        let page: Page = browser.connection().get_typed("page").await.unwrap();
        let (fired, mut closed) = tokio::sync::mpsc::unbounded_channel();
        page.on_close(move || {
            fired.send(()).unwrap();
            async { Ok(()) }
        })
        .await
        .unwrap();
        let closing = crate::task::spawn(async move { page.close().await });
        tokio::task::yield_now().await;

        soon("close returns", browser.close()).await.unwrap();

        soon("page.close ends", closing).await.unwrap().unwrap_err();
        soon("on_close fires", closed.recv()).await.unwrap();
    }

    #[tokio::test]
    async fn closing_a_connected_browser_twice_succeeds() {
        let (endpoint, _serving) = serve(Handshake::ServesABrowser).await;
        let browser = chromium().await.connect(&endpoint, None).await.unwrap();

        soon("the first close returns", browser.close())
            .await
            .unwrap();
        soon("the second close returns", browser.close())
            .await
            .unwrap();

        assert!(!browser.is_connected());
    }

    #[tokio::test]
    async fn a_call_that_closing_a_connected_browser_interrupts_reports_the_reason() {
        let (endpoint, _serving) = serve(Handshake::ServesABrowser).await;
        let browser = chromium().await.connect(&endpoint, None).await.unwrap();
        let calling = crate::task::spawn({
            let browser = browser.clone();
            async move { browser.new_context().await.map(|_| ()) }
        });
        tokio::task::yield_now().await;
        let options = crate::protocol::BrowserCloseOptions::default().reason("suite is over");

        soon("close returns", browser.close_with_options(options))
            .await
            .unwrap();

        let interrupted = soon("the call ends", calling).await.unwrap();
        let later = soon("a later call ends", browser.new_context())
            .await
            .map(|_| ());
        for outcome in [interrupted, later] {
            assert!(
                matches!(&outcome, Err(crate::error::Error::TargetClosed { context, .. })
                    if context == "suite is over"),
                "{outcome:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_failed_connect_disconnects_from_the_server() {
        let (endpoint, serving) = serve(Handshake::ServesNoBrowser).await;

        let outcome = chromium().await.connect(&endpoint, None).await;

        assert!(
            matches!(&outcome, Err(crate::error::Error::ProtocolError(m)) if m.contains("pre-launched browser")),
            "{:?}",
            outcome.err()
        );
        soon("the server sees the client leave", serving)
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn an_abandoned_connect_disconnects_from_the_server() {
        let (asked, was_asked) = tokio::sync::oneshot::channel();
        let (endpoint, serving) = serve(Handshake::NeverAnswers(asked)).await;
        let chromium = chromium().await;

        tokio::select! {
            outcome = chromium.connect(&endpoint, None) => panic!("{:?}", outcome.err()),
            asked = soon("the server is asked", was_asked) => asked.unwrap(),
        }

        soon("the server sees the client leave", serving)
            .await
            .unwrap();
    }
}
