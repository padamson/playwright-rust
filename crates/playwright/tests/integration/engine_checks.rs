//! What `firefox.rs` and `webkit.rs` both run, so the two engines are held to
//! the same behavior.

use crate::common::{open_page_in, poll_until, with_page_in};
use crate::test_server::TestServer;
use playwright_rs::expect;
use playwright_rs::protocol::click::{ClickOptions, MouseButton};
use playwright_rs::protocol::screenshot::{ScreenshotOptions, ScreenshotType};
use playwright_rs::protocol::{
    AddScriptTagOptions, AddStyleTagOptions, Browser, BrowserContextOptions, CheckOptions, Cookie,
    FillOptions, FulfillOptions, GotoOptions, LocalStorageItem, Origin, Page, Playwright,
    SelectOption, StorageState, Viewport,
};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PNG: &[u8] = &[0x89, 0x50, 0x4E, 0x47];
const JPEG: &[u8] = &[0xFF, 0xD8];

async fn with_engine(engine: &str, body: impl AsyncFnOnce(&Browser)) {
    crate::common::init_tracing();
    let playwright = Playwright::launch().await.expect("launch the driver");
    let browser_type = match engine {
        "firefox" => playwright.firefox(),
        "webkit" => playwright.webkit(),
        other => panic!("no smoke tests for {other}"),
    };
    let browser = browser_type
        .launch()
        .await
        .unwrap_or_else(|e| panic!("launch {engine}: is it installed? {e}"));
    assert_eq!(browser.name(), engine);
    body(&browser).await;
    browser.close().await.expect("close the browser");
}

async fn open(page: &Page, server: &TestServer, path: &str) {
    page.goto(&format!("{}{path}", server.url()), None)
        .await
        .unwrap_or_else(|e| panic!("open {path}: {e}"));
}

pub async fn page_and_context(engine: &str) {
    with_engine(engine, async |browser| {
        let server = TestServer::start().await;
        with_page_in(browser, async |page| navigates(page, &server).await).await;
        knows_its_pages_and_browser(browser).await;
        context_options_apply(browser).await;
        storage_state_is_restored(browser).await;
        server.shutdown();
    })
    .await;
}

async fn knows_its_pages_and_browser(browser: &Browser) {
    let context = browser.new_context().await.unwrap();
    assert_eq!(context.pages().len(), 0);
    let page = context.new_page().await.unwrap();
    assert_eq!(context.pages().len(), 1);
    let owner = context.browser().expect("the context's browser");
    assert_eq!(owner.name(), browser.name());
    assert_eq!(owner.version(), browser.version());
    page.close().await.unwrap();
    context.close().await.unwrap();
}

async fn navigates(page: &Page, server: &TestServer) {
    let index = format!("{}/", server.url());
    let response = page.goto(&index, None).await.unwrap().expect("a response");
    assert_eq!(response.status(), 200);
    assert_eq!(response.url(), index);
    assert_eq!(page.url(), index);
    assert_eq!(page.title().await.unwrap(), "Test Index");
    let content = page.content().await.unwrap();
    assert!(content.contains("<title>Test Index</title>"), "{content}");

    page.goto("data:text/html,<title>From a data URL</title>", None)
        .await
        .unwrap();
    let content = page.content().await.unwrap();
    assert!(content.contains("From a data URL"), "{content}");

    open(page, server, "/anchors.html").await;
    let navigated = page
        .expect_event("framenavigated", Some(5000.0))
        .await
        .unwrap();
    page.locator("#link-to-section1").click(None).await.unwrap();
    navigated.wait().await.expect("a hash navigation");
    assert_eq!(
        page.url(),
        format!("{}/anchors.html#section1", server.url())
    );
}

async fn inner_size(page: &Page) -> (u32, u32) {
    page.evaluate("[window.innerWidth, window.innerHeight]", ())
        .await
        .unwrap()
}

async fn context_options_apply(browser: &Browser) {
    let options = BrowserContextOptions::builder()
        .viewport(Viewport {
            width: 640,
            height: 480,
        })
        .locale("de-DE".to_string())
        .build();
    open_page_in(browser, Some(options), async |page| {
        assert_eq!(inner_size(page).await, (640, 480));
        let language = page.evaluate_value("navigator.language").await.unwrap();
        assert_eq!(language, "de-DE");

        page.set_viewport_size(Viewport {
            width: 375,
            height: 667,
        })
        .await
        .unwrap();
        assert_eq!(inner_size(page).await, (375, 667));
    })
    .await;
}

