//! The dogfood deploy gate: serve the Trunk-built landing page and drive it
//! with playwright-rs, asserting it works as advertised. Because the site is a
//! Leptos CSR/WASM app, these assertions also prove the WASM bundle boots and
//! that its interactive widgets actually react (a static-HTML check could not).
//!
//! The steps are written the way you would test a real app: wait for the SPA
//! to render (auto-waiting locators, no sleeps), perform user interactions and
//! assert the resulting state, then check key content. Each step also writes an
//! element screenshot to `crates/site/dist/receipts/steps/`, and the whole run
//! is traced to `dist/receipts/trace.zip`; the page's walkthrough surfaces both.
//! Those artifacts are byproducts. The assertions are the gate.
//!
//! Run after building the site:
//!   (cd crates/site && trunk build)
//!   cargo test --manifest-path crates/site-e2e/Cargo.toml
//!
//! Skips gracefully when `crates/site/dist` is absent.

mod common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::http::{StatusCode, header::CONTENT_TYPE};
use axum::response::IntoResponse;
use playwright_rs::protocol::{
    ActionCursor, Animations, AriaSnapshotMode, AriaSnapshotOptions, Page, Playwright,
    ScreencastStartOptions, ScreenshotOptions, ShowActionsOptions, ShowActionsStyle,
    StartHarOptions, TracingStartOptions, TracingStopOptions, Viewport,
};
use playwright_rs::{expect, expect_page};
use tower_http::services::ServeDir;

use common::{broken_responses, launch_page, serve, serve_snapshot, snapshot_env};

fn dist_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/dist")
}

/// What the in-process backend answers for `/versions.json`: the JSON, or
/// `None` for an outage. Shared with the test, which rewrites it mid-run.
type Backend = Arc<Mutex<Option<String>>>;

fn backend_answering(manifest: &str) -> Backend {
    Arc::new(Mutex::new(Some(manifest.to_string())))
}

/// A router answering `/versions.json` from `backend`, for stubbing what the
/// version switcher fetches.
fn versions_manifest(backend: &Backend) -> Router {
    let answers = backend.clone();
    Router::new().route(
        "/versions.json",
        axum::routing::get(move || {
            let answer = answers.lock().expect("backend lock").clone();
            async move {
                match answer {
                    Some(json) => ([(CONTENT_TYPE, "application/json")], json).into_response(),
                    None => StatusCode::SERVICE_UNAVAILABLE.into_response(),
                }
            }
        }),
    )
}

/// The built site, or `None` when it is absent — these tests skip rather than
/// fail so `cargo test` is useful without a prior `trunk build`.
fn dist_or_skip(what: &str) -> Option<PathBuf> {
    let dist = dist_dir();
    if dist.join("index.html").exists() {
        return Some(dist);
    }
    eprintln!(
        "skipping {what}: {} not built. Run `trunk build` in crates/site first.",
        dist.display()
    );
    None
}

/// The origin every in-process test serves the site on. Nothing listens here,
/// and the driver never resolves it.
const IN_PROCESS_ORIGIN: &str = "https://playwright-rust.test";

/// Open the landing page without a socket, serving `dist` straight from the
/// test process through `route_service`.
///
/// Two tests deliberately keep the socket instead, and should not be migrated:
/// `landing_page_works_as_advertised` is the walkthrough the landing page
/// narrates as running "against the page", and the second walkthrough's whole
/// point is the contrast with it; and `deployed_snapshot_is_sound` checks that
/// assets resolve under the deployed path layout, which is worth asserting
/// against a real server. Keeping one socket path also means an ordinary
/// network regression still shows up in this suite.
async fn open_site_in_process(
    dist: &PathBuf,
    overlay: Option<Router>,
) -> (Playwright, playwright_rs::protocol::Browser, Page) {
    let app = overlay
        .unwrap_or_else(Router::new)
        .fallback_service(ServeDir::new(dist));
    let (pw, browser, page) = launch_page().await;
    page.route_service(&format!("{IN_PROCESS_ORIGIN}/**"), app)
        .await
        .expect("serve the site in-process");
    page.goto(IN_PROCESS_ORIGIN, None)
        .await
        .expect("navigate to the in-process site");
    (pw, browser, page)
}

/// Write an element screenshot of `selector` to the step file. An element
/// screenshot scrolls the element into view and frames it tightly, so each
/// step's receipt is distinct (a viewport screenshot of adjacent sections looks
/// nearly identical).
async fn shot(page: &Page, steps: &Path, file: &str, selector: &str) {
    // Freeze CSS animations/transitions so the receipt captures the settled
    // state. This consumes the `animations` option that dogfooding this very
    // site added to playwright-rs.
    let opts = ScreenshotOptions::builder()
        .animations(Animations::Disabled)
        .build();
    let bytes = page
        .locator(selector)
        .screenshot(opts)
        .await
        .unwrap_or_else(|e| panic!("screenshot {selector}: {e:?}"));
    std::fs::write(steps.join(file), bytes)
        .unwrap_or_else(|e| panic!("write step screenshot {file}: {e:?}"));
}

