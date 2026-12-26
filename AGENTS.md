# Canopy agent guide

Canopy is a tree-based web browser: a GPUI/CEF desktop (`desktop/`), an optional GTK/WebKitGTK fallback, a shared Rust core (`src/`, `crates/`), a sync server (`server/`), and an Android Kotlin and WebView shell (`android/app/`, `android/core/` via UniFFI). See `docs/development.md` for architecture boundaries and `docs/design.md` for product rules.

## Fast checks

- Rust core and GPUI desktop: `cargo fmt --check && cargo test --locked --quiet && cargo clippy --locked --all-targets -- -D warnings`
- For core changes, also run `cargo test --locked --quiet -p canopy --lib` to catch missing dependencies hidden by desktop features.
- Run Android unit tests with `.agents/skills/verify-canopy-android/scripts/canopy-android-verify test`. The app uses Groovy in `android/app/build.gradle`.
- During iteration, use `scripts/check-changed` for focused tests against the merge base with `origin/main` (override with `--base REF`, preview with `--dry-run`). Have one agent run the full checks for the integrated change. Share the result and commit with reviewers. Rerun affected checks after edits.
- When building in parallel checkouts, start with `export CARGO_BUILD_JOBS=2` in each shell to limit concurrent compiler processes. The CEF build honors smaller job counts too. Set `CMAKE_BUILD_PARALLEL_LEVEL` to override CEF separately.
- Use the checkout's own Cargo targets. Unset inherited target and build directory overrides before verification.
- For a requested desktop update, run `scripts/rebuild-desktop` from the main checkout. This is also T3's **Rebuild app** action. It replaces the installed browser and keeps the previous binary.
- GPUI window and profile checks: `desktop/check-tree`, `desktop/check-continuity`, `desktop/check-gtk-cookies` and `desktop/check-gtk-keyring`.
- GTK check (fmt, clippy, unit tests, all `*_smoke` suites under Xvfb): `.agents/skills/verify-canopy/scripts/check.sh`
- Single GUI smoke suite: `.agents/skills/verify-canopy/scripts/check.sh "$PWD" <suite_name>`
- Engine boundary: only `src/pages/engine/webkit/`, `src/chrome/`, and `src/lib.rs` may reference `webkit2gtk`, `javascriptcore`, or `soup` (`tests/engine_boundary.rs` enforces this).

## Waiting for checks

Use the running command's completion event when available. In T3 Code, use `watch_pull_request` for pending PR checks and reviews. Avoid loops that sleep, fetch status or tail logs.

For a local command shared across shells, run `scripts/check-job run cargo test --locked --quiet`. It streams output and prints a wait command for the other shell. That command blocks on a file lock until the check exits and returns the same status, even for late readers. Add `--notify` after `run` for a desktop notification. Completed records under `.cache/check-jobs/` hold only the exit status and elapsed time and can be deleted after handoff.

## Repo skills

Skills live in `.agents/skills/` (`.claude/skills` is a symlink to it):

- **Desktop verification:** `.agents/skills/verify-canopy/SKILL.md` (`canopy-verify` drives a private Xvfb window, seeded SQLite schema 24, screenshots, and `db` reads).
- **Android verification:** `.agents/skills/verify-canopy-android/SKILL.md` (`canopy-android-verify` builds and installs `dev.binoui.canopy.debug`, boots or targets the emulator or phone, and captures `db` and `CanopyDriver` logs).
- See `.agents/skills/canopy-session/SKILL.md` for the desktop session CLI. Use the private verifier's `cli session` on GPUI. Only use the `session` shortcut with `--gtk`.

## Hard safety rules

- Never run `canopy` or `canopy-gtk` directly without `--data-dir` and a private `XDG_RUNTIME_DIR`; otherwise it talks to the owner's live browser. Use `canopy-verify cli ...` instead.
- Never start Xvfb with `-displayfd` or a low display number, and never run `pkill -f Xvfb` (other sessions run Xvfb concurrently).
- On a physical phone, install and read only `dev.binoui.canopy.debug`. Never clear, uninstall, or overwrite `dev.binoui.canopy`.
- Keep `XDG_RUNTIME_DIR` and test data paths short (Unix domain sockets truncate at 108 characters).
- `canopy-verify run [options] -- COMMAND` and failed launches clean up automatically. Only run `canopy-verify cleanup` for your own successful manual launch. After Android device checks, run `canopy-android-verify cleanup` and shut down any emulator you booted. Build and test commands use single-use Gradle processes.

## Sharing local checks

Run `scripts/verify-result fmt test clippy core` to share local Rust checks between agents. Omit `core` for desktop-only changes. Each gate waits for a matching in-progress run and reuses a clean success for up to one hour. Share the printed record path and commit. Dirty worktrees and CI always run directly. Use `--fresh` for independent verification, after changing system libraries or ignored inputs, or when investigating flaky tests. Records live under the common Git directory and contain no environment values.
