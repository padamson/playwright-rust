// Copyright 2026 Paul Adamson
// Licensed under the Apache License, Version 2.0
//
// Tracing — Playwright trace recording
//
// Architecture Reference:
// - Python: playwright-python/playwright/_impl/_tracing.py
// - JavaScript: playwright/packages/playwright-core/src/client/tracing.ts
// - Docs: https://playwright.dev/docs/api/class-tracing

//! Tracing — record Playwright traces for debugging
//!
//! Tracing is a per-context feature. Access the Tracing object via
//! [`BrowserContext::tracing`](crate::protocol::BrowserContext::tracing).
//!
//! # Example
//!
//! ```no_run
//! use playwright_rs::protocol::{Playwright, TracingStartOptions};
//!
//! #[tokio::main]
//! async fn main() -> Result<(), Box<dyn std::error::Error>> {
//!     let playwright = Playwright::launch().await?;
//!     let browser = playwright.chromium().launch().await?;
//!     let context = browser.new_context().await?;
//!
//!     let tracing = context.tracing().await?;
//!
//!     // Start tracing with options
//!     tracing.start(Some(TracingStartOptions::default()
//!         .name("my-trace")
//!         .screenshots(true)
//!         .snapshots(true))).await?;
//!
//!     let page = context.new_page().await?;
//!     page.goto("https://example.com", None).await?;
//!
//!     // Stop and save the trace
//!     use playwright_rs::protocol::TracingStopOptions;
//!     tracing.stop(Some(TracingStopOptions::default()
//!         .path("/tmp/trace.zip"))).await?;
//!
//!     context.close().await?;
//!     browser.close().await?;
//!     Ok(())
//! }
//! ```
//!
//! See: <https://playwright.dev/docs/api/class-tracing>

use crate::error::Result;
use crate::protocol::har_options::{HarStart, StartHarOptions};
use crate::server::channel::Channel;
use crate::server::channel_owner::{
    ChannelOwner, ChannelOwnerImpl, DisposeReason, ParentOrConnection,
};
use crate::server::connection::ConnectionLike;
use serde::Serialize;
use serde_json::Value;
use std::any::Any;
use std::sync::Arc;

/// Options for starting a trace recording.
///
/// Serializes straight to the driver's `tracingStart` parameters. The
/// driver ignores keys it does not know rather than rejecting them, so a
/// stale spelling costs every trace its snapshots and its timeline with no
/// error anywhere; the unit tests below pin the current spellings.
///
/// See: <https://playwright.dev/docs/api/class-tracing#tracing-start>
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct TracingStartOptions {
    /// Custom name for the trace. Shown in trace viewer as the trace title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether to record a screencast during tracing. Its frames are the
    /// timeline preview in the trace viewer.
    #[serde(rename = "screencast", skip_serializing_if = "Option::is_none")]
    pub screenshots: Option<bool>,
    /// Which snapshots to capture on each action. `snapshots(true)` is the
    /// DOM snapshot alone; a [`TraceSnapshots`] value selects DOM,
    /// accessibility, and screen captures individually.
    #[serde(flatten)]
    pub snapshots: Option<TraceSnapshots>,
    /// Whether to enable live trace updates while recording. When `true`,
    /// the trace viewer can attach and observe the trace as it is being
    /// captured, rather than waiting for the recording to finish. Useful
    /// for debugging long-running flows.
    ///
    /// See: <https://playwright.dev/docs/api/class-tracing#tracing-start-option-live>
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<bool>,
}

impl TracingStartOptions {
    /// Trace name (affects file naming in the traces directory).
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }
    /// Capture screenshots during tracing.
    pub fn screenshots(mut self, screenshots: bool) -> Self {
        self.screenshots = Some(screenshots);
        self
    }
    /// Capture snapshots on each action: `true` for the DOM snapshot, or a
    /// [`TraceSnapshots`] selecting DOM, accessibility, and screen captures.
    pub fn snapshots(mut self, snapshots: impl Into<TraceSnapshots>) -> Self {
        self.snapshots = Some(snapshots.into());
        self
    }
    /// Enable live tracing (view in the trace viewer while running).
    pub fn live(mut self, live: bool) -> Self {
        self.live = Some(live);
        self
    }
}

