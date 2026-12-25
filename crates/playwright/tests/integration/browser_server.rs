//! A Chromium served over a WebSocket by the driver's `launchServer`.
//!
//! xtask includes this file with `#[path]`.

use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, BufReader};
use tokio::process::{Child, ChildStdin, Command};

/// The variable that points `with_page` at a running server.
pub const TEST_ENDPOINT: &str = "PLAYWRIGHT_RS_TEST_ENDPOINT";

/// Closing stdin closes the server and its browser, which a killed server
/// could leave running. The package path is an argument, not spliced into
/// the script, so a Windows path needs no escaping. Node would outlive a
/// browser that crashed, so the script exits with it.
const SCRIPT: &str = r#"
const { chromium } = require(process.argv[1]);
(async () => {
  const server = await chromium.launchServer();
  let stopping = false;
  server.on('close', () => stopping || process.exit(1));
  console.log(server.wsEndpoint());
  process.stdin.resume();
  process.stdin.on('close', async () => {
    stopping = true;
    await server.close();
    process.exit(0);
  });
})().catch((e) => {
  console.error(e);
  process.exit(1);
});
"#;

/// A running browser server. It stops when this process ends, however it
/// ends, because its stdin closes.
pub struct Server {
    process: Child,
    /// Held apart from `process`, whose `wait` would close it.
    stdin: ChildStdin,
    /// The WebSocket endpoint a client connects to.
    pub endpoint: String,
}

impl Server {
    /// Start a server from the driver package at `package`, with its stderr
    /// in `log` and the driver's `DEBUG` set to `debug`. The log is a file,
    /// not a pipe: Node writes a file synchronously and a pipe
    /// asynchronously on macOS, where the last lines could still be in
    /// flight when the server stops.
    pub async fn start(
        node: &Path,
        package: &Path,
        log: &Path,
        debug: Option<&str>,
    ) -> Result<Server, String> {
        let stderr =
            std::fs::File::create(log).map_err(|e| format!("create {}: {e}", log.display()))?;
        let mut command = Command::new(node);
        command
            .arg("-e")
            .arg(SCRIPT)
            .arg(package)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(stderr)
            .kill_on_drop(true);
        if let Some(debug) = debug {
            command.env("DEBUG", debug);
        }
        let mut process = command
            .spawn()
            .map_err(|e| format!("start {}: {e}", node.display()))?;
        let stdin = process
            .stdin
            .take()
            .ok_or("the server's stdin is not piped")?;
        let stdout = process
            .stdout
            .take()
            .ok_or("the server's stdout is not piped")?;
        let mut lines = BufReader::new(stdout).lines();
        let endpoint = tokio::time::timeout(Duration::from_secs(30), async {
            while let Ok(Some(line)) = lines.next_line().await {
                if line.starts_with("ws://") {
                    return Some(line);
                }
            }
            None
        })
        .await;
        let failure = match endpoint {
            Ok(Some(endpoint)) => {
                // A write to a closed stdout would fail the server.
                tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
                return Ok(Server {
                    process,
                    stdin,
                    endpoint,
                });
            }
            Ok(None) => "the browser server exited without an endpoint",
            Err(_) => "no endpoint from the browser server in 30 s",
        };
        process.kill().await.ok();
        let stderr = std::fs::read_to_string(log).unwrap_or_default();
        let tail = &stderr[stderr.floor_char_boundary(stderr.len().saturating_sub(4000))..];
        Err(format!("{failure}; its stderr ends:\n{tail}"))
    }

    /// Wait for the server to exit without asking it to.
    pub async fn exited(&mut self) -> std::io::Result<ExitStatus> {
        self.process.wait().await
    }

    /// Close the server and its browser, or kill it after 10 s.
    pub async fn stop(mut self) {
        drop(self.stdin);
        if tokio::time::timeout(Duration::from_secs(10), self.process.wait())
            .await
            .is_err()
        {
            self.process.kill().await.ok();
        }
    }
}
