<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/banner-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="docs/assets/banner-light.svg">
    <img src="docs/assets/banner-light.svg" alt="Canopy: a browser where your browsing forms trees" width="880">
  </picture>
</p>

<p align="center">
  A Linux browser written in Rust that remembers <b>how you got there</b>. Every page keeps the page it came from, so going back and following another link grows a second branch instead of losing the first.
</p>

<p align="center">
  <img alt="Linux" src="https://img.shields.io/badge/Linux-X11_and_Wayland-2f9e5f?style=flat-square&labelColor=151917">
  <img alt="Written in Rust" src="https://img.shields.io/badge/Rust-stable-2f9e5f?style=flat-square&logo=rust&logoColor=white&labelColor=151917">
  <img alt="Engine: WebKitGTK 4.1" src="https://img.shields.io/badge/engine-WebKitGTK_4.1-2f9e5f?style=flat-square&labelColor=151917">
  <img alt="Status: prototype" src="https://img.shields.io/badge/status-prototype-e6ba66?style=flat-square&labelColor=151917">
  <img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-2f9e5f?style=flat-square&labelColor=151917">
</p>

<p align="center">
  <img src="docs/assets/shots/fork.webp" width="880" alt="A repotting tree grows through a forum thread. Three links are left waiting, another is followed, then the column shows the whole tree">
</p>

<p align="center">
  <sub>One tree growing: a link followed, three left waiting for later, another followed, then the whole tree opened in the column.</sub>
</p>

<p align="center">
  <a href="#quick-start">Quick start</a> ·
  <a href="#what-it-is">What it is</a> ·
  <a href="#a-look-inside">A look inside</a> ·
  <a href="#what-it-does">What it does</a> ·
  <a href="#keyboard">Keyboard</a> ·
  <a href="#install-it">Install it</a> ·
  <a href="#working-on-canopy">Working on Canopy</a> ·
  <a href="#how-it-is-built">How it is built</a>
</p>

<table align="center">
  <tr>
    <td align="center" width="290"><a href="#quick-start"><b>Try it</b></a><br>Build it, run it, grow your first fork.</td>
    <td align="center" width="290"><a href="docs/guide.md"><b>Read the guide</b></a><br>Every feature, step by step.</td>
    <td align="center" width="290"><a href="#working-on-canopy"><b>Work on Canopy</b></a><br>Run the checks, read the design notes.</td>
  </tr>
</table>

## Quick start

1. **Install the build tools and libraries:** stable Rust, GTK 3, WebKitGTK 4.1, SQLite, and the two programs WebKit's sandbox needs.

   ```sh
   # Debian or Ubuntu
   sudo apt install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libsqlite3-dev bubblewrap xdg-dbus-proxy

   # Arch Linux
   sudo pacman -S --needed base-devel pkgconf gtk3 webkit2gtk-4.1 libsoup3 sqlite bubblewrap xdg-dbus-proxy
   ```

2. **Run it** from the project folder:

   ```sh
   cargo run --locked
   ```

3. **Grow a fork.** Press **Ctrl+K**, type an address and press **Enter**. Follow a link. Click the Previous tab in the strip, then follow a different link. Both pages now hang under the first one, and neither is lost.

Good to know:

