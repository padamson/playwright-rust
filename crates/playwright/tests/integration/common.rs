use futures_util::FutureExt;
use playwright_rs::protocol::{Browser, BrowserContext, GotoOptions, Page, Playwright, WebSocket};
use std::path::PathBuf;
use std::sync::Once;

static INIT: Once = Once::new();

pub fn init_tracing() {
    INIT.call_once(|| {
        // Default to 'error' to keep tests quiet unless RUST_LOG is set
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("error"));

        let _ = tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_test_writer()
            .try_init();
    });
}

/// First navigation after a deliberately failed one, retried past the
/// error-page-commit interrupt.
///
/// A failed navigation can leave Chromium committing a
/// `chrome-error://chromewebdata/` page *after* `goto` has already returned
/// `Err`, and that commit legitimately interrupts an immediately-following
/// `goto` (upstream behavior, not a crate bug). Two error shapes are
/// retryable within the window: that interrupt, and a per-attempt timeout —
/// the attempt cap exists so one slow attempt cannot eat the whole window,
/// so hitting it must buy another attempt, not a panic. (Both arrive as
/// `Error::ProtocolError`; the crate never constructs `NavigationTimeout`.)
/// Anything else panics immediately with the context, attempt count, and
/// elapsed time, so a real goto regression cannot hide inside the window.
/// Every retry is logged at warn, with a capped exponential backoff so a
/// wedged page produces dozens of attempts in the log, not hundreds.
pub async fn goto_recovering(page: &Page, url: &str, context: &str) {
    const RECOVERY_WINDOW: std::time::Duration = std::time::Duration::from_secs(10);
    const ATTEMPT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
    const BACKOFF_CAP: std::time::Duration = std::time::Duration::from_millis(250);

    let start = tokio::time::Instant::now();
    let mut attempts = 0u32;
    let mut backoff = std::time::Duration::from_millis(25);
    loop {
        attempts += 1;
        match page
            .goto(url, Some(GotoOptions::new().timeout(ATTEMPT_TIMEOUT)))
            .await
        {
            Ok(_) => {
                tracing::info!(
                    "{context}: recovered in {attempts} attempt(s), {:?}",
                    start.elapsed()
                );
                return;
            }
            Err(e) => {
                let retryable = matches!(
                    &e,
                    playwright_rs::Error::ProtocolError(m)
                        if m.contains("interrupted by another navigation")
                            || (m.contains("Timeout") && m.contains("exceeded"))
                );
                assert!(
                    retryable,
                    "{context}: navigation failed for a non-retryable reason after \
                     {attempts} attempt(s) in {:?}: {e:?}",
                    start.elapsed()
                );
                assert!(
                    start.elapsed() < RECOVERY_WINDOW,
                    "{context}: page did not recover after {attempts} attempt(s) \
                     in {:?}; last error: {e:?}",
                    start.elapsed()
                );
                tracing::warn!("{context} attempt {attempts} failed; retrying: {e:?}");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(BACKOFF_CAP);
            }
        }
    }
}

/// Launches the driver and a Chromium.
pub async fn launch_chromium() -> (Playwright, Browser) {
    init_tracing();
    let playwright = Playwright::launch()
        .await
        .expect("launch the driver: is it installed?");
    let browser = playwright
        .chromium()
        .launch()
        .await
        .expect("launch Chromium: is it installed?");
    (playwright, browser)
}

