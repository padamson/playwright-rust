use crate::browser_server::{Server, TEST_ENDPOINT};
use crate::common::{
    close_quietly, connect_shared, connect_shared_within, driver_node_and_package, launch_chromium,
    with_launched_page, with_page, with_page_in, with_page_with,
};
use futures_util::FutureExt;
use playwright_rs::protocol::{BrowserContext, BrowserContextOptions, Cookie};
use std::panic::AssertUnwindSafe;

#[tokio::test]
async fn a_panicking_body_fails_with_its_own_message_and_closes_its_context() {
    let (_playwright, browser) = launch_chromium().await;
    let mut context: Option<BrowserContext> = None;

    let outcome = AssertUnwindSafe(with_page_in(&browser, async |page| {
        context = Some(page.context().expect("the page's context"));
        panic!("the body failed");
    }))
    .catch_unwind()
    .await;

    let panic = outcome.expect_err("the body's panic reaches the test");
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"the body failed"));
    let context = context.expect("the body ran");
    assert!(context.is_closed(), "the context outlived a panicking body");
    browser.close().await.expect("close Chromium");
}

#[tokio::test]
async fn a_body_returns_its_value_and_its_context_is_closed() {
    let (_playwright, browser) = launch_chromium().await;
    let mut context: Option<BrowserContext> = None;

    let title = with_page_in(&browser, async |page| {
        context = Some(page.context().expect("the page's context"));
        page.set_content("<title>from the body</title>", None)
            .await
            .expect("set content");
        page.title().await.expect("read the title")
    })
    .await;

    assert_eq!(title, "from the body");
    assert!(context.expect("the body ran").is_closed());
    browser.close().await.expect("close Chromium");
}

#[tokio::test]
async fn a_second_page_does_not_see_the_first_pages_cookies() {
    let (_playwright, browser) = launch_chromium().await;

    with_page_in(&browser, async |page| {
        let cookie = Cookie::new("left", "behind").domain("example.com");
        let context = page.context().expect("the page's context");
        context.add_cookies(&[cookie]).await.expect("add a cookie");
    })
    .await;
    let cookies = with_page_in(&browser, async |page| {
        let context = page.context().expect("the page's context");
        context.cookies(None).await.expect("read the cookies")
    })
    .await;

    assert_eq!(
        cookies.len(),
        0,
        "the second page saw the first one's cookies"
    );
    browser.close().await.expect("close Chromium");
}

#[tokio::test]
async fn a_body_may_close_its_own_context() {
    let (_playwright, browser) = launch_chromium().await;
    with_page_in(&browser, async |page| {
        let context = page.context().expect("the page's context");
        context.close().await.expect("close the context");
    })
    .await;
    browser.close().await.expect("close Chromium");
}

#[tokio::test]
async fn a_body_may_close_the_browser() {
    with_launched_page(async |_playwright, browser, _page| {
        browser.close().await.expect("close Chromium");
    })
    .await;
}

#[tokio::test]
async fn a_close_that_never_finishes_is_given_up() {
    let gave_up = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        close_quietly(std::future::pending()),
    )
    .await;
    assert!(gave_up.is_ok(), "the fixture waited on a hung close");
}

#[tokio::test]
async fn with_page_gives_a_blank_page() {
    let url = with_page(async |page| page.url()).await;
    assert_eq!(url, "about:blank");
}

#[tokio::test]
async fn with_page_with_opens_its_page_in_a_context_made_from_the_options() {
    let options = BrowserContextOptions::builder()
        .user_agent("fixture-agent".to_string())
        .build();
    let agent: String = with_page_with(options, async |page| {
        page.evaluate_value("navigator.userAgent").await.unwrap()
    })
    .await;
    assert_eq!(agent, "fixture-agent");
}

#[tokio::test]
async fn a_page_opens_in_a_shared_browser_without_a_driver() {
    let (_log, server) = start_server().await;
    let browser = connect_shared(&server.endpoint).await;
    let text = with_page_in(&browser, async |page| {
        page.set_content("<p>shared</p>", None)
            .await
            .expect("set content");
        page.locator("p")
            .text_content()
            .await
            .expect("read the text")
    })
    .await;

    assert_eq!(text.as_deref(), Some("shared"));
    server.stop().await;
}