impl TracingStartOptions {
    /// Convert options to JSON value for protocol
    pub(crate) fn to_json(&self) -> Value {
        serde_json::to_value(self).expect("TracingStartOptions serialization cannot fail")
    }
}

/// Which snapshots a trace captures on each action.
///
/// `true` converts to the DOM snapshot alone, which is what
/// `snapshots(true)` has always meant; the accessibility and screen
/// captures are what the trace viewer's Display Aria mode shows side by
/// side.
///
/// See: <https://playwright.dev/docs/api/class-tracing#tracing-start-option-snapshots>
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct TraceSnapshots {
    /// Capture the DOM on each action, replayed as the trace viewer's DOM view.
    #[serde(rename = "snapshotDom", skip_serializing_if = "Option::is_none")]
    pub dom: Option<bool>,
    /// Capture an accessibility snapshot on each action.
    #[serde(rename = "snapshotAria", skip_serializing_if = "Option::is_none")]
    pub aria: Option<bool>,
    /// Capture a screen snapshot on each action.
    #[serde(rename = "snapshotScreen", skip_serializing_if = "Option::is_none")]
    pub screen: Option<bool>,
}

impl TraceSnapshots {
    /// Capture the DOM on each action.
    pub fn dom(mut self, dom: bool) -> Self {
        self.dom = Some(dom);
        self
    }
    /// Capture an accessibility snapshot on each action.
    pub fn aria(mut self, aria: bool) -> Self {
        self.aria = Some(aria);
        self
    }
    /// Capture a screen snapshot on each action.
    pub fn screen(mut self, screen: bool) -> Self {
        self.screen = Some(screen);
        self
    }
}

impl From<bool> for TraceSnapshots {
    fn from(dom: bool) -> Self {
        Self::default().dom(dom)
    }
}

/// Options for stopping a trace recording.
///
/// See: <https://playwright.dev/docs/api/class-tracing#tracing-stop>
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct TracingStopOptions {
    /// Path to export the trace file to. If not provided, the trace is discarded.
    /// The file is written as a `.zip` archive.
    pub path: Option<String>,
}

impl TracingStopOptions {
    /// Export the trace to the given path.
    pub fn path(mut self, path: impl Into<String>) -> Self {
        self.path = Some(path.into());
        self
    }
}

/// In-flight HAR recording state: what `harExport` and the write need once
/// the recording stops.
pub(crate) struct HarRecording {
    har_id: Option<String>,
    path: String,
    resources_dir: Option<String>,
}

/// Tracing — records Playwright traces for debugging and inspection.
///
/// Trace files can be opened in the Playwright Trace Viewer.
/// This is a Chromium-only feature; calling tracing methods on Firefox or
/// WebKit contexts will fail.
///
/// See: <https://playwright.dev/docs/api/class-tracing>
#[derive(Clone)]
pub struct Tracing {
    base: ChannelOwnerImpl,
    /// Shared across clones so `start_har`/`stop_har` on the same context's
    /// `Tracing` see one recording. `stop_har` takes no path (matching the
    /// upstream API), so the path and `harId` are stashed here at start.
    har: Arc<parking_lot::Mutex<Option<HarRecording>>>,
}

impl Tracing {
    /// Creates a new Tracing from protocol initialization.
    ///
    /// Called by the object factory when the server sends a `__create__` message.
    pub fn new(
        parent: ParentOrConnection,
        type_name: String,
        guid: Arc<str>,
        initializer: Value,
    ) -> Result<Self> {
        Ok(Self {
            base: ChannelOwnerImpl::new(parent, type_name, guid, initializer),
            har: Arc::new(parking_lot::Mutex::new(None)),
        })
    }

    /// Start tracing.
    ///
    /// Playwright implements tracing as a two-step process: `tracingStart` to
    /// configure the trace, then `tracingStartChunk` to begin recording.
    ///
    /// # Arguments
    ///
    /// * `options` - Optional trace configuration (name, screenshots, snapshots, live)
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Tracing is already active
    /// - Communication with browser process fails
    ///
    /// See: <https://playwright.dev/docs/api/class-tracing#tracing-start>
    #[tracing::instrument(level = "info", skip_all, fields(guid = %self.guid()))]
    pub async fn start(&self, options: impl Into<Option<TracingStartOptions>>) -> Result<()> {
        let options = options.into();
        let opts = options.unwrap_or_default();

        // Step 1: tracingStart — configure the trace
        self.channel()
            .send_no_result("tracingStart", opts.to_json())
            .await?;

        // Step 2: tracingStartChunk — begin the chunk/recording
        let mut chunk_params = serde_json::json!({});
        if let Some(name) = opts.name {
            chunk_params["name"] = serde_json::Value::String(name);
        }

        self.channel()
            .send_no_result("tracingStartChunk", chunk_params)
            .await
    }

