---
name: release-process
description: End-to-end release runbook for playwright-rust — version bump, supply-chain refresh, per-crate CHANGELOGs, tag-prefix routing for the three workspace crates, the safer push-then-tag workflow that waits for CI before publishing, and the post-release follow-ups.
metadata:
  internal: true
---

# Release Process

This skill captures the procedural steps for shipping a playwright-rust
release, for in-context reference when walking through one manually or
guiding the user.

## Pre-flight, before touching any version string

The checklist below assumes these already pass; run them first so a
failure lands here rather than halfway through a bump. All are read-only
against the tree as it stands.

```bash
cargo nextest run --workspace --all-features               # what release.yml runs
cargo nextest run --workspace --run-ignored ignored-only   # engine-specific stress set
cargo test --doc --workspace --all-features
cargo xtask verify-changelog-links      # [Unreleased] and the link footer agree
cargo xtask verify-driver-version       # every pinned reference matches build.rs
cargo xtask verify-agent-docs           # skill compiles and names every feature
cargo xtask verify-site-snippets
cargo xtask sync-protocol-spec --check  # vendored spec is the pinned driver's
cargo xtask verify-protocol-methods     # every method the crate sends is in that spec
cargo vet && scripts/deny-lockfiles.sh
prek run cargo-lockpatrol --all-files   # advisories, every lockfile, --locked all
```

Run `prek` on a line of its own. In a Claude Code session it runs outside
the sandbox only as a command's first token; anywhere else it is sandboxed
and fails cloning or building the hook. A stale excluded lockfile fails it
as broken (exit 2), since the hook passes `--locked all`;
`scripts/check-external-lockfiles.sh` names the tree and the refresh
command.

Then check the cross-crate couplings that a bump makes bite. Step 4 below
lists the dependency lines that move together; confirm each is at the
version about to be superseded before editing any of them, so a line that
was already stale does not get mistaken for one this bump changed.

## Workspace layout — three independently-versioned crates

Three publishable crates, each with its own CHANGELOG and tag prefix:

| Crate                  | Path                              | CHANGELOG                                          | Tag prefix     |
|------------------------|-----------------------------------|----------------------------------------------------|----------------|
| `playwright-rs`        | `crates/playwright/`              | `crates/playwright/CHANGELOG.md`                   | `vX.Y.Z`       |
| `playwright-rs-macros` | `crates/playwright-rs-macros/`    | `crates/playwright-rs-macros/CHANGELOG.md`         | `macros-vX.Y.Z`|
| `playwright-rs-trace`  | `crates/playwright-rs-trace/`     | `crates/playwright-rs-trace/CHANGELOG.md`          | `trace-vX.Y.Z` |

A new crate or tag prefix also goes into the `release tags` ruleset, the
`release` environment's deployment policies, and a Trusted Publisher on
crates.io naming that environment. All three are set on the web, not in
the tree, so nothing fails until the first publish does.

The top-level `CHANGELOG.md` is an **index file**, not a changelog —
release notes are generated per-crate from each crate's own CHANGELOG.

The `xtask` workspace member is `publish = false` and has no CHANGELOG;
its workflow is documented in [`crates/xtask/`](../../../crates/xtask/).

## Versioning

- `0.x.y` — pre-1.0, API may change (current stage)
- `1.0.0` — stable API, ready for production
- Patch (`x.y.Z`) — bug fixes, security advisories, no API changes
- Minor (`x.Y.0`) — additive features, deprecations, no breaking changes
  permitted in 1.x but acceptable in 0.x
- Major (`X.0.0`) — breaking changes (post-1.0)

Security advisories against transitive deps **always** warrant a patch
release, even if functional behavior is unchanged. See the
**supply-chain** skill.

## Pre-release checklist

Steps below assume you're releasing **`playwright-rs`** (the main crate).
For the macros or trace crate, swap the paths and tag prefix per the
table above; the workflow is otherwise identical.

