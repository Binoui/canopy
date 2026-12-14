# Canopy GPUI experiment

Try Canopy's tree with a GPUI window and CEF (Chromium) on x86-64 Linux. The experiment has its own Cargo workspace, lockfile and Rust toolchain. The existing GTK desktop and Android builds stay unchanged.

## Browse with the Canopy tree

From the repository root, run the following command. The first launch downloads the pinned CEF SDK and builds the helper and Rust window. See the CEF prerequisites below.

```sh
experiments/gpui/run --browser
```

Type an address and press Enter. Follow a link, press **Alt+Left**, then follow another link. Choose **Show whole tree** in the sidebar to see both branches. Click either page to reopen it. Start a second tree and the open trees appear above the current tree. Each tab returns to the page you left. Close the window and run the command again to resume.

Launching again brings the existing window forward. Each supplied URL opens in a new tree. Canopy shows the last one unless Sync, Settings or the password manager is open. The `session` CLI still requires GTK.

Type a known site name such as `reddit` and press **Enter** to open its home page. To return to a specific page, choose it from the results. If the name matches several domains, Canopy highlights a web search. In a new tree an exact bookmark name takes priority.

| Control | Action |
| --- | --- |
| **Ctrl+K** or the toolbar search field | Search from this page. Pick an existing result to reopen it or type an address to grow a child. |
| **Ctrl+L** | Select the current address for editing. |
| **Ctrl+T** or **New tree** | Start a separate tree. An optional URL on the command line does the same. |
| **New branch** | Start a new path in this tree by typing an address, clicking a bookmark or choosing a suggested page. |
| **Up**, **Down**, **Enter**, **Esc** | Select and open a search result or dismiss the palette. **Alt+Enter** opens a page in a new tree. **Shift+Enter** searches Google. |
| **Ctrl+1** to **Ctrl+9**, **F6** | Switch trees by number, or focus tree tabs and use the arrow keys and Enter. |
| **Ctrl+Shift+E** | Focus the active tree’s pages. Use Up, Down and Enter to open one. |
| **Ctrl+D**, **Ctrl+Shift+K** | Toggle a bookmark or pin the page in its tree. |
| **Ctrl+W**, **Ctrl+Shift+W** | Dismiss the overlay or close a branch. Add Shift to put the tree in History while reading. |
| **Ctrl+Shift+L** or the key button | Fill the saved login for this site. If several accounts match, choose one. |
| **Ctrl+F**, **Enter**, **Shift+Enter** | Find text and move between matches. Use **F3** or **Ctrl+G** to continue searching. **Esc** closes Find. |
| **Ctrl++**, **Ctrl+−**, **Ctrl+0**, **Ctrl+wheel** | Zoom in, zoom out or reset. Canopy remembers the size for each scheme, host and port. |
| **Ctrl+M**, **Ctrl+Shift+M** | Mute or unmute the current page or its entire tree. |
| **Ctrl+J** | Show this visit’s downloads. Choose a filename to open it or its details to open the folder. |
| **Ctrl+,** or the sliders button | Open Settings and privacy. |
| **Ctrl+Shift+S** or **Sync** | Sign in, check sync status, sync now or manage devices. |
| **Ctrl+H**, **Ctrl+Shift+T** | Find closed trees or undo the most recent close. |
| **Alt+Right**, **Alt+Left** in History | Expand or collapse the selected tree. Use Up and Down to select a page, then Enter to reopen it. |
| **Shift+Delete** in History | Delete the selected page, branch or tree. Release Shift between deletions. |
| **Alt+Left**, **Alt+Right**, **Ctrl+R**, **Ctrl+Q** | Go Back, go Forward, reload or quit. |

In **History**, search by page title or URL, or click the arrow beside a closed tree to see its pages. **Delete page** removes just that visit. **Delete branch** also removes every page opened from it. **Delete tree** removes the entire tree. **Undo** restores the last deletion until you leave History or delete something else. Bookmarks and downloaded files stay in place.

