# <img src="assets/logo/canopy.svg" width="36" alt="Canopy logo" align="middle"> Canopy

Canopy is a browser for Linux and Android. You can decide a page deserves its own tab *after* you've hit Back.

[Run it on Linux](#quick-start) · [Android](docs/android.md) · [Desktop guide](desktop/README.md) · [Sync](docs/guide.md#sync-across-devices)

You're reading a forum thread about repotting a juniper. You click through to a guide on root pruning, go back, then open another grower's spring log. Halfway down the page, you want that guide again.

Press **Ctrl+E** on Linux or tap the map button at the bottom left on Android. You still have one tab open. The map shows both paths branching off the thread.

![The Repotting session has one open tab. Its map branches at the forum thread into Root pruning and Spring repotting log.](docs/assets/shots/session-map.png)

On the desktop, drag **Root pruning** onto **Left** at the bottom of the map to read the two pages side by side.

![Canopy on Linux with the root pruning guide on the left and the repotting log on the right. Both tabs appear under Repotting.](docs/assets/shots/session-split.png)

Canopy remembers the split when you quit. If you close the whole tree with **Ctrl+Shift+W**, all four pages go into **History**. Press **Ctrl+Shift+T** to undo the close.

## Tabs and sessions

On Linux, **Ctrl+N** starts a fresh tree. **Ctrl+T** adds a branch to the current tree. Middle-click a link to add a linked tab in the background. Use the arrow beside the first tab to fold or show the linked tabs.

Drag one tree onto another to group them in a session. You can also right-click the sidebar and choose **New session**. Point at a session and click its **+** to add a branch, or drag a branch between trees. **Map** shows all the trees in that session. You can ungroup them at any time.

To keep a reference in view, right-click the link and choose **Open beside** or **Float in Canopy**. See [more ways to arrange pages](desktop/README.md#arrange-pages).

On Android, swipe right on the bottom bar or tap the tab count to open the side pane with your trees and sessions. On a tablet it stays beside the page. Drag a tree onto another to group them. Hold a link and choose **Later** to keep it as a waiting tab.

## Pick up on another device

[Sync](docs/guide.md#sync-across-devices) is optional. Once you've paired your devices, your session names and the trees in each session sync across devices. Tap **+** on your phone to pick up a tree that is open on your computer. Tab order, folds and pane layouts stay on each device.

You can [pair by QR code](docs/guide.md#pair-an-android-device-by-qr) or use a sync code without an email address. Only scan a code from your own device. Pairing gives the new device access to your sessions, bookmarks, and Canopy vault logins. Short passages of saved text sync too.

Sync uses end-to-end encryption. You can [host the server yourself](server/README.md).

## Quick start

For now, build Canopy from source. The desktop shown above runs on x86-64 Linux with X11 or Wayland. It uses GPUI for the interface and Chromium via [CEF](docs/desktop-engine.md) for web pages. The [optional GTK build](#install-it) uses WebKitGTK and has different controls.

Install Rustup and the dependencies for your distribution. The checkout selects Rust 1.100.1.

**Debian or Ubuntu**

```sh
sudo apt install build-essential pkg-config libsqlite3-dev libfontconfig1-dev \
  libwayland-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev libxkbregistry-dev \
  libegl-dev libgles-dev libgbm-dev libdrm-dev cmake ninja-build clang \
  curl bzip2 bubblewrap
```

**Arch Linux**

```sh
sudo pacman -S --needed base-devel pkgconf sqlite fontconfig wayland libxcb \
  libxkbcommon libxkbcommon-x11 libglvnd mesa libdrm cmake ninja clang \
  curl bzip2 bubblewrap
```

If you use the GTK version, quit it first. Both versions share your [existing profile](desktop/README.md#profile). Start Canopy from the repository root.

```sh
cargo run --locked
```

For a separate test profile, use `cargo run --locked -- --data-dir .data` instead.

The first run downloads and verifies the 340 MB CEF SDK, then builds a sandboxed helper. Bubblewrap needs unprivileged user namespaces. Keep the checkout in place while you use this build.

## Install it

On Android, follow the [build and install guide](docs/android.md) to put the APK on your phone.

Both Linux desktops support [browser imports](desktop/README.md#import-from-another-browser) and the [`canopy session` CLI](desktop/README.md#use-canopy-session).

Download prebuilt Linux `x86_64` archives and Android APKs from [GitHub Releases](https://github.com/Binoui/canopy/releases).
For [automatic Android updates](docs/android.md#automatic-updates), add Canopy to Obtainium.

<details>
<summary>Install the GTK browser and add it to your Linux desktop menu</summary>

Install the [GTK dependencies](docs/development.md#gtk-fallback). Make sure `~/.local/bin` is on your `PATH`, then run these commands from the repository root.

```sh
cargo build --release --locked -p canopy --features desktop --bin canopy-gtk
install -Dm755 target/release/canopy-gtk ~/.local/bin/canopy
install -Dm644 packaging/canopy.desktop ~/.local/share/applications/canopy.desktop
install -Dm644 assets/logo/canopy.svg ~/.local/share/icons/hicolor/scalable/apps/canopy.svg
for size in 16 22 24 32; do
  install -Dm644 assets/logo/canopy-small.svg ~/.local/share/icons/hicolor/${size}x${size}/apps/canopy.svg
done
```

To make it your default browser, run `xdg-settings set default-web-browser canopy.desktop`.

</details>

## Working on Canopy

The [Rust core](docs/design.md) stores visits in SQLite. The Linux desktop talks to a [sandboxed CEF helper](desktop/README.md#cef-protocol). Android uses the same core through UniFFI and renders pages with the system WebView.

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

See the [development guide](docs/development.md#check-the-project) for the window tests and how to run them with a private profile.

## License and credits

Canopy uses the [MIT license](LICENSE). [Inter](https://rsms.me/inter/) ships under the [SIL Open Font License](assets/fonts/LICENSE.txt).

The screenshots show the Linux desktop browsing [fictional sites from the test suite](tests/readme_site/mod.rs).