1. **Tests are green on `main`** before starting
2. **Decide the version** (`X.Y.Z`) — independent of the other crates
3. **Bump the version** in the relevant `Cargo.toml`:
   - For `playwright-rs`: workspace `version` in the top-level `Cargo.toml`
   - For `playwright-rs-macros`: `version` in `crates/playwright-rs-macros/Cargo.toml`
   - For `playwright-rs-trace`: `version` in `crates/playwright-rs-trace/Cargo.toml`
4. **If a sibling crate's version changed too**, update the dep line in
   `crates/playwright/Cargo.toml`:
   - `playwright-rs-macros = { version = "...", path = "..." }` for the macros bump
   - `playwright-rs-trace = { version = "...", path = "..." }` for the trace bump — **two lines carry it**, the optional dependency behind the `trace` feature and the dev-dependency the tracing integration test uses, and both need the new version. Cargo does not fall back to crates.io for a path dependency whose version requirement fails, so a stale line breaks every workspace command until it is updated
   - `xtask`'s `playwright-rs = { path = "...", version = "..." }` if the main crate version changes (cargo-deny's no-wildcard rule)
5. **Run `cargo vet`.** A version bump needs no change in `supply-chain/`,
   since our own crates are `audit-as-crates-io = false` (see the
   **supply-chain** skill)
6. **Update the relevant CHANGELOG** (`crates/<crate>/CHANGELOG.md`):
   - Rename `## [Unreleased]` to `## [X.Y.Z] - YYYY-MM-DD`
   - Add a fresh empty `## [Unreleased]` heading above
   - Update the compare-link footer: add `[X.Y.Z]: <compare/prevtag...thistag>`
     and repoint `[Unreleased]` at the new tag. This step was skipped on
     three consecutive releases, leaving those headings rendering as
     literal `[0.14.0]` text, so it is now enforced by
     `cargo xtask verify-changelog-links` (pre-commit; run it directly if
     you want to check before committing).
7. **Sync README.md to the release** — applies to `playwright-rs` only.
   The repo's `README.md` describes the **latest published release**, not
   `main`'s in-progress state. A pointer line under the **Status:** header
   directs readers at `crates/playwright/CHANGELOG.md` `[Unreleased]` for
   anything not yet on crates.io. At release time, fold in everything the
   `[Unreleased]` CHANGELOG has been previewing — feature flags table,
   install/CI snippets, Testing & Debugging additions, etc. Also bump the
   install snippet's pinned `"0.X"` (line 136 area) if this is a minor or
   major bump. If this release carries a driver bump, update the README
   badge only: install snippets are version-free by design (they go through
   the `install-browsers` example / `install_browsers`), so verify none
   regressed to a pinned `npx playwright@X.Y.Z`.
8. **Sync the landing site's release-facing constants** — applies to
   `playwright-rs` only, and these are **not** covered by
   `cargo xtask verify-driver-version` (that guard deliberately anchors
   only on `PLAYWRIGHT_DEV`, since the released values legitimately lag
   `main` between releases). Easy to miss, and both are rendered on the
   published `/vX.Y.Z` snapshot:
   - `crates/site/src/components/hero.rs` — `PLAYWRIGHT_RELEASED` must
     become the driver version this release bundles (i.e. match
     `PLAYWRIGHT_DEV` at release time).
   - `crates/site/snippets/install.toml` — the crates.io pin (`"0.X"` and
     its `0.X.y` comment).
   Also drop `unreleased=true` from any `FeatureCard` in
   `crates/site/src/components/features.rs` whose feature ships in this
   release (unreleased cards render **only** on the dev build, so they
   would be missing from the release snapshot), and set the matching
   row's flag to `false` in the `cards` table of
   `crates/site-e2e/tests/landing_page.rs`.

   Then read the release's CHANGELOG `Added` and `Changed` headlines
   against the feature cards. This is the last check before the
   `/vX.Y.Z` snapshot publishes, and a backstop for the slice-time rule
   in AGENTS.md ("Working on Features"), not a replacement for it. A
   headline with no card, or a card whose snippet or blurb the release
   made untrue, is fixed in its own commit before the bump. 0.22.0's
   typed evaluate was caught here, after its slices had missed it.