The start page has Continue cards, tree notes, bookmarks and suggestions. Search can open existing saved text offline. **Open source** returns to the original visit. **Esc** dismisses the active screen or stops a pending load. While reading, **Esc** goes to the website.

**Sync** uses the same encrypted account as Android. On a new profile, enter your server URL, email and password. On a copied profile, check the account shown and enter its password. The choice applies to every open tree, including any you opened in GPUI before signing in. Choose to move them here or leave them on the previous device. The original browser stays signed in. It shows transferred trees under Elsewhere after sync. Canopy skips trees that another device has closed or moved. Use **Continue here** on a remote tree to move it individually.

### Arrange two pages

Turn on **Page windows** in **Settings**. This experimental setting starts off and stays on this device.

- Drag a page from the current tree in the sidebar onto the left or right side of the reading area. The green outline shows where the page will open. You can drag a waiting page, too. Press **Esc** or release over the sidebar to cancel.
- Drag the divider to give either page more room. Press **Esc** during the drag to undo it, or double-click the divider to make the pages equally wide.
- Drag the six dots beside an address to move the page. Drop on the opposite side to swap two pages, or on **Pop out** above them to open a separate window. You can also click the dots to choose a destination.
- Drag the six dots in a pop-out back to **Dock left** or **Dock right** in the main window. The split keeps its previous width. Choose **Dock** to return the page to the right side.
- Click the four corners next to **Pop out** or **Dock** to fill the main window with that page. Click **×** to dismiss the pane and keep the other page in view. Both pages stay in the tree.
- Choose **Split** or press **Ctrl+Alt+S**. Select a second page in the same tree or enter its address with **Ctrl+L**. Choose **Single** to keep the focused page in view. Both pages stay in the tree.
- Right-click a link or another page in the sidebar and choose **Open beside** or **Open in pop-out**. You can also drag a text link to the left or right edge of the page.
- Click a page to focus it. The shaded half of the two-page button marks the focused side. Click the button to switch sides, or use **Ctrl+Alt+Left** and **Ctrl+Alt+Right**. Scrolling over a page leaves keyboard focus where it was.
- Press **Ctrl+E** to open the current tree’s map. Drag the background to pan, use the wheel to zoom, or choose **Fit**. Click a card to open it. Drag a card to **Left**, **Right** or **Pop out** to place it. Moving a visible page to the opposite side swaps the pages.
- **Ctrl+Alt+P** detaches the focused page. Press it again, click **Dock** or close the separate window to bring the page back.

When you quit, Canopy saves each open tree’s two pages and divider position on this device. On restart, it reopens the active tree with the same page focused. Other trees load their pages when you switch to them. Pop-outs reopen beside the main page. Choose **Single** to clear one tree’s split, or turn off **Page windows** to clear all splits.

Both pages can load and follow redirects at the same time, including in a separate window. Switching sides leaves both loads running. Back, Forward and Escape act on the focused page. Only that page can prompt for permissions or sign-in details.

### Everyday browsing

Use **Shift+right-click** to open the page menu when a website hides it. **Shift+F10** opens the menu for the focused page or tab. Right-click a link to open a branch, start a tree, queue it for later, copy its address or download it. Right-click a page in the sidebar for mute controls and its downloads. New-tab links become waiting children. A sign-in popup that you open can talk to its opener. **Ctrl+V** pastes text into it and **Ctrl+W** closes it. Canopy allows one popup at a time.

Downloads go to the desktop’s Downloads directory. Chromium writes into a private temporary directory. Canopy copies completed files to Downloads and adds a number if a name is taken. Large files need space for both copies.

A page playing sound stays live when you open another tree or branch. Click the violet **Playing** button to return to the most recently viewed background player. If several pages are playing, the button shows how many. A speaker marks each audible page and tree. Closing a tree stops its players. Silent background players can resume between tracks. Under memory pressure, Canopy can release silent pages and dismiss their notifications. Active calls and location watches stay live.