/// Runs `body` on a page in a fresh context of `browser`, and closes the
/// context however the body ends. A panic in the body is raised again once
/// the context is closed.
pub async fn with_page_in<T>(browser: &Browser, body: impl AsyncFnOnce(&Page) -> T) -> T {
    let context = browser
        .new_context()
        .await
        .expect("with_page: create a context");
    let page = context.new_page().await.expect("with_page: create a page");
    let outcome = std::panic::AssertUnwindSafe(body(&page))
        .catch_unwind()
        .await;
    close_quietly(context.close()).await;
    match outcome {
        Ok(value) => value,
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

/// Waits for a fixture's close, for at most five seconds, and ignores its
/// error. The body may have closed the target itself, and a close that fails
/// or hangs on a broken browser must not hide the body's own result.
pub async fn close_quietly(close: impl Future<Output = playwright_rs::Result<()>>) {
    let _ = tokio::time::timeout(std::time::Duration::from_secs(5), close).await;
}

/// The variable that points [`with_page`] at a shared browser server.
pub const TEST_ENDPOINT: &str = "PLAYWRIGHT_RS_TEST_ENDPOINT";

/// Runs `body` on a page in a fresh context: of the shared browser when
/// [`TEST_ENDPOINT`] is set, or of a newly launched Chromium when it is not.
pub async fn with_page<T>(body: impl AsyncFnOnce(&Page) -> T) -> T {
    match std::env::var(TEST_ENDPOINT) {
        Ok(endpoint) => {
            init_tracing();
            let browser = connect_shared(&endpoint).await;
            with_page_in(&browser, body).await
        }
        Err(_) => with_launched_page(async |_, _, page| body(page).await).await,
    }
}

/// Connects to the browser a `launchServer` process at `endpoint` serves,
/// without starting a driver.
pub async fn connect_shared(endpoint: &str) -> Browser {
    connect_shared_within(endpoint, std::time::Duration::from_secs(30)).await
}

/// Like [`connect_shared`], giving up after `limit`.
pub async fn connect_shared_within(endpoint: &str, limit: std::time::Duration) -> Browser {
    use playwright_rs::server::connection::{Connection, ConnectionExt};
    use playwright_rs::server::transport::WebSocketTransport;

    let handshake = async {
        let (transport, messages) = WebSocketTransport::connect(endpoint, None)
            .await
            .unwrap_or_else(|e| panic!("connect to the shared browser at {endpoint}: {e}"));
        let (sender, receiver) = transport.into_parts();
        let connection = std::sync::Arc::new(Connection::new(sender, receiver, messages));
        let pump = std::sync::Arc::clone(&connection);
        tokio::spawn(async move { pump.run().await });
        let root = connection
            .initialize_playwright()
            .await
            .unwrap_or_else(|e| panic!("initialize the shared browser at {endpoint}: {e}"));
        (connection, root)
    };
    let (connection, root) = tokio::time::timeout(limit, handshake)
        .await
        .unwrap_or_else(|_| panic!("the shared browser at {endpoint} did not answer in {limit:?}"));
    let guid = root.initializer()["preLaunchedBrowser"]["guid"]
        .as_str()
        .expect("the endpoint serves a launched browser")
        .to_owned();
    connection
        .get_typed::<Browser>(&guid)
        .await
        .expect("the shared browser")
}

/// Like [`with_page`], for a test that also needs the driver or the browser.
pub async fn with_launched_page<T>(body: impl AsyncFnOnce(&Playwright, &Browser, &Page) -> T) -> T {
    let (playwright, browser) = launch_chromium().await;
    let value = with_page_in(&browser, async |page| {
        body(&playwright, &browser, page).await
    })
    .await;
    close_quietly(browser.close()).await;
    value
}

/// Launch Playwright + Chromium browser + new page.
///
/// Initializes tracing and provides a ready-to-use (Playwright, Browser, Page) tuple.
/// Panics with descriptive messages if any step fails.
pub async fn setup() -> (Playwright, Browser, Page) {
    init_tracing();
    let playwright = Playwright::launch()
        .await
        .expect("setup: failed to launch Playwright — is the driver installed?");
    let browser = playwright
        .chromium()
        .launch()
        .await
        .expect("setup: failed to launch Chromium — are browsers installed?");
    let page = browser
        .new_page()
        .await
        .expect("setup: failed to create new page");
    (playwright, browser, page)
}

/// Launch Playwright + Chromium browser + new context (without creating a page).
///
/// Use this when you need to configure the context before creating pages,
/// or when testing context-level features like `on_page` or `expect_page`.
pub async fn setup_context() -> (Playwright, Browser, BrowserContext) {
    init_tracing();
    let playwright = Playwright::launch()
        .await
        .expect("setup_context: failed to launch Playwright — is the driver installed?");
    let browser = playwright
        .chromium()
        .launch()
        .await
        .expect("setup_context: failed to launch Chromium — are browsers installed?");
    let context = browser
        .new_context()
        .await
        .expect("setup_context: failed to create new context");
    (playwright, browser, context)
}

/// Launches Chromium and opens a page in a context created with `base_url`.
pub async fn setup_with_base_url(base_url: String) -> (Playwright, Browser, BrowserContext, Page) {
    init_tracing();
    let playwright = Playwright::launch()
        .await
        .expect("setup_with_base_url: failed to launch Playwright — is the driver installed?");
    let browser = playwright
        .chromium()
        .launch()
        .await
        .expect("setup_with_base_url: failed to launch Chromium — are browsers installed?");
    let options = playwright_rs::protocol::BrowserContextOptions::builder()
        .base_url(base_url)
        .build();
    let context = browser
        .new_context_with_options(options)
        .await
        .expect("setup_with_base_url: failed to create the context");
    let page = context
        .new_page()
        .await
        .expect("setup_with_base_url: failed to create a page");
    (playwright, browser, context, page)
}

/// The driver's own Node runtime and its `package/` directory, for tests
/// that script the driver directly. The bundled runtime, not whatever
/// `node` is on PATH, so the script sees the same Playwright the crate does.
pub fn driver_node_and_package() -> (PathBuf, PathBuf) {
    let (node, cli_js) =
        playwright_rs::server::driver::get_driver_executable().expect("locate the driver");
    let package = cli_js
        .parent()
        .expect("cli.js sits inside the package directory")
        .to_path_buf();
    (node, package)
}

/// A JavaScript string literal for `path`, so a Windows path with
/// backslashes survives being pasted into a `require(...)`.
pub fn js_string(path: &std::path::Path) -> String {
    serde_json::to_string(&path.to_string_lossy()).expect("a string always serializes")
}

/// The request URLs a `.har` file at `path` recorded.
pub fn har_urls(path: &std::path::Path) -> Result<Vec<String>, Box<dyn std::error::Error>> {
    let har: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    Ok(har["log"]["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry["request"]["url"].as_str().map(str::to_string))
        .collect())
}

/// `path` written relative to the current directory, for a test that must
/// hand the crate a relative path. Both must be on one volume, which a
/// directory under `CARGO_TARGET_TMPDIR` is unless the target directory is
/// on another drive.
pub fn relative_to_cwd(path: &std::path::Path) -> String {
    let cwd = std::env::current_dir().expect("the current directory");
    let common = cwd
        .components()
        .zip(path.components())
        .take_while(|(a, b)| a == b)
        .count();
    let mut relative: PathBuf = cwd.components().skip(common).map(|_| "..").collect();
    relative.extend(path.components().skip(common));
    assert!(
        relative.is_relative(),
        "{} is not on the current volume",
        path.display()
    );
    relative.to_str().expect("a UTF-8 path").to_string()
}

/// Poll `cond` until it returns `true` or `timeout` elapses; returns whether
/// it became true. Replaces "sleep a fixed N ms, then assert state changed"
/// patterns, which flake on loaded CI — this waits only as long as needed, up
/// to a generous bound, checking every 25ms.
pub async fn poll_until<F: FnMut() -> bool>(timeout: std::time::Duration, mut cond: F) -> bool {
    let start = std::time::Instant::now();
    loop {
        if cond() {
            return true;
        }
        if start.elapsed() >= timeout {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

/// The timeout, in ms, that the driver reports a call timed out at, read from
/// its "Timeout {ms}ms exceeded" message; `None` for any other error.
pub fn timeout_ms_in(error: &playwright_rs::Error) -> Option<f64> {
    let playwright_rs::Error::Timeout(message) = error else {
        return None;
    };
    let (_, rest) = message.split_once("Timeout ")?;
    let (ms, _) = rest.split_once("ms exceeded")?;
    ms.parse().ok()
}

/// Navigates with a navigation timeout of `secs`, for a test that expects the
/// navigation to fail or wait.
pub async fn goto_within(
    page: &Page,
    url: &str,
    secs: u64,
) -> playwright_rs::Result<Option<playwright_rs::protocol::Response>> {
    page.goto(
        url,
        Some(GotoOptions::new().timeout(std::time::Duration::from_secs(secs))),
    )
    .await
}

/// Navigates and asserts that a route handler's failure aborted the request,
/// rather than leaving it to time out.
pub async fn navigate_and_expect_an_abort(page: &Page, url: &str) {
    let error = goto_within(page, url, 5)
        .await
        .expect_err("an aborted navigation fails");
    assert!(
        error.to_string().contains("net::ERR_FAILED"),
        "the handler's error aborts the request instead of leaving it to time out: {error}"
    );
}

/// What the test server's `/api/echo-request` endpoint saw, read from the
/// page that navigated to it: method, path, headers, and body.
pub async fn echoed_request(page: &Page) -> serde_json::Value {
    let text = page
        .evaluate_value("document.body.textContent")
        .await
        .expect("read echoed request");
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("echo endpoint returned {text:?}: {e}"))
}

/// The first WebSocket a page opens after [`capture_websocket`] was called.
pub struct CapturedWebSocket(tokio::sync::oneshot::Receiver<WebSocket>);

impl CapturedWebSocket {
    pub async fn wait(self) -> WebSocket {
        tokio::time::timeout(std::time::Duration::from_secs(5), self.0)
            .await
            .expect("no websocket event within 5s")
            .expect("websocket handler was dropped before a socket opened")
    }
}

/// Registers a `websocket` handler that hands out the first socket the page
/// opens. Call before the navigation that opens it.
pub async fn capture_websocket(page: &Page) -> CapturedWebSocket {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = std::sync::Arc::new(std::sync::Mutex::new(Some(tx)));
    page.on_websocket(move |ws| {
        let tx = tx.clone();
        Box::pin(async move {
            if let Some(tx) = tx.lock().unwrap().take() {
                let _ = tx.send(ws);
            }
            Ok(())
        })
    })
    .await
    .expect("register on_websocket");
    CapturedWebSocket(rx)
}