9. **Verify locally**:
   - `cargo nextest run --workspace`
   - `cargo clippy --workspace --all-targets --all-features -- -D warnings`
   - `cargo test --doc --workspace`
   - `scripts/check-external-lockfiles.sh`: a version bump leaves
     `crates/site-e2e/Cargo.lock` and `crates/playwright/fuzz/Cargo.lock`
     behind the path dependency. Refresh each tree it names with the
     command it prints, and stage those lockfiles with the bump, since the
     next two lines and the commit hooks run `--locked`.
   - `scripts/deny-lockfiles.sh --locked && cargo vet`
   - `prek run cargo-lockpatrol --all-files`, on its own line
   - **Dry-run the publish**: `cargo publish --dry-run -p <crate>` —
     catches packaging issues (missing files, license check, README
     path) before the irreversible real `cargo publish`. Pass
     `--allow-dirty` if you're verifying mid-edit. **Coordinated
     first-publish caveat**: when a release pushes a not-yet-published
     sibling crate (e.g. v0.13.0's first publish of
     `playwright-rs-macros`), the main crate's dry-run fails with
     `no matching package named '<sibling>' found ... required by
     package 'playwright-rs'` because cargo resolves all deps against
     the crates.io index. Dry-run the sibling crates in dependency
     order (`-p playwright-rs-macros` → `-p playwright-rs-trace` →
     `-p playwright-rs`); the main crate's dry-run only completes after
     the siblings are actually published. For pre-release verification,
     `cargo package --list -p playwright-rs --allow-dirty` confirms the
     tarball contents without index lookups.

## The safer push-then-tag workflow

A pushed git tag triggers `release.yml` which publishes to crates.io.
**Crates.io publishing is irreversible** — you cannot unpublish, only
yank. Always validate on CI before tagging.

### Single-crate release (the common case)

```bash
# 1. Commit the version-bump changes for the chosen crate
git add Cargo.toml Cargo.lock crates/<crate>/Cargo.toml \
        crates/<crate>/CHANGELOG.md \
        supply-chain/imports.lock supply-chain/config.toml
# (also stage README.md if you bumped the main crate's minor version, and
# any excluded crate's Cargo.lock that step 9 refreshed)
git commit -m "Bump <crate> to <prefix>vX.Y.Z"

# 2. Push the COMMIT first (no tag yet)
git push origin main

# 3. Watch CI — Test on linux/mac/windows + Security & Quality
gh run watch  # or check the Actions tab in GitHub

# 4. Only after ALL required checks are green, create and push the tag.
#    release.yml enforces part of this: publishing fails unless the tagged
#    commit is on main (the on-main job), and its supply-chain-gates job
#    runs deny, advisories and vet again on the tagged commit itself.
#    Tag prefix maps to crate (see workspace table at top of file):
#      v0.13.0          → playwright-rs
#      macros-v0.1.1    → playwright-rs-macros
#      trace-v0.1.1     → playwright-rs-trace
git tag -a <prefix>vX.Y.Z -m "Release <crate> <prefix>vX.Y.Z — <one-line summary>"
git push origin <prefix>vX.Y.Z
```

### Coordinated release (multiple crates bumped together)

When a `playwright-rs` release also requires bumping a sibling crate
(e.g. v0.13.0 wants a fresh `playwright-rs-macros` 0.2.0), publish the
sibling first so the dep is available on crates.io when the main
crate's `cargo publish` runs:

```bash
# Single commit bumps all relevant Cargo.toml + CHANGELOG files.
git push origin main
gh run watch                      # CI must be green

# Push tags in dependency order. Wait ~30s between tags so the
# crates.io index propagates before the next publish runs.
git tag -a macros-vA.B.C -m "Release playwright-rs-macros vA.B.C"
git push origin macros-vA.B.C
sleep 30                          # crates.io index propagation
git tag -a trace-vD.E.F -m "Release playwright-rs-trace vD.E.F"
git push origin trace-vD.E.F
sleep 30
git tag -a vX.Y.Z -m "Release playwright-rs vX.Y.Z"
git push origin vX.Y.Z
```

If a sibling's version is unchanged this cycle, just skip its tag.

If CI fails on `main` after the version-bump commit:

- Don't tag. Land a follow-up commit fixing the failure (or revert).
- A failed `main` is recoverable; a published bad version is not.

