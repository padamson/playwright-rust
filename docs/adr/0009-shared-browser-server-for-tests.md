# ADR 0009: A shared browser server for the integration tests

**Status:** Accepted

**Date:** 2026-12-23

**Related Documents:**
- [Implementation plan: shared-browser tests](../implementation-plans/shared-browser-tests.md)

---

## Context and Problem Statement

Most integration tests need one thing: a page in a clean browser context.
Each test gets it by starting the Playwright driver and launching Chromium,
and nextest runs every test in its own process, so that startup is repeated
for each one.

Playwright isolates tests with browser contexts, not with browsers, and its
`launchServer` lets several clients use one browser over a WebSocket. A
test that needs only a page can connect to a running browser and open its
own context.

[`laravel-browser-rs`](https://github.com/jfatr/laravel-browser-rs), a
crate built on `playwright-rs`, already works this way: its
`SharedChromium` owns a `launchServer` process, passes the endpoint to the
test processes in an environment variable, and each of them connects
without starting a driver. The design here follows the same shape, and its
published measurements shape the validation below.

### Requirements Summary

- **Functional:** the same test body runs against a launched browser or a
  shared one, and each test starts from a fresh context.
- **Coverage:** the full suite runs in launch mode, which is what most
  users run, on every push.
- **Maintainability:** `cargo nextest run` keeps working with no setup, and
  the published crate does not change.

---

## Decision Drivers

1. Time per test on macOS and Windows, which take longer than Linux in CI.
2. A failure found on the push that caused it.
3. No public API before its shape has been tried on a real suite.

---

## Options Considered

### Where the shared browser comes from

1. **A wrapper command starts the server, runs nextest, and stops the
   server.** One process owns the server's lifetime, on every OS.
2. **A nextest setup script.** nextest can pass a script's variables to the
   tests, but the feature is still experimental and its documentation
   describes no teardown, so the server would have to detach and something
   else would have to stop it.
3. **A browser shared inside the test process.** nextest starts a process
   per test, so there is nothing to share it with.

### How a test connects without starting a driver

`BrowserType::connect` opens its own WebSocket connection and does not use
the local driver, but a caller only has a `BrowserType` after launching one.

1. **A helper in the test suite,** built on the `server` module, which is
   already public and hidden from the docs for integration tests.
2. **A new public method.** `laravel-browser-rs` makes the same connection
   through the hidden `server` module, so the need is not only ours. But
   playwright-python has no equivalent to follow, and whatever shape it
   gets becomes part of the 1.0 API.
3. **A `test-support` feature.** The integration tests are one binary, so a
   plain `cargo nextest run` would skip them all or fail to compile.

### Whose server code to use

1. **The server this repository already has** in `conformance_capture.rs`,
   which starts `launchServer` and stops it by closing its stdin.
2. **A dependency on `laravel-browser-rs`.** It would bring the
   `laravel-rust` framework into the test build, and it depends on a
   released `playwright-rs` rather than the one under test.

### Where launch mode runs

1. **Linux runs everything in launch mode; macOS and Windows share a
   browser.**
2. **Every OS shares a browser, and a scheduled job runs launch mode.** A
   failure there would arrive after the push that caused it.

---

## Decision Outcome

Option 1 in each case. Sharing was to go ahead only if it is faster on
the macOS and Windows runners, and it is, by five to seven times on
page-only tests (see Results). The two fixtures are worth having either
way.

- `cargo xtask test-shared` starts one Chromium server, sets
  `PLAYWRIGHT_RS_TEST_ENDPOINT`, runs nextest with the arguments it was
  given, and stops the server.
- `with_page` gives a test its page. It connects when the variable is set
  and launches when it is not. If the variable is set and the server cannot
  be reached, the test fails; it does not fall back to launching.
- `with_launched_page` always launches.
- CI runs the suite through the wrapper on macOS and Windows, and directly
  on Linux.

A test uses `with_launched_page` when it depends on something a shared
browser cannot give it:

- launch options, the driver's lifecycle, or the `Playwright` object;
- `LocalUtils`, which the driver does not offer to remote clients
  (`route_from_har`, HAR extraction, and device descriptors use it);
- a file the browser side writes to a local path;
- the state of the whole browser, such as its list of contexts;
- Firefox or WebKit.

A public way to connect without a driver is a separate decision, to be made
once the helper has run the suite. It would let other crates stop depending
on the hidden module.

---

## Consequences

### Positive

- A shareable test pays for a connection and a context, not for a driver
  and a browser.
- The remote connection path is exercised by most of the suite on two
  operating systems.
- A local run needs no setup, and is the same run as CI's on Linux.

### Negative

- A test can pass in one mode and fail in the other, so reproducing a macOS
  or Windows failure may need `cargo xtask test-shared`.
- The author of a test chooses between two fixtures.
- The helper repeats the connection steps in `BrowserType::connect`, whose
  own tests still cover the public method.
- Linux gets no faster, so its job sets the lower bound on CI time.

### Risks and Mitigations

- **One browser cannot keep up with parallel tests.** Chromium opens
  contexts and pages mostly on one thread. `laravel-browser-rs` measured
  four busy processes at 32 tests/s on one Chromium and 41 with one each,
  and advises against sharing between busy processes on fewer than eight
  cores, which the standard hosted runners have. Its processes ran eight
  tests per launch and nextest's run one, which favors sharing here, so
  only a measurement on the runners settles it. On the runners, one
  Chromium served three and four parallel processes of light tests
  without slowing them (see Results). Heavier tests may still find its
  limit, and then a small pool is the next thing to try.
  `laravel-browser-rs` has one under the MIT license, whose notice stays
  with any code taken from it.
- **A browser crash fails every test after it.** The wrapper reports that
  the server exited, so the log names the cause.
- **A test leaves state in the shared browser.** The fixture closes the
  context on every path, including a panic, and tests that change
  browser-wide state launch their own.

---

## Validation

- Before the suite moves, the same page-only tests run under nextest on
  macOS and Windows runners, at the suite's usual parallelism, launched and
  shared. If sharing is not faster, with a pool or without one, the shared
  server is dropped and this ADR records the result.
- The fixtures have tests of their own: a page opens in both modes, two
  tests do not see each other's cookies, a panicking body still closes its
  context, and an unreachable endpoint is an error.
- The server has tests too, both taken from what `laravel-browser-rs`
  checks: a test process with no browser installed can still open a page
  through the server, and stopping the owner closes the listener.
- The suite passes in both modes on every OS before CI switches over.
- The same tests run in both modes, compared by name with `cargo nextest
  list`.

### Results

Sixty page-only tests (set content, click a button, read the result) ran
under nextest at its default parallelism on the hosted runners, on
2026-12-23. Each mode ran three times, alternating, after one discarded
warm-up run each. All runs passed.

| Runner | Cores | Launched, median (range) | Shared, median (range) |
|---|---|---|---|
| macOS | 3 | 23.2 s (20.5 to 23.4) | 4.6 s (4.55 to 4.67) |
| Windows | 4 | 25.7 s (25.1 to 25.9) | 3.6 s (3.60 to 3.67) |

That is about 0.9 s saved per test on macOS and 1.5 s on Windows. The
tests were chosen to be small, so a whole suite gains less than these
ratios: the saving per test holds, and the time spent in each test body
does not shrink.

---

## References

- Playwright browser contexts: <https://playwright.dev/docs/browser-contexts>
- `launchServer`: <https://playwright.dev/docs/api/class-browsertype#browser-type-launch-server>
- `laravel-browser-rs`, "Share Chromium across integration binaries":
  <https://github.com/jfatr/laravel-browser-rs#share-chromium-across-integration-binaries>
- nextest setup scripts: <https://nexte.st/docs/configuration/setup-scripts/>
