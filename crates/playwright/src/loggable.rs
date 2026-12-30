//! URLs and errors as they may be logged, without what grants access.

use crate::error::Error;
use url::Url;

/// `endpoint` as it may be logged: its scheme, host and port. Its login, path
/// and query can each hold what lets a client in; a browser server's path is
/// such a secret. A browser channel's name, which `connect_over_cdp` also
/// takes, is kept.
pub(crate) fn endpoint(endpoint: &str) -> String {
    match Url::parse(endpoint) {
        Ok(url) if url.has_host() => {
            let host = url.host_str().unwrap_or_default();
            let port = url.port().map(|port| format!(":{port}"));
            format!("{}://{host}{}", url.scheme(), port.unwrap_or_default())
        }
        _ if endpoint
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-') =>
        {
            endpoint.to_string()
        }
        _ => "<not a URL>".to_string(),
    }
}

/// `error` from connecting to `endpoint`, with each URL that the driver put in
/// its text cut down as [`endpoint`] does.
pub(crate) fn connect_error(error: Error, endpoint: &str) -> Error {
    match error {
        Error::Timeout(text) => Error::Timeout(without_secrets(&text, endpoint)),
        Error::ProtocolError(text) => Error::ProtocolError(without_secrets(&text, endpoint)),
        other => other,
    }
}

fn without_secrets(text: &str, endpoint: &str) -> String {
    // First as given, since it need not look like a URL.
    text.replace(endpoint, &self::endpoint(endpoint))
        .split_inclusive(char::is_whitespace)
        .map(without_url_secrets)
        .collect()
}

fn without_url_secrets(word: &str) -> String {
    let Some(colon) = word.find("://") else {
        return word.to_string();
    };
    let in_scheme = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    let start = word[..colon].trim_end_matches(in_scheme).len();
    let end = word.trim_end().len();
    match Url::parse(&word[start..end]) {
        Ok(url) if url.has_host() => {
            let shown = endpoint(url.as_str());
            format!("{}{shown}{}", &word[..start], &word[end..])
        }
        _ => word.to_string(),
    }
}

/// The `url` of a navigation as it may be logged: without its login, query and
/// fragment.
pub(crate) fn page_url(url: &str) -> String {
    if url.starts_with("data:") {
        return url.to_string();
    }
    let shown = url.split(['?', '#']).next().unwrap_or_default();
    match Url::parse(shown) {
        Ok(mut parsed) if !parsed.username().is_empty() || parsed.password().is_some() => {
            // Neither fails for a URL that has a login.
            let _ = parsed.set_username("");
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        _ => shown.to_string(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Arc;

    /// Everything logged at debug and above while `body` runs, new spans
    /// included.
    pub(crate) async fn logged(body: impl Future<Output = ()>) -> String {
        use tracing_subscriber::fmt::format::FmtSpan;

        #[derive(Clone, Default)]
        struct Log(Arc<std::sync::Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().write(bytes)
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let log = Log::default();
        let writer = log.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_max_level(tracing::Level::DEBUG)
            .with_span_events(FmtSpan::NEW)
            .with_ansi(false)
            .with_writer(move || writer.clone())
            .finish();
        let guard = tracing::subscriber::set_default(subscriber);
        body.await;
        drop(guard);
        let bytes = log.0.lock().unwrap().clone();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_loggable_endpoint_keeps_only_what_grants_no_access() {
        for (endpoint, logged) in [
            (
                "wss://user:pass@host.test/path?token=x#y",
                "wss://host.test",
            ),
            ("ws://127.0.0.1:9222/path", "ws://127.0.0.1:9222"),
            ("http://[::1]:9222", "http://[::1]:9222"),
            ("chrome-beta", "chrome-beta"),
            ("host.test/?token=x", "<not a URL>"),
            ("localhost:9222/?token=x", "<not a URL>"),
            ("user:pass@host.test", "<not a URL>"),
        ] {
            assert_eq!(super::endpoint(endpoint), logged, "{endpoint}");
        }
    }

    #[test]
    fn a_connect_error_keeps_its_text_but_no_secret_from_its_urls() {
        let given = "http://user:pass@host.test:9222/path?token=x";
        for (text, shown) in [
            (
                "status 403 when connecting to http://user:pass@host.test:9222/path/json/version/?token=x.\nTry ws://.",
                "status 403 when connecting to http://host.test:9222\nTry ws://.",
            ),
            (
                "  - <ws connecting> ws://127.0.0.1:1/devtools/id\n  - next",
                "  - <ws connecting> ws://127.0.0.1:1\n  - next",
            ),
            ("(ws://host.test/id", "(ws://host.test"),
            (
                "at run (file:///driver/index.js:1:2)",
                "at run (file:///driver/index.js:1:2)",
            ),
        ] {
            for wrap in [Error::Timeout, Error::ProtocolError] {
                let error = connect_error(wrap(text.to_string()), given);
                assert_eq!(error.to_string(), wrap(shown.to_string()).to_string());
            }
        }
    }

    #[test]
    fn a_connect_error_hides_an_endpoint_that_is_not_a_url() {
        let error = Error::ProtocolError("url from user:pass@host/path".to_string());

        let shown = connect_error(error, "user:pass@host/path").to_string();

        assert_eq!(shown, "Protocol error: url from <not a URL>");
    }

    #[test]
    fn a_loggable_page_url_has_no_login_query_or_fragment() {
        for (url, logged) in [
            (
                "https://user:pass@host.test/a?sig=x#y",
                "https://host.test/a",
            ),
            ("https://user@host.test/a", "https://host.test/a"),
            ("https://:pass@host.test/a", "https://host.test/a"),
            ("https://host.test", "https://host.test"),
            ("https://host.test/a#token=x", "https://host.test/a"),
            ("/login?token=x", "/login"),
            ("about:blank", "about:blank"),
            (
                "data:text/html,<a href='?b#c'>",
                "data:text/html,<a href='?b#c'>",
            ),
        ] {
            assert_eq!(page_url(url), logged, "{url}");
        }
    }

    #[tokio::test]
    async fn goto_logs_no_secret_from_its_url() {
        let (_connection, browser, _calls) =
            crate::protocol::browser::close_tests::driven_browser().await;
        let page = browser.new_page().await.unwrap();

        let log = logged(async {
            let url = "https://user-secret:pass-secret@host.test/report?sig=query-secret";
            page.goto(url, None).await.unwrap();
        })
        .await;

        assert!(log.contains("https://host.test/report"), "{log}");
        assert!(!log.contains("secret"), "{log}");
    }
}
