# Canopy agent guide

Canopy is a tree-based web browser: a Rust and GTK/WebKitGTK desktop app (`src/`), a shared core (`src/views/`, `crates/`), a sync server (`server/`), and an Android Kotlin and WebView shell (`android/app/`, `android/core/` via UniFFI). See `docs/development.md` for architecture boundaries and `docs/design.md` for product rules.

## Fast checks

- Rust core: `cargo fmt --check && cargo test --locked && cargo clippy --locked --all-targets -- -D warnings`
- Full desktop check (fmt, clippy, unit tests, all `*_smoke` suites under Xvfb): `.agents/skills/verify-canopy/scripts/check.sh`
- Single GUI smoke suite: `.agents/skills/verify-canopy/scripts/check.sh "$PWD" <suite_name>`
- Engine boundary: only `src/pages/engine/webkit/`, `src/chrome/`, and `src/lib.rs` may reference `webkit2gtk`, `javascriptcore`, or `soup` (`tests/engine_boundary.rs` enforces this).

## Repo skills

Skills live in `.agents/skills/` (`.claude/skills` is a symlink to it):

- **Desktop verification:** `.agents/skills/verify-canopy/SKILL.md` (`canopy-verify` drives a private Xvfb window, seeded SQLite schema 20, screenshots, and `db` reads).
- **Android verification:** `.agents/skills/verify-canopy-android/SKILL.md` (`canopy-android-verify` builds and installs `dev.binoui.canopy.debug`, boots or targets the emulator or phone, and captures `db` and `CanopyDriver` logs).
- **Browser session CLI:** `.agents/skills/canopy-session/SKILL.md` (`canopy session` commands over `instance.sock`).

## Hard safety rules

- Never run the `canopy` binary directly without `--data-dir` and a private `XDG_RUNTIME_DIR`; otherwise it talks to the owner's live browser. Use `canopy-verify cli ...` instead.
- Never start Xvfb with `-displayfd` or a low display number, and never run `pkill -f Xvfb` (other sessions run Xvfb concurrently).
- On a physical phone, install and read only `dev.binoui.canopy.debug`. Never clear, uninstall, or overwrite `dev.binoui.canopy`.
- Keep `XDG_RUNTIME_DIR` and test data paths short (Unix domain sockets truncate at 108 characters).
- Always run cleanup (`canopy-verify cleanup` or `canopy-android-verify cleanup`) after verification so no Xvfb, fixture server, Gradle daemon, or idle emulator outlives the task.