#[tokio::test]
async fn a_shared_endpoint_that_never_answers_is_given_up() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let endpoint = format!("ws://{}/", listener.local_addr().expect("address"));
    let _held = tokio::spawn(async move {
        let (socket, _) = listener.accept().await.expect("accept");
        std::future::pending::<()>().await;
        drop(socket);
    });

    let connect = AssertUnwindSafe(connect_shared_within(
        &endpoint,
        std::time::Duration::from_millis(200),
    ))
    .catch_unwind();
    let panic = tokio::time::timeout(std::time::Duration::from_secs(10), connect)
        .await
        .expect("the connect waited on a silent endpoint")
        .expect_err("a silent endpoint is an error");

    let message = panic
        .downcast_ref::<String>()
        .map(String::as_str)
        .unwrap_or_default();
    assert!(message.contains(&endpoint), "{message}");
}

/// A server, and the directory its log is in, which has to outlive it.
async fn start_server() -> (tempfile::TempDir, Server) {
    let dir = tempfile::tempdir().expect("temp dir");
    let (node, package) = driver_node_and_package();
    let server = Server::start(&node, &package, &dir.path().join("log"), None)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    (dir, server)
}

/// Runs `with_page_gives_a_blank_page` in a process of its own, pointed at
/// `endpoint`. Returns whether it passed, and what it printed.
async fn blank_page_test_in_a_child(
    endpoint: &str,
    browsers: Option<&std::path::Path>,
) -> (bool, String) {
    let mut child = tokio::process::Command::new(std::env::current_exe().expect("test binary"));
    child
        .args(["--exact", "fixtures::with_page_gives_a_blank_page"])
        .env(TEST_ENDPOINT, endpoint)
        .kill_on_drop(true);
    if let Some(browsers) = browsers {
        child.env("PLAYWRIGHT_BROWSERS_PATH", browsers);
    }
    let output = child.output().await.expect("run the child test");
    let text = [output.stdout, output.stderr].concat();
    let text = String::from_utf8_lossy(&text).into_owned();
    assert!(text.contains("running 1 test"), "{text}");
    (output.status.success(), text)
}

#[tokio::test]
async fn with_page_uses_the_shared_browser_and_needs_none_installed() {
    let (_log, server) = start_server().await;
    let empty = tempfile::tempdir().expect("temp dir");

    let (passed, output) =
        blank_page_test_in_a_child(&server.endpoint, Some(&empty.path().join("none"))).await;

    assert!(passed, "{output}");
    server.stop().await;
}

#[tokio::test]
async fn with_page_fails_when_the_shared_browser_cannot_be_reached() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let endpoint = format!("ws://{}/", listener.local_addr().expect("address"));
    drop(listener);

    let (passed, output) = blank_page_test_in_a_child(&endpoint, None).await;

    assert!(!passed, "{output}");
    let expected = format!("connect to the shared browser at {endpoint}");
    assert!(output.contains(&expected), "{output}");
}

#[tokio::test]
async fn a_stopped_server_refuses_connections() {
    let (_log, server) = start_server().await;
    let address = server
        .endpoint
        .trim_start_matches("ws://")
        .split('/')
        .next()
        .expect("host and port")
        .to_owned();
    tokio::net::TcpStream::connect(&address)
        .await
        .expect("a running server accepts");

    server.stop().await;

    let error = tokio::net::TcpStream::connect(&address)
        .await
        .expect_err("a stopped server accepted a connection");
    assert_eq!(error.kind(), std::io::ErrorKind::ConnectionRefused);
}

#[tokio::test]
async fn watching_a_server_for_an_early_exit_leaves_it_running() {
    let (_log, mut server) = start_server().await;

    let watch = tokio::time::timeout(std::time::Duration::from_secs(1), server.exited()).await;

    assert!(watch.is_err(), "the server exited: {watch:?}");
    server.stop().await;
}

#[tokio::test]
async fn a_server_exits_when_its_browser_dies() {
    let (_log, mut server) = start_server().await;
    let browser = connect_shared(&server.endpoint).await;
    let session = browser
        .new_browser_cdp_session()
        .await
        .expect("open a CDP session");

    // The browser can be gone before it answers.
    let _ = tokio::time::timeout(
        std::time::Duration::from_secs(5),
        session.send("Browser.close", None),
    )
    .await;

    let status = tokio::time::timeout(std::time::Duration::from_secs(10), server.exited())
        .await
        .expect("the server outlived its browser")
        .expect("wait for the server");
    assert_eq!(status.code(), Some(1));
}
