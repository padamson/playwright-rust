# Shared-browser tests

Work tracking for [ADR 0009](../adr/0009-shared-browser-server-for-tests.md):
the integration tests move onto two fixtures, and macOS and Windows CI run
the shareable ones against a shared browser if slice 3 shows that it is
faster. Nothing in the published crate
changes, so there is no CHANGELOG entry.

This lands before slices 2 to 7 of
[v0.23](v0.23-playwright-1.66.md), whose tests are written on the new
fixtures.

## Slice 1: test names without the `test_` prefix

One commit that changes names only.

- Rename every `test_*` test function in the workspace. A few would then
  share a name with the function they test; those get a name that states
  the behavior.
- Update the stress filter in `.config/nextest.toml`, which selects tests
  by name.
- Turn on `clippy::redundant_test_prefix`, so the hooks and CI keep the
  prefix out.

Done when `cargo nextest list` shows the same number of tests before and
after, and the stress filter selects the same ones. The commit's SHA then
goes into a new `.git-blame-ignore-revs`, in a commit of its own because
the SHA has to exist first.

## Slice 2: the fixtures

In `tests/integration/common.rs`, both launching a browser for now:

- `with_page(body)` opens a page in a fresh context, runs the body, and
  closes the context on every path, including a panic.
- `with_launched_page(body)` does the same and also passes the `Playwright`
  and `Browser` objects.

The first test is a body that panics: its context is closed, and the
original panic still fails the test. Move one small file onto the fixtures
in the same commit, to try the signatures on real tests.

## Slice 3: measure sharing on the runners

Slices 5 and 6 depend on this result. Slice 4 does not.

- Add `connect_shared(endpoint)` to `common.rs`, built on `Connection` and
  `WebSocketTransport`, and have `with_page` connect when
  `PLAYWRIGHT_RS_TEST_ENDPOINT` is set.
- On a branch, start a server from the `Server` in
  `conformance_capture.rs` and run a set of page-only tests under nextest,
  launched and shared, on macOS and Windows runners. Use the suite's usual
  parallelism, alternate the two modes, and run each several times, since
  runner speed varies.
- If one browser is slower than launching, or barely faster, try a pool
  before giving up on sharing.

Done when the result is in ADR 0009. If sharing is faster, the helper
lands. If it is not, the helper is dropped with slices 5 and 6, and the
ADR's status says so.

## Slice 4: move the suite, file by file

One commit per file or small group of related files. In each:

- Move the tests onto `with_page`, or `with_launched_page` where the ADR's
  list applies.
- Make each test's assertion fail when the behavior it names is wrong, and
  give it a name that says what that behavior is.
- Merge exact duplicates. The commit message names each test removed and
  the one that covers its behavior.
- Move logic that needs no browser into a unit test, where mutation testing
  reaches it.

Firefox and WebKit get one smoke file each. An engine test stays where it
is when the crate has code specific to that engine, or when it guards a bug
that engine had.

`setup()` and its variants go when nothing calls them.

## Slice 5: the shared server

Only if slice 3 shows that sharing is faster.

- An endpoint that cannot be reached is an error, with a test that says so.
- `cargo xtask test-shared [nextest args]`. `conformance_capture.rs`, which
  xtask already includes, has a `Server` that starts `launchServer` and
  stops it by closing stdin; share that code. The command returns nextest's
  exit code, stops the server on Ctrl-C, and says so if the server exits
  early. It removes the variables cargo sets for xtask before starting
  nextest, so that dependencies are not rebuilt.
- Two tests of the server. A child test process whose
  `PLAYWRIGHT_BROWSERS_PATH` does not exist opens a page through it, which
  proves the child did not launch its own browser. After the owner stops
  the server, a connection to its port is refused.
- If slice 3 needed a pool, it goes in here, with the MIT notice for any
  code taken from `laravel-browser-rs`.

Done when the suite passes in both modes on Linux, macOS, and Windows, from
a branch run. A test that passes only when launched moves to
`with_launched_page` with the reason, or turns out to be a bug in
`connect`, which gets its own fix.

## Slice 6: CI

Only if slice 5 landed.

- The test job runs `cargo xtask test-shared` on macOS and Windows, and
  `cargo nextest run` on Linux, with the same filter.
- `AGENTS.md` and `docs/development.md` describe the two fixtures and how
  to reproduce a failure in either mode.
- Compare the job times with the runs before it. If Linux is now the
  slowest job, splitting it is the next step.

## Afterward

Decide whether connecting without a driver should be public API, in an ADR
of its own. `laravel-browser-rs` does it through the hidden `server`
module today, so its needs are input to that decision.
