//! The HAR files a page or context replays, so they can be closed with it.

use crate::protocol::LocalUtils;
use std::sync::Mutex;

/// The HARs open for one page or context.
#[derive(Default)]
pub(crate) struct OpenHars(Mutex<State>);

#[derive(Default)]
struct State {
    hars: Vec<OpenHar>,
    owner_closed: bool,
}

impl OpenHars {
    /// Keeps `har` open, unless the owner closed while it was being opened.
    pub(crate) fn add(&self, har: OpenHar) {
        let mut state = self.0.lock().unwrap();
        if !state.owner_closed {
            state.hars.push(har);
        }
    }

    /// Takes the HARs open now, which close when dropped.
    #[must_use]
    pub(crate) fn take(&self) -> Vec<OpenHar> {
        std::mem::take(&mut self.0.lock().unwrap().hars)
    }

    /// Closes the HARs of an owner that has closed.
    pub(crate) fn owner_closed(&self) {
        self.0.lock().unwrap().owner_closed = true;
        drop(self.take());
    }
}

/// A HAR the driver keeps in memory until it is told to close it, which
/// dropping this does.
pub(crate) struct OpenHar {
    pub(crate) local_utils: LocalUtils,
    pub(crate) id: String,
}

impl Drop for OpenHar {
    /// Closes the HAR without waiting. A failure is only logged: it usually
    /// means the driver, and the HAR with it, is gone.
    fn drop(&mut self) {
        // A future can be dropped outside the runtime, where nothing can be sent.
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let local_utils = self.local_utils.clone();
        let id = std::mem::take(&mut self.id);
        crate::task::spawn(async move {
            if let Err(e) = local_utils.har_close(&id).await {
                tracing::debug!("Failed to close a HAR: {e}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::loggable::tests::logged;
    use crate::protocol::browser::close_tests::{REFUSED_PATTERN, driven_browser};
    use crate::protocol::{Browser, BrowserContext, Page, RouteFromHarOptions, UnrouteBehavior};
    use crate::server::connection::Connection;
    use crate::server::connection::tests::{create, message};
    use serde_json::{Value, json};
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;
    use std::time::Duration;
    use tempfile::NamedTempFile;
    use tokio::sync::Notify;
    use tokio::sync::mpsc::UnboundedReceiver;

    type Calls = UnboundedReceiver<(String, Value)>;

    /// A file to replay, and its path as the driver is given it.
    fn har() -> (NamedTempFile, String) {
        let file = NamedTempFile::new().unwrap();
        let path = file.path().canonicalize().unwrap();
        let path = path.to_str().unwrap().to_string();
        (file, path)
    }

    async fn emit_close(connection: &Arc<Connection>, guid: &str) {
        let event = json!({ "guid": guid, "method": "close", "params": {} });
        connection.dispatch(message(event)).await.unwrap();
    }

    /// Reports a request for `url` to the route handlers of `guid`.
    async fn emit_route(connection: &Arc<Connection>, guid: &str, url: &str) {
        let request = json!({ "url": url, "method": "GET", "headers": [] });
        for sent in [
            create("context", "Request", "request", request),
            create("request", "Route", "route", json!({})),
            json!({ "guid": guid, "method": "route", "params": { "route": { "guid": "route" } } }),
        ] {
            connection.dispatch(message(sent)).await.unwrap();
        }
    }

    /// Runs `call` up to its first wait.
    async fn start<F: Future>(call: &mut Pin<Box<F>>) {
        assert!(futures_util::poll!(call).is_pending(), "the call waits");
    }

    /// The path of the next HAR the driver is told to close.
    async fn next_closed(calls: &mut Calls) -> String {
        let (call, params) = tokio::time::timeout(Duration::from_secs(5), calls.recv())
            .await
            .expect("harClose is sent")
            .expect("the wire is open");
        assert_eq!(call, "harClose localUtils");
        params["harId"].as_str().unwrap().to_string()
    }

    async fn assert_none_closed(calls: &mut Calls) {
        let sent = tokio::time::timeout(Duration::from_millis(100), calls.recv()).await;
        assert!(sent.is_err(), "{sent:?}");
    }

    async fn open_page(browser: &Browser) -> Page {
        browser.new_page().await.unwrap()
    }

    async fn open_context(browser: &Browser) -> BrowserContext {
        browser.new_context().await.unwrap()
    }

    macro_rules! owner_tests {
        ($owner:ident, $owner_type:ty, $open:path) => {
            mod $owner {
                use super::*;

                const GUID: &str = stringify!($owner);

                /// Leaves a route handler running until the result is notified.
                pub(super) async fn run_handler(
                    connection: &Arc<Connection>,
                    owner: &$owner_type,
                ) -> Arc<Notify> {
                    let (running, finish) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
                    let handler = (Arc::clone(&running), Arc::clone(&finish));
                    owner
                        .route("**/*", move |route| {
                            let (running, finish) = handler.clone();
                            async move {
                                running.notify_one();
                                finish.notified().await;
                                route.abort(None).await
                            }
                        })
                        .await
                        .unwrap();
                    emit_route(connection, GUID, "https://host.test/").await;
                    tokio::time::timeout(Duration::from_secs(5), running.notified())
                        .await
                        .expect("the handler runs");
                    finish
                }

                #[tokio::test]
                async fn closing_closes_each_har() {
                    let (connection, browser, mut calls) = driven_browser().await;
                    let owner = $open(&browser).await;
                    let ((_first, first), (_second, second)) = (har(), har());
                    owner.route_from_har(&first, None).await.unwrap();
                    owner.route_from_har(&second, None).await.unwrap();

                    emit_close(&connection, GUID).await;

                    assert_eq!(next_closed(&mut calls).await, first);
                    assert_eq!(next_closed(&mut calls).await, second);
                }

                #[tokio::test]
                async fn a_har_still_opening_when_its_owner_closes_is_closed() {
                    let (connection, browser, mut calls) = driven_browser().await;
                    let owner = $open(&browser).await;
                    let (_file, path) = har();
                    let mut opening = Box::pin(owner.route_from_har(&path, None));
                    start(&mut opening).await;

                    emit_close(&connection, GUID).await;
                    // The real driver refuses the route; this one does not.
                    _ = opening.await;

                    assert_eq!(next_closed(&mut calls).await, path);
                }

                #[tokio::test]
                async fn a_har_whose_route_is_refused_closes_with_its_owner() {
                    let (connection, browser, mut calls) = driven_browser().await;
                    let owner = $open(&browser).await;
                    let (_file, path) = har();
                    let refused = RouteFromHarOptions::default().url(REFUSED_PATTERN);
                    let error = owner.route_from_har(&path, refused).await.unwrap_err();
                    assert!(error.to_string().contains("no route"), "{error:?}");

                    emit_close(&connection, GUID).await;

                    assert_eq!(next_closed(&mut calls).await, path);
                }

                #[tokio::test(start_paused = true)]
                async fn unroute_all_closes_its_har_once_running_handlers_finish() {
                    let (connection, browser, mut calls) = driven_browser().await;
                    let owner = $open(&browser).await;
                    let ((_before, before), (_during, during)) = (har(), har());
                    owner.route_from_har(&before, None).await.unwrap();
                    let finish = run_handler(&connection, &owner).await;

                    let mut unrouting = Box::pin(owner.unroute_all(Some(UnrouteBehavior::Wait)));
                    start(&mut unrouting).await;
                    owner.route_from_har(&during, None).await.unwrap();
                    assert_none_closed(&mut calls).await;
                    finish.notify_one();
                    unrouting.await.unwrap();

                    assert_eq!(next_closed(&mut calls).await, before);
                    assert_none_closed(&mut calls).await;
                }

                #[tokio::test]
                async fn a_failed_har_lookup_logs_its_url_without_login_or_query() {
                    let (connection, browser, mut calls) = driven_browser().await;
                    let owner = $open(&browser).await;
                    let (_file, path) = har();
                    owner.route_from_har(&path, None).await.unwrap();

                    // The driver answers the lookup with nothing, which fails it.
                    let log = logged(async {
                        let url = "https://user-secret:pass-secret@host.test/data?sig=query-secret";
                        emit_route(&connection, GUID, url).await;
                        let sent = tokio::time::timeout(Duration::from_secs(5), calls.recv()).await;
                        let (call, _) = sent.expect("the request goes on").unwrap();
                        assert_eq!(call, "continue route");
                    })
                    .await;

                    assert!(log.contains("https://host.test/data"), "{log}");
                    assert!(!log.contains("secret"), "{log}");
                }

                #[tokio::test]
                async fn an_abandoned_unroute_all_closes_its_har() {
                    let (connection, browser, mut calls) = driven_browser().await;
                    let owner = $open(&browser).await;
                    let (_file, path) = har();
                    owner.route_from_har(&path, None).await.unwrap();

                    let _finish = run_handler(&connection, &owner).await;

                    let mut unrouting = Box::pin(owner.unroute_all(Some(UnrouteBehavior::Wait)));
                    start(&mut unrouting).await;
                    assert!(calls.try_recv().is_err(), "the handler still needs its HAR");
                    drop(unrouting);

                    assert_eq!(next_closed(&mut calls).await, path);
                }
            }
        };
    }

    #[test]
    fn an_unroute_all_dropped_outside_the_runtime_does_not_panic() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let page = runtime.block_on(async {
            let (connection, browser, _calls) = driven_browser().await;
            let page = open_page(&browser).await;
            let (_file, path) = har();
            page.route_from_har(&path, None).await.unwrap();
            page::run_handler(&connection, &page).await;
            page
        });
        let mut unrouting = Box::pin(page.unroute_all(Some(UnrouteBehavior::Wait)));
        runtime.block_on(start(&mut unrouting));

        drop(unrouting);
    }

    owner_tests!(page, Page, open_page);
    owner_tests!(context, BrowserContext, open_context);

    #[tokio::test(start_paused = true)]
    async fn a_contexts_har_outlives_its_page() {
        let (connection, browser, mut calls) = driven_browser().await;
        let context = browser.new_context().await.unwrap();
        let page = context.new_page().await.unwrap();
        let ((_shared, shared), (_own, own)) = (har(), har());
        context.route_from_har(&shared, None).await.unwrap();
        page.route_from_har(&own, None).await.unwrap();

        emit_close(&connection, "page").await;

        assert_eq!(next_closed(&mut calls).await, own);
        assert_none_closed(&mut calls).await;
    }
}