    /// Stop tracing.
    ///
    /// Playwright implements stopping as a two-step process: `tracingStopChunk`
    /// to finalize the recording, then `tracingStop` to tear down.
    ///
    /// If `options.path` is provided, the trace is exported to that file as a
    /// `.zip` archive. If no path is provided, the trace is discarded.
    ///
    /// # Arguments
    ///
    /// * `options` - Optional stop options; set `path` to save the trace to a file
    ///
    /// # Errors
    ///
    /// Returns error if:
    /// - Tracing was not active
    /// - Communication with browser process fails
    ///
    /// See: <https://playwright.dev/docs/api/class-tracing#tracing-stop>
    #[tracing::instrument(level = "info", skip_all, fields(guid = %self.guid()))]
    pub async fn stop(&self, options: impl Into<Option<TracingStopOptions>>) -> Result<()> {
        let options = options.into();
        let path = options.and_then(|o| o.path);

        // Step 1: tracingStopChunk — mode "entries" collects trace data
        // mode "archive" or "compressedTrace" would export, but "entries" is simpler
        let mode = if path.is_some() { "archive" } else { "discard" };
        let stop_chunk_params = serde_json::json!({ "mode": mode });

        let chunk_result: Value = self
            .channel()
            .send("tracingStopChunk", stop_chunk_params)
            .await?;

        // Step 2: tracingStop — tear down
        self.channel()
            .send_no_result("tracingStop", serde_json::json!({}))
            .await?;

        // If a path was requested, save the artifact
        if let Some(dest_path) = path
            && let Some(artifact_guid) = chunk_result
                .get("artifact")
                .and_then(|a| a.get("guid"))
                .and_then(|g| g.as_str())
        {
            // Resolve the artifact and save it
            self.save_artifact(artifact_guid, &dest_path).await?;
        }

        Ok(())
    }

    /// Save a trace artifact to a file path.
    async fn save_artifact(&self, artifact_guid: &str, dest_path: &str) -> Result<()> {
        use crate::protocol::artifact::Artifact;
        use crate::server::connection::ConnectionExt;

        let artifact = self
            .connection()
            .get_typed::<Artifact>(artifact_guid)
            .await?;

        artifact.save_as(dest_path).await
    }

    /// Start recording a HAR (HTTP Archive) of network traffic to `path`.
    ///
    /// The HAR is written when [`stop_har`](Self::stop_har) is called. A `.zip`
    /// path bundles resource bodies as separate entries (`Attach`); a plain
    /// path inlines them (`Embed`). The recorded HAR can be opened in browser
    /// devtools or replayed in tests via `route_from_har`.
    ///
    /// # Errors
    ///
    /// Returns an error if communication with the browser process fails.
    ///
    /// See: <https://playwright.dev/docs/api/class-tracing#tracing-start-har>
    #[tracing::instrument(level = "info", skip_all, fields(guid = %self.guid()))]
    pub async fn start_har(
        &self,
        path: impl Into<String>,
        options: impl Into<Option<StartHarOptions>>,
    ) -> Result<()> {
        let har = HarStart::new(&path.into(), options.into().unwrap_or_default())?;
        let recording = self.begin_har(har).await?;
        *self.har.lock() = Some(recording);
        Ok(())
    }

    /// Sends `harStart` for `har` and returns what
    /// [`export_har`](Self::export_har) needs to write it.
    pub(crate) async fn begin_har(&self, har: HarStart) -> Result<HarRecording> {
        let HarStart {
            path,
            options: opts,
        } = har;
        let rec_options = opts.to_record_har_json(&path);
        let result: Value = self
            .channel()
            .send("harStart", serde_json::json!({ "options": rec_options }))
            .await?;
        let har_id = result
            .get("harId")
            .and_then(|v| v.as_str())
            .map(str::to_owned);
        Ok(HarRecording {
            har_id,
            path,
            resources_dir: opts.resources_dir,
        })
    }