Canopy plays sound through `pacat` on a PulseAudio or PipeWire Pulse server. If the command is missing, it uses `pw-cat` with native PipeWire. The comparison previews remain muted.

### Settings and privacy

Open **Settings and privacy** with **Ctrl+,**. Use **Tab** to move between rows and the arrow keys to change a choice. **Esc** returns to the previous screen.

* **Site permissions** lists saved choices. Revoke a choice to stop access and ask again. Clear **Remember** on a prompt to limit access to the current page. Use **Ctrl+V** to paste from the desktop clipboard.
* **Theme** changes the window and tells websites which color scheme you prefer. Choose **System** to follow the desktop.
* **Search engine** applies to the palette and queries sent from the command line. Choose a preset or save an HTTPS URL with `%s` for the query, such as `https://example.com/search?q=%s`.
* **Block ads and trackers** applies to new requests. Changing **Block on this site** reloads the page. The exception matches its scheme, host and port.
* **Offer to fill and save passwords** controls sign-in detection. Turn it off to stop offers while keeping access to **Manage passwords**. Choose **Canopy vault** or an installed password helper. Use the arrow keys to highlight a provider and **Enter** to select it.

The blocker uses EasyList, EasyPrivacy and Liste FR. Set `CANOPY_BLOCKLISTS` to space-separated list URLs to replace them, or to an empty string to disable lists. Canopy loads cached rules before opening a page. On first use, requests can go through while lists download. Requests also go through if the filter times out, disconnects or reaches its queue limit. A late reply is discarded and filtering resumes. If the connection breaks, Settings asks you to restart Canopy.

CEF filters network requests associated with a page. It does not hide page elements or cover requests that run without a browser, such as some service worker traffic.

### Camera, microphone, location and notifications

Only the visible top-level page can request new permissions. Use HTTPS or localhost. Canopy checks the page and its origin before contacting the desktop. The CEF sandbox has no direct access to desktop buses, audio servers or capture devices.

* **Camera and microphone**. Sites can select inputs using device IDs specific to the site and browser session. Labels appear after you allow that kind of input. The toolbar stops active capture across trees. One camera and one microphone can run at once, even on different pages.
* **Capture formats**. FFmpeg reads V4L2 cameras. Sites can request up to 1280×720 at 30 fps, or 640×360 when the socket buffer is smaller. Microphones support 8–48 kHz mono or stereo through `parec` or `pw-cat`. Canopy uses `udevadm`, `pactl` and `pw-dump` to discover inputs. Echo cancellation, noise suppression and automatic gain control are unavailable.
* **Location**. The desktop Location portal supplies positions and may ask you to confirm access. **Stop location** ends all active watches, including those in other trees. Without a location provider, sites receive a location error.
* **Notifications**. Desktop notifications show the sending site. On desktops with notification actions, clicking a notification returns to its tree and runs its click handler. A service worker can use `showNotification` while a top-level page from the same origin is live. Canopy forwards the click to the worker as a synthetic event without native user activation. Push subscriptions and delivery after all site pages close are unavailable.

Switching trees keeps an approved call, location watch or notification active. The toolbar identifies background capture. Reloading or closing the owning page ends its services and clears its temporary grants. Revoking a saved choice in Settings affects all live pages at that origin.

### Website sign-ins

Quit GTK, then launch the GPUI browser with its default profile. Canopy imports three kinds of data from `$XDG_DATA_HOME/canopy` independently, once each. Profiles opened with `--data-dir` skip migration. The original GTK data stays in place.

* **Passwords** from the GTK vault are re-encrypted with the new profile’s key and listed under **Manage passwords**. The import stays local. Existing accounts and deletions take precedence. Unlock the system keyring if prompted.
* **Cookies** come from `profile/cookies`. Chromium imports unexpired persistent cookies offline and keeps existing cookies with the same domain, path and name.
* **Local storage** comes from WebKit’s `profile/localstorage` databases. An offline Chromium helper restores missing keys for each HTTP or HTTPS origin before opening pages. Existing values win.

