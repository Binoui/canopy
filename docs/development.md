# Working on Canopy

## Desktop platforms

From the repository root, `cargo run --locked` starts `canopy` from `canopy-desktop`. Rustup selects 1.100.1. The root package `canopy` is the shared Rust core. Both packages belong to the default workspace build, so the main checks cover both. Android and the sync server still select their own packages. See [Linux setup](../README.md#quick-start) and [the desktop guide](../desktop/README.md).

- `desktop/src/app/` holds the GPUI window, navigation, tree and sync session. `desktop/src/page.rs` defines the CEF protocol. `desktop/src/profile.rs` selects a database inside a platform-supplied data home. Keep these shared when adding a platform.
- `desktop/src/platform/linux/` implements XDG paths, Secret Service access, instance forwarding, X11 and Wayland input, WebKit migration, D-Bus and media services. It prepares the CEF helper in `desktop/cef/` and launches it through `desktop/linux/sandbox`. The Rust build can run offline with cached crates. Only runtime preparation needs the SDK.
- `experiments/run` compares engines with disposable data. The [comparisons](../experiments/README.md) build as the `engines` example.

Linux x86-64 is the first desktop target. CI type-checks the shared library for Apple Silicon macOS and x86-64 Windows. To repeat that check on Linux, run

```sh
rustup target add aarch64-apple-darwin x86_64-pc-windows-gnu
cargo check --locked -p canopy-desktop --lib --target aarch64-apple-darwin --target x86_64-pc-windows-gnu
```

These checks cover profile selection, page messages and keyboard conversion. The full window and helper still need native builds. Each port needs a GPUI platform backend, CEF runtime layout, signed subprocess launch and sandbox, a data home and stable installation ID, secure storage, single-instance IPC, window coordinates, downloads, notifications, location and media permissions. Test those on each OS, including IME and accessibility. Keep directory identity stable across upgrades because both the vault and sync pairing depend on it.

## GTK fallback

The optional `desktop` feature in the core package builds GTK/WebKitGTK. Install GTK 3, WebKitGTK 4.1, SQLite, pkg-config, bubblewrap and xdg-dbus-proxy. On Debian or Ubuntu use `libgtk-3-dev libwebkit2gtk-4.1-dev libsqlite3-dev` for the libraries. On Arch use `gtk3 webkit2gtk-4.1 libsoup3 sqlite`.

```sh
cargo run --locked -p canopy --features desktop --bin canopy-gtk
cargo test --locked -p canopy --features desktop
```

Quit one browser before switching to the other. They share the profile lock and forest. GTK smoke tests and Linux release packages use this build. The packaged binary keeps the name `canopy`.

## Check the project

Run the default checks from the repository root.

```sh
cargo fmt --check
cargo test --locked -p canopy --lib
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

Cargo defaults to two test threads here. The ledger simulations use separate databases but contend on SQLite's process-wide allocation statistics. To vary test concurrency for a local run, set `RUST_TEST_THREADS` or pass `-- --test-threads=N`. This is independent of Cargo build jobs and explicit fuzz shards.

For GPUI run these checks with Xvfb, xdotool, ImageMagick, Python, jq and sqlite3. The scripts use private profiles. The continuity and keyring checks also build GTK. The keyring check uses gnome-keyring-daemon on a private D-Bus session.

```sh
desktop/check-tree
desktop/check-continuity
desktop/check-gtk-cookies
desktop/check-gtk-keyring
desktop/check-settings
desktop/check-browser-import
desktop/check-session-cli
cargo test --locked -p canopy-desktop --bin canopy -- --ignored --test-threads=1
```

The last command needs a prepared CEF runtime. Run `desktop/cef/build` first if you skipped the window tests.

The optional Bitwarden reference helper has its own test suite, which runs it against a stand-in for `bw`:

```sh
python3 helpers/test_canopy_login_bitwarden.py
```


The GTK GUI tests load locally served pages and drive the window with real pointer and keyboard input. They check the HTML chrome through its own DOM. Install Xvfb and xdotool, then run every suite like this. The script keeps the window on Xvfb from a Wayland session.

```sh
.agents/skills/verify-canopy/scripts/check.sh
```

Each window suite uses a private, short runtime directory under /tmp and removes it on exit: WebKit leaves sandbox folders behind in the session runtime.
An explicitly supplied XDG_RUNTIME_DIR outside /run/user/<uid> is respected, so external test runners can own cleanup.

Run the GTK suites for changes to the GTK fallback. Compare failures with the main branch in a separate checkout. Use the GPUI window checks for the default desktop.

`open_url_smoke` starts the `canopy-gtk` binary on temporary data folders and launches it again with addresses, so it checks the hand-off between real processes. It needs no session bus.

`CANOPY_BLOCKLISTS` accepts whitespace-separated HTTP or HTTPS list URLs.
The library uses an empty list set when the variable is unset or empty. The
`canopy` binary supplies EasyList, EasyPrivacy, and Liste FR when it is unset.
Tests that launch the binary and the full check pass an empty value.
`canopy-verify` passes an exported override through and otherwise starts with no
lists. Export a loopback list URL to exercise blocking without contacting the
publishers. `blocking_smoke` supplies its own loopback server.

The download test points `HOME`, `XDG_CONFIG_HOME` and `XDG_DATA_HOME` at a temporary folder, so it never writes to your real download folder and opens files with a stand-in app instead of yours. Set `CANOPY_DOWNLOAD_SHOTS` to a folder to keep screenshots of the leaves and their list.

`newtree_smoke` checks pinned cards, the tab menu, new-tree typing and focus, the empty strip placeholder, and scrolling at 900 by 600. Set `CANOPY_NEWTREE_SHOTS=1` to save dark and light captures in `.cache/shots/`.

## Check the Canopy map

`canopy_smoke` drives the return journey, native wheel anchors, held refreshes, drag suppression, menus and keyboard controls. It saves dark and light captures at 1920, 728 and 390 px in `.cache/shots/canopy-view/`. Run it with `LC_TIME=fr_FR.UTF-8` and the private display recipe above.

`forest_latency_smoke` runs only with `FOREST_LATENCY=1`. Build with `--release` for measurements. `FOREST_FIXTURE` supplies a copied database. `FOREST_ZOOM=1` measures native wheel threshold steps and a Near wheel step. `FOREST_BIG=500` generates a local 500-page tree, prints six showings-query samples, and drives native keyboard, menu and drag input after timing. The first query sample is the warmup. `FOREST_LAYOUT=islands` selects Islands in the private observer profile. Each opening ends two animation frames after the expected scene is visible. Keep first-open and reopen samples separate and alternate base and candidate runs on the same database.

## Capture the desktop and GTK screenshots

The website and README show the GPUI desktop browsing [fictional bonsai sites](../tests/readme_site/mod.rs). Those screenshots used a separate local server for the bonsai pages. The desktop verifier serves different sample pages.

To try the same interaction, use the [private desktop verifier](../.agents/skills/verify-canopy/SKILL.md) to [follow two links in one tab](../.agents/skills/verify-canopy/features/fork.md). Before opening the map, run `$V shot session-tab window`. With the map open, run `$V shot session-map window`. Drag the earlier page onto **Left** and run `$V shot session-split window`.

To retake the older GTK screenshots and short film, install Xvfb, xdotool, and ffmpeg, then run the GTK capture script.

```sh
scripts/readme-shots.sh
```

It uses a private runtime folder, keeps temporary build files in `.cache/tmp`, and writes `docs/assets/shots/`. `tests/readme_shots.rs` holds the browsing session and the list of pictures. Run without `CANOPY_README_SHOTS`, that test does nothing.

## Where things live in the core and GTK browser

Only `src/pages/engine/webkit/`, `src/chrome/` (the chrome's own WebKit view) and `src/lib.rs` (environment variables) may name the engine crates `webkit2gtk`, `javascriptcore` and `soup`. The rest of `src/` reaches the engine through `src/pages/engine/`, so another engine can sit beside WebKit. `tests/engine_boundary.rs`, part of `cargo test --locked`, fails when another file names one. Test-only accessors that hand the GUI suites the WebKit view use the backend's `NativeView` alias.

| Path | What it holds |
| --- | --- |
| `src/browser.rs`, `src/browser/` | The forest: visits, trees, bookmarks, history and saved text, in SQLite. The only writer of the database. |
| `src/pages/` | The web views that show pages, one per live branch, and what Canopy reads from them. |
| `src/pages/engine/` | The web engine behind the pages, in engine-neutral types: the shared profile (`Engine`), each view (`EngineView`), its events (`ViewEvent`) and the content rule store. WebKitGTK lives in `src/pages/engine/webkit/`. |
| `src/chrome/` | The chrome, drawn in HTML over the page: tabs, strip, column, palette, cards, new-tree page, forest view. |
| `src/ui/` | The window, the keyboard shortcuts and the glue between pages and chrome. |
| `src/suggest.rs`, `src/naming.rs` | Suggestions from your history, and automatic tree names. |
| `src/logins.rs`, `src/login_helper.rs`, `helpers/` | The login vault, external helper discovery and IPC, and reference helpers. |
| `src/mail/` | Memory-only unread mail sources (`GmailSource`, `HelperSource`), mark-read tracking, and `MailWatch`. |
| `src/import/` | Bringing history, bookmarks, cookies and passwords from Chrome. |
| `src/instance.rs` | One Canopy per data folder, and the hand-off of links from a second launch. |
| `tests/` | The GUI suites, which drive the real window. |
| `docs/` | Design notes, the guide and the README's pictures. |

## Reusing Rust dependencies in local worktrees

In trusted Linux worktrees of one clone, use `scripts/cargo-cached build --locked -p canopy-desktop` or `scripts/cargo-cached test --locked -p canopy --lib` from the workspace. The opt-in wrapper uses sccache with Unix sockets and base-directory normalization (tested with 0.19). It caches eligible registry compilations. Workspace and Git sources go straight to rustc. Each checkout owns its target directory, incremental state, build scripts and final binaries.

`scripts/cargo-cached --stats` reports cumulative hits and misses. Compare the counters across two builds. The separate server reads the registered worktrees at startup, so a newly added checkout may miss until the server restarts after idling. It uses up to 4 GiB by default under the common Git directory. Set `SCCACHE_CACHE_SIZE` before startup to change the limit. Use ordinary Cargo for a different compiler wrapper, a long socket path or an independent rebuild.