async fn storage_state_is_restored(browser: &Browser) {
    let state = StorageState::default()
        .cookies(vec![
            Cookie::new("saved", "cookie")
                .domain(".example.com")
                .same_site("Lax"),
        ])
        .origins(vec![Origin::new(
            "https://example.com",
            vec![LocalStorageItem::new("saved", "item")],
        )]);
    let options = BrowserContextOptions::builder()
        .storage_state(state)
        .build();
    open_page_in(browser, Some(options), async |page| {
        fulfill(
            page,
            "https://example.com/",
            200,
            "<title>example</title>",
            HashMap::new(),
        )
        .await;
        page.goto("https://example.com/", None).await.unwrap();
        let cookie = page.evaluate_value("document.cookie").await.unwrap();
        assert_eq!(cookie, "saved=cookie");
        let item = page
            .evaluate_value("localStorage.getItem('saved')")
            .await
            .unwrap();
        assert_eq!(item, "item");
    })
    .await;
}

async fn fulfill(
    page: &Page,
    url: &str,
    status: u16,
    html: &'static str,
    headers: HashMap<String, String>,
) {
    page.route(url, move |route| {
        let response = FulfillOptions::builder()
            .status(status)
            .headers(headers.clone())
            .content_type("text/html")
            .body_string(html)
            .build();
        async move { route.fulfill(response).await }
    })
    .await
    .unwrap();
}

pub async fn input(engine: &str) {
    with_engine(engine, async |browser| {
        let server = TestServer::start().await;
        with_page_in(browser, async |page| {
            fills_and_clicks(page, &server).await;
            checks_a_checkbox(page, &server).await;
            types_and_moves_the_mouse(page, &server).await;
            selects_and_uploads(page, &server).await;
        })
        .await;
        // On a page of its own: a pointer left by an earlier click can already
        // be over the button.
        with_page_in(browser, async |page| hovers(page, &server).await).await;
        server.shutdown();
    })
    .await;
}

async fn fills_and_clicks(page: &Page, server: &TestServer) {
    open(page, server, "/input.html").await;
    let field = page.locator("#input");
    field.fill("plain", None).await.unwrap();
    assert_eq!(field.input_value(None).await.unwrap(), "plain");
    let force = FillOptions::builder().force(true).build();
    field.fill("forced", Some(force)).await.unwrap();
    assert_eq!(field.input_value(None).await.unwrap(), "forced");

    open(page, server, "/button.html").await;
    let button = page.locator("#btn");
    button.click(None).await.unwrap();
    expect(button).to_have_text("clicked").await.unwrap();

    open(page, server, "/click_options.html").await;
    let right = ClickOptions::builder().button(MouseButton::Right).build();
    page.locator("#button").click(Some(right)).await.unwrap();
    // Engines differ on whether contextmenu or auxclick comes last; the page
    // writes "right" for both.
    let result = page.locator("#result");
    expect(result.clone())
        .to_contain_text("right")
        .await
        .unwrap();
    assert!(result.inner_text().await.unwrap().contains("right"));
}

async fn checks_a_checkbox(page: &Page, server: &TestServer) {
    open(page, server, "/checkbox.html").await;
    let checkbox = page.locator("#checkbox");
    checkbox.check(None).await.unwrap();
    assert!(checkbox.is_checked().await.unwrap());
    checkbox.set_checked(false, None).await.unwrap();
    assert!(!checkbox.is_checked().await.unwrap());
    checkbox.set_checked(true, None).await.unwrap();
    assert!(checkbox.is_checked().await.unwrap());
    checkbox.set_checked(false, None).await.unwrap();
    let force = CheckOptions::builder().force(true).build();
    checkbox.check(Some(force)).await.unwrap();
    assert!(checkbox.is_checked().await.unwrap());
}

async fn hovers(page: &Page, server: &TestServer) {
    open(page, server, "/hover.html").await;
    let tooltip = page.locator("#tooltip");
    expect(tooltip.clone()).to_be_hidden().await.unwrap();
    page.locator("#hover-button").hover(None).await.unwrap();
    expect(tooltip).to_be_visible().await.unwrap();
}

async fn types_and_moves_the_mouse(page: &Page, server: &TestServer) {
    open(page, server, "/keyboard_mouse.html").await;
    let field = page.locator("#keyboard-input");
    field.click(None).await.unwrap();
    page.keyboard().type_text("typed", None).await.unwrap();
    assert_eq!(field.input_value(None).await.unwrap(), "typed");

    page.mouse().click(150.0, 200.0, None).await.unwrap();
    expect(page.locator("#mouse-result"))
        .to_have_text("Clicked")
        .await
        .unwrap();
}