## What `release.yml` does on tag push

The workflow handles all three tag prefixes (`v*`, `macros-v*`,
`trace-v*`) with one routed pipeline:

1. **Checks the release references** first (`release-refs`), and the
   tests and semver check wait on it. It resolves the tag:
   - `macros-v*` → `playwright-rs-macros` + `crates/playwright-rs-macros/CHANGELOG.md`
   - `trace-v*` → `playwright-rs-trace` + `crates/playwright-rs-trace/CHANGELOG.md`
   - `v*` → `playwright-rs` + `crates/playwright/CHANGELOG.md`

   Then it fails if that crate's `Cargo.toml` is not at the tag's
   version, if its CHANGELOG has no section for that version, or if a
   publishable crate requires a sibling at anything but the sibling's
   full current version. The last check is a backstop: the same
   `sibling-reqs` check, from `padamson/rust-ci-workflows`, runs as a
   pre-commit hook and in `test.yml`, so a missed line fails the bump
   commit. It holds on every commit, so a macros-only release still needs
   `playwright-rs`'s line on macros moved. It covers only part of step 4
   of the bump above: the trace dev-dependency line and `xtask`'s line
   are not checked.
2. **Runs the test suite** on linux/macOS/windows as a final pre-publish
   gate (always, regardless of tag prefix).
