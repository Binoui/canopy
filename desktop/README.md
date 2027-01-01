# Canopy desktop

Canopy uses GPUI for its windows and CEF (Chromium Embedded Framework) for web pages. The desktop currently runs on x86-64 Linux with X11 or Wayland.

## Browse with tabs

Install the [Linux prerequisites](../README.md#quick-start) and run this from the checkout. The first launch on a machine downloads the pinned 340 MB CEF 158.0.7 SDK, verifies its SHA-256 digest and builds the helper under `desktop/target/cef`. Run `desktop/cef/build` ahead of time to prepare the runtime without opening a profile. Cargo builds and unit tests need no CEF download.

Fresh checkouts can reuse the uncompressed SDK archive under `${XDG_CACHE_HOME:-$HOME/.cache}/canopy/cef/` (about 1.6 GiB per version). The build checks its SHA-256 digest before extraction. Each checkout builds its own helper and runtime. You can delete cached archives between builds to reclaim space.

```sh
cargo run --locked
```

**H.264 and AAC on Linux**

Canopy prefers a matching system CEF under `/usr` and falls back to the verified minimal SDK, which lacks H.264 and AAC. To use a trusted local build, extract a compatible package such as Arch `extra/cef` and set the absolute prefix **on every launch**, including checks.

```sh
export CANOPY_CEF_PREFIX="$HOME/cef-package/usr"
desktop/check-codecs
```

The prefix must contain the complete `lib/cef/` runtime and `include/cef/include/cef_version.h` with `CEF_VERSION` exactly `158.0.7+g8900448+chromium-158.0.8127.108`. Canopy still builds the helper against the pinned SDK. An invalid override stops preparation. Unset the variable to restore automatic selection.

The package runs native code. Verify its origin and install its host dependencies. A version match alone guarantees neither codec support nor redistribution rights. Canopy does not supply a codec-enabled package. The check requires FFmpeg with libx264, AAC, libvpx-vp9 and libopus. It verifies changing frames and a 1 kHz tone in a private Xvfb session, with WebM controls and a malformed MP4.

Type an address and press **Enter**. Follow a link, press **Alt+Left**, then follow another link. The sidebar still shows one tab. Press **Ctrl+E** to see both branches in **Map**. Opening a past page from Map adds a tab or focuses the tab that already shows it.

Click a drop-down list to see its choices. Click an option, or use the arrow keys and press **Enter**. Press **Esc** or click outside the list to close it.

Drag a card between targets on the same web page. Press **Esc** to cancel. A drag can also stop if the page changes, stops responding or crosses into a separately rendered frame. You cannot drag page content to another pane or desktop app. Site popups do not support drags or file drops.

In a regular window, drop local files on an upload zone or file input. Canopy offers the site temporary copies with their original names only after you release the mouse. Folders, symbolic links and targets that require moving the originals are unsupported. Private windows do not accept files.

On Wayland, Canopy needs to see the pointer move after it receives the file list. If the list arrives too late, Canopy ignores the drop. Try again and move the pointer slightly over the target before releasing.

On X11, if the file list arrives too late, try again and pause over the target before releasing. Canopy also ignores drops when the list of file URLs exceeds 4 KiB. Long paths take more space in the list. Try dropping fewer files at a time. This limit applies only to the list, so the files themselves can be larger.

Drop an image on the sidebar to open it as a new page. Canopy also tries to import images when a page refuses a drop or Chromium tries to open the dropped file directly. A site can accept a drop without displaying a result.

A page can show a message, ask a question or request text. The dialog names the site and covers only its page. Press **Tab** to move between controls, **Enter** to accept or **Esc** to cancel. A background page waits for your answer until you return to it.

If a site warns you about unsaved changes, choose **Stay** to keep editing. Choose **Leave** or **Reload** to continue. Closing a tab or a tree also warns you, and a page in the background opens first so you can see it. Quitting Canopy skips this warning.

Click **+** above the tabs or press **Ctrl+N** to start a fresh tree. Point at a tree and click its **+** to add a branch there. **Ctrl+T** adds a branch to the current tree. Both shortcuts open **New page**. Switch between them to change the destination without losing your search.

**Ctrl+Shift+click** opens a link in a new tab under the current page and switches to it. **Shift+click** opens the link in a separate window. If **Page windows** is off or a reference occupies the extra pane, the link goes to **Later**.

Middle-click or **Ctrl+click** a link to open a linked tab in the background. Click its row or press **Ctrl+Tab** to switch to it. Back stops at the link you opened.

The page you are reading stays in front, and a small window at the top right lists the tree's waiting pages. It folds after a few seconds into a button with their icons and a count. Point at the button to see the list again:

- Click a page to open it. Rest the pointer on it to see a picture first.
- Click **Open beside**, or drag the page out of the list, to read it next to the current one.
- Click **×** to close it.
- Click the pin to keep the window open.

Canopy loads up to three of these pages at a time, muted, while memory allows. They cannot open dialogs or start downloads until you open them. Links saved with **Read later**, and links left waiting when Canopy last closed, load when you open them.

The arrow on a tab folds its linked tabs. Hover over the folded row to see their titles. Click the title to resume reading. Click the magnifier above the tabs to search by tree, session, or page name.

### Browse in a private window

Choose **Private window** on the start page or under **More actions**, or press **Ctrl+Shift+N**. Look for the purple **Private** label above the page. The shortcut returns to the same window. Inside it, press **Ctrl+N** to start another private tree.

Private trees, child pages, and popups share site data. Closing the last tree returns to the start page and keeps the session open. Close the private window to discard its trees, history, undo list, and site data. If Chromium crashes, private pages lose their site data.

Private windows have no sync, saved logins, form history, contact suggestions, bookmarks, uploads, image imports, fullscreen, or extra page windows. Canopy denies site permission requests. Use **Ctrl+J** to check or cancel active downloads. Saved files stay on your device without an entry in Canopy’s download history. Sites and network operators can still see your activity.

### Add a note or an image

Press **Ctrl+N** for a new tree or **Ctrl+T** for a new branch. Choose **Note**, **Image…** or **Paste image** under the address field. Drop image files on the sidebar to import them directly. From a note, paste a screenshot with **Ctrl+V** to put it directly below the note.

The first line names the note. Click the checkbox button to add a task. Click its marker to mark it done. The clock button shows recent edits on this computer. Click a link below the text to open a child page. Press **Ctrl+Alt+S** and select the note from the sidebar to read and write side by side.

The image viewer has zoom controls and **Keep offline**. Right-click a session and choose **Keep session images offline** to download the originals for the whole group. See [storage and sync](../docs/guide.md#notes-and-images) for the limits.

### Group trees in a session

Drag one tree onto the center of another to put both in a session. Each tree keeps its own history. To start with one tree, right-click it and choose **New session with this tree**. Type a name and press **Enter**.

To start with a new page, right-click **+** above the tabs or empty space in the sidebar and choose **New session**. Enter an address or pick a bookmark. Canopy saves the session when the page loads.

Point at a session and click its **+** to add a branch to its active tree. In another session, the button uses its most recently used tree. To add an independent tree, right-click the folder and choose **New tree in session**.

Click the folder to fold or expand the session. Drag a tree onto the folder to join it. To take a tree out, drag it below the list or onto **New tree**, which appears at the bottom of the sidebar while you drag. Choose **Ungroup** on the folder to release all its trees in place.

### Pin sites, trees and sessions above your tabs

Open **Bookmarks** at the top of the sidebar or **New page**. Start dragging a bookmark and drop it on **Pin** above the tabs. You can also drop a tree or a session folder there. Dropping a pane’s page title pins the site.

To pin from a menu, choose **Pin site** on a bookmark or page, **Pin tree** under **Tree options**, or **Pin session** on a folder.

- A **site** pin returns to the last page you visited on that site in its tree. If you followed a link from a video to a discussion on another site, the pin returns to the video. The discussion stays in the tree. While you’re on that site in the linked tree, point at the pin or focus it with the keyboard to see a house. Click to open the saved address, or right-click and choose **Open saved address** at any time. If the tree is closed or open on another device, the saved address opens in a new tree. The pin follows the new tree once the page loads.
- A **tree** pin resumes its last page. If the tree is open on another device, use **Find tabs** to continue here.
- A **session** pin resumes the last tree and page you used in that session, even if you closed the tree. If that tree is open on another device, Canopy tries the next most recent tree you can open here.
- Point at a tree or session pin to preview its pages or trees, then click one to jump there. Click the active pin to see its fitted map. A tree pin shows just that tree, even inside a session. Pick a page on the map, or click the pin again or press **Esc** to return.

Inactive pinned trees and sessions fold into their tiles. Closing a tree leaves its pin in place. You can restart Canopy without reopening it. Right-click a pin to move it or choose **Unpin** to remove just the shortcut. Drag one pin onto another to reorder them.

Drag a standalone tree from the tab list onto a pinned session to move it there while you keep reading. Drop it on another open standalone tree’s pin to open a menu.

- **Group both in a pinned session** replaces the target pin with a folder. The tree you dragged keeps its own pin if it already had one.
- **Pin separately** appears only if the tree you dragged is unpinned. It adds a pin and keeps the trees independent.

**Cancel** is selected by default. Press **Esc** to cancel, or click **Undo** after a move. If every tree in a session has its own pin and the folder is hidden, right-click an open member’s pin and choose **Session options** to manage the session.

Canopy keeps this order on the current device in `favorites.json`. Existing site favorites keep their order, followed by any trees you had pinned. Sidebar pins leave your bookmarks, six new-page shortcuts and pinned pages in their own places.

### Organize tabs

- Hover over a tab to show **×** and **…**. Click **×** or middle-click the row to close it. Closing the last tab moves the tree to **History**. Press **Ctrl+Shift+T** to undo the last close.
- Double-click a page name or choose **Rename** from its **…** menu. Press **Enter** to save or **Esc** to cancel. Clear the name to use the original title.
- To rename, pin, mute, or close the whole tree, choose **Tree options**. To rename a session, choose **Rename session** on its own **…** menu.
- Drag a tree or branch to a row edge to reorder it. The line shows where it will go. Press **Esc** to cancel.
- Drag an indented branch onto another tree to move the branch and its descendants. The destination tree expands. To give an open branch its own tree, drop it on **New tree** at the bottom of the sidebar.
- Choose **Hide page** or drag a tab to **Hide** at the bottom of the sidebar. The open panes stay in place. Click **Undo** to reverse the last change. Click the number of hidden tabs below the list to restore one later.

To reverse a sidebar move, click **Undo** before you click the page or make another change. The notice lasts up to six seconds. Undo also works after you group trees or drop a branch on **New tree**. It returns the branch and its descendants to their original place in the tree and sidebar. **Ctrl+Shift+T** still reopens the last tab you closed.

Back up the entire profile and [update paired devices](../docs/guide.md#sync-across-devices) before you launch the new desktop version. Older builds cannot open a schema 24 database. Canopy imports existing session folders on first use. If sync is on, this can pause incoming tabs on older devices until you update them.

Renaming a session, moving trees between sessions or ungrouping them also updates your other devices when sync is on. Each device keeps its own sidebar order and folds in `sessions.json`. The profile’s `sidebar.json` keeps tree folds, linked tab order, page nicknames, and hidden or closed tabs.

### Open and switch tabs

Launching again brings the existing window forward. Each supplied URL opens in a standalone tab. Canopy shows the last one unless Sync, Settings or the password manager is open.

Canopy fills six shortcuts automatically. It counts the days you visited each bookmark over the past 30 days, breaking ties by the last visit day and then by when you saved it. With no visits, your newest bookmarks come first. Under **More bookmarks**, click **Newest** to switch to **A to Z**.

To keep a shortcut in place, click its pin. Drag a bookmark onto a shortcut to put it there, or choose **Arrange**, select a bookmark and click a position. Unpin it to let Canopy choose again. Pins and sort order stay on this device in `launcher.json`. They are separate from sidebar pins. Tabs show the page’s site icon when available. Bookmarks and site pins use the same local icons and show a letter when an icon is missing.

**Often visited** shows up to three pages you visited on at least two different days in the past month. Each row shows how often you came back. Click the bookmark icon to save the page or **×** to dismiss it. Canopy counts days in UTC.

Type a known site name such as `reddit` and press **Enter** to open its home page. An exact bookmark name takes priority over that home page in **New page** and **Quick Open**. If the name matches several domains, Canopy highlights a web search.

| Control | Action |
| --- | --- |
| **Ctrl+K** | Open **Quick Open** over the current page. Pick a shortcut, browse **All bookmarks** or type to search. A bookmark opens a standalone tab. An address opens a child of the current page. |
| Click a pane title | Open **Quick Open** with that page’s full address selected. |
| **Ctrl+L** | Edit the address or open a bookmark in the current tab. |
| **Ctrl+T** | Start a branch in the current tree. With no open tree, start a new one. |
| **Ctrl+N** or **+** above the tabs | Start an independent tree. |
| **Ctrl+Shift+N** | Open the private window or start another tree inside it. |
| Right-click **+**, then **New session** | Start a folder with a new page. |
| **Ctrl+Tab**, **Ctrl+E** | Cycle through tabs in sidebar order or open Map. |
| **Up**, **Down**, **Enter**, **Esc** | Select and open a search result or dismiss the palette. **Alt+Enter** opens a standalone tab. **Shift+Enter** searches Google. |
| **Ctrl+1** to **Ctrl+9**, **F6** | Switch trees by number, or focus the tree list and use the arrow keys and Enter. |
| **Ctrl+Shift+E** | Focus the active tree’s pages. Use Up, Down and Enter to open one. |
| **F2**, **Shift+F10** | Rename the selected row or open its menu. |
| **Shift+F6** | Focus the pins. Use **Left** and **Right** to choose, **Enter** to open, **Down** to preview a tree or session, and **Shift+F10** for the menu. **Alt+Left** and **Alt+Right** move the pin. |
| **Ctrl+D**, **Ctrl+Shift+K** | Toggle a bookmark or pin the page in its tree. |
| **Ctrl+W**, **Ctrl+Shift+W** | Dismiss the overlay or close the focused tab. Add Shift while reading to close the whole tree. |
| **Ctrl+Shift+L** or the key button | Fill the saved login for this site. If several accounts match, choose one. |
| **Ctrl+F**, **Enter**, **Shift+Enter** | Find text and move between matches. Use **F3** or **Ctrl+G** to continue searching. **Esc** closes Find. |
| **Ctrl++**, **Ctrl+−**, **Ctrl+0**, **Ctrl+wheel** | Zoom in, zoom out or reset. Canopy remembers the size for each scheme, host and port. |
| **Ctrl+M**, **Ctrl+Shift+M** | Mute or unmute the current page or its entire tree. |
| **Ctrl+J** | Check progress or cancel an active download. For files saved during this visit, choose a filename to open it or its details to open the folder. |
| **Ctrl+P** | Print the focused page. |
| **F12** or **Ctrl+Shift+I** | Open or close Developer tools for the focused web page. |
| **Ctrl+,** or the sliders below the tabs | Open Settings and privacy. |
| **Ctrl+Shift+S** or **…** then **Sync** | Create or enter a sync code, sign in with email, or manage devices. |
| **Ctrl+H**, **Ctrl+Shift+T** | Find closed trees or undo the most recent close. |
| **Alt+Right**, **Alt+Left** in History | Expand or collapse the selected tree. Use Up and Down to select a page, then Enter to reopen it. |
| **Shift+Delete** in History | Delete the selected page, branch or tree. Release Shift between deletions. |
| **Alt+Left**, **Alt+Right**, **Ctrl+Q** | Go Back, go Forward or quit. |
| **Ctrl+R** or **F5** | Reload the focused page. |
| **Ctrl+Shift+R**, **Ctrl+F5** or **Shift+F5** | Reload the focused page without using the cache. |

In **History**, search by page title or URL, or click the arrow beside a closed tree to see its pages. **Delete page** removes just that visit. **Delete branch** also removes every page opened from it. **Delete tree** removes the entire tree. **Undo** restores the last deletion until you leave History or delete something else. Bookmarks and downloaded files stay in place.

Search your tabs to edit a tree note or to continue a tree from another device. Search can open existing saved text offline. **Open source** returns to the original visit. **Esc** dismisses the active screen, stops a pending load or restores maximized panes. Otherwise, while reading, **Esc** goes to the website.

**Sync** works with Android. Enter the server URL or check the preset. Choose **Create a new sync code** on your first device. Save the code and server address outside Canopy before starting sync. On another device, enter both and choose **Connect this device**. Existing email accounts can use **Sign in with email**. See [setup and recovery](../docs/guide.md#sync-across-devices).

To add an Android device, choose **Pair with QR code** and enter your saved code. Scan the QR in Canopy on the other device. Choose **Hide QR code** when done. If the code or QR was exposed, choose **Replace sync code** and save the new code before confirming. Other devices will need it to reconnect.

On a copied profile, check the server and enter the original sync code or account password. The choice applies to every open tree, including any you opened in GPUI before signing in. Choose to move them here or leave them on the previous device. The original browser stays signed in. It shows transferred trees under Elsewhere after sync. Canopy skips trees that another device has closed or moved. Use **Continue here** on a remote tree to move it individually.

### Inspect a web page

In a regular Linux window, click the page or reference pane you want to inspect. Press **F12** or **Ctrl+Shift+I**, or choose **Developer tools** from the page’s **…** menu. To select a specific element, right-click it and choose **Inspect element**.

The panel shows the site's origin and the page title. Split, floating, and detached pages also have a pane label. Use **Elements** to explore the DOM. Type JavaScript into **Console** to run it in that page. Only run code you trust.

The panel takes keyboard and pointer input for the window. To interact with the page again, click the panel's close button or press **F12**, **Ctrl+Shift+I**, or **Ctrl+W**.

Use **Ctrl+Tab** to switch tabs or **Ctrl+Alt+Left** and **Ctrl+Alt+Right** to switch panes. These shortcuts close the panel. Inspection also ends when the window loses focus, the page reloads, or a new document loads. The panel can stay open when the page changes its URL without loading a new document, as with `history.pushState()`.

Canopy runs Chromium's built-in DevTools inside the CEF helper's sandbox. It opens no debugging port. You can inspect one page at a time per profile. Private windows, site popups, fullscreen pages, and Canopy's own screens are excluded.

The panel supports typing, left clicks, dragging, and vertical scrolling. It cannot share the system clipboard or compose text with an input method editor. Secondary windows, native menus, and native popovers are unavailable. Software frames use one pixel per logical pixel, up to the pixel count of a 3840 × 2160 image. If the panel fails to open or closes after a resize, try a smaller window.

### Arrange pages

**Page windows** is on by default. Each pane has its own title, site, and navigation controls. **Back** and **Forward** stay in place. A dim arrow means the pane has no history in that direction. Click the title to edit that address. Drag the title to move the page. Click **…** for more actions, such as **Move page…** to choose a destination. Canopy respects an earlier choice to turn Page windows off in **Settings**.

**Find a page on the map**

Choose **Map** in the sidebar or press **Ctrl+E** in either window. For a grouped tab, Map shows the whole session. Closed members stay on Map while any member is open. Hover over the site name on a card to see the full title and address. Click the magnifier or type part of a title or address to search. **Tab** and the arrow keys move between matches. **Enter** opens the selected page. **Esc** clears a search, then returns to the pane you were reading. The other window stays usable.

Choose **Fit** or press **0** to see how the branches connect. The button then says **Pages**, which returns to the original zoom. The map stays fitted as you resize the window until you pan, zoom or choose **Pages**. On dense maps, Canopy labels major forks where there’s room. Click a label to open that page, or hover over a small card to read its title. Drag the background to pan or use the wheel to zoom.

**Drag a link**

Drop a web link on a green edge to open it on that side immediately, even when the site accepts links. Elsewhere in the pane, the site handles a link it accepts. If it refuses the link, choose **Left**, **Right**, **Float** or **Window**. Click a choice or use the arrow keys and **Enter**. Press **Esc** to cancel. The new page belongs to the branch you dragged from.

**Keep a reference in view**

- Choose **Float in Canopy** from the page’s **…** menu. You can also right-click a link or another page in the sidebar and choose **Float in Canopy**.
- In the placement menu, use the arrow keys or **Tab** to choose a destination. Press **Enter** to move the page or **Esc** to cancel.
- Drag the title to move the page. Drag any edge or corner to resize it. Press **Esc** during a drag to undo it. Moving to an edge leaves the page floating.
- Click the chevron to collapse the page to its title. Click the four corners that replace it to restore the page. **Ctrl+Alt+M** toggles collapse.
- Switch trees or press **Ctrl+E** to open the map. You can still scroll and type in the floating page. Its tree stays where you left it.
- Choose **Dock** to return the page to its tree. If two pages already share the space, the reference becomes a third pane. **Ctrl+Alt+F** switches between floating and docked views.
- Click **×** to dismiss the reference. The page stays in its tree. If the reference was your only page, it fills the reading area again.

**Work side by side**

- Drag a page from the sidebar to the left or right side of the reading area. The green outline shows where it will open. Drop on **Float** to keep it above the other pages. Press **Esc** to cancel.
- Click the split button at the right of the page header or press **Ctrl+Alt+S**. Type a search or address in the new pane, choose a bookmark, or select another page in the same tree from the sidebar. The first page stays visible. You can also right-click a link and choose **Open beside**.
- With two pages open, press **Ctrl+Alt+S** again or choose **Add pane** from a pane’s **…** menu. Select a third page in the sidebar or on the map. Use the arrow keys or **Tab** to skip pages marked **Already open**, then press **Enter**. To open a new address, choose **Enter address**. If the tree has only two pages, the address field opens directly. On a narrow window, the second and third pages share the right column. Choose **Float** on the third pane to move it above the other two.
- Drag the divider to adjust the split. Double-click it to give both sides the same width.
- Choose **Maximize pane** from a pane’s **…** menu or press **Ctrl+Alt+Enter** to fill the reading area. The other pages stay open. Choose **Restore panes** or press **Esc** to return to the same split. Press **Ctrl+Alt+Shift+S** to keep only the focused page in view. The other pages stay in the tree.
- Click a page to focus it. The sidebar and map show which side each page is on. The green line under a pane’s title marks the page that receives **Back**, **Forward**, **Reload** and **Ctrl+L**. Use **Ctrl+Alt+Left** and **Ctrl+Alt+Right** to switch sides, or choose **Focus next pane** in the pane menu. The cycle button stays visible while maximized. Scrolling leaves keyboard focus where it was.
- Choose another page in the same tree from the sidebar, map or search. It opens in the focused pane. If the page is already visible, Canopy focuses its pane.
- On the map, drag a card to **Left**, **Right**, or **Float**, or choose a destination for the selected page. Drop a visible page on the opposite side to swap the two pages.
- After closing a tree, press **Ctrl+Shift+T** to restore its position and available panes. Opening the tree from **History** starts a fresh layout.

**Use another screen**

Choose **Move page…** from the page’s **…** menu, then **Window**, or press **Ctrl+Alt+P**. You can keep the separate window open while you switch sessions. Choose **Dock** or press **Ctrl+Alt+P** again to return the page to its tree. While that session is open, you can also drag its title back to **Dock left** or **Dock right** in the main window. To add a third pane, dock the separate window first.

Canopy keeps one reference at a time. If another session has a third pane, choose **Show reference** to return to it or **Dismiss reference** to free the pane. The page stays in its tree. Canopy saves each session’s split and divider position on this device. A docked third page reopens with its session. Canopy remembers which pane had focus. Floating references stay open until you dismiss them or quit Canopy. Separate windows reopen as part of the split. Turn off **Page windows** to clear all splits.

### Everyday browsing

Right-click a web link to open a new tab or a new session, read it later, bookmark it, copy its address or download it. With **Page windows** on, you can also open it beside the current page, float it or open a separate window. Choose **Share link…** to scan a QR code, copy the address or start an email draft. Canopy generates the code on your device.

Use **Shift+right-click** to open the page menu when a website hides it. **Shift+F10** opens the menu for the focused page or session. Type the first letter of an action to select it. Right-click a page in the sidebar for mute controls and its downloads. Links that request a new tab open in the background. A sign-in popup that you open can talk to its opener. **Ctrl+V** pastes text into it and **Ctrl+W** closes it. Canopy allows one popup at a time.

Downloads go to the desktop’s Downloads directory. Chromium writes into a private temporary directory. Canopy copies completed files to Downloads and adds a number if a name is taken. Large files need space for both copies.

A page playing sound stays live when you open another session or branch. Click the violet **Playing** button to return to the most recently viewed background player. If several pages are playing, the button shows how many. A speaker marks each audible page and session. Closing a session stops its players. Silent background players can resume between tracks. Under memory pressure, Canopy can release silent pages and dismiss their notifications. Active calls and location watches stay live.

Canopy plays sound through `pacat` on a PulseAudio or PipeWire Pulse server. If the command is missing, it uses `pw-cat` with native PipeWire. The comparison previews remain muted.

### Print pages

Press **Ctrl+P** while a web page has keyboard focus, including in a split pane, separate window or popup. A website’s Print button opens the same system dialog. Choose a destination, paper and pages. Canopy can print selected text if the dialog offers **Selection**. The current GTK and KDE portal dialogs omit that option. Canopy does not support a custom **Scale**. If you choose one, it tells you that the settings are not supported and sends nothing.

A site can request one dialog within five seconds of a click or key press on that page. A receipt popup opened from the main window can use that click on its initial page. Redirects do not inherit the click. Canopy dismisses a pending dialog if the page navigates, closes or moves to another window, or if you open a browser overlay. A receipt that closes itself can finish sending an approved PDF.

**Cancel** closes the dialog quietly. After five minutes without a response, Canopy closes the dialog and tells you that nothing was sent. Some systems give the same response for **Escape** and a dialog error. In that case Canopy says **Nothing was sent to the printer.** If you see **Print not confirmed**, check the printer before trying again. Canopy never retries automatically.

Page ranges use the printed layout. Canopy prints each matching page once in document order. If no pages match, it tells you and sends nothing. Choosing a range requires Bubblewrap, Python 3 and the Poppler tools `pdfinfo`, `pdftocairo` and `pdfunite` in `/usr/bin`. Canopy draws the selected pages into a new PDF. Range printing does not support interactive links or attachments.

Printing needs `xdg-desktop-portal` and a backend with print support. Canopy interprets margins using GTK’s paper orientation rules. KDE margins are unverified. On Wayland the compositor must support exporting the parent window via xdg-foreign. Canopy gives the print service the title “Canopy page” instead of the page title or address. The service can choose its own name for the job.

### Settings and privacy

Open **Settings and privacy** with **Ctrl+,**. Use **Tab** to move between rows and the arrow keys to change a choice. **Esc** returns to the previous screen.

* **Site permissions** lists saved choices. Revoke a choice to stop access and ask again. Clear **Remember** on a prompt to limit access to the current page. Use **Ctrl+V** to paste from the desktop clipboard.
* **Appearance** controls the color scheme of the window and tells websites whether you prefer dark or light. Choose **System** to follow the desktop.
* The theme button beside **System** opens the color editor. Choose Canopy (near-black with green, the default), Glacier, Maple, Orchid, or Graphite. Use **Preview** to try either appearance without changing what websites see. Choose **Apply** to keep a preset or press **Esc** to cancel.
* To make a theme, enter six hex digits for **Canvas** and **Accent** or drag the RGB sliders. Canopy adjusts the display colors for contrast and keeps the values you entered. It derives light colors from dark ones until you edit the light preview. Choose **Use automatic light** to remove that override.
* **Save custom** replaces the profile's one custom theme. Switching to a preset keeps it available under **Custom**. **Reset** discards edits to the selected theme. Use **Copy JSON** and **Paste JSON** to share colors or keep extra themes.
* **Remember pages** saves text from pages you read. Press **Ctrl+K** and search for a phrase to open the saved text offline. Canopy skips form fields, editable areas, and pages with a visible password field. Turn this off to stop saving new text. Existing text stays searchable.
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

### Share a screen or window

On Linux, use the site's share button. Check the site name in Canopy, select **Choose what to share…**, then choose one screen or window in the system picker. Canopy asks every time. **Don’t share** dismisses the first prompt. While the picker is open, use **Cancel** or press **Esc**. If the page asks for fullscreen while you decide, Canopy ends it and keeps its prompt or **Cancel** button visible.

The sharing indicator names the site. Select **Stop sharing** in the main window, a detached page window or fullscreen, even after switching trees. Clones made with the display track’s `clone()` or the returned stream’s `clone()` keep playing when the original track stops. **Stop sharing** ends those clones too. Sharing also ends on reload, navigation to another document, page close, helper loss or desktop revocation.

* **Access** requires a focused, visible top-level page over HTTPS or loopback, a recent click or key press and permission under the site's display capture policy. Canopy refuses requests from private windows, embedded frames and popups. For a floating reference or third pane, open the page in one of the two main panes before sharing. Only one page can share at a time in a profile.
* **Video** defaults to 15 fps and supports up to 1920×1080 at 30 fps. Canopy fits the size reported by the picker into the requested bounds and drops old frames if the page falls behind. A scaled display can report a smaller logical size. The video uses square pixels and a fixed frame size, so resizing a shared window can stretch the picture. If the picker omits the size, the reader adds borders as needed to preserve the source proportions.
* **Audio** stays off even if requested. The camera and microphone have separate permissions and stop controls.
* **Constraints** can include preferred and maximum dimensions and frame rates. Canopy rounds down to a multiple of eight pixels wide and two pixels high. It rejects maxima below 16×4 or 1 fps, and rejects `min`, `exact` and `advanced` video constraints. A positive `aspectRatio.max` is checked after selection. If the rounded video is wider than that ratio allows, the request fails with `OverconstrainedError`.

Sharing needs PipeWire, a session manager such as WirePlumber and a ScreenCast backend for `xdg-desktop-portal`. The backend must identify the source as a screen or window. Canopy uses `gst-launch-1.0`, the GStreamer base plugins and a PipeWire plugin with `keepalive-time` and serial targeting. Only the reader gets the portal's PipeWire connection. The browser helper receives video frames through a read-only buffer.

An unanswered picker closes after five minutes. A connected, still source can send a frame each second. If no complete frame arrives or the page leaves a frame unacknowledged for ten seconds, the share ends. Start a new request to try again.

### Clear browsing data

Open **Settings and privacy → Browsing data → Clear browsing data…**. Choose **This site** or **All sites**. Choose cookies, cache, site storage, or any combination. **Clear…** shows what you selected. Choose **Clear data** to confirm or **Cancel** to go back.

Clearing cookies can sign you out of sites that share a domain. Site storage includes offline data and service workers. Your trees, history, saved text, passwords, and bookmarks stay. Open sites can store new data.

### Fill forms

Open **Settings and privacy → Forms → Manage forms** to add, edit, or delete a contact. You can save several contacts. Leave any details you do not want to share blank.

Click a field or start typing. Click a suggestion, or use the arrow keys and press **Enter**. Press **Esc** to dismiss the list.

* A **Form history** suggestion fills one field. Canopy remembers values you type and submit. Suggestions match the field and the site's exact scheme, host, and port.
* **Fill** followed by a contact name fills the selected field and other matching, empty fields in the same section. Check the list of fields before you choose a contact. The site can read the values as soon as Canopy fills them.

Canopy checks visible text inputs on the active HTTPS page or localhost. It skips embedded frames, login forms, and fields it recognizes as sensitive, such as payment details and verification codes. It also skips fields with `autocomplete="off"`.

Canopy stores form history and contacts in `forms.json` in your local profile. The file is unencrypted and stays out of sync. Turn off **Remember form history** to stop saving and suggesting entries. Use **Clear form history…** to remove existing entries across all sites. Contacts remain available until you delete them.

### Website sign-ins

#### Passkeys

Choose the site's passkey button. Check the site address and the passkey domain in Canopy. Connect one USB FIDO2 security key. Choose **Create passkey** or **Sign in**, then verify on the key. Canopy starts looking for the key only after you approve. Press **Esc** or choose **Cancel** to return to the page. If the provider or key is unavailable, Canopy shows a message and leaves the site's password form available.

Canopy runs [Yubico python-fido2](https://github.com/Yubico/python-fido2) outside CEF using `/usr/bin/python3 -I`. The system Python environment needs python-fido2 and cryptography. The reference client version is 2.3.0. The key must support resident credentials and have built-in verification configured, such as an enrolled fingerprint. Canopy requires user presence and verification. It cannot use PIN-only keys, store the private key or sync passkeys. The same key works across regular profiles.

* Start the request with a click or key press in the active top-level HTTPS page or on localhost. Canopy declines passkey requests while screen sharing is pending or active. Private windows, popups, embedded frames, conditional autofill and requests that mix credential types cannot use this provider.
* Registration supports ES256 and discoverable credentials. Canopy reports `credProps` when requested. It ignores unsupported optional extensions and rejects requirements such as enforced credential protection or required large-blob storage. Direct and indirect attestation requests receive `none`, with no identifying statement or device model. Sites that require attestation can reject registration.
* Sign-in requires a single matching account. Canopy cannot choose among several connected keys or multiple returned accounts.
* Pages receive JavaScript credentials with binary response fields, WebAuthn prototypes and JSON serialization. Operations that require a native credential's internal state can reject them. Chromium's native passkey dialog stays blocked because it cannot appear in a windowless browser.
* Switching away, closing the page or aborting ends the request. The key can retain a credential if it finished creating it before cancellation reached the device. Provider failure and user cancellation both return `NotAllowedError` to the site.

#### Passwords and site data

Quit GTK before opening the same profile in GPUI. **Manage passwords** opens the existing vault with its original keyring identity. Unlock the system keyring if prompted. Canopy imports two kinds of WebKit data from the selected directory, including when you use `--data-dir`.

* **Cookies** come from `profile/cookies`. Chromium imports unexpired persistent cookies offline and keeps existing cookies with the same domain, path and name.
* **Local storage** comes from WebKit’s `profile/localstorage` databases. An offline Chromium helper restores missing keys for each HTTP or HTTPS origin before opening pages. Existing values win.

Canopy records each completed import beside `web`. Cookies and local storage have separate completion markers. If an import fails, Canopy retries it on the next launch. Signing out or clearing `web` won’t repeat completed imports. Some sites may still require sign-in because of expired sessions, device checks, rejected cookies or data in IndexedDB or memory.

Canopy keeps cookies, including session cookies, and site storage across restarts. A forced quit can lose recent changes. Websites can still expire a session or require another sign-in. Cookies stay on this device. Sign out on the website to end its session. Signing out of Canopy Sync leaves the websites signed in.

When the site stops asking for a password, choose **Save**, **Not now** or **Never for this site**. If the password changed, choose **Update**. The encrypted vault uses the system keyring and syncs with your Canopy account.

In the active tab, click a sign-in password field to see saved accounts. In a sign-in popup, use the key button or **Ctrl+Shift+L**. Click an account or use the arrow keys and **Enter** to fill it. **Escape** dismisses the list. You can also click the key button or press **Ctrl+Shift+L** on either step of a two-step login. Canopy waits for you to submit the form. It matches the exact scheme, host and port of the main page. It skips embedded frames and insecure sites, except local addresses such as localhost and loopback.

Canopy lists executable `canopy-login-NAME` helpers next to the browser or on `PATH`. Only choose helpers you trust. The selected helper receives the page address for lookups and the credentials you agree to save. If it is locked, use **Ctrl+Shift+L** to unlock it, then use the shortcut again to fill. The unlock state lasts until you quit or switch providers. If the selected helper is missing, offers stay off. See the [Bitwarden setup](../docs/guide.md#bitwarden-reference-helper).

**Manage passwords** always edits the Canopy vault. Search by site or username, add or edit logins, and manage sites where Canopy should never save a password. You have ten seconds to undo a deletion. Revealed passwords hide after 30 seconds. Canopy also clears a copied password after 30 seconds if it still owns the clipboard entry.

**Import CSV** previews the changes and lets you skip or replace conflicting logins. **Export CSV** asks for confirmation before writing the file. The file is readable only by its owner, but **the passwords are in plain text**. Delete it after use.

### Import from another browser

In **Settings** (`Ctrl+,`), choose a local Chrome, Chromium, Brave or Firefox profile. Canopy copies history and bookmarks into your active profile. Chromium-based imports also copy cookies and saved passwords. Unlock your system keyring if prompted. Repeating an import refreshes that source's history and adds missing bookmarks.

You can also run these commands from a terminal. Omit the profile path to use the first profile Canopy finds for that browser.

```sh
canopy --import-chrome [PROFILE]
canopy --import-chromium [PROFILE]
canopy --import-brave [PROFILE]
canopy --import-firefox [PROFILE]
canopy --import-bookmarks bookmarks.html
canopy --export-bookmarks canopy-bookmarks.html
```

### Use canopy session

With Canopy running, use `canopy session` to list open trees, waiting pages and trees saved for later. Add `--json` for IDs or `--text` for visible page text. If you started Canopy with `--data-dir DIR`, use the same option for the command.

```sh
canopy session --json
canopy session search WORDS...
canopy session read PAGE
canopy session tree PAGE
```

Local programs running as you can read page text, including private messages. The [commands that change trees](../docs/guide.md#let-agents-open-pages-and-name-trees) require **Settings → Let agents change trees**. This setting starts off in each profile. Commands leave the current page selected. Each tree in the output has its own ID, even when you group several trees into one sidebar session. GPUI waits for you to select queued pages before loading them. `read` uses live text when available and falls back to existing saved text.

### Profile

Click the initial at the bottom of the sidebar or press **Ctrl+Shift+P**. While the sidebar is hidden, the initial is in the page header. Choose a name to switch, or choose **Add profile** to start with an empty browser. Use **Rename** to give your existing **Personal** profile a different name. You can also use the arrow keys to select a profile, **F2** to rename it and **Enter** to open it.

Turn on **Ask at startup** to choose a profile before Canopy opens any page. Links sent to the startup picker wait for your choice. With this setting off, Canopy opens the last profile you used.

Each profile keeps its own tabs, history, bookmarks, website data, password vault, preferences and Sync setup. Save unfinished forms and let active downloads finish before switching. Canopy reloads the page when you return. If the previous profile is still saving, try again in a moment.

Anyone using the same Linux account can switch profiles. Files saved to Downloads remain accessible outside Canopy.

The original profile keeps its files in place. Each additional profile has a directory under `profiles/`. The local `profiles.json` in the original directory records names, colors, the last choice and the startup setting. An explicit `--data-dir` has its own profile list.

#### How Canopy finds the original profile

On Linux the data home is `$XDG_DATA_HOME`, normally `~/.local/share`. Canopy opens profiles in place. The directory determines which vault and Sync installation own the forest.

| What exists on first launch | What opens by default |
| --- | --- |
| A profile in `canopy/`, including when both profiles exist | The standard Canopy profile |
| Only the earlier GPUI profile in `canopy-gpui/` | That existing profile, including its Chromium data |
| Neither | A new `canopy/forest.sqlite3` |

If only the earlier GPUI profile exists on the first default launch, Canopy creates an empty `gpui-default-profile` marker in that directory after opening its database. This keeps it selected if you launch GTK later. If the marker remains but the database disappears, startup reports the missing forest. To switch the default back to an existing standard profile, quit Canopy and remove just that marker.

The two profiles stay separate. To open the earlier GPUI profile when both exist, run `cargo run --locked -- --data-dir "${XDG_DATA_HOME:-$HOME/.local/share}/canopy-gpui"`. An explicit directory always wins for that launch and leaves the marker alone. Within the selected directory Canopy opens `forest.sqlite3` first, then an existing `gpui.sqlite3`, otherwise it creates `forest.sqlite3`. It never merges histories or imports credentials from another directory.

Only one browser process can use a profile at a time. A detached page shares that process and profile. Chromium keeps its data in a private `web` directory under the same profile. The helper can reach the host network. It has no mount for Canopy’s login vault or tree database. The separate comparison modes still use disposable profiles.

Treat the contents of `web` as sensitive. The Chromium sandbox has no access to the system keyring. Anyone who can read the profile may be able to reuse its cookies. Use [Clear browsing data](#clear-browsing-data) to remove local website sessions and site storage.

When you switch sessions or open another tab from Canopy, the page stays live. You can return to an unfinished form without reloading the page. A site can keep running scripts while its page is hidden.

If Chromium stops, Canopy tries to restore the current page in the same window. It reloads only a confirmed GET. Press **Ctrl+R** if a form was submitted, a navigation was in progress or the page failed again. A renderer crash can leave drafts in other pages intact. Losing the whole helper loses unsaved page state. Canopy restarts that helper automatically once per window and uses software rendering for the replacement.

After two idle minutes, Canopy freezes hidden pages. Their timers pause and their drafts stay in memory. Selecting a page or showing it in another pane resumes it. Pages with audio, downloads, capture, location watches or notification permission stay awake. After playback stops, Canopy waits 30 seconds before counting idle time so the next track can start. Set `CANOPY_FREEZE_AFTER_SECS` to change the delay.

Under memory pressure, Canopy releases hidden pages. Closing a session or tab also releases its pages. After a release or restart, Canopy loads the saved address and tries to restore your scroll position. Canopy does not save drafts to restore them later.

After you follow a link, Back and Forward can return to the original Chromium entry. Use the toolbar, **Alt+Left**, **Alt+Right** or the mouse side buttons. If Chromium kept the document, you get its draft and scroll position back. If it did not, the page may load again. A new link after Back replaces the forward entries in Chromium. You can still open the other branch from **Map**.

A click that adds a new address through JavaScript can create a child visit. Section links stay on the same visit. Back prefers an earlier visit in the open tree, then the parent, then an earlier section. Text input is basic.

Canopy asks before returning to a live form result. **Escape** cancels. If the result has left the cache, Canopy opens the saved address by GET. The website may show a different page.

### Enable a trusted local extension on Linux

The CEF desktop can run one unpacked Manifest V3 content extension per regular profile. It starts disabled. Private windows, imports and other profiles skip your selection. Canopy keeps its built-in extension for **Clear browsing data**.

**Review the code before you approve it.** A script can read passwords and form entries, change pages, act as you and send data elsewhere. The match list controls which top-level pages receive the code. It does not restrict where the code can send data. Styles can hide controls or load remote resources.

Use the checkout that runs your browser. Both the command and the CEF helper need Python 3.9 or later at `/usr/bin/python3` for local extensions. If the executable is missing at launch, Canopy skips the local extension.

Open the profile in Canopy once, then quit. Find the [profile directory](#profile) that contains the database and the private `web` directory. You must own both directories. Other users must have no write access to the profile and no access to `web`.

Give `--profile` an absolute path. The extension source path can be relative or absolute. Neither path may contain symbolic links or `..`. Keep the profile and the extension source outside any Canopy profile's `web` directory.

This example underlines links on HTTPS pages at `example.org`. Replace the profile path if you use another profile.

```sh
profile="${XDG_DATA_HOME:-$HOME/.local/share}/canopy"
source_dir=$(mktemp -d)
cat > "$source_dir/manifest.json" <<'JSON'
{
  "manifest_version": 3,
  "name": "Underline links",
  "version": "1",
  "content_scripts": [
    {"matches": ["https://example.org/*"], "css": ["links.css"]}
  ]
}
JSON
echo 'a { text-decoration: underline !important; }' > "$source_dir/links.css"
desktop/extension --profile "$profile" enable "$source_dir"
```

Check the profile, name, version, files and site list. Type `enable` to replace any previous approval. Press Enter to cancel. Restart Canopy and open a matching page. To inspect the selection for the next launch, run `desktop/extension --profile "$profile" status`.

Canopy saves the approved manifest and code in `local-extension.json` beside the profile database. The helper checks the snapshot against its checksum and profile path, then copies the declared files into a read-only sandbox directory. It ignores missing or invalid snapshots. A checksum cannot protect you from another program running as you. Editing or deleting the source leaves the snapshot unchanged. Run `enable` again to approve changes or a moved profile.

To remove the snapshot, run `desktop/extension --profile "$profile" disable`. Quit and restart Canopy to stop a running copy. This keeps the original files and any changes the extension made to sites.

#### Supported manifests

* Use only the four top-level fields in the example. Give the extension a short ASCII name and a numeric Chrome version. Use one `content_scripts` entry.
* List 1 to 16 distinct HTTP or HTTPS matches. Use an exact lowercase ASCII hostname or dotted IPv4 address and `/*`. Each match covers all paths and ports. Wildcard hosts, internationalized names and explicit ports are unsupported.
* Specify one `js` file, one `css` file or both. Put them beside `manifest.json`. The optional `run_at` accepts `document_start`, `document_end` or `document_idle`.
* Use a filename like `page.js` or `links.css`. Before the `.js` or `.css` suffix, use 1 to 64 ASCII letters, digits, underscores or hyphens. Start with a letter or digit.
* Use non-empty UTF-8 regular files without symbolic or hard links. The manifest limit is 64 KiB. Each script or style can be up to 1 MiB.
* Canopy rejects other fields, including extra permissions, background workers, toolbar actions and injection into subframes. It does not install Web Store extensions, fetch updates or check script logic.

## GPU page rendering on Linux

Canopy can keep page pixels on the GPU between Chromium and GPUI. This works with an X11 or Wayland window. The CEF helper needs a separate Wayland connection to produce textures. Canopy starts a private headless Weston for that connection and keeps your desktop socket outside the sandbox.

On Arch Linux, run `desktop/linux/prepare-weston` once to enable this path for the checkout. It downloads the Weston package listed in the local pacman database, checks its SHA-256 digest and unpacks it under `desktop/target/weston`. It changes no system packages. On other distributions, install Weston with its headless GL backend and run `CANOPY_GPU=1 cargo run --locked`. The tested configuration uses Weston 15 and the NVIDIA 620.85.02 driver.

A prepared checkout uses GPU frames on the next launch. Set `CANOPY_GPU=0` to use software frames. A missing compositor or failed EGL setup selects software paint. If the GPUI adapter cannot import an image, the helper reads the pixels back for the CPU path. If the descriptor socket closes during browsing, the helper switches to CPU readback and keeps the page open. Popups use software paint.

Pages and popups use the display scale of their window. Pointer coordinates stay in logical pixels. Canopy reduces the effective scale if a frame would exceed 7680×4320 physical pixels. Run `desktop/check-hidpi --gpu 2` or `desktop/check-hidpi --software 1.5` to check pixel detail and clicks in a page, a popup and a detached window.

On Wayland, GPU pages follow the refresh rate of their window's display up to 240 fps. A detached page follows its own display. Canopy requests 60 fps on X11 and when the display rate is unknown. Software paint, GPU readback and popups stay at or below 60 fps.

With the desktop verification dependencies installed, run `desktop/check-rendering --gpu` and `desktop/check-rendering --software`. Each uses an isolated profile to check page colors, scrolling under a menu, wheel input, a Chromium popup and shutdown. The GPU check fails if the browser silently switches to readback. `desktop/check-rendering --readback` hides the Vulkan drivers from GPUI and checks the fallback with OpenGL.

To measure scrolling, prepare Weston 15 as above and run `cargo build --release --locked --bin canopy`, then `desktop/check-pacing --hz 144 --trace /tmp/canopy-pacing.json`. The check builds a small Weston module with a C compiler and the Pixman, Wayland server and GLES development files. It samples a colored strip on a local article in a private compositor. It counts distinct scroll positions and repeated images, reports the gaps between movements, and checks that Canopy saved the final position. Use `--hz 60` to compare at a lower refresh rate.

## Verify on Linux

Run `desktop/check-continuity` to seed a private GTK forest and open it twice through the default Cargo command. It compares visit IDs, parents, URLs, the current page and the window title. Install the GTK build dependencies listed in the [development guide](../docs/development.md) for this check.

Run `desktop/check-launcher` to check suggestions across days, saving and dismissing pages, arranging shortcuts, and opening them with **Ctrl+K** after a restart.

Run `desktop/check-presentation` with Python Xlib to check for blank frames across five links and ten session switches. Run `desktop/check-favorites` with Pillow and `jq` to check site pins, returning from an off-site link and bookmark shortcuts. Run `desktop/check-pins` with `jq` to check pin order, previews, grouping, undo, maps and restart. Run `desktop/check-site-icons` to check a cross-origin icon in the sidebar and New session before and after restart.

Run `desktop/check-native-history` to check link navigation, JavaScript history, drafts, visit IDs, redirects, form returns, cancellation and reload in a private window.

Run `desktop/check-hard-refresh` to compare normal and hard reloads with a cacheable script. It also checks scroll position, visit identity, pane focus, form submissions and the leave prompt.

Run `desktop/check-devtools` with Pillow and the desktop verifier prerequisites to check element selection, Console input, draft retention, tab switching, floating and detached pages, and private window isolation on local fixtures.

Run `desktop/check-web-drag` with GTK 3 and PyGObject for card and link drags, cancellation, uploads, and image import on the sidebar and unhandled pages. Use `desktop/check-web-drag --state` with the local CEF SDK to check delayed target feedback without a browser.

Run `desktop/check-page-drag` for sidebar drops, cancellation, title drags, and the **Move page…** menu. Run `desktop/check-pane-resize` for live page widths, click coordinates and sidebar drops after a resize. Run `desktop/check-panes` for two live drafts, map placement, docking and tree switching. Run `desktop/check-independent-panes` for concurrent redirects, cancellation, history and automatic navigation. Run `desktop/check-pane-links` for Settings and link placement.

Run `desktop/check-link-placement` to try all four link drop choices, cancel a drop and check the link menu, clipboard, bookmarks and email draft. Install `zbarimg` to also decode the QR code from the screenshot.

With `jq` installed, run `desktop/check-session-tabs` to check navigation, background tabs, the launcher, folding, ungrouping and restart. It also checks that Undo restores moved and detached branches and that Ctrl+Shift+T reopens the last closed tab. Run `desktop/check-waiting-window` to check background loading and the window of waiting pages. Run `desktop/check-sessions` to check renaming, reordering tabs, grouping independent trees, hiding tabs, and restoring them after a restart in a private profile. Run `desktop/check-workspace` for the third pane, map, keyboard focus, and Undo. Run `desktop/check-window-map` for input in the uncovered window.

Run `desktop/check-pane-restore` to verify page order, focus, widths and request counts across restarts. It also checks that quitting while a third page is still reopening preserves that pane and its focus.

Run `desktop/check-pane-navigation` to check menu and picker keys, stacked drops, pane navigation, pending loads and branch closure. Run `desktop/check-add-pane` to open a third page from the map or a new address. Run `desktop/check-floating-page` to check a live draft above the map and across tree switches, resizing, collapse, docking, and a third pane. Run `desktop/check-reference-window` to type into a separate window while another tree is selected.

Run `desktop/check-page-window` to expand and dismiss panes, drag a pop-out back to either side and check that both pages stay live. Run `desktop/check-fullscreen` to check HTML fullscreen over split panes, a floating page, and a detached window, with Escape and in-page exit.

Run `desktop/check-recovery` to check renderer loss, helper loss and malformed output in a private profile. Run `desktop/check-freeze` to check two freeze and resume cycles with an unsaved draft. Run `desktop/check-retention` to check drafts, scripts, scroll position, and request counts across switches, cancellation, reload, restart, and memory pressure.

Run `desktop/check-background-audio` to test switching trees, returning to a live player, cancelling navigation, downloading an attachment, mixing two players, recovering from a failed audio output, resuming a playlist after a silent gap, muting one tree and closing both. The check measures non-silent samples for each player.

Run `desktop/check-capture` to test device grants and shutdown with FFmpeg test sources. Run `desktop/check-capture-devices` for input selection and format negotiation. Run `desktop/check-desktop` to test notifications and location on a private D-Bus session. It requires Python's D-Bus and GLib bindings. Run `desktop/check-worker` for service worker delivery and stale replies. These tests use private profiles and require no physical devices or location provider.

Run `desktop/check-input` to check French dead keys, held keys, shortcuts and plain-text clipboard operations in a page, a popup and a reference pane. Run `desktop/check-ime` with Fcitx 5, its Unicode and Classic UI addons, and Python Xlib to check candidate placement and insertion. The helper sends selected text to the desktop for Copy and Cut. A secure page can also copy plain text with `document.execCommand("copy")` during a direct click in the focused page, or with `navigator.clipboard` within five seconds of a click or key press. Images and other formats stay inside the page. Run `desktop/check-copy` to check `navigator.clipboard`. This does not grant clipboard read access. For games and other sites that use `KeyboardEvent.code`, Canopy infers key positions from the active XKB layout. GPUI does not expose physical scan codes, so custom remaps, keypad keys and right-side modifiers can be ambiguous. Unknown layouts fall back to US positions.

Run `desktop/check-clicks` to check right and middle drags, simultaneous buttons, release outside the page and on focus changes, and single, double and triple clicks in pages and popups.

Run `desktop/check-downloads` to cancel one of two active downloads with the same name and check the saved files and visit history.

Run `desktop/check-everyday` for the private browser test. It checks visible Find highlights, site zoom, context menus, downloaded bytes and visit history, sign-in popups, mute and permission choices. It captures the PCM sent to a test player without using your speakers.

Run `desktop/check-tree` to test the window against local pages. It uses the repository's desktop verification helper, Xvfb, xdotool, ImageMagick and sqlite3. It checks Back, restart, reopened branches, reload, failed requests, session switching, search by keyboard and mouse, bookmarks, notes, History and undo. It also checks saved text, bookmark placement and whether Escape reaches the page. It compares the saved visit IDs, parents, titles and URLs before and after reopening the branches. The temporary profile is removed on exit.

Run `desktop/check-gtk-cookies` to test migration with a synthetic login, cookies and local storage in a private XDG data directory against a loopback website.

Run `desktop/check-gtk-keyring` to import a fixture through the GTK command line, then fill it in GPUI with a private GNOME keyring. It requires `gnome-keyring-daemon`, `gdbus` and `dbus-daemon`.

Run `desktop/check-forms` to check form suggestions, contact fills, and clearing history in a private profile.

Run `desktop/check-logins` with the same tools and Python 3 to check sign-in persistence, explicit fill, saving, updating and account selection. It uses a loopback website, synthetic accounts and a private file-backed test vault.

Run `desktop/check-passkeys --provider` with system Python, python-fido2 2.3.0 and cryptography. The test substitutes a disposable device beneath Yubico's client. It exercises direct CTAP2.0 verification and the CTAP2.1 built-in verification token flow. The localhost relying party checks registration, sign-in with and without a credential list, the exact origin, challenge, RP hash, credential ID, user presence, verification and assertion signature.

Run `desktop/check-passkeys --renderer` to check request filtering, cancellation and late replies in a simulated page. Only this mode needs Node.js 22 or later.

Run `desktop/check-passkeys` for the GPUI and CEF path. It requires the tools for `desktop/check-logins`, Bubblewrap, Pillow and system Python (`/usr/bin/python3 -I`) with python-fido2 2.3.0 and cryptography. The check starts its own private D-Bus session with `dbus-daemon`. Only `CANOPY_PROFILE=release` needs `gnome-keyring-daemon` and `gdbus` for the private keyring.

The window check hides host devices and substitutes HID discovery inside a mount namespace. Inspect the consent, detached window, unavailable notice and password picker screenshots in the printed evidence directory. These tests use no physical USB key or fingerprint reader.

After `desktop/cef/build`, run `cargo test --locked -p canopy-desktop --bin canopy passkey_replies_only_reach_the_live_request -- --ignored` to check stale replies, timeout and private page refusal. This check requires Bubblewrap and simulates host replies.

Run `desktop/check-themes` with ImageMagick 7 and Python’s Tk bindings to check live previews, RGB sliders, clipboard exchange, and restart behavior.

Run `desktop/check-page-text` and `desktop/check-page-text panes` to check saved text. Run `desktop/check-browsing-data` to check cancellation and one site. Add `categories` to check each category or `all` to check both sites across a restart. The last check uses a private GNOME keyring.

Run `python3 -I desktop/cef/tests/extension.py` to test approval and helper arguments without a display. Run `desktop/check-extension` for real content scripts on loopback pages, site-data clearing, a private window, a second profile and restart after removal.

Run `desktop/check-settings` with the same tools and Python's Tk bindings. It checks theme changes inside Chromium, search preferences, server-side request counts, site exceptions, password editing and persistence across restarts.

Run `desktop/check-passwords` to check CSV confirmation, file permissions and password expiry. It uses a private D-Bus session with Python’s dbus, GLib and Tk bindings. Run `desktop/check-helper` to test the Bitwarden helper with a stand-in for `bw` and a private test vault. Run `desktop/check-filter` to check timeout recovery and a burst of blocked requests in the sandboxed CEF helper.

### Print checks

Run `desktop/check-print` with a built desktop and helper, Python’s D-Bus and GLib bindings, `dbus-daemon` and Poppler tools including `pdftotext` and `pdfdetach`. Each mode uses a local site and a private profile. The three window modes (`--window`, `--panes` and `--dialog`) use `canopy-verify` and also need Xvfb, `xdotool`, ImageMagick and `sqlite3`. They run with a private session bus and no access to the system bus or CUPS.

| Mode | Real | Simulated |
| --- | --- | --- |
| `--helper` | Headless Chromium layout, selection, the full PDF for range filtering, cancellation, retry and renderer loss | Window commands and dialog answers |
| `--window`, the default | Keyboard and mouse input, focus, receipt popups, selected PDF pages, pending fetches and helper loss | Print portal and dialog |
| `--panes` | Split and detached panes, adjacent shortcuts, docking and quitting | Print portal and dialog |
| `--dialog` | Desktop portal, GTK dialog, Cancel, Escape and two print-to-file jobs | None |

`--dialog` also needs `xdg-desktop-portal`, `xdg-desktop-portal-gtk`, `gdbus` and `dbus-monitor`. It enables only GTK’s file backend. It checks the portal calls, the notice area after each dismissal and the print-only text and page count in each PDF. Inspect the saved screenshots for the wording after Escape. If Tesseract is installed the check also reads the notice.

The helper never sees the requested page numbers. Use `--window` to check the final PDF for disjoint, overlapping and partially matching ranges. It checks that an empty range sends nothing and that the replacement page can finish a fetch and print on its first shortcut or button click. Inspect the `empty-range` screenshot for the notice.

Only `--helper` tests selection printing, using a simulated dialog answer. The GTK dialog check prints the whole document. These modes do not exercise Wayland dialogs, KDE’s backend or physical printers.

### Screen sharing checks

`desktop/check-screen-share` uses loopback pages, private profiles and synthetic video. Each mode checks for changing red and green frames. The PipeWire tests also run a blue source that must never appear in the screen track.

| Mode | What the check exercises | What the fixture supplies |
| --- | --- | --- |
| `--helper` | Headless Chromium, video playback, track and stream clones, a local WebRTC peer, blocked writes, retry, navigation and renderer loss | Window commands, picker replies and frames |
| `--reader` | The portal client, PipeWire, WirePlumber and GStreamer, including padding when the picker omits the size, pause, source loss, cancellation and service loss | A private D-Bus service and two video sources |
| `--window` (default) | The browser on Xvfb, trusted input, private refusal, camera coexistence, Stop across trees, fullscreen and detached windows | A private D-Bus service, two PipeWire sources and a synthetic FFmpeg camera |

`--helper` needs a built helper. `--reader` builds the desktop unit tests. `--window` uses `canopy-verify` and needs a built desktop and helper, Pillow and FFmpeg with lavfi. Inspect the `consent`, `choosing`, `narrow`, `fullscreen` and `detached` screenshots for the origin and controls. In `narrow-camera` and `detached-camera`, check that the camera prompt shows its own port below the sharing indicator. The test logs both origins and dismisses each request without granting access.

Both PipeWire modes need `bwrap`, `dbus-daemon`, `pipewire`, `wireplumber`, `pw-dump`, GStreamer and Python's D-Bus and GLib bindings. The reader test uses a private runtime directory and session bus, points the system bus at a missing socket and clears display settings. The simulated portal gives the reader a connection to the private test graph. These checks cannot establish the permissions of a real portal connection. Verify a real chooser and Wayland separately with disposable windows on an isolated desktop.

### Wayland drag check

Run `desktop/check-wayland-drag` with KWin 6, libei, `dbus-daemon`, GTK 3 and PyGObject. The initial `canopy-verify` run also needs Xvfb, `xdotool` and `sqlite3`. The drag check starts a private virtual KWin compositor and sends input through libei. The pointer starts over the GTK file source before typing and stays there until the button press. The drag enters the orange area and ends in the blue area.

- On a single page and across split panes, a file list received before the last movement delivers one file at the blue target. A late list delivers nothing and leaves the current page and tree unchanged.
- The split run repeats both cases without typing and checks that fresh motion after a late list restores the drop.

The check records input order, Wayland events, page events and copied file names. It uses no physical input devices or live desktop session.

## CEF protocol

Both desktops use the shared Rust palette, tab summaries and session page order. Canopy chooses the destination for Back, Forward, reload and restore. The window sends `select <request> <document>` for a live page. For a fresh load it sends `open <request> <scroll-y> <url>`. The helper waits for `show <document>` before it changes the visible page. Canceling a pending switch leaves the original document active. A fragment jump in the current document uses `load <request> <url>`.

To reload a live document, the window sends `reload <request> <document> <scroll-y> <url>` or `hard-reload` with the same arguments. The helper registers the request first. A hard reload bypasses the cache when the visible entry matches the committed GET. Otherwise the helper loads the saved URL with a GET to avoid resubmitting a form.

Before Chromium starts, Canopy reads site icons from the selected profile’s Chromium and WebKit databases. It groups icons by the page’s origin. Opening New page does not contact the bookmarked sites.

For a missing site icon, the window sends `favicon <document>`. CEF checks the visible document and downloads its icon without cookies. The icon can come from another host. An HTTPS page requires an HTTPS icon. The window checks that the document is still live before it displays the image.

For **Ctrl+P** the window sends `print <document>`. Both that command and a site’s `window.print()` lead to a `print` event with the document, job ID and selection availability. The shell checks the input, helper generation, document and window before opening the dialog. It replies with `print-reply <document> <id> <settings>` or `print-reply <document> <id> cancel`.

The helper opens Chromium’s PDF read-only and unlinks it inside the sandbox. It passes the descriptor over a private Unix datagram socket, fd 7 in the helper. The payload is the document and job ID as two native-endian 32-bit integers. The helper sends `printfile` and releases Chromium without waiting for the portal. The shell checks the IDs, current owner, descriptor access, file type, link count, PDF signature and 512 MiB limit before submitting the file to the same portal service that supplied the settings. A job that ends before transfer sends `printend`.

CEF exposes no page count before rendering. For ranges the shell sends `print-reply <document> <id> filter <settings>` and Chromium renders the whole document with the chosen paper, margins and orientation. Chromium’s callback completes at transfer. The helper keeps the job ID while filtering so a receipt popup can finish printing before it closes. The shell replies with `release` just before submission or `cancel` on failure.

A separate networkless Bubblewrap sandbox reads the PDF on standard input. It counts pages, draws only the matching spans with `pdftocairo` and joins disjoint spans with `pdfunite`. Scratch space and the output PDF each have a 512 MiB limit. Each worker process has a 1 GiB address space limit and 60 seconds of CPU time. After approval the shell waits up to five minutes for rendering and filtering. The helper also cancels an unfinished job 330 seconds after it requests the dialog, so time spent choosing settings can shorten that wait. Cancellation stops the worker. Before submission the shell seals the output, reopens it read-only and checks the file, portal owner, job, window and document again. Only the filtered descriptor goes to the portal.

For `getDisplayMedia()` the helper sends `share` with the document, origin, share ID and a `limits` JSON string. It can contain `width`, `height`, `frameRate` and a maximum `aspectRatio`. The shell checks the input, helper generation, document and window, asks the user and opens the ScreenCast portal. It replies with `share-reply <document> <id> start <details>`, `NotAllowedError` or `NotReadableError`. It never requests a restore token. The start details specify the surface, width, height and frame rate. The helper sends `shareend` with the document, share ID and a `failed` flag when it ends a request or stream.

The shell passes the portal’s PipeWire connection to `gst-launch-1.0` as standard input and names the one node to read. CEF never receives that connection. The shell clears the reader’s X11 and Wayland settings and points its runtime directories, default PipeWire remote and both D-Bus addresses at nonexistent paths. The reader runs without a separate sandbox.

Just before a `start` reply the shell passes two descriptors over a private Unix datagram socket, fd 8 in the helper. They are a sequenced-packet channel and shared memory for one I420 frame. The payload is the share ID, width and height as native-endian 32-bit integers. The shell writes byte 1 after each frame. The helper returns byte 1 when the page has consumed it, and only then does the shell write the next one. Closing the channel from either side ends the share.

GPUI keeps the most recent paint for each visible document and up to three more for recent switches or paints that arrived before their navigation events. When a link replaces a document in the same pane and origin, its last image can remain visible for up to 150 ms. It accepts no input. The first paint for the destination replaces it.

A separate private socket carries stereo PCM tagged with the document ID. The host opens an output stream for each player. Closing the final tree unloads its document. On stdout, a width of `0xffffffff` introduces a byte length and a JSON event for navigation, titles or login events. For autofill, CEF runs the shared field helper in an isolated JavaScript context. The private command pipe carries the chosen login as JSON. CEF sends subresource URLs and their top-level origins to the Rust filter over a separate private socket. Keep both pipes and the socket out of logs. Request IDs distinguish issued loads from page navigation. Document IDs tie later updates to the right page. Navigation events stay in order even when GPUI skips images.

For software frames the helper replies on stdout with four little-endian 32-bit words (width, height, source and readback microseconds), a little-endian 64-bit Unix timestamp in microseconds, then packed BGRA pixels. Source 0 means WPE shared memory, 1 means WPE DMA-BUF, 2 means CEF OnPaint and 3 means Servo GL readback. Live Servo (4) and live CEF (5) include the site origin between the timestamp and pixels as a little-endian 16-bit byte count followed by the origin string. Popup windows (6), pages (7), widgets (8) and Developer tools (9) carry the document ID in the fourth word. The inspector has its own document ID, distinct from the inspected page. Widget frames add five 32-bit words after the timestamp. They give the widget ID, signed x and y offsets, width and height in view coordinates. The shell ignores frames for a widget after its `widgetend` event. The previews write zero for unavailable readback timing.

For accelerated paints, bit `0x100` on the source marks a texture request. After the timestamp the host sends the stride, offset and DRM modifier (32, 32 and 64 bits, little-endian) on a private sequenced-packet socket, fd 6 in the helper. The host sends the descriptor of a single-plane ARGB8888 DMA-BUF on GPUI's GPU. It can reuse a matching image after the last Vulkan view retires and the queue completes the transfer of ownership back to the helper. The host can hold two retired images and one ready image. If no image is ready, it allocates a new one. A zero layout without a descriptor requests readback.

CEF can reuse its own image as soon as the paint callback returns. The helper blits the visible content into the host image and finishes the GPU work before it writes byte 1 to stdout. GPUI acquires the image for Vulkan sampling and draws it in the normal image layer. A reply of 0 means the same frame's BGRA pixels follow on stdout. The host keeps the document ID, dimensions and timestamp in either case. The [renderer patch](vendor/gpui_renderer_wgpu/README.md) records how to test the GPU image's lifetime.
