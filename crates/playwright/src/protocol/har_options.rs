// HAR recording options for Tracing::start_har.
//
// Kept in its own module (rather than in tracing.rs) so the pure
// RecordHarOptions serialization is covered by mutation testing, while the
// integration-only start_har/stop_har stay out of scope.

use serde::Serialize;
use serde_json::Value;

use crate::error::{Error, Result};
use crate::protocol::RecordHar;

/// How resource bodies are stored in a recorded HAR.
///
/// See: <https://playwright.dev/docs/api/class-tracing#tracing-start-har-option-content>
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HarContent {
    /// Do not store bodies (smallest HAR).
    Omit,
    /// Inline bodies into the HAR as base64 (the default for a non-`.zip` path).
    Embed,
    /// Store bodies as separate files / zip entries (the default for a `.zip` path).
    Attach,
}

/// Level of detail recorded in a HAR.
///
/// See: <https://playwright.dev/docs/api/class-tracing#tracing-start-har-option-mode>
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
#[non_exhaustive]
pub enum HarMode {
    /// Record everything (default).
    Full,
    /// Record only essentials (size, timing) and omit headers/bodies/cookies.
    Minimal,
}

/// Options for [`Tracing::start_har`](crate::protocol::Tracing::start_har).
///
/// # Example
///
/// ```
/// use playwright_rs::{StartHarOptions, HarContent, HarMode};
///
/// let opts = StartHarOptions::default()
///     .content(HarContent::Attach)
///     .mode(HarMode::Minimal)
///     .url_filter("**/api/**");
/// ```
///
/// See: <https://playwright.dev/docs/api/class-tracing#tracing-start-har>
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct StartHarOptions {
    /// How resource bodies are stored. Defaults to `Attach` for a `.zip` path,
    /// `Embed` otherwise.
    pub content: Option<HarContent>,
    /// Level of detail. Defaults to [`HarMode::Full`].
    pub mode: Option<HarMode>,
    /// Glob pattern; only requests whose URL matches are recorded.
    pub url_filter: Option<String>,
    /// Directory to store `attach`-mode resource files in (for non-zip paths).
    pub resources_dir: Option<String>,
}

impl StartHarOptions {
    /// How resource bodies are stored (`Attach` / `Embed` / `Omit`).
    pub fn content(mut self, content: HarContent) -> Self {
        self.content = Some(content);
        self
    }
    /// Level of detail (`Full` / `Minimal`).
    pub fn mode(mut self, mode: HarMode) -> Self {
        self.mode = Some(mode);
        self
    }
    /// Glob pattern; only requests whose URL matches are recorded.
    pub fn url_filter(mut self, url_filter: impl Into<String>) -> Self {
        self.url_filter = Some(url_filter.into());
        self
    }
    /// Directory to store `attach`-mode resource files in (for non-zip paths).
    pub fn resources_dir(mut self, resources_dir: impl Into<String>) -> Self {
        self.resources_dir = Some(resources_dir.into());
        self
    }

    /// Build the protocol `RecordHarOptions` object for the given output path.
    ///
    /// `harPath` is intentionally omitted: setting it makes the driver write its
    /// own archive at that path (appending `.zip`), which would duplicate the
    /// file we already produce via `harExport` + unzip in `stop_har`. The path
    /// here only selects the default `content` mode.
    pub(crate) fn to_record_har_json(&self, path: &str) -> Value {
        let is_zip = path.ends_with(".zip");
        let content = self.content.unwrap_or(if is_zip {
            HarContent::Attach
        } else {
            HarContent::Embed
        });
        let mode = self.mode.unwrap_or(HarMode::Full);

        let mut o = serde_json::json!({});
        o["content"] = serde_json::to_value(content).expect("serialize HarContent cannot fail");
        o["mode"] = serde_json::to_value(mode).expect("serialize HarMode cannot fail");
        if let Some(glob) = &self.url_filter {
            o["urlGlob"] = serde_json::json!(glob);
        }
        if let Some(dir) = &self.resources_dir {
            o["resourcesDir"] = serde_json::json!(dir);
        }
        o
    }
}