async fn selects_and_uploads(page: &Page, server: &TestServer) {
    open(page, server, "/select.html").await;
    let select = page.locator("#single-select");
    let chosen = select.select_option("cherry", None).await.unwrap();
    assert_eq!(chosen, ["cherry"]);
    let label = SelectOption::Label("Apple".to_string());
    assert_eq!(select.select_option(label, None).await.unwrap(), ["apple"]);
    let index = SelectOption::Index(2);
    assert_eq!(select.select_option(index, None).await.unwrap(), ["banana"]);

    open(page, server, "/upload.html").await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("upload.txt");
    std::fs::write(&file, "uploaded").unwrap();
    let field = page.locator("#single-file");
    field.set_input_files(&file, None).await.unwrap();
    expect(page.locator("#file-info"))
        .to_have_text("Single: upload.txt")
        .await
        .unwrap();
    let content: String = field
        .evaluate("input => input.files[0].text()", ())
        .await
        .unwrap();
    assert_eq!(content, "uploaded");
}

pub async fn assertions_and_timeouts(engine: &str) {
    with_engine(engine, async |browser| {
        let server = TestServer::start().await;
        with_page_in(browser, async |page| {
            open(page, &server, "/text.html").await;
            let heading = page.locator("h1");
            assert!(heading.is_visible().await.unwrap());
            let text = heading.text_content().await.unwrap();
            assert_eq!(text.as_deref(), Some("Welcome to Playwright"));
            expect(heading)
                .to_have_text("Welcome to Playwright")
                .await
                .unwrap();
            expect(page.locator("#long-text"))
                .to_contain_text("middle of the text")
                .await
                .unwrap();
            expect(page.locator("#name-input"))
                .to_have_value("John Doe")
                .await
                .unwrap();
            expect(page.locator("#name-input"))
                .to_be_enabled()
                .await
                .unwrap();
            expect(page.locator("#missing"))
                .to_be_hidden()
                .await
                .unwrap();

            page.evaluate_expression(
                "document.body.insertAdjacentHTML('beforeend', '<p id=late hidden>late</p>');
                 setTimeout(() => document.querySelector('#late').hidden = false, 300);",
            )
            .await
            .unwrap();
            expect(page.locator("#late")).to_be_visible().await.unwrap();

            let error = page
                .goto(
                    &format!("{}/slow.html", server.url()),
                    Some(GotoOptions::new().timeout(Duration::from_millis(100))),
                )
                .await
                .expect_err("the page takes longer than the timeout");
            assert!(
                matches!(&error, playwright_rs::Error::Timeout(m) if m.contains("/slow.html")),
                "{error:?}"
            );
        })
        .await;
        server.shutdown();
    })
    .await;
}

pub async fn scripts_and_screenshots(engine: &str) {
    with_engine(engine, async |browser| {
        let server = TestServer::start().await;
        with_page_in(browser, async |page| {
            page.add_init_script("window.fromInit = 'init';")
                .await
                .unwrap();
            open(page, &server, "/locators.html").await;
            let init = page.evaluate_value("window.fromInit").await.unwrap();
            assert_eq!(init, "init");

            let script = AddScriptTagOptions::builder()
                .content("window.fromTag = 'tag';")
                .build();
            page.add_script_tag(Some(script)).await.unwrap();
            let tag = page.evaluate_value("window.fromTag").await.unwrap();
            assert_eq!(tag, "tag");

            let style = AddStyleTagOptions::builder()
                .content("body { background-color: rgb(0, 128, 0) !important; }")
                .build();
            page.add_style_tag(style).await.unwrap();
            let color = page
                .evaluate_value("getComputedStyle(document.body).backgroundColor")
                .await
                .unwrap();
            assert_eq!(color, "rgb(0, 128, 0)");

            let png = page.screenshot(None).await.unwrap();
            assert!(png.starts_with(PNG));
            let options = ScreenshotOptions::builder()
                .screenshot_type(ScreenshotType::Jpeg)
                .quality(80)
                .build();
            let jpeg = page.screenshot(Some(options)).await.unwrap();
            assert!(jpeg.starts_with(JPEG));
            let heading = page.query_selector("h1").await.unwrap().expect("an h1");
            let element = heading.screenshot(None).await.unwrap();
            assert!(element.starts_with(PNG));
        })
        .await;
        server.shutdown();
    })
    .await;
}

