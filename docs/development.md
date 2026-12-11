# Working on Canopy

## Check the project

Check the formatting, the core tests and the compiler diagnostics:

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The optional Bitwarden reference helper has its own test suite, which runs it against a stand-in for `bw`:

```sh
python3 helpers/test_canopy_login_bitwarden.py
```


The GUI tests load locally served pages and drive the window with real pointer and keyboard input. They check the HTML chrome through its own DOM. Install Xvfb and xdotool, then run every suite like this. Unsetting `WAYLAND_DISPLAY` keeps the window on Xvfb from a Wayland session:

```sh
for suite in tests/*_smoke.rs; do
  env -u WAYLAND_DISPLAY GDK_BACKEND=x11 xvfb-run -a -s '-screen 0 1440x1000x24' \
    cargo test --locked --features gui-smoke --test "$(basename "$suite" .rs)" || echo "FAILED $suite"
done
```

Each window suite uses a private, short runtime directory under /tmp and removes it on exit: WebKit leaves sandbox folders behind in the session runtime.
An explicitly supplied XDG_RUNTIME_DIR outside /run/user/<uid> is respected, so external test runners can own cleanup.

Run them all before merging a change to the chrome or the store, and compare any failure with the main branch.

`open_url_smoke` starts the `canopy` binary on temporary data folders and launches it again with addresses, so it checks the hand-off between real processes. It needs no session bus.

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

## Retake the README's pictures

The pictures and the short film in the README come from the real window, browsing made-up sites that `tests/readme_site` serves on this computer. Nothing is fetched from the web. After a change to the chrome, retake them all with one command. It needs Xvfb, xdotool and ffmpeg:

```sh
scripts/readme-shots.sh
```

It uses a private runtime folder, keeps temporary build files in `.cache/tmp`, and writes `docs/assets/shots/`. `tests/readme_shots.rs` holds the browsing session and the list of pictures. Run without `CANOPY_README_SHOTS`, that test does nothing.

## Where things live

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
