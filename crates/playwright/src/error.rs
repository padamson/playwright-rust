// Error types for playwright-core

use thiserror::Error;

/// Result type alias for playwright-core operations
pub type Result<T> = std::result::Result<T, Error>;

/// Errors that can occur when using playwright-core
///
/// A message can quote secrets a page handles. The driver's call log includes
/// text passed to calls such as
/// [`Locator::fill`](crate::protocol::Locator::fill), and a failed assertion
/// includes the value it found. Redact messages before logging them. An error
/// that an event or route handler returns is logged by this crate as a
/// `tracing` warning, message included, so handle it inside the handler when
/// it could hold a secret.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    /// No Playwright driver could be located
    ///
    /// The crate's build script normally assembles the driver at compile
    /// time. The message says what became of that driver for this build:
    /// the download failed (cargo hides a dependency's build warnings, so
    /// this is the first place a consumer hears of it), it was skipped with
    /// `PLAYWRIGHT_SKIP_DRIVER_DOWNLOAD`, or it has since gone missing. It
    /// then names the ways to provide one: rebuilding, `playwright-rs
    /// install`, or `PLAYWRIGHT_DRIVER_PATH`.
    #[error("{}", crate::server::driver::BundledDriver::for_this_build().server_not_found_message())]
    ServerNotFound,

    /// Failed to launch the Playwright server process
    ///
    /// The Playwright server process could not be started.
    /// Common causes: Node.js not installed, insufficient permissions, or port already in use.
    /// Details: {0}
    #[error("Failed to launch Playwright server: {0}. Check that Node.js is installed.")]
    LaunchFailed(String),

    /// A driver override environment variable is set but does not point at
    /// a usable driver
    ///
    /// `PLAYWRIGHT_DRIVER_PATH`, `PLAYWRIGHT_NODE_EXE`, or `PLAYWRIGHT_CLI_JS`
    /// named a path that does not exist. The message names the variable.
    /// Unset the variable to use the bundled driver, or point it at the right
    /// path.
    #[error("Playwright driver override is misconfigured: {0}")]
    DriverMisconfigured(String),

    /// Server error (runtime issue with Playwright server)
    #[error("Server error: {0}")]
    ServerError(String),

    /// Browser is not installed
    ///
    /// The specified browser has not been installed for the bundled driver.
    /// To resolve this, install browsers through the crate (version-safe), or
    /// with the one-off npx command using the exact bundled driver version.
    #[error(
        "Browser '{browser_name}' is not installed.\n\n\
        {message}\n\n\
        To install {browser_name} from your project (version-safe, rides Cargo.lock):\n  \
        playwright_rs::install_browsers(Some(&[\"{browser_name}\"])).await\n  \
        (see the crate's install-browsers example)\n\n\
        Or as a one-off shell command:\n  \
        npx playwright@{playwright_version} install {browser_name}\n  \
        (the version must match the bundled driver; avoid hardcoding it in CI)\n\n\
        See: https://playwright.dev/docs/browsers"
    )]
    BrowserNotInstalled {
        browser_name: String,
        message: String,
        playwright_version: String,
    },

    /// Failed to establish connection with the server
    #[error("Failed to connect to Playwright server: {0}")]
    ConnectionFailed(String),

    /// Transport-level error (stdio communication)
    #[error("Transport error: {0}")]
    TransportError(String),

    /// Protocol-level error (JSON-RPC)
    #[error("Protocol error: {0}")]
    ProtocolError(String),

    /// I/O error
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// JSON serialization/deserialization error
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Timeout waiting for operation
    ///
    /// Contains context about what operation timed out and the timeout duration.
    /// Common causes include slow network, server not responding, or element not becoming actionable.
    /// Consider increasing the timeout or checking if the target is accessible.
    #[error("Timeout: {0}")]
    Timeout(String),

    /// Navigation timeout
    ///
    /// Occurs when page navigation exceeds the specified timeout.
    /// Includes the URL being navigated to and timeout duration.
    #[error("Navigation timeout after {duration_ms}ms navigating to '{url}'")]
    NavigationTimeout { url: String, duration_ms: u64 },

    /// Target was closed (browser, context, or page)
    ///
    /// Occurs when attempting to perform an operation on a closed target.
    /// The target must be recreated before it can be used again.
    #[error("Target closed: Cannot perform operation on closed {target_type}. {context}")]
    TargetClosed {
        target_type: String,
        context: String,
    },

    /// Unknown protocol object type
    #[error("Unknown protocol object type: {0}")]
    UnknownObjectType(String),

    /// Channel closed unexpectedly
    #[error("Channel closed unexpectedly")]
    ChannelClosed,

    /// Invalid argument provided to method
    #[error("Invalid argument: {0}")]
    InvalidArgument(String),

    /// Element not found by selector. No call returns it: one that waits for an
    /// element and never sees it fails with [`Error::Timeout`].
    #[deprecated(
        since = "0.23.0",
        note = "no call returns it; a wait for an element that never appears fails with `Error::Timeout`"
    )]
    #[error("Element not found: selector '{0}'")]
    ElementNotFound(String),

    /// Assertion timeout (expect API)
    #[error("Assertion timeout: {0}")]
    AssertionTimeout(String),

    /// Assertion failed (expect API, server returned mismatch without timeout)
    #[error("Assertion failed: {0}")]
    AssertionFailed(String),
    /// Object not found in registry (may have been closed/disposed)
    #[error("Object not found (may have been closed): {0}")]
    ObjectNotFound(String),

    /// Type mismatch when downcasting a protocol object
    ///
    /// Occurs when a protocol object's concrete type does not match the expected type.
    /// This typically indicates a Playwright protocol version mismatch or a bug in the
    /// object factory.
    #[error("Type mismatch for object '{guid}': expected {expected}, got {actual}")]
    TypeMismatch {
        guid: String,
        expected: String,
        actual: String,
    },

    /// Invalid path provided
    #[error("Invalid path: {0}")]
    InvalidPath(String),

    /// Error with additional context
    #[error("{0}: {1}")]
    Context(String, #[source] Box<Error>),
}

impl Error {
    /// Adds context to the error
    pub fn context(self, msg: impl Into<String>) -> Self {
        Error::Context(msg.into(), Box::new(self))
    }
}