Canopy records each completed import beside `web`. A previous cookie import won’t prevent the other two. If an import fails, Canopy retries it on the next launch. Signing out or clearing `web` won’t repeat completed imports. Some sites may still require sign-in because of expired sessions, device checks, rejected cookies or data in IndexedDB or memory.

Canopy keeps cookies, including session cookies, and site storage across restarts. A forced quit can lose recent changes. Websites can still expire a session or require another sign-in. Cookies stay on this device. Sign out on the website to end its session. Signing out of Canopy Sync leaves the websites signed in.

When the site stops asking for a password, choose **Save**, **Not now** or **Never for this site**. If the password changed, choose **Update**. The encrypted vault uses the system keyring and syncs with your Canopy account.

On a sign-in page, click the key button or press **Ctrl+Shift+L**. For a two-step login, use it on each page. Canopy waits for you to submit the form. It matches the exact scheme, host and port of the main page. It skips embedded frames and insecure sites, except local addresses such as localhost and loopback.

Canopy lists executable `canopy-login-NAME` helpers next to the browser or on `PATH`. Only choose helpers you trust. The selected helper receives the page address for lookups and the credentials you agree to save. If it is locked, use **Ctrl+Shift+L** to unlock it, then use the shortcut again to fill. The unlock state lasts until you quit or switch providers. If the selected helper is missing, offers stay off. See the [Bitwarden setup](../../docs/guide.md#bitwarden-reference-helper).

**Manage passwords** always edits the Canopy vault. Search by site or username, add or edit logins, and manage sites where Canopy should never save a password. You have ten seconds to undo a deletion. Revealed passwords hide after 30 seconds. Canopy also clears a copied password after 30 seconds if it still owns the clipboard entry.

**Import CSV** previews the changes and lets you skip or replace conflicting logins. **Export CSV** asks for confirmation before writing the file. The file is readable only by its owner, but **the passwords are in plain text**. Delete it after use.

### Profile

Page titles, full URLs, search terms, notes and bookmarks persist in `$XDG_DATA_HOME/canopy-gpui/gpui.sqlite3` (normally `~/.local/share/canopy-gpui/gpui.sqlite3`). Choose another directory with `--data-dir DIR`. Only one browser process can use a profile at a time. A detached page shares that process and profile. Chromium keeps its data in a private `web` directory under the same profile. The helper can reach the host network. It has no mount for Canopy’s login vault or tree database. The separate comparison modes still use disposable profiles.

Treat the contents of `web` as sensitive. The Chromium sandbox has no access to the system keyring. Anyone who can read the profile may be able to reuse its cookies. To clear all local website sessions and site storage, quit Canopy fully and move `web` outside the profile. Keep the moved directory private. Canopy will create an empty one next time.

When you switch trees or open another branch from Canopy, the page stays live. You can return to an unfinished form without reloading the page. A site can keep running scripts while its page is hidden.

Under memory pressure, Canopy releases hidden pages. Closing a tree or branch also releases its pages. After a release or restart, Canopy loads the saved address and tries to restore your scroll position. Canopy does not save drafts to restore them later.

After you follow a link, Back and Forward can return to the original Chromium entry. Use the toolbar, **Alt+Left**, **Alt+Right** or the mouse side buttons. If Chromium kept the document, you get its draft and scroll position back. If it did not, the page may load again. A new link after Back replaces the forward entries in Chromium. You can still open the other branch from the sidebar.

A click that adds a new address through JavaScript can create a child visit. Section links stay on the same visit. Back prefers an earlier visit in the open tree, then the parent, then an earlier section. Text input is basic.

Canopy asks before returning to a live form result. **Escape** cancels. If the result has left the cache, Canopy opens the saved address by GET. The website may show a different page.

Run `experiments/gpui/check-native-history` to check link navigation, JavaScript history, drafts, visit IDs, redirects, form returns, cancellation and reload in a private window.

Run `experiments/gpui/check-page-drag` for sidebar drops, cancellation, and the grip menu. Run `experiments/gpui/check-pane-resize` for live page widths, click coordinates and sidebar drops after a resize. Run `experiments/gpui/check-panes` for two live drafts, map placement, docking and tree switching. Run `experiments/gpui/check-independent-panes` for concurrent redirects, cancellation, history and automatic navigation. Run `experiments/gpui/check-pane-links` for Settings and link placement.

Run `experiments/gpui/check-pane-restore` to restart Canopy with two different splits and verify the page order, focus, widths and request count for each tree.

Run `experiments/gpui/check-page-window` to expand and dismiss panes, drag a pop-out back to either side and check that both pages stay live.

Run `experiments/gpui/check-retention` to check drafts, scripts, scroll position, and request counts across switches, cancellation, reload, restart, and memory pressure.

Run `experiments/gpui/check-background-audio` to test switching trees, returning to a live player, cancelling navigation, downloading an attachment, mixing two players, recovering from a failed audio output, resuming a playlist after a silent gap, muting one tree and closing both. The check measures non-silent samples for each player.

Run `experiments/gpui/check-capture` to test device grants and shutdown with FFmpeg test sources. Run `experiments/gpui/check-capture-devices` for input selection and format negotiation. Run `experiments/gpui/check-desktop` to test notifications and location on a private D-Bus session. It requires Python's D-Bus and GLib bindings. Run `experiments/gpui/check-worker` for service worker delivery and stale replies. These tests use private profiles and require no physical devices or location provider.

Run `experiments/gpui/check-everyday` for the private browser test. It checks visible Find highlights, site zoom, context menus, downloaded bytes and visit history, sign-in popups, mute and permission choices. It captures the PCM sent to a test player without using your speakers.

Run `experiments/gpui/check-tree` to test the window against local pages. It uses the repository's desktop verification helper, Xvfb, xdotool, ImageMagick and sqlite3. It checks Back, restart, reopened branches, reload, failed requests, tree tabs, search by keyboard and mouse, bookmarks, notes, History and undo. It also checks saved text, bookmark placement and whether Escape reaches the page. It compares the saved visit IDs, parents, titles and URLs before and after reopening the branches. The temporary profile is removed on exit.

Run `experiments/gpui/check-gtk-cookies` to test migration with a synthetic login, cookies and local storage in a private XDG data directory against a loopback website.

Run `experiments/gpui/check-logins` with the same tools and Python 3 to check sign-in persistence, explicit fill, saving, updating and account selection. It uses a loopback website, synthetic accounts and a private file-backed test vault.

Run `experiments/gpui/check-settings` with the same tools and Python's Tk bindings. It checks theme changes inside Chromium, search preferences, server-side request counts, site exceptions, password editing and persistence across restarts.

Run `experiments/gpui/check-passwords` to check CSV confirmation, file permissions and password expiry. It uses a private D-Bus session with Python’s dbus, GLib and Tk bindings. Run `experiments/gpui/check-helper` to test the Bitwarden helper with a stand-in for `bw` and a private test vault. Run `experiments/gpui/check-filter` to check timeout recovery and a burst of blocked requests in the sandboxed CEF helper.

## Compare the six website shortcuts

From the repository root on x86-64 Linux, choose one of these commands.

```sh
experiments/gpui/run --cef --sites
experiments/gpui/run --servo --sites
```

The window opens Hacker News. Choose another starting page in the sidebar or the **Sites** menu. You can follow links, scroll, drag, type basic text and use **Back**, **Forward** and **Reload**. The top bar shows the current site's origin. It has no editable address field. Close the window to end the temporary session.

**Stay signed out and keep personal information out of this preview.** The helper gets a temporary home and no Canopy profile. This mode gives it access to the host network, including DNS. Links and third-party resources can reach sites beyond the six shortcuts. This is an experimental browser with limited input and permission handling.

### What worked on December 13, 2026

We tested the same six starting addresses in separate signed-out GPUI sessions on Linux under Xvfb. Both used a 1370 × 890 window with a 1152 × 838 page. We used the mouse and keyboard and checked what changed on screen. These results cover specific actions in these builds. They don't isolate the cause of failures or measure speed.

| Site and action | CEF 158.0.7 | Servo 0.9.0 |
| --- | --- | --- |
| Hacker News · Open a discussion, scroll, go Back, Forward and Reload | Forward restored the reading position. Reload worked. | Same result. |
| Wikipedia · Jump to Performance, then search for “Web browser” | Section navigation, suggestions and Enter worked. The article, images and icons appeared. | Search and navigation worked. Some icons appeared as black squares. |
| GitHub · Browse the Servo repository, open **Code** and the `components` folder | The menu opened and the folder showed commit messages and dates. | The folder opened. Commit details stayed blank and the menu didn't open. |
| React TodoMVC · Add a task with Enter, mark it complete, toggle all and filter | The checkmark, count and Active filter reflected each change. | Enter added the task. Neither the checkbox nor the toggle-all control marked it complete. |
| OpenStreetMap · Zoom and drag the map of Paris | The map zoomed and panned. New streets loaded. | Same result. |
| YouTube · Play “Me at the zoo” after declining optional cookies | Pause and resume worked. Playback reached 0:19 of 0:19. The preview mutes audio. | The page displayed thumbnails and the comment count. The player reported a browser playback error and stayed at 0:00 after a retry. |

During the first CEF run a child process logged a stack guard failure while switching sites. After changing how CEF child processes exit, we repeated the switches and the full window test without that failure. CEF still logged `Hash Manager Error` during text entry. The search and task entry checks passed, but the cause of that message is unresolved.

## Try the offline demo

From the repository root on x86-64 Linux, choose one of these commands.

```sh
experiments/gpui/run --servo
experiments/gpui/run --cef
experiments/gpui/run --arch
```

Click **Save note** on the page, open **Contents** over it, jump between sections, scroll and resize. The moving sky is a generated VP8 clip. The button changes local page state only. Close the window to quit.

All previews use Rustup, the GPUI build dependencies, bubblewrap and a system with unprivileged user namespaces. The offline demo also uses FFmpeg with libvpx. Each offline helper has a temporary home, a separate network namespace and muted audio. The missing system, session or accessibility bus can produce log messages. The smoke tests use only the offline page.

- **Servo** builds the pinned 0.9.0 release with WebGL and GStreamer enabled. The first run compiles an independent Rust workspace under `servo/` and can take several minutes and several GB of disk. The build uses a C/C++ toolchain, Clang, Python, pkg-config, Fontconfig and GStreamer development packages including Play, GL and WebRTC. Playback needs the VP8 and WebM plugins. The helper uses the system CA bundle at `/etc/ssl/certs/ca-certificates.crt`. The launcher caches the build under `target/servo`. The Servo helper has no GTK, WebKit or CEF dependency.
- **CEF** needs CMake, Ninja, Clang with C++20, EGL and libdrm headers, curl, tar, bzip2 and strip. The first run downloads the pinned 340 MB [CEF 158.0.7 Linux minimal SDK](https://cef-builds.spotifycdn.com/index.html), verifies its SHA-256 digest and builds the C++ helper under `target/cef`. The stripped runtime with all locales, notices and helper measured 399 MB on disk and 144 MB as a tar archive compressed with zstd level 9. These sizes exclude GPUI and the SDK. No system package is installed. The launcher leaves Chromium's sandbox enabled.
- **WPE** uses a C compiler, pkg-config, libsoup 3, libepoxy and GStreamer with VP8 support. Run `experiments/gpui/run` with WPE WebKit 2.54+ development files installed. On Arch or CachyOS, `experiments/gpui/run --arch` downloads the WPE package selected by pacman, checks its SHA-256 digest and unpacks it privately under `target/probe`. This needs curl, bsdtar and the package's runtime dependencies. Bubblewrap mounts the child executables where WPE expects them.

## Check the preview

```sh
experiments/gpui/run --servo --smoke
experiments/gpui/run --cef --smoke
experiments/gpui/run --arch --smoke
cd experiments/gpui
cargo fmt --check
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo fmt --manifest-path servo/Cargo.toml --check
cargo test --locked --manifest-path servo/Cargo.toml --target-dir target/servo
cargo clippy --locked --manifest-path servo/Cargo.toml --target-dir target/servo --all-targets -- -D warnings
```

Keep the window visible during the smoke test. Some compositors suspend redraws on inactive workspaces. The test injects events into GPUI and checks the overlay opens and closes, the page reports a click and scrolling, the video advances, and sky colors actually change. The page must move down before the return gesture. Servo 0.9 lacks `requestVideoFrameCallback`, so the fixture uses elapsed video time (at least 1.6 seconds) there and 48 video callbacks elsewhere. The check for changing pixels applies to every engine. Servo and CEF must also finish shutdown. The log identifies the GPUI adapter separately from the page renderer.

## Servo findings

The Rust helper feeds GPUI the same page as the other engines. Servo handled video playback, saving a note, scrolling, jumping to sections, resizing and drawing the page under GPUI's menu. The smoke test also requires the page to create a WebGL context. This tests one local page. It does not establish general website compatibility.

The earlier GTK prototype let Servo paint straight into GTK's OpenGL surface. Here we use Servo's standalone `SoftwareRenderingContext`. On this Linux setup the underlying OpenGL renderer reported the RTX 4070, including for the page's WebGL context. A second run with GPU devices hidden from the helper passed using Mesa llvmpipe. The GPUI window used the GPU in both runs. **The display path still copies each frame through system memory.**

On this machine GStreamer 1.28.9 reported a `gst_bus_set_flushing` assertion when Servo dropped the video player. The helper finished shutdown and exited successfully. The diagnostic remains visible in the log.

## Check CEF texture sharing

Run this separate four-second diagnostic from the repository root on a Wayland desktop.

```sh
experiments/gpui/run --cef --check-textures
```

Only this diagnostic passes the Wayland socket into the CEF helper. It enables shared textures, tries to create an EGL image from each single-plane RGBA or BGRA DMA-BUF, and destroys it before returning from `OnAcceleratedPaint`. CEF may reuse the buffer immediately afterward. The command succeeds when it receives at least one frame and imports every frame. It opens no GPUI window.

On an RTX 4070 with driver 620.85.02 and private Weston 15.0.1, the check imported over 200 frames in four seconds using OpenGL ES. Chromium logged a Vulkan compatibility warning on this path. With `WAYLAND_DISPLAY` unset, the headless Vulkan backend reported a capture allocation failure and delivered zero shared textures even though the video advanced. These results are specific to this machine and graphics configuration.

**The preview still copies pixels.** GPUI 0.3.0's wgpu renderer skips surface batches on Linux. A direct path needs a renderer that can consume a GPU image and a way to finish using the CEF buffer before it is recycled. Importing an EGL image tests only the first step.

## Measurements

All three previews passed on private Wayland (Weston) and X11 (Xvfb). The CEF preview uses headless Chromium with ANGLE on Vulkan, with no display socket inside the helper. Chromium delivers packed BGRA through `OnPaint`. WPE 2.54.4 delivered DMA-BUFs which the helper imported through EGL and read back. All three helpers pipe pixels to a single-slot queue. GPUI discards superseded frames and uploads each image it uses, so its menu can cover the page without a native child window.

The log measures batches of 60 distinct images used by the GPUI scene. Timing starts at each engine's frame callback and includes pipe transfer and scheduling. WPE's time includes the measured pixel readback. CEF's callback starts with a CPU image already available, so any internal readback is outside that measurement. Servo starts timing when it signals a new frame, before painting, reading back and flipping the rows. All three exclude GPUI upload and presentation. The timings cannot establish which engine is faster end to end.

With a 1702 × 1028 page under Weston, two CEF batches had callback-to-scene p95 values of 12.9 and 12.5 ms. WPE measured 13.2 and 13.3 ms. Servo measured 19.7 and 11.8 ms in its two batches. Under Xvfb, the same page size reached about 21 ms on CEF and WPE and 42 ms on Servo. Earlier WPE tests with a 724 × 1004 page on Hyprland reached about 19 ms. These are development builds with a single page. Compositor scheduling affects the results.

Two other Linux findings still apply.

- With the default NVIDIA video path in WPE, the video clock advanced over a solid green image. The helper uses Canopy's existing GStreamer workaround. The clip decodes in software while the page compositor stays on the GPU.
- A GPUI 0.3.0 background thread could release Vulkan resources during NVIDIA driver shutdown. The Linux probe briefly waits for its own atlas worker after the event loop returns. This workaround depends on a GPUI thread name and should be revisited with a framework update.

## Portability

The comparison executable takes a helper command after `--` and sends newline-delimited resize, click, scroll and section commands on stdin. For a live session, GPUI provides the initial HTTPS address at launch and sends `site <url>` for subsequent shortcuts. Both live helpers support history, reload, key presses, pointer movement, press and release.

The optional `browser` feature builds `canopy-gpui` against Canopy's Rust core. Both desktops use the shared Rust palette, tab summaries, session page order and Continue cards. Canopy chooses the destination for Back, Forward, reload and restore. The window sends `select <request> <document>` for a live page. For a fresh load, including an explicit reload, it sends `open <request> <scroll-y> <url>`. The helper waits for `show <document>` before it changes the visible page. Canceling a pending switch leaves the original document active. A fragment jump in the current document uses `load <request> <url>`.

A separate private socket carries stereo PCM tagged with the document ID. The host opens an output stream for each player. Closing the final tree unloads its document. On stdout, a width of `0xffffffff` introduces a byte length and a JSON event for navigation, titles or login events. For autofill, CEF runs the shared field helper in an isolated JavaScript context. The private command pipe carries the chosen login as JSON. CEF sends subresource URLs and their top-level origins to the Rust filter over a separate private socket. Keep both pipes and the socket out of logs. Request IDs distinguish issued loads from page navigation. Document IDs tie later updates to the right page. Navigation events stay in order even when GPUI skips images.

The helper replies on stdout with four little-endian 32-bit words (width, height, source and readback microseconds), a little-endian 64-bit Unix timestamp in microseconds, then packed BGRA pixels. Source 0 means WPE shared memory, 1 means WPE DMA-BUF, 2 means CEF OnPaint and 3 means Servo GL readback. Live Servo (4) and live CEF (5) include the site origin between the timestamp and pixels as a little-endian 16-bit byte count followed by the origin string. Popup frames (6) and main browser frames (7) carry the document ID in the fourth word. The previews write zero for unavailable readback timing.

Only Linux helpers are implemented. The [CEF build feed](https://cef-builds.spotifycdn.com/index.html) also carries this release for Windows and macOS. An earlier version of the Rust shell type-checked from Linux for x86-64 Windows and Apple Silicon macOS. The latter required running GPUI's runtime shader generator separately. Neither target was linked or run.

Before choosing a desktop stack, test native CEF packaging, sandboxing, keyboard and IME handling, accessibility and performance with multiple pages on each OS. Android keeps its existing Kotlin, WebView and UniFFI boundary.