    /// Stop the HAR recording started by [`start_har`](Self::start_har) and
    /// write it to the path given there.
    ///
    /// # Errors
    ///
    /// Returns an error if `start_har` was not called first, or if
    /// communication with the browser process fails.
    ///
    /// See: <https://playwright.dev/docs/api/class-tracing#tracing-stop-har>
    #[tracing::instrument(level = "info", skip_all, fields(guid = %self.guid()))]
    pub async fn stop_har(&self) -> Result<()> {
        let Some(recording) = self.har.lock().take() else {
            return Err(crate::error::Error::InvalidArgument(
                "stop_har called without a matching start_har".to_string(),
            ));
        };
        if let Some(artifact) = self.har_export(&recording).await? {
            self.write_har(&artifact, &recording).await?;
        }
        Ok(())
    }

    /// Sends `harExport` for `recording` and returns the guid of the archive
    /// it produced, if any. The driver forgets a recording once it is
    /// exported, so this succeeds at most once per recording.
    pub(crate) async fn har_export(&self, recording: &HarRecording) -> Result<Option<String>> {
        let mut params = serde_json::json!({ "mode": "archive" });
        if let Some(id) = &recording.har_id {
            params["harId"] = Value::String(id.clone());
        }

        let result: Value = self.channel().send("harExport", params).await?;
        Ok(result
            .get("artifact")
            .and_then(|a| a.get("guid"))
            .and_then(|g| g.as_str())
            .map(str::to_owned))
    }

    /// Writes the archive [`har_export`](Self::har_export) produced to the
    /// recording's path: a `.zip` path takes it as-is, any other path gets
    /// the `.har` JSON extracted out of it.
    pub(crate) async fn write_har(
        &self,
        artifact_guid: &str,
        recording: &HarRecording,
    ) -> Result<()> {
        if recording.path.ends_with(".zip") {
            return self.save_artifact(artifact_guid, &recording.path).await;
        }
        let local_utils = self.find_local_utils()?;
        let tmp_zip = format!("{}.tmp.zip", recording.path);
        self.save_artifact(artifact_guid, &tmp_zip).await?;
        let unzipped = local_utils
            .har_unzip(
                &tmp_zip,
                &recording.path,
                recording.resources_dir.as_deref(),
            )
            .await;
        let _ = std::fs::remove_file(&tmp_zip);
        unzipped
    }

    /// Locate the connection's `LocalUtils` (used to extract a `.har` from the
    /// exported zip archive).
    fn find_local_utils(&self) -> Result<crate::protocol::LocalUtils> {
        let connection = self.connection();
        connection
            .all_objects_sync()
            .into_iter()
            .find(|o| o.type_name() == "LocalUtils")
            .and_then(|o| {
                o.as_any()
                    .downcast_ref::<crate::protocol::LocalUtils>()
                    .cloned()
            })
            .ok_or_else(|| {
                crate::error::Error::ProtocolError(
                    "stop_har: LocalUtils not found in connection registry".to_string(),
                )
            })
    }
}

impl ChannelOwner for Tracing {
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

    fn dispose(&self, reason: DisposeReason) {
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

impl std::fmt::Debug for Tracing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tracing")
            .field("guid", &self.guid())
            .finish()
    }
}

#[cfg(test)]
mod to_json_tests {
    use super::*;

    #[test]
    fn keys_are_the_driver_spellings() {
        let params = TracingStartOptions::default()
            .name("t")
            .screenshots(true)
            .snapshots(TraceSnapshots::default().dom(true).aria(false).screen(true))
            .live(false)
            .to_json();

        assert_eq!(
            params,
            serde_json::json!({
                "name": "t",
                "screencast": true,
                "snapshotDom": true,
                "snapshotAria": false,
                "snapshotScreen": true,
                "live": false,
            })
        );
    }

    #[test]
    fn a_bool_selects_the_dom_snapshot_alone() {
        let params = TracingStartOptions::default().snapshots(true).to_json();

        assert_eq!(params, serde_json::json!({ "snapshotDom": true }));
    }

    #[test]
    fn unset_options_send_no_keys() {
        assert_eq!(
            TracingStartOptions::default().to_json(),
            serde_json::json!({})
        );
    }
}