impl StartHarOptions {
    /// The recording a context's `record_har` option stands for: the same
    /// `harStart` as [`Tracing::start_har`](crate::protocol::Tracing::start_har),
    /// with the same content and mode defaults. `omit_content` means
    /// [`HarContent::Omit`] unless `content` names a policy explicitly.
    pub(crate) fn from_record_har(record: &RecordHar) -> Result<Self> {
        let content = match record.content.as_deref() {
            Some(name) => Some(parse_content(name)?),
            None if record.omit_content == Some(true) => Some(HarContent::Omit),
            None => None,
        };
        let mode = record.mode.as_deref().map(parse_mode).transpose()?;
        Ok(Self {
            content,
            mode,
            url_filter: record.url_filter.clone(),
            resources_dir: None,
        })
    }
}

/// A HAR recording ready to start, checked before anything is created: a
/// context's `record_har` option fails on a bad name or path without
/// launching anything.
pub(crate) struct HarStart {
    pub(crate) path: String,
    pub(crate) options: StartHarOptions,
}

impl HarStart {
    /// Resolves the path and resources directory against this process's
    /// current directory, as the Playwright clients do: the driver refuses a
    /// relative path to a HAR it writes.
    pub(crate) fn new(path: &str, mut options: StartHarOptions) -> Result<Self> {
        if let Some(dir) = &options.resources_dir {
            options.resources_dir = Some(absolute(dir)?);
        }
        Ok(Self {
            path: absolute(path)?,
            options,
        })
    }

    pub(crate) fn from_record_har(record: RecordHar) -> Result<Self> {
        Self::new(&record.path, StartHarOptions::from_record_har(&record)?)
    }
}

fn absolute(path: &str) -> Result<String> {
    let resolved = std::path::absolute(path)
        .map_err(|e| Error::InvalidPath(format!("HAR path {path:?}: {e}")))?;
    into_utf8(resolved, path)
}

/// The driver takes paths as strings, so a resolved path that is not UTF-8
/// (from the current directory) is refused rather than sent mangled.
fn into_utf8(resolved: std::path::PathBuf, path: &str) -> Result<String> {
    resolved.into_os_string().into_string().map_err(|resolved| {
        Error::InvalidPath(format!(
            "HAR path {path:?} resolves to {resolved:?}, which is not UTF-8"
        ))
    })
}

fn parse_content(name: &str) -> Result<HarContent> {
    match name {
        "omit" => Ok(HarContent::Omit),
        "embed" => Ok(HarContent::Embed),
        "attach" => Ok(HarContent::Attach),
        other => Err(Error::InvalidArgument(format!(
            "record_har content must be \"omit\", \"embed\" or \"attach\", not {other:?}"
        ))),
    }
}