#[tokio::test]
async fn landing_page_works_as_advertised() {
    let Some(dist) = dist_or_skip("dogfood test") else {
        return;
    };
    // Write receipts into the site's `public/receipts/` source dir (not dist/).
    // Trunk's copy-dir re-copies it into dist on every build, so receipts
    // survive `trunk serve` rebuilds and show up with hot reload.
    let receipts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/public/receipts");
    let steps = receipts.join("steps");
    std::fs::create_dir_all(&steps).expect("create receipts/steps dir");

    let (addr, server) = serve(&dist).await;

    let pw = Playwright::launch().await.expect("launch playwright");
    // WebMCP is behind a flag in Chromium; step 7 drives the page's tools.
    let browser = pw
        .chromium()
        .launch_with_options(
            playwright_rs::LaunchOptions::new().args(vec!["--enable-features=WebMCP".into()]),
        )
        .await
        .expect("launch chromium with WebMCP");
    let context = browser.new_context().await.expect("new context");

    // Trace the whole run; published as a downloadable receipt.
    let tracing = context.tracing().await.expect("tracing handle");
    tracing
        .start(Some(
            TracingStartOptions::default()
                .name("playwright-rust.dev dogfood")
                .screenshots(true)
                .snapshots(true),
        ))
        .await
        .expect("start trace");

    // Also record a HAR of the run; published as a downloadable receipt so
    // visitors can see exactly what the page loaded. Real network traffic, no
    // contrived surface needed.
    tracing
        .start_har(
            receipts.join("dogfood.har").to_string_lossy().into_owned(),
            Some(StartHarOptions::default()),
        )
        .await
        .expect("start HAR recording");

    let page = context.new_page().await.expect("new page");
    page.goto(&format!("http://{addr}"), None)
        .await
        .expect("navigate to site");

    // Asset paths (receipts, images) must be RELATIVE so they resolve under the
    // version subpath (/vX.Y.Z/ or /dev/) on the deployed site, not the domain
    // root. Root-absolute "/receipts/..." 404'd on the versioned deploy. The
    // gate serves at root (where both resolve), so guard the invariant directly.
    let abs_assets = page
        .locator(
            "img[src^='/receipts'], a[href^='/receipts'], img[src^='/crates-io'], a[href^='/architecture']",
        )
        .count()
        .await
        .expect("count root-absolute asset paths");
    assert_eq!(
        abs_assets, 0,
        "receipt/image paths must be relative so they resolve under the version subpath"
    );

    // Step 1: the SPA renders. The locator auto-waits for the WASM app to mount
    // and paint the hero, so there is no sleep or readiness polling.
    expect(page.locator("#hero-title"))
        .to_have_text("Playwright for Rust")
        .await
        .expect("hero renders once the WASM app boots");
    // The primary CTA must point at the docs (a navigation contract: catches a
    // broken or wrong docs link).
    expect(page.locator("#cta-docs"))
        .to_have_attribute("href", "https://docs.rs/playwright-rs")
        .await
        .expect("the Docs button links to docs.rs");
    // The architecture tree ships inside the snapshot, so both links to it
    // are relative; the snapshot gate proves the target resolves.
    for link in ["#cta-architecture", "#footer-architecture"] {
        expect(page.locator(link))
            .to_have_attribute("href", "architecture/")
            .await
            .unwrap_or_else(|e| panic!("{link} links to the bundled architecture tree: {e:?}"));
    }
    // Accessibility guard: assert the page's key landmarks via the page-level
    // ARIA snapshot (Playwright 1.60). Partial/template matching keeps it robust
    // to unrelated copy changes while catching structural a11y regressions (the
    // hero stops being a level-1 heading in a `banner`, a section heading loses
    // its level, etc.).
    expect_page(&page)
        .to_match_aria_snapshot(
            "- banner:\n  - heading \"Playwright for Rust\" [level=1]\n- heading \"Install\" [level=2]\n- heading \"What you get\" [level=2]",
        )
        .await
        .expect("the page's accessibility landmarks are present");
    // Publish the full accessibility tree as a downloadable receipt, with each
    // element's bounding box appended (the 1.60 `boxes` option).
    let aria_tree = page
        .aria_snapshot(Some(AriaSnapshotOptions::default().boxes(true)))
        .await
        .expect("aria snapshot");
    std::fs::write(receipts.join("aria-snapshot.txt"), aria_tree).expect("write aria receipt");
    // The hero the way an agent reads it: `ai` mode tags each element with a
    // ref, and get_by_ref turns the one it picked back into a locator. The
    // snapshot is scoped to the hero, since the footer has a Docs link too.
    let ai_tree = page
        .locator("#hero")
        .aria_snapshot(AriaSnapshotOptions::default().mode(AriaSnapshotMode::Ai))
        .await
        .expect("ai-mode aria snapshot of the hero");
    let docs_ref = ai_tree
        .lines()
        .find(|line| line.contains(r#"link "Docs""#))
        .and_then(|line| line.split("[ref=").nth(1))
        .and_then(|rest| rest.split(']').next())
        .unwrap_or_else(|| {
            panic!("the hero's ai snapshot names its Docs link with a ref:\n{ai_tree}")
        });
    expect(page.get_by_ref(docs_ref))
        .to_have_attribute("id", "cta-docs")
        .await
        .expect("the snapshot's ref resolves to the hero's Docs button");
    shot(&page, &steps, "01.png", "#hero").await;

    // Step 2: switch the comparison language and assert the resulting state.
    // The default tab is Python; clicking Java must swap the snippet and mark
    // the Java tab selected.
    let comparison = page.locator("#comparison");
    expect(comparison.clone())
        .to_contain_text("sync_playwright")
        .await
        .expect("comparison defaults to Python");
    page.locator("[data-lang='Java']")
        .click(None)
        .await
        .expect("click the Java tab");
    expect(page.locator("[data-lang='Java']"))
        .to_have_attribute("aria-selected", "true")
        .await
        .expect("the Java tab becomes selected");
    expect(comparison.clone())
        .to_contain_text("Playwright.create()")
        .await
        .expect("the Java snippet is shown");
    expect(comparison)
        .not()
        .to_contain_text("sync_playwright")
        .await
        .expect("the Python snippet is replaced");
    shot(&page, &steps, "02.png", "#comparison").await;

    // Step 3: a second interactive widget. Switch the cross-browser tile from
    // Chromium to Firefox, scoping the locator to that card.
    page.locator("#feature-cross-browser [data-lang='Firefox']")
        .click(None)
        .await
        .expect("click the Firefox engine tab");
    expect(page.locator("#feature-cross-browser [data-lang='Firefox']"))
        .to_have_attribute("aria-selected", "true")
        .await
        .expect("the Firefox tab becomes selected");
    expect(page.locator("#feature-cross-browser [data-lang='Chromium']"))
        .to_have_attribute("aria-selected", "false")
        .await
        .expect("the Chromium tab deselects");
    expect(page.locator("#feature-cross-browser"))
        .to_contain_text("firefox")
        .await
        .expect("the Firefox snippet is shown");
    shot(&page, &steps, "03.png", "#feature-cross-browser").await;

    // Step 4: every feature card renders its own snippet, actually highlighted.
    // For each card assert it is visible, shows a token unique to its snippet
    // (so we are not testing one shared constant), and that its code contains
    // colored <span>s. The color check is what proves the build-time syntect
    // HTML rendered as markup: a broken pipeline (escaped text, empty const, no
    // highlighting) would show the same text but zero colored spans.
    // The list must cover every card the page renders, which the count check
    // below enforces. Twice now a release has added cards here with no
    // coverage at all (webstorage/webauthn/fake-fs in 0.15.0, then
    // wait-for-function/evaluate-callback/session-state in 0.16.0), each time
    // by adding to the page and not to this hand-maintained list. An
    // unreleased card renders only on the dev build, which the hero's
    // crates.io badge identifies.
    let is_dev = page
        .locator("#hero-badges img[alt='crates.io: unreleased']")
        .count()
        .await
        .expect("count the unreleased badge")
        == 1;
    let cards = [
        ("#feature-locators", "page.locator", false),
        ("#feature-assertions", "to_have_text", false),
        ("#feature-cross-browser", "launch", false),
        ("#feature-routing", "route", false),
        ("#feature-tracing", "tracing_subscriber", false),
        ("#feature-responsive", "set_viewport_size", false),
        ("#feature-webstorage", "local_storage", false),
        ("#feature-webauthn", "credentials", false),
        ("#feature-wait-for-function", "wait_for_function", false),
        ("#feature-typed-evaluate", "getBoundingClientRect", false),
        (
            "#feature-evaluate-callback",
            "evaluate_with_callback",
            false,
        ),
        ("#feature-session-state", "storage_state", false),
        ("#feature-fake-fs", "fake_file_system", false),
        ("#feature-route-service", "route_service", false),
        ("#feature-webmcp", "webmcp", false),
    ];
    let cards: Vec<(&str, &str)> = cards
        .into_iter()
        .filter_map(|(id, token, unreleased)| (is_dev || !unreleased).then_some((id, token)))
        .collect();
    let rendered = page
        .locator("[id^='feature-']")
        .count()
        .await
        .expect("count rendered feature cards");
    assert_eq!(
        rendered,
        cards.len(),
        "{rendered} feature cards render but {} are checked; add the new card \
         (id + a token unique to its snippet) to the list above",
        cards.len()
    );
    for &(id, token) in &cards {
        expect(page.locator(id))
            .to_be_visible()
            .await
            .unwrap_or_else(|e| panic!("feature card {id} should render: {e:?}"));
        expect(page.locator(id))
            .to_contain_text(token)
            .await
            .unwrap_or_else(|e| panic!("feature card {id} should show its snippet: {e:?}"));
    }
    // Every card highlights its code: the first colored span inside each card,
    // one per card, so a card that renders plain text drops the count.
    let colored_per_card = page
        .locator("span[style*='color']")
        .first()
        .within(&page.locator("[id^='feature-']"))
        .count()
        .await
        .expect("count cards with highlighted code");
    if colored_per_card != rendered {
        let mut plain = Vec::new();
        for (id, _) in &cards {
            let colored = page
                .locator(format!("{id} span[style*='color']"))
                .count()
                .await
                .unwrap_or_else(|e| panic!("count colored spans in {id}: {e:?}"));
            if colored == 0 {
                plain.push(*id);
            }
        }
        panic!(
            "{colored_per_card} of {rendered} feature cards render highlighted code; \
             the ones with none: {plain:?}"
        );
    }
    shot(&page, &steps, "04.png", "#features").await;

    // Step 5: the footer is up front about being an unofficial binding.
    let disclaimer = page.locator("#disclaimer");
    expect(disclaimer.clone())
        .to_contain_text("unofficial")
        .await
        .expect("footer discloses unofficial status");
    expect(disclaimer)
        .to_contain_text("Microsoft")
        .await
        .expect("footer names the Microsoft trademark");
    shot(&page, &steps, "05.png", "#footer").await;

    // Step 6: demonstrate masking. Capture the hero with its badges redacted
    // behind a solid rust-colored box. This consumes the mask / mask_color
    // screenshot options that completed screenshot parity in playwright-rs.
    let masked = ScreenshotOptions::builder()
        .animations(Animations::Disabled)
        .mask(vec![page.locator("#hero-badges img")])
        .mask_color("#ce422b")
        .build();
    let bytes = page
        .locator("#hero")
        .screenshot(Some(masked))
        .await
        .expect("masked hero screenshot");
    std::fs::write(steps.join("06.png"), bytes).expect("write step 06 screenshot");

    // Step 7: an agent changes the page through a tool the page publishes
    // (WebMCP), and the locators a click would be checked with confirm it.
    // Step 2 switched to Java by clicking; the agent asks for .NET.
    let shown: serde_json::Value = page
        .webmcp()
        .call_tool(
            "compare_with",
            &serde_json::json!({ "language": ".NET" }),
            None,
        )
        .await
        .expect("call compare_with");
    let answer = shown["content"][0]["text"].as_str().unwrap_or_default();
    assert!(
        answer.contains(".NET:") && answer.contains("Rust:"),
        "the agent gets both versions: {shown}"
    );
    expect(page.locator("#comparison [data-lang='.NET']"))
        .to_have_attribute("aria-selected", "true")
        .await
        .expect("the tool switched the comparison as a click would");
    shot(&page, &steps, "07.png", "#comparison").await;

    // The walkthrough is itself an interactive stepper. Driving it covers the
    // third interactive widget on the page.
    page.locator("#walk-next")
        .click(None)
        .await
        .expect("click the walkthrough Next button");
    expect(page.locator("#walkthrough"))
        .to_contain_text("Step 2 of 7")
        .await
        .expect("the walkthrough advances to the next step");

    // Write the HAR receipt (every request the run made).
    tracing.stop_har().await.expect("write HAR receipt");

    // Save the trace zip as the deep-dive receipt.
    tracing
        .stop(Some(TracingStopOptions::default().path(
            receipts.join("trace.zip").to_string_lossy().into_owned(),
        )))
        .await
        .expect("write trace receipt");
    // A published receipt nobody can open is no receipt: read it back with
    // the crate's own parser and find the run's navigation in it. A driver
    // that changes the trace format, or how it names calls, fails here
    // instead of in a visitor's download.
    let mut trace =
        playwright_rs::trace::open(receipts.join("trace.zip")).expect("open trace receipt");
    let actions = trace
        .actions()
        .expect("trace actions")
        .collect::<Result<Vec<_>, _>>()
        .expect("every action in the receipt parses");
    assert!(
        actions
            .iter()
            .any(|a| a.method == "goto" && a.end_time.is_some()),
        "the trace receipt records the completed navigation: {:?}",
        actions.iter().map(|a| &a.method).collect::<Vec<_>>()
    );

    browser.close().await.ok();
    server.abort();
}

/// The version switcher is fetch-driven (it reads `/versions.json` at runtime),
/// so prove it boots, populates the dropdown from the manifest, and shows the
/// "unreleased" banner on the dev build — served with a fixture manifest.
#[tokio::test]
async fn version_switcher_lists_versions_and_warns_on_dev() {
    let Some(dist) = dist_or_skip("switcher test") else {
        return;
    };

    // Overlay a fixture manifest the dev build can fetch.
    let manifest = versions_manifest(&backend_answering(
        r#"{"latest":"9.9.9","versions":["9.9.9","0.14.0"]}"#,
    ));
    let (_pw, browser, page) = open_site_in_process(&dist, Some(manifest)).await;

    // The dropdown is always present; once the manifest loads it carries the
    // published versions, and the dev build shows the unreleased banner.
    expect(page.locator("#version-select"))
        .to_be_visible()
        .await
        .expect("version dropdown visible");
    expect(page.locator("#version-select"))
        .to_contain_text("v0.14.0")
        .await
        .expect("dropdown lists published version from manifest");
    expect(page.locator("text=Unreleased dev build"))
        .to_be_visible()
        .await
        .expect("dev build shows the unreleased banner");

    browser.close().await.ok();
}

/// The dev (main HEAD) build reflects its ahead-of-crates.io state: it installs
/// from git and its hero badges read "unreleased", where a release snapshot pins
/// the published version. The dogfood build is SITE_VERSION=dev, so these
/// dev-only distinctives must render.
#[tokio::test]
async fn dev_build_reflects_unreleased_state() {
    let Some(dist) = dist_or_skip("dev-features test") else {
        return;
    };
    let (_pw, browser, page) = open_site_in_process(&dist, None).await;

    // The dev build installs from git (main HEAD), not the crates.io version.
    expect(page.locator("#install"))
        .to_contain_text("git = \"https://github.com/padamson/playwright-rust\"")
        .await
        .expect("dev build's install block uses a git dependency");

    // The dev build's hero badges reflect unreleased reality: crates.io shows
    // "unreleased" (not the published version) and the Playwright badge tracks
    // the newer bundled driver. Match on alt text (robust to the external
    // shields image not loading in CI).
    let crates_badge = page
        .locator("#hero-badges img[alt='crates.io: unreleased']")
        .count()
        .await
        .expect("count crates.io badge");
    assert_eq!(
        crates_badge, 1,
        "dev build shows the unreleased crates.io badge"
    );
    let pw_badge = page
        .locator("#hero-badges img[alt='Playwright 1.65.2']")
        .count()
        .await
        .expect("count Playwright badge");
    assert_eq!(pw_badge, 1, "dev build shows the 1.65.2 Playwright badge");

    // Dogfood the screencast API (shipped in 0.15.0): record the page with
    // cursor decoration and save a frame as the DogfoodBanner's receipt (the
    // snapshot build copies receipts into release snapshots too). This is the
    // live on_frame path, flow-controlled by the driver since 1.62: it only
    // streams because the client acks frames.
    let receipts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/public/receipts");
    std::fs::create_dir_all(&receipts).expect("create receipts dir");

    let latest_frame: Arc<Mutex<Option<Vec<u8>>>> = Arc::new(Mutex::new(None));
    let sink = latest_frame.clone();
    let screencast = page.screencast();
    screencast.on_frame(move |frame| {
        let sink = sink.clone();
        async move {
            *sink.lock().unwrap() = Some(frame.data.to_vec());
            Ok(())
        }
    });
    screencast
        .start(ScreencastStartOptions::default())
        .await
        .expect("start screencast");
    screencast
        .show_actions(
            ShowActionsOptions::default()
                .cursor(ActionCursor::Pointer)
                .style(
                    ShowActionsStyle::default()
                        .point("width: 18px; height: 18px; border-radius: 50%; background: #ce422b")
                        .highlight("outline: 2px solid #ce422b"),
                ),
        )
        .await
        .expect("show_actions with a pointer cursor and the brand style");
    // An interaction makes the cursor overlay appear and drives fresh frames.
    page.locator("#cta-docs")
        .hover(None)
        .await
        .expect("hover the docs CTA");

    // Poll for a streamed frame (no fixed pre-assert sleep).
    let mut captured = None;
    for _ in 0..60 {
        if let Some(bytes) = latest_frame.lock().unwrap().clone() {
            captured = Some(bytes);
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    screencast.stop().await.ok();
    let frame = captured.expect("screencast should stream at least one frame");
    std::fs::write(receipts.join("screencast.jpeg"), frame).expect("write screencast receipt");

    browser.close().await.ok();
}

/// The artifact that actually deploys — not the build the gate above drives.
///
/// The Pages workflow builds `dist/` at `SITE_VERSION=dev` with public-url `/`
/// for the dogfood gate, then builds a *second* time into `dist-snapshot/` at
/// `SITE_VERSION=<ver>` with public-url `/<dest>/`, and ships that. Two classes
/// of breakage are invisible to the gate by construction:
///
/// - **Sub-path resolution.** A root-absolute asset resolves at `/` and 404s
///   under `/vX.Y.Z/`. This already shipped once (`46f12fa`).
/// - **Release-only rendering.** Components branch on `version::is_dev()`, so
///   the release values (`PLAYWRIGHT_RELEASED`, `install.toml`) are unreachable
///   from a dev build. These shipped stale to `/v0.15.0/` and were caught by
///   eye, not by test.
///
/// Driven by env so it exercises the real artifact rather than rebuilding one:
///   `SNAPSHOT_DIST`     path to the snapshot dist dir
///   `SNAPSHOT_BASE`     base path it was built for, e.g. `/v0.15.0/`
///   `SNAPSHOT_VERSION`  the `SITE_VERSION` used, e.g. `0.15.0` or `dev`
///
/// Skips when unset, so a plain `cargo test` stays useful locally.
#[tokio::test]
async fn deployed_snapshot_is_sound() {
    let Some((dist, base, version)) = snapshot_env("snapshot test") else {
        return;
    };
    assert!(
        dist.join("index.html").exists(),
        "SNAPSHOT_DIST has no index.html: {}",
        dist.display()
    );

    // Mirror the real gh-pages layout: the snapshot lives under its base path,
    // while the version manifest sits at the *root*, shared by every snapshot.
    // Serving only the sub-path would 404 the switcher's `/versions.json` fetch
    // and misreport it as broken — the first run of this test did exactly that.
    let manifest = format!(r#"{{"latest":"{version}","versions":["{version}"]}}"#);
    let overlay = versions_manifest(&backend_answering(&manifest));
    let (addr, server) = serve_snapshot(&dist, &base, Some(overlay)).await;

    let (_pw, browser, page) = launch_page().await;

    // Registered before navigating: any 4xx/5xx here is an asset the snapshot
    // build pointed at the wrong place. This is the sub-path guard.
    let broken = broken_responses(&page).await;

    page.goto(&format!("http://{addr}{base}"), None)
        .await
        .expect("navigate to snapshot under its base path");

    // The hero only renders once the WASM bundle boots, which it cannot do if
    // its own assets 404 — so this doubles as the "bundle loads" assertion.
    expect(page.locator("#hero"))
        .to_be_visible()
        .await
        .expect("snapshot renders under its base path");

    if version == "dev" {
        expect(page.locator("#install"))
            .to_contain_text("git = \"https://github.com/padamson/playwright-rust\"")
            .await
            .expect("dev snapshot installs from git");
    } else {
        // Invariants that are only true at release time, which is exactly when
        // this runs. `cargo xtask verify-driver-version` cannot cover the first
        // one: it anchors only PLAYWRIGHT_DEV, because the released value
        // legitimately lags main between releases.
        let badge = format!("Playwright {}", playwright_rs::PLAYWRIGHT_VERSION);
        let count = page
            .locator(format!("#hero-badges img[alt='{badge}']"))
            .count()
            .await
            .expect("count Playwright badge");
        assert_eq!(
            count, 1,
            "release snapshot must advertise the driver it bundles ({badge}); \
             PLAYWRIGHT_RELEASED in hero.rs is stale"
        );

        let minor = version.split('.').take(2).collect::<Vec<_>>().join(".");
        let pin = format!("playwright-rs = \"{minor}\"");
        expect(page.locator("#install"))
            .to_contain_text(&pin)
            .await
            .unwrap_or_else(|e| panic!("release snapshot install pin should be {pin}: {e:?}"));

        let unreleased = page
            .locator("[data-unreleased-badge]")
            .count()
            .await
            .expect("count unreleased badges");
        assert_eq!(
            unreleased, 0,
            "unreleased feature cards are dev-only; they must not ship in a release snapshot"
        );
    }

    let broken = broken.lock().unwrap().clone();
    assert!(
        broken.is_empty(),
        "snapshot requested assets that do not resolve under {base}: {broken:#?}"
    );

    browser.close().await.ok();
    server.abort();
}

/// Serve this site in-process through `route_service` and rewrite its backend
/// under the running app; each step writes the receipt the second walkthrough
/// shows.
#[tokio::test]
async fn site_served_in_process_boots_and_reacts() {
    let Some(dist) = dist_or_skip("in-process serving test") else {
        return;
    };
    let receipts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/public/receipts");
    let steps = receipts.join("serve");
    std::fs::create_dir_all(&steps).expect("create receipts/serve dir");

    // Step 1: the app under test, its backend owned by the test. Nothing is
    // listening, and the origin is made up.
    let backend = backend_answering(r#"{"latest":"9.9.9","versions":["9.9.9","0.17.0"]}"#);
    let app = versions_manifest(&backend).fallback_service(ServeDir::new(&dist));

    let (_pw, browser, page) = launch_page().await;
    page.route_service(&format!("{IN_PROCESS_ORIGIN}/**"), app)
        .await
        .expect("register the in-process app");
    page.goto(IN_PROCESS_ORIGIN, None)
        .await
        .expect("navigate to the in-process site");
    expect(page.locator("#hero-title"))
        .to_have_text("Playwright for Rust")
        .await
        .expect("the wasm app boots when served in-process");
    let secure = page
        .evaluate_value("String(window.isSecureContext) + ':' + location.origin")
        .await
        .expect("probe the security context");
    assert_eq!(secure, format!("true:{IN_PROCESS_ORIGIN}"));
    shot(&page, &steps, "01.png", "#hero").await;

    // The switcher bar is one wide row; a phone-width viewport keeps its
    // receipts legible in the walkthrough's frame.
    page.set_viewport_size(Viewport {
        width: 480,
        height: 640,
    })
    .await
    .expect("narrow the viewport");

    // Step 2: the router answered the app's own fetch with the test's JSON.
    expect(page.locator("#version-select"))
        .to_contain_text("v9.9.9")
        .await
        .expect("the switcher lists the made-up release the in-process endpoint returned");
    expect(page.locator("#version-switcher a"))
        .to_contain_text("v9.9.9")
        .await
        .expect("the banner nudges toward the made-up release");
    shot(&page, &steps, "02.png", "#version-switcher").await;

    // Step 3: rewrite the backend's answer; the app follows on reload.
    *backend.lock().expect("backend lock") =
        Some(r#"{"latest":"0.17.0","versions":["0.17.0"]}"#.to_string());
    page.reload(None)
        .await
        .expect("reload against the new answer");
    expect(page.locator("#version-switcher a"))
        .to_contain_text("v0.17.0")
        .await
        .expect("the banner follows the backend's new latest");
    shot(&page, &steps, "03.png", "#version-switcher").await;

    // Step 4: take the backend down; the app degrades to the current build.
    *backend.lock().expect("backend lock") = None;
    page.reload(None).await.expect("reload against the outage");
    expect(page.locator("#version-select option"))
        .to_have_count(1)
        .await
        .expect("only the current build is offered during the outage");
    expect(page.locator("#version-switcher a"))
        .to_have_count(0)
        .await
        .expect("no nudge without a manifest");
    shot(&page, &steps, "04.png", "#version-switcher").await;

    // The walkthrough that shows these receipts renders on the dev build and
    // steps through them.
    page.set_viewport_size(Viewport {
        width: 1280,
        height: 720,
    })
    .await
    .expect("restore the viewport");
    expect(page.locator("#serve-walkthrough"))
        .to_be_visible()
        .await
        .expect("the in-process walkthrough renders");
    page.locator("#serve-next")
        .click(None)
        .await
        .expect("advance the in-process walkthrough");
    expect(page.locator("#serve-walkthrough img"))
        .to_have_attribute("src", "receipts/serve/02.png")
        .await
        .expect("the second step shows its receipt");

    browser.close().await.expect("close browser");
}

/// The page publishes tools for AI agents through WebMCP (`agent_tools.rs` in
/// the site). An agent driving a browser can call them in place of reading the
/// page, so list and call each the way an agent would, from playwright-rs.
/// Chromium keeps the API behind a flag; the tool list is published as a
/// receipt.
#[tokio::test]
async fn the_page_publishes_tools_for_agents() {
    let Some(dist) = dist_or_skip("agent tools test") else {
        return;
    };
    let manifest = versions_manifest(&backend_answering(
        r#"{"latest":"9.9.9","versions":["9.9.9","0.14.0"]}"#,
    ));
    let (addr, server) = common::serve_with(&dist, Some(manifest)).await;
    let pw = Playwright::launch().await.expect("launch playwright");
    let browser = pw
        .chromium()
        .launch_with_options(
            playwright_rs::LaunchOptions::new().args(vec!["--enable-features=WebMCP".into()]),
        )
        .await
        .expect("launch chromium with WebMCP");
    let page = browser.new_page().await.expect("new page");
    page.goto(&format!("http://{addr}"), None)
        .await
        .expect("open the site");
    expect(page.locator("#hero-title"))
        .to_have_text("Playwright for Rust")
        .await
        .expect("the app mounts, which is when it registers its tools");

    let webmcp = page.webmcp();
    let mut tools = webmcp.tools(None).await.expect("list the page's tools");
    tools.sort_by(|a, b| a.name.cmp(&b.name));
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "compare_with",
            "get_install",
            "get_snippet",
            "list_features",
            "list_versions",
            "open_version"
        ]
    );
    for tool in &tools {
        assert!(
            !tool.description.is_empty(),
            "{} describes itself",
            tool.name
        );
        let changes_the_page = ["compare_with", "open_version"].contains(&tool.name.as_str());
        assert_eq!(
            tool.annotations.as_ref().and_then(|a| a.read_only),
            (!changes_the_page).then_some(true),
            "{} says whether it only reads the page",
            tool.name
        );
    }
    let receipt: Vec<serde_json::Value> = tools
        .iter()
        .map(|t| {
            serde_json::json!({
                "name": t.name,
                "description": t.description,
                "input_schema": t.input_schema,
            })
        })
        .collect();
    let receipts = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../site/public/receipts");
    std::fs::create_dir_all(&receipts).expect("create receipts dir");
    std::fs::write(
        receipts.join("agent-tools.json"),
        serde_json::to_string_pretty(&receipt).expect("tool list as JSON"),
    )
    .expect("write the agent tools receipt");

    let text = |result: &serde_json::Value| {
        result["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    };

    let install: serde_json::Value = webmcp
        .call_tool("get_install", &(), None)
        .await
        .expect("call get_install");
    assert!(text(&install).contains("playwright-rs"), "{install}");

    let listed: serde_json::Value = webmcp
        .call_tool("list_features", &(), None)
        .await
        .expect("call list_features");
    let features: Vec<serde_json::Value> =
        serde_json::from_str(&text(&listed)).expect("list_features answers with JSON");
    let cards = page
        .locator("[id^='feature-']")
        .count()
        .await
        .expect("count the feature cards");
    assert_eq!(features.len(), cards, "one entry per card the page shows");
    assert!(
        features
            .iter()
            .any(|f| f["id"] == "locators" && f["title"] == "Auto-waiting locators"),
        "{features:?}"
    );

    let snippet: serde_json::Value = webmcp
        .call_tool(
            "get_snippet",
            &serde_json::json!({ "id": "locators" }),
            None,
        )
        .await
        .expect("call get_snippet");
    assert!(text(&snippet).contains("page.locator"), "{snippet}");
    let unknown: serde_json::Value = webmcp
        .call_tool("get_snippet", &serde_json::json!({ "id": "nope" }), None)
        .await
        .expect("an unknown id is the tool's own error, not a failed call");
    assert_eq!(unknown["isError"], true, "{unknown}");
    assert!(
        text(&unknown).contains("locators"),
        "it names the ids it knows: {unknown}"
    );

    // The versions come from the switcher, which read them from /versions.json.
    expect(page.locator("#version-select"))
        .to_contain_text("v0.14.0")
        .await
        .expect("the switcher has loaded the versions");
    let listed: serde_json::Value = webmcp
        .call_tool("list_versions", &(), None)
        .await
        .expect("call list_versions");
    let versions: Vec<serde_json::Value> =
        serde_json::from_str(&text(&listed)).expect("list_versions answers with JSON");
    let open: Vec<&str> = versions
        .iter()
        .filter(|v| v["open"] == true)
        .filter_map(|v| v["version"].as_str())
        .collect();
    assert_eq!(open, ["dev"], "{versions:?}");
    assert!(
        versions.iter().any(|v| v["version"] == "0.14.0"),
        "{versions:?}"
    );

    let refused: serde_json::Value = webmcp
        .call_tool(
            "open_version",
            &serde_json::json!({ "version": "0.0.1" }),
            None,
        )
        .await
        .expect("an unknown version is the tool's own error");
    assert_eq!(refused["isError"], true, "{refused}");
    // Last, since the page navigates away once the tool answers.
    let opened: serde_json::Value = webmcp
        .call_tool(
            "open_version",
            &serde_json::json!({ "version": "0.14.0" }),
            None,
        )
        .await
        .expect("call open_version");
    assert!(text(&opened).contains("0.14.0"), "{opened}");
    expect_page(&page)
        .to_have_url(&format!("http://{addr}/v0.14.0/"))
        .await
        .expect("the page opens that version, as the switcher would");

    browser.close().await.ok();
    server.abort();
}