pub async fn network_and_events(engine: &str) {
    with_engine(engine, async |browser| {
        let server = TestServer::start().await;
        with_page_in(browser, async |page| routes(page, &server).await).await;
        with_page_in(browser, async |page| {
            open(page, &server, "/").await;
            accepts_a_dialog(page).await;
            downloads(page).await;
            chooses_a_file(page, &server).await;
        })
        .await;
        server.shutdown();
    })
    .await;
}

async fn routes(page: &Page, server: &TestServer) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = Arc::clone(&seen);
    page.route("**/*", move |route| {
        let log = Arc::clone(&log);
        async move {
            let request = route.request();
            let url = request.url();
            log.lock()
                .unwrap()
                .push(format!("{} {url}", request.method()));
            if url.contains("block-me") {
                route.abort(None).await
            } else {
                route.continue_(None).await
            }
        }
    })
    .await
    .unwrap();

    let index = format!("{}/", server.url());
    let response = page.goto(&index, None).await.unwrap().expect("a response");
    assert_eq!(response.status(), 200);
    assert_eq!(page.title().await.unwrap(), "Test Index");
    let fetched = |path: &str| {
        let script = format!("fetch('{path}').then(() => 'answered', () => 'failed')");
        async move { page.evaluate_value(&script).await.unwrap() }
    };
    assert_eq!(fetched("/block-me.png").await, "failed");
    assert_eq!(fetched("/button.html").await, "answered");
    let seen = seen.lock().unwrap().clone();
    for path in ["/", "/block-me.png", "/button.html"] {
        let request = format!("GET {}{path}", server.url());
        assert!(seen.contains(&request), "no {request} in {seen:?}");
    }

    page.route("**/denied.json", |route| async move {
        route.abort(Some("accessdenied")).await
    })
    .await
    .unwrap();
    assert_eq!(fetched("/denied.json").await, "failed");

    let url = format!("{}/fulfilled", server.url());
    let headers = HashMap::from([("set-cookie".to_string(), "from=route; Path=/".to_string())]);
    fulfill(
        page,
        &url,
        201,
        "<title>Fulfilled</title><p>from the route",
        headers,
    )
    .await;
    let response = page.goto(&url, None).await.unwrap().expect("a response");
    assert_eq!(response.status(), 201);
    assert_eq!(page.title().await.unwrap(), "Fulfilled");
    expect(page.locator("p"))
        .to_have_text("from the route")
        .await
        .unwrap();
    let cookie = page.evaluate_value("document.cookie").await.unwrap();
    assert_eq!(cookie, "from=route");
}

async fn accepts_a_dialog(page: &Page) {
    page.on_dialog(|dialog| async move { dialog.accept(None).await })
        .await
        .unwrap();
    page.set_content(
        "<button onclick=\"this.textContent = confirm('Sure?')\">ask</button>",
        None,
    )
    .await
    .unwrap();
    let button = page.locator("button");
    button.click(None).await.unwrap();
    expect(button).to_have_text("true").await.unwrap();
}

async fn downloads(page: &Page) {
    page.set_content(
        "<a download='test.txt'>save</a>
         <script>
           document.querySelector('a').href = URL.createObjectURL(new Blob(['saved']));
         </script>",
        None,
    )
    .await
    .unwrap();
    let handled = Arc::new(Mutex::new(None));
    let name = Arc::clone(&handled);
    page.on_download(move |download| {
        let name = Arc::clone(&name);
        async move {
            *name.lock().unwrap() = Some(download.suggested_filename().to_string());
            Ok(())
        }
    })
    .await
    .unwrap();
    let waiter = page.expect_download(Some(5000.0)).await.unwrap();
    page.locator("a").click(None).await.unwrap();
    let download = waiter.wait().await.expect("a download");
    assert_eq!(download.suggested_filename(), "test.txt");
    let handler_ran = || handled.lock().unwrap().as_deref() == Some("test.txt");
    assert!(poll_until(Duration::from_secs(5), handler_ran).await);
    let path = download.path().await.unwrap().expect("a saved file");
    assert_eq!(std::fs::read_to_string(path).unwrap(), "saved");
}

async fn chooses_a_file(page: &Page, server: &TestServer) {
    open(page, server, "/upload.html").await;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("chosen.txt");
    std::fs::write(&file, "chosen").unwrap();
    let waiter = page.expect_file_chooser(Some(5000.0)).await.unwrap();
    page.locator("#single-file").click(None).await.unwrap();
    let chooser = waiter.wait().await.expect("a file chooser");
    assert!(!chooser.is_multiple());
    chooser.set_files(&[file]).await.unwrap();
    expect(page.locator("#file-info"))
        .to_have_text("Single: chosen.txt")
        .await
        .unwrap();
}