fn parse_mode(name: &str) -> Result<HarMode> {
    match name {
        "full" => Ok(HarMode::Full),
        "minimal" => Ok(HarMode::Minimal),
        other => Err(Error::InvalidArgument(format!(
            "record_har mode must be \"full\" or \"minimal\", not {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn record_har_defaults_leave_content_and_mode_to_start_har() {
        let options = StartHarOptions::from_record_har(&RecordHar::new("run.har")).unwrap();
        assert_eq!(options.content, None);
        assert_eq!(options.mode, None);
        assert_eq!(options.url_filter, None);
    }

    #[test]
    fn record_har_omit_content_means_omit_unless_content_is_named() {
        let omit = RecordHar::new("run.har").omit_content(true);
        assert_eq!(
            StartHarOptions::from_record_har(&omit).unwrap().content,
            Some(HarContent::Omit)
        );
        let named = RecordHar::new("run.har")
            .omit_content(true)
            .content("attach");
        assert_eq!(
            StartHarOptions::from_record_har(&named).unwrap().content,
            Some(HarContent::Attach)
        );
        let kept = RecordHar::new("run.har").omit_content(false);
        assert_eq!(
            StartHarOptions::from_record_har(&kept).unwrap().content,
            None
        );
    }

    #[test]
    fn record_har_names_map_to_their_variants() {
        for (name, content) in [
            ("omit", HarContent::Omit),
            ("embed", HarContent::Embed),
            ("attach", HarContent::Attach),
        ] {
            let record = RecordHar::new("run.har").content(name);
            assert_eq!(
                StartHarOptions::from_record_har(&record).unwrap().content,
                Some(content)
            );
        }
        for (name, mode) in [("full", HarMode::Full), ("minimal", HarMode::Minimal)] {
            let record = RecordHar::new("run.har").mode(name);
            assert_eq!(
                StartHarOptions::from_record_har(&record).unwrap().mode,
                Some(mode)
            );
        }
        let filtered = RecordHar::new("run.har").url_filter("**/api/**");
        assert_eq!(
            StartHarOptions::from_record_har(&filtered)
                .unwrap()
                .url_filter
                .as_deref(),
            Some("**/api/**")
        );
    }

    #[test]
    fn record_har_rejects_an_unknown_content_or_mode() {
        let content = RecordHar::new("run.har").content("zip");
        assert!(matches!(
            StartHarOptions::from_record_har(&content),
            Err(Error::InvalidArgument(msg)) if msg.contains("\"zip\"")
        ));
        let mode = RecordHar::new("run.har").mode("partial");
        assert!(matches!(
            StartHarOptions::from_record_har(&mode),
            Err(Error::InvalidArgument(msg)) if msg.contains("\"partial\"")
        ));
    }

    #[test]
    fn test_start_har_options_zip_defaults_to_attach() {
        let json = StartHarOptions::default().to_record_har_json("run.har.zip");
        assert_eq!(json["content"], "attach");
        assert_eq!(json["mode"], "full");
        // harPath is deliberately not sent (avoids the driver double-writing).
        assert!(json.get("harPath").is_none());
    }

    #[test]
    fn test_start_har_options_plain_defaults_to_embed() {
        let json = StartHarOptions::default().to_record_har_json("run.har");
        assert_eq!(json["content"], "embed");
    }

    #[test]
    fn test_start_har_options_setters() {
        let opts = StartHarOptions::default()
            .content(HarContent::Omit)
            .mode(HarMode::Minimal)
            .url_filter("**/api/**");
        let json = opts.to_record_har_json("run.har");
        assert_eq!(json["content"], "omit");
        assert_eq!(json["mode"], "minimal");
        assert_eq!(json["urlGlob"], "**/api/**");
        assert!(json.get("resourcesDir").is_none());
    }

    #[test]
    fn test_start_har_options_resources_dir_setter() {
        let json = StartHarOptions::default()
            .resources_dir("/tmp/har-resources")
            .to_record_har_json("run.har");
        assert_eq!(json["resourcesDir"], "/tmp/har-resources");
    }

    fn in_cwd(name: &str) -> String {
        std::env::current_dir()
            .unwrap()
            .join(name)
            .to_string_lossy()
            .into_owned()
    }

    fn assert_har_path_refused<T: std::fmt::Debug>(result: Result<T>) {
        match result {
            Err(Error::InvalidPath(m)) if m.contains("HAR path") => {}
            other => panic!("expected a refused HAR path, got {other:?}"),
        }
    }

    #[test]
    fn har_paths_resolve_against_the_current_directory() {
        let har = HarStart::new(
            "run.har",
            StartHarOptions::default().resources_dir("bodies"),
        )
        .unwrap();
        assert_eq!(har.path, in_cwd("run.har"));
        assert_eq!(
            har.options.resources_dir.as_deref(),
            Some(in_cwd("bodies").as_str())
        );
    }

    #[test]
    fn an_absent_resources_dir_stays_absent() {
        let har = HarStart::new("run.har", StartHarOptions::default()).unwrap();
        assert_eq!(har.options.resources_dir, None);
    }

    #[test]
    fn an_empty_har_path_or_resources_dir_is_refused() {
        assert_har_path_refused(HarStart::new("", StartHarOptions::default()).map(|h| h.path));
        assert_har_path_refused(
            HarStart::new("run.har", StartHarOptions::default().resources_dir("")).map(|h| h.path),
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_har_path_that_resolves_to_invalid_utf8_is_refused() {
        use std::os::unix::ffi::OsStringExt;
        let resolved =
            std::path::PathBuf::from(std::ffi::OsString::from_vec(b"/caf\xe9/run.har".to_vec()));
        assert_har_path_refused(into_utf8(resolved, "run.har"));
        assert_eq!(
            into_utf8("/café/run.har".into(), "run.har").unwrap(),
            "/café/run.har"
        );
    }

    #[test]
    fn record_har_paths_are_resolved() {
        let har = HarStart::from_record_har(RecordHar::new("run.har")).unwrap();
        assert_eq!(har.path, in_cwd("run.har"));
        assert_har_path_refused(HarStart::from_record_har(RecordHar::new("")).map(|h| h.path));
    }
}