3. **Gates the publish** alongside the tests. `on-main` refuses a tag on a
   commit main does not contain, `semver-checks` compares against
   crates.io, and `supply-chain-gates` (the shared `supply-chain.yml`)
   runs deny, advisories and vet on the tagged commit. That last one reads
   advisories and imported audits as they are at tag time, so an advisory
   published after main went green can stop a release main passed. Nothing
   has published at that point, so the version is still unused, but the
   tag points at the failed commit and the fix is a new commit on main
   (the supply-chain skill's advisory section). Two ways out, and which
   one is the repo admin's call, since the `release tags` ruleset lets
   only an admin delete a tag:
   - move the tag: the admin deletes it (`git push origin
     :refs/tags/<prefix>vX.Y.Z`, `git tag -d <prefix>vX.Y.Z`) and tags
     the fixed commit once main is green on it. No second bump, and the
     CHANGELOG entry stands. The default, because no release, crate or
     site snapshot was ever made from the old tag.
   - cut the next patch: a second bump commit with its own CHANGELOG
     entry, leaving the dead tag in place. Needs no admin.
4. **Generates release notes** from the resolved CHANGELOG via
   `parse-changelog <CHANGELOG> <VERSION>` — the **per-crate
   CHANGELOG is the single source of truth** for release notes; no
   manual paste needed.
5. **Creates the GitHub Release** with `name = "<crate> <version>"`
   and the body from the parsed CHANGELOG section.
6. **Publishes to crates.io** — `cargo publish -p` on the crate
   `release-refs` resolved, so each tag publishes exactly one. Failure
   aborts the workflow (no `continue-on-error`); the release tag
   stays in place but the publish didn't happen, so re-running with
   the same tag after fixing the issue is safe. The job runs in the
   `release` environment, which only the three tag patterns can deploy
   to, and each crate's Trusted Publisher names it. A re-run uses the
   tagged commit's `release.yml`, so a tag on a commit from before the
   job named the environment gets a token crates.io refuses; cut a new
   patch tag instead.

The workflow is library-only: no binary artifacts are built, archived,
or attested. If a CLI is ever shipped, add a separate binary-release
pipeline rather than bolting onto this workflow.

## Post-release

1. **Verify** the GitHub Release at
   `https://github.com/padamson/playwright-rust/releases/tag/<prefix>vX.Y.Z`
2. **Verify** crates.io has the new version. The JSON API often refuses
   this with a data-access-policy error; the sparse index answers reliably:
   `curl -s https://index.crates.io/pl/ay/playwright-rs | tail -1`
3. **Publish the versioned site snapshot** — applies to `playwright-rs`
   only, and **nothing triggers this automatically**:

   ```bash
   gh workflow run pages.yml --ref vX.Y.Z -f version=X.Y.Z
   ```

   `--ref vX.Y.Z` is load-bearing: the workflow builds `/v<version>/` from
   *current source at that ref*, so dispatching from `main` would publish
   `main`'s content under the release's URL. A tag push does **not** fire
   `pages.yml` (its `on.push` filters to branches), so skipping this leaves
   `versions.json` advertising the previous release as `latest` and omits
   the new version from the dropdown. This was missed for 0.15.1 and again
   for 0.16.0, which is why it is now a numbered step rather than a comment
   in the workflow header.

   Verify after: `curl -s https://playwright-rust.dev/versions.json`
4. **First-time publish bookkeeping** — if this was the first crates.io
   release of a workspace crate, confirm `supply-chain/config.toml` has
   `[policy.<crate>] audit-as-crates-io = false`. Without it `cargo vet`
   fails every push once the crate is on crates.io. It belongs in the
   commit that adds the crate: vet accepts a `false` policy before the
   first publish (it was `true` that it rejected).
5. **Flip the release-state doc** — one follow-up commit, `[skip ci]`,
   for a minor release that closed driver surface:
   `docs/implementation-plans/v1.0-gap-analysis.md`, the version's section
   heading and the Coverage Summary paragraph. A patch release that changes
   no coverage needs nothing here. `docs/roadmap.md` carries no per-release
   status by design and is never touched at release time.
   The gap analysis claims a release exists, so it must **not** ride the
   version-bump commit: that lands on `main` before CI and before the tag,
   and a failed publish would leave `main` advertising a release nobody
   can install. Keep it in the "cut, awaiting tag" phrasing until the
   publish is verified in steps 1-2, then flip it in one commit.
   A version tracked in its own `vX.Y-*.md` plan may have no section here
   at all (0.22.0 had none). Then the same commit writes the section, with
   the shipped date and a link to the plan, adds the release to the
   Coverage Summary, and sets the plan's **Status:** line to shipped.
6. **Close the issues this release was promised to.** A promise to close
   on release usually sits in a comment ("ships in 0.21.0, I'll close this
   when it's on crates.io"), not in a label or milestone, so search the
   text, which covers comments:

       gh search issues --repo padamson/playwright-rust --state open "X.Y.Z"
       gh search issues --repo padamson/playwright-rust --state open "next release"

   For each hit whose work is in the tag (`git merge-base --is-ancestor
   <sha> vX.Y.Z`), comment what shipped, with the SHAs, and close it.
   After 0.21.0, an issue promised to it stayed open for four days because
   this step only said "update tracking issues".
7. **Reconcile the parked backlog.** Anything this release shipped that
   was parked as a refactor, a deferred follow-up or a measured item gets
   its body deleted and a ledger row added where it was parked, in this
   session. Left to a later audit, shipped work keeps reading as open.
8. **Announce** if applicable (depends on release significance)

## Common pitfalls

- **Hand-editing `supply-chain/imports.lock`** — never; it is generated
  by `cargo vet` (see supply-chain skill)
- **Tagging before CI** — a single failing platform is enough to make a
  release un-rerunnable
- **Forgetting the `[Unreleased]` reset** in the per-crate CHANGELOG —
  leaves the next session's CHANGELOG additions homeless
- **Editing the top-level `CHANGELOG.md`** — it's an index, not a
  changelog. Per-crate CHANGELOGs are the source of truth; if you
  tried adding a release entry to the index it won't appear in the
  generated GitHub release notes.
- **Skipping the README version bump** on minor releases of
  `playwright-rs` — the install snippet's pinned `"0.X"` controls what
  new users see in the README on GitHub before the version on
  crates.io is current
- **Coordinated release without sleep between tags** — crates.io index
  propagation takes ~10–30s; `cargo publish -p playwright-rs` will fail
  to resolve a freshly-published `playwright-rs-macros` if the tags
  are pushed back-to-back without a wait
- **Pushing the wrong prefix** — `vX.Y.Z` always means `playwright-rs`;
  `macros-vX.Y.Z` is the macros crate; `trace-vX.Y.Z` is the trace
  crate. The `release-refs` job rejects unknown prefixes, and a tag
  whose crate is not at its version