- Close Canopy and start it again: the trees and the page you were on are kept.
- Your data lives in `~/.local/share/canopy`. To try Canopy without touching it, run `cargo run --locked -- --data-dir .data`.
- Open **Settings → Import & export…** (or run `canopy --import-chrome`, `--import-chromium`, `--import-brave`, `--import-firefox`, `--import-bookmarks`, or `--export-bookmarks`) to bring history, bookmarks, cookies, and passwords from another browser or Netscape HTML ([how it works](docs/guide.md#import-and-export)).
- `canopy session` prints the open trees and the page on screen, so coding agents can see what you are reading. `canopy session search`, `read` and `tree` let them search past pages and read any page's text ([details](docs/guide.md#let-agents-see-what-is-open)). With **Settings → Let agents change trees** on, `canopy session open`, `name`, `close` and `save` let them leave their sources as a named tree and put it away, without changing the page you are on.
- If the window does not start, or video plays green on an NVIDIA card, see [Sandbox and video](docs/guide.md#sandbox-and-video).

## What it is

A tab bar is a flat list. It forgets which page led to which, and going back to try another link throws away where you had been. Canopy keeps that shape. Each visit records its parent, and the tabs at the top are whole trees. Open the start page with **Ctrl+K** to grow a child from the page you’re reading, or **Ctrl+T** to start a new tree. **Alt+Enter** opens a result in a new tree.

The strip under the tree tabs shows Previous, Current, Next, and pages marked for Later. The column on the left shows the whole tree. Close a branch to put it away and keep your place. Open it again from the column when you need it.

A tree is also a place to keep things. Links you open with a middle click wait in the tree until you read them. Files you download hang as leaves on the page they came from. The text of the pages you read is saved, so a few remembered words find the page again, along with the comment that linked to it.

> [!NOTE]
> **Prototype.** Canopy is a personal browser in active development for Linux, with an [Android companion](docs/android.md) and optional self-hosted [sync](docs/guide.md#sync-across-devices). It has no extensions, no global downloads list on Linux, and restarting does not restore open forms. The [guide](docs/guide.md) states what each feature does not do yet.

## A look inside

Every picture here is the real window, taken by the test suite while it browses a small made-up web about repotting a bonsai. They follow your GitHub theme: Canopy has a dark and a light theme, and starts dark.

<table>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/card-dark.webp">
        <img src="docs/assets/shots/card-light.webp" width="418" alt="Previous, Current and Later tabs with a preview of the previous page">
      </picture>
      <br><sub><b>The strip.</b> See where Back takes you and which pages are waiting for later.</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/column-dark.webp">
        <img src="docs/assets/shots/column-light.webp" width="418" alt="The tree column with the current path highlighted and Later pages marked with green dots">
      </picture>
      <br><sub><b>The column.</b> Open a page or put a branch away.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/forest-dark.webp">
        <img src="docs/assets/shots/forest-light.webp" width="418" alt="Canopy, the map of open trees: the repotting tree drawn as branches with its site folded, the page you left marked Back, and two more trees beside it">
      </picture>
      <br><sub><b>Canopy.</b> Every open tree on one map. Pan, zoom, and click a page to return to it.</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/history-dark.webp">
        <img src="docs/assets/shots/history-light.webp" width="418" alt="History lists three settled trees under Today, with a small drawing of each, its pages and sites, and Reopen and Delete on the selected row">
      </picture>
      <br><sub><b>History.</b> Settled trees keep every page. Find one by name, site or page and reopen it.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/switcher-dark.webp">
        <img src="docs/assets/shots/switcher-light.webp" width="418" alt="The Ctrl+Tab filmstrip: a large preview of a waiting page above thumbnails of Later pages and recently read pages">
      </picture>
      <br><sub><b>Hold Ctrl+Tab.</b> A filmstrip of the pages waiting for you and the ones you just read.</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/files-dark.webp">
        <img src="docs/assets/shots/files-light.webp" width="418" alt="The current page’s Downloads menu shows its two files and their sizes">
      </picture>
      <br><sub><b>Downloads are leaves.</b> A file stays attached to the page it came from.</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/palette-dark.webp">
        <img src="docs/assets/shots/palette-light.webp" width="418" alt="The palette searching for akadama: results from saved text, each with the passage that matched, and a web search below">
      </picture>
      <br><sub><b>Search what you read.</b> Search finds passages inside pages you visited.</sub>
    </td>
    <td width="50%" align="center">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/assets/shots/start-dark.webp">
        <img src="docs/assets/shots/start-light.webp" width="418" alt="The new-tree page: a search field, two saved trees drawn as small trees, twelve bookmarks, and suggestions from history with the reason under each">
      </picture>
      <br><sub><b>A new tree.</b> Search across your trees and bookmarks, reopen saved trees or pick up a suggestion from your history.</sub>
    </td>
  </tr>
</table>

## What it does

Each heading links to its part of the [guide](docs/guide.md).

### [Trees instead of tabs](docs/guide.md#find-your-way-around)

- The sidebar shows the current tree. **Pin page** keeps a starting point in the outline, and **+N** reveals the steps along a folded path.
- **New branch** starts a separate path inside the tree. You can also start from the current page or a pin.
- **Open trees** shows where you left off in each tree. Click a row to resume, hover to pick a page, or click the heading to search across trees.
- **Ctrl+Shift+E** shows the tree column and focuses the current row. Choose Left or Top layout in **Settings → Layout**, and Rail, Hidden, or Open for the sidebar.
- **Ctrl+E** opens Canopy, a map of every open tree. Choose Flow or Islands, fold dormant branches onto a dated timeline rail, and zoom from whole trees to single pages.
- **Ctrl+W** closes the branch you followed and opens the next unread page in that tree. If nothing is waiting, you return to the fork, pin or starting page. **Ctrl+Shift+W** puts the whole tree in History. **Ctrl+Shift+T** undoes either action.
- **Delete page**, **Delete branch** or **Delete tree** in a page menu or in History removes visits and their saved text for good. **Undo** brings back the last deletion.

### [Read now, read later](docs/guide.md#resume-reading)

- **Ctrl+click** or **middle-click** a link and its page waits in the tree, with the comment or passage it was linked from.
- Click **Later** or press **Ctrl+Shift+K** to keep the current page for later. Queued links and pages you keep appear in Later. **Ctrl+Tab** opens the first Later tab, or the most recent read page if Later is empty. Keep holding **Ctrl** to choose a page in the filmstrip.
- Canopy saves the text of the pages you read, or only the passage you select with **Ctrl+S**. Form fields are left out, and a page showing a password form is not saved automatically.
- **Ctrl+K** searches titles, addresses and saved text. A saved passage opens offline, with a way back to its source.

### [A new-tree page that knows your habits](docs/guide.md#find-your-way-around)

- **Ctrl+T**, **New branch** and the address bar share a start page with all your bookmarks, newest saved first. Search across folders, trees, pages, saved text and imported history in one field. Paste an address to go directly, or press **Shift+Enter** to search Google.
- Add, edit, and remove bookmarks, organize them into folders, rename or delete folders, and drag bookmarks to reorder or move them between folders.
- Keep a suggestion as a bookmark, save a tree for later or dismiss the suggestion for good.
- Until Canopy has history of its own, your busiest Chrome sites fill in.

### [Downloads that stay in context](docs/guide.md#download-files)

- A file is saved straight to your download folder, never over an existing file.
- It shows as a green leaf on the page it came from. Click the leaf to open the file or its folder.
- Move or delete the file and the leaf turns hollow.

### [Fewer ads, your search engine, your privacy](docs/guide.md#ads-and-trackers)

- Ads and trackers are blocked by default with EasyList, EasyPrivacy, and Liste FR, refreshed about once a week. Turn blocking off for one site from the gear menu.
- Choose DuckDuckGo, Google, Kagi, Brave, Startpage, or a custom `%s` URL template in **Settings → Search engine**.
- Manage camera, microphone, location, notification, and other per-site grants in **Settings → Site permissions**.
- Clear cookies, cache, site storage, or browsing data globally in **Settings → Clear browsing data…**, or for the current site with **Clear site data…**.
- **Settings → Keyboard shortcuts** rebinds commands. Search by name or key, and move a key that is already taken.
- Page size is remembered per site, from 25% to 500%. The page menu also offers **Inspect page**, **Print**, and per-page or per-tree audio muting.

### [Unread mail at a glance](docs/guide.md#read-unread-mail)

- Open **Settings → Mail** to choose how Canopy checks Gmail (**Auto**, **Always check Gmail**, or **Off**) and to enable external `canopy-mail-*` helpers. Bundled Python helpers support [Fastmail (JMAP)](docs/guide.md#fastmail-jmap) and [IMAP / Proton Bridge](docs/guide.md#imap-and-proton-bridge), keeping tokens and passwords in memory only.
- When an active source finds unread mail, the mail button shows your unread count. Open it for the newest messages under day headings, switch between accounts, group messages by sender, and mark a message read without leaving your page.

### [Logins, yours or your password manager's](docs/guide.md#sign-in-with-a-saved-login)

- By default, saved logins live in an encrypted Canopy vault whose key stays in your system keyring.
- Nothing is filled until you ask, with the key button or **Ctrl+Shift+L**, and only on the exact site the login was saved for. Sign-in popups support filling and saving too.
- Once a site lets you in, Canopy offers to save the login and names the vault that will receive it, or lets you pick **Never for this site**.
- Open **Settings → Passwords → Manage passwords…** to search, add, edit, reveal, copy, or delete saved logins, manage the never-save list, import RFC 4180 password CSV files with conflict handling, or export the vault as CSV.
- Open **Settings → Passwords** to switch immediately between **Canopy vault**, **Off**, and any executable `canopy-login-*` helper on `PATH` or next to Canopy. A [login helper](docs/guide.md#write-a-helper) is a small program that answers three questions in JSON.

### [Sync across devices](docs/guide.md#sync-across-devices)

- Optional end-to-end encrypted sync connects Linux and Android through a self-hosted `canopy-sync-server`.
- Trees, bookmarks, Canopy vault logins, and reading memory captures up to 32 KiB each sync within a 2 MiB aggregate synced capture budget while the server stores only encrypted items. Larger captures stay on the device where you read them. When the 2 MiB budget fills, older captures prune from sync while local copies remain searchable on the device that saved them.
- Check storage quota usage, manage signed-in devices, change your sync password, and generate or replace a recovery key in **Settings → Sync**.
- Trees open on your other devices appear in Canopy so you can continue reading from any device.

### [Coming from another browser](docs/guide.md#import-and-export)

- Open **Settings → Import & export…** or run `canopy --import-chrome`, `--import-chromium`, `--import-brave`, or `--import-firefox` to import history and bookmarks (plus cookies and passwords for Chromium-family profiles) while your other browser stays open.
- Import and export Netscape Bookmarks HTML files (`NETSCAPE-Bookmark-file-1`) with folder hierarchies and add dates preserved.
- Imported history is searchable and fills suggestions without planting trees of its own.

### [A good desktop citizen](docs/guide.md#open-links-from-other-apps)

- `canopy URL…` opens each address as a new tree. If Canopy is already running, the links go to that window.
- It can be your default browser: `xdg-settings set default-web-browser canopy.desktop`.
- Pages run inside WebKit's sandbox.

## Keyboard

These are the defaults. Change most of them in **Settings → Keyboard shortcuts**.

| Keys | What they do |
| --- | --- |
| **Ctrl+K**, **Ctrl+L** | Open the palette: search your forest and saved text, or go to an address. **Ctrl+L** selects the current address. |
| **Enter**, **Alt+Enter** | In the palette, open the result here, or in a new tree. |
| **Ctrl+T** | Open **New tree**. Type an address or search, then press **Enter** to open the highlighted result. **Shift+Enter** searches Google. |
| **Ctrl+1** to **Ctrl+9** | Switch to a tree. |
| **Ctrl+Shift+PageUp**, **Ctrl+Shift+PageDown** | Move the active tab left or right. |
| **Ctrl+W** | Close the open overlay or New tree tab. While reading, close the current branch and open the next waiting page. |
| **Ctrl+Shift+W** | Put the whole tree in History. |
| **Ctrl+E** | Canopy, the map of open trees. |
| **Ctrl+H** | History: settled trees, to find and reopen. |
| **Ctrl+Shift+E** | Show the tree column and focus its current row. |
| **Alt+Left**, **Alt+Right** | Go back or forward. Previous and Next show the same destinations. |
| **Alt+Up**, **Alt+Down** | Previous or next sibling. |
| **Ctrl+Shift+Tab** | Switch to the previously shown open tree. |
| **Ctrl+Shift+T** | Reopen the most recently settled tree or branch. |
| **Ctrl+Tab** | Open the first Later tab, or the last read page when Later is empty. Hold **Ctrl** and press **Tab** again to pick a page. |
| **F6** | Move the keyboard between the page and the strip. **Left** and **Right** move between tabs. **Enter** opens the focused tab. |
| **Shift+F10**, **Menu** | Open the focused page, tab, pinned-card or bookmark menu. |
| **Ctrl+Shift+K** | Keep the current page for later. |
| **Ctrl+D** | Bookmark the page, or remove its bookmark. |
| **Ctrl+S** | Remember the selected passage. |
| **Ctrl+F** | Find in the page. **Enter** and **Shift+Enter** go to the next or previous match. **Escape** closes the bar. |
| **Ctrl+G**, **F3** | Next match. With **Shift**, the previous match. |
| **Ctrl+Shift+L** | Fill the saved login. |
| **Ctrl+Shift+V** | Paste plain text, even where the page blocks pasting. |
| **Ctrl+R**, **F5** | Reload. |
| **Ctrl+=**, **Ctrl+plus**, **Ctrl+-** | Make the page larger or smaller. Keypad Add and Subtract also work. |
| **Ctrl+0** | Reset page size. Keypad 0 also works, and on AZERTY Ctrl+à or Ctrl+Shift+0. |
| **Ctrl+wheel** over the page | Change page size for this site. |
| **Escape** | Close the open chrome surface, or stop the current load. |
| **Ctrl+Q** | Quit. |

## Install it

### Arch Linux

Both `canopy-browser` (build from source) and `canopy-browser-bin` (prebuilt binary) are available on the AUR once published:

```sh
yay -S canopy-browser
yay -S canopy-browser-bin
```

### Prebuilt downloads

Download prebuilt Linux `x86_64` archives and Android APKs from [GitHub Releases](https://github.com/Binoui/canopy/releases).

### Build from source

To build an optimized binary into `~/.local/bin` and add Canopy to rofi, wofi or your desktop menu:

```sh
cargo install --path . --locked --root ~/.local
install -Dm644 packaging/canopy.desktop ~/.local/share/applications/canopy.desktop
install -Dm644 assets/logo/canopy.svg ~/.local/share/icons/hicolor/scalable/apps/canopy.svg
for size in 16 22 24 32; do
  install -Dm644 assets/logo/canopy-small.svg ~/.local/share/icons/hicolor/${size}x${size}/apps/canopy.svg
done
```

Run the first command again after pulling changes. The binary embeds its font, so it does not need the project folder. The simpler `canopy-small.svg` replaces the icon at 32 pixels and below, where the full drawing blurs.

To install an optional external password manager helper, place an executable `canopy-login-NAME` binary on `PATH` or next to Canopy. This repository includes `helpers/canopy-login-bitwarden` as a reference helper example:

```sh
install -Dm755 helpers/canopy-login-bitwarden ~/.local/bin/canopy-login-bitwarden
```

To make Canopy your default browser, so links clicked in other apps open in it:

```sh
xdg-settings set default-web-browser canopy.desktop
```

## Working on Canopy

```sh
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
```

The GUI suites drive the real window with pointer and keyboard input under Xvfb, and check the chrome through its own DOM. [Working on Canopy](docs/development.md) explains how to run them all, where things live in the source, and how to retake the pictures on this page with one command.

`rust-toolchain.toml` selects stable Rust for this project only. It does not change your default version elsewhere.

## How it is built

Canopy is one Rust program. WebKitGTK shows the pages, one live web view per branch you keep open. The chrome (tabs, strip, column, palette, forest) is HTML drawn by a transparent web view over the page. SQLite holds the forest, and one module is its only writer.

The design notes explain the choices and what was rejected:

- [A forest of visits](docs/design.md): the data model, and why SQLite owns the forest and the cursor.
- [Keeping an exploration](docs/reading-memory.md): waiting links, saved text and the search over them.
- [Themes an agent can write](docs/theming.md): a design for chrome themes as one JSON file. Not built yet.

## License and credits

Canopy is MIT-licensed, as declared in `Cargo.toml`. It ships the [Inter](https://rsms.me/inter/) typeface in `assets/fonts/`, under the SIL Open Font License in `assets/fonts/LICENSE.txt`.

The sites in the pictures (Bonsai Wiki, Rootbound, Moss & Wire, Kōen Nursery and the others) do not exist. They are served by the test suite from `tests/readme_site`.
