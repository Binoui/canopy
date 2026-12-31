# Install Canopy for Android

## Automatic updates

Canopy supports Android 8.0 and later on arm64 and x86_64. If you already have Canopy, read [Existing installations](#existing-installations) first.

1. Install [Obtainium](https://obtainium.imranr.dev/) on your phone.
2. Choose one update channel.
   - For the latest tested build of `main`, open the [Android section of the Canopy site](https://canopy.binoui.dev/#android). Tap **Add Canopy nightly to Obtainium** and confirm the import.
   - For stable releases, add `https://github.com/Binoui/canopy` in Obtainium. Turn off **Include prereleases**. This channel needs a published stable release.
3. Install or update Canopy through Obtainium. Approve the Android installation prompt.
4. On Android 12 or later, enable **Background silent installs** in Obtainium. Android can still ask you to confirm an update. See [Obtainium's background update requirements](https://wiki.obtainium.imranr.dev/app_tracking/#background-updates).

If the link does not open, add the repository address in Obtainium. Enable prereleases and filter release titles with `^android-nightly-[0-9]+$`. Extract the version with `[0-9]+$` and compare it with the installed version code.

## Existing installations

Both channels update the same app, `dev.binoui.canopy`. To switch to stable, wait for a stable build at least as recent as your nightly.

If Android reports a signing conflict, **keep the installed app**. Uninstalling erases local data. A local build may use a debug key even if the filename says release. Ask the person who signed your build for a compatible update. An older `dev.canopy` installation has a different application ID.

The public signing certificate has this SHA-256 fingerprint.

```text
0755efbf19f0064f2aeb2af6cb020b889958cd08aedc37a2de051e444364dfc6
```

## Build the APK

Install JDK 21, the Android SDK Platform 36 and Build Tools 36.1.0, NDK
29.0.14206865, and Android SDK Platform-Tools. Set `JAVA_HOME` and
`ANDROID_HOME` to your JDK and SDK directories. Add `cargo-ndk` and `adb`
to your path, and install these Rust targets.

```sh
rustup target add aarch64-linux-android x86_64-linux-android
```

From the repository root, build the release APK.

```sh
./android/gradlew -p android :app:assembleRelease
```

Find the APK at `android/app/build/outputs/apk/release/app-release.apk` with application ID `dev.binoui.canopy`.
It supports Android 8.0 and later on arm64 and x86_64 devices.

Gradle signs the APK with this machine's debug key by default. To use an
existing release key, set `canopyReleaseStoreFile` to the absolute keystore
path in `~/.gradle/gradle.properties`. Set `canopyReleaseStorePassword`,
`canopyReleaseKeyAlias`, and `canopyReleaseKeyPassword` in the same file.
Use the same signing key for every update to an existing installation.
Installing `dev.binoui.canopy` installs side by side with any older `dev.canopy` build.

## Install on your phone

Enable **USB debugging** in **Developer options**, connect your phone over
USB, and approve the computer on your phone. On Android 11 or later, you
can also turn on **Wireless debugging** and select **Pair device with pairing
code**. Connect the phone and computer to the same Wi-Fi network. Run
`adb pair PHONE_IP:PAIRING_PORT` and enter the code when prompted. If the
phone does not connect automatically, run `adb connect PHONE_IP:DEBUG_PORT`
with the address and port from the main **Wireless debugging** screen.

Run `adb devices -l` to check the connection, then install the APK.

```sh
adb install -r android/app/build/outputs/apk/release/app-release.apk
```

If several devices are connected, put `-s SERIAL` before `install`. Open
**Canopy** in the launcher after the install succeeds.

## What works on Android

Canopy for Android (`dev.binoui.canopy`) shares the desktop's Rust core through UniFFI and renders pages with Android's system WebView.

- **Page controls.** Tap the host above the page to edit the address. The page menu has **Forward**, **Reload** or **Stop**, and **Find in page**. On a phone, the bottom buttons are **Tabs and sessions**, **+**, and **Map**, in that order.
- **Side pane.** Tap the tab count on the left or swipe right on the bottom bar. On a tablet, the pane stays beside the page. Tap the pane icon at the upper left to hide or show it. Tap the magnifying glass to find an open tab by name, address, or note text.
- **Linked tabs.** Tap the arrow beside a tree to show or hide its previews. Scroll down for more rows. Previews use saved pictures. A site icon or a note or image symbol appears when no picture is available. Tap a preview to read the page.
- **Arrange the pane.** Hold a tab until it lifts, then drag it. Drop a tree between two others to reorder it, or on another tree to start a session with both. Drag a preview between its neighbors to reorder linked tabs. Drop it on another tree to move it there with everything opened from it. Let go without dragging to rename the tab, add a note, or move its tree to a session.
- **Pins.** Hold a tab and choose **Pin site** or **Pin tree**. Hold a session name and choose **Pin session**. The pins above the tabs belong to this profile on this device. They leave bookmarks, session membership, and **Pin page** unchanged. Hold a pin to unpin it.
- **Resume a pin.** Tap a site to return to its last page in the linked tree. Tap it again while on that site to open the saved address. If the tree has closed, the address opens in a new tree. Tap a tree or session pin to resume reading. Tap the active pin to see its map, then again to return.
- **Sessions.** Tap **+** in the pane and choose **New session**, or drag one tree onto another. Tap the three dots beside its name to add a tree or branch, rename it, keep its images offline, or ungroup it. Paired devices share session names and membership. The order, folds, and names of single tabs stay on this device.
- **New page.** Tap **+**. Choose **New tree** for a separate tree or **New branch** for another path in the current one. Enter an address, or tap **Note**, **Image**, or **Paste**. A pasted image becomes a tab, and pasted text goes in the address field. Back cancels.
- **Map.** Tap **Map** on the right of the bottom bar, swipe up on the bar, or pinch the page. The map shows where you've been in the whole session, with closed pages faded. A link or Back changes the page in the same tab. Tap an earlier page to return to its tab or reopen it. Hold a page to delete it or its branch.
- **Notes and images.** Notes autosave. The clock below a note opens recent edits on this device. Tap a link listed under the note to open it as a child tab. Pinch an image to zoom. See [Notes and images](guide.md#notes-and-images) for offline storage and sync.
- **Write beside a page.** On a wide tablet, open a web page. Hold an existing note in the pane and choose **Open beside page**, or use the split button above the page. Tap either heading to move the green focus line. Tap **×** above the note to close the split. The note stays in its tab when you close the split or narrow the window.
- **Close a tab.** Hold a row or preview and choose **Close page**. Its page stays on the map. Closing the last tab moves the tree to **History**. Tap **Undo** to bring it back.
- **History.** Tap **History** in the side pane to search closed trees and the ones you saved for later. Tap a tree to reopen it. Hold it to rename it, add a searchable reminder, or delete it.
- **Later.** Hold a link and choose **Later**. Its tab has an amber dot. Closing the tab keeps the link in the tree's queue. Tap the amber count beside the address to see the waiting pages. The list also shows pinned pages, which do not count as waiting. To see the list when the count is zero, choose **Waiting pages** in the page menu. Tap outside the list to keep your place.
- **Profiles and settings.** Tap the initial at the bottom of the pane to switch profiles or open **Bookmarks**, **Downloads**, **Passwords**, and **Settings**. The pane also has a bookmark button at the top and a settings button at the bottom. **Manage profiles** creates and renames profiles. **Personal** keeps your existing data. Each profile has its own tabs, history, bookmarks, site logins, passwords, and sync settings. Turn on **Ask at startup** to choose a profile before Canopy opens a page on a cold start. Anyone using the device can switch profiles. If **Create profile** is unavailable, update Android System WebView.
- **Sync.** In **Settings → Sync**, check the server URL or enter a custom one. Choose **Create** to generate a sync code without email. Save the code and server URL together. On the next device, choose **Join** and enter both or use **Scan QR code**. Check the server before joining. Connected devices can **Show pairing QR code** or **Replace sync code** using the saved code. [Pairing and replacement](guide.md#pair-an-android-device-by-qr) explain how to reconnect other devices. **Use email instead** opens the existing account flows. You can remove devices from the same screen. Trees open on your other devices are listed on the New page under **Open on** and the device's name. Tap one to continue it here. Email accounts also support password changes and recovery keys.
- **Bookmarks.** View, search, add, edit, and delete bookmarks (with undo) from the Bookmarks sheet, create, rename, and delete folders (with undo), reorder bookmarks, move bookmarks between folders, and toggle the current page's bookmark from the page menu.
- **Passwords, biometric gate, and CSV import and export.** Saved logins live in an encrypted vault whose key stays in the Android Keystore. Canopy offers autofill and save prompts in both pages and sign-in popups. **Settings → Passwords** shows the current mode (`Canopy vault` or `Autofill off`) and opens the **Passwords** sheet, which includes an **Autofill passwords** toggle (`Fill and save logins with Canopy vault. Turn off to use Android autofill.`) saved in `<data_dir>/autofill.json`. Turning autofill off detaches Canopy's `WebViewLoginBridge`, clears active offers, and lets Android's system `AutofillService` handle third-party password managers on login forms, while Canopy vault management and sync remain available. Re-enabling autofill applies to newly loaded pages. Biometric or device credential verification gates revealing, copying, importing, exporting, and origin edits. The **Passwords** sheet supports searching, adding, editing, deleting, managing the never-save list, importing RFC 4180 password CSV files with conflict handling (keep existing or overwrite), and exporting CSV.
- **Downloads and sharing.** View, open, share, or remove download entries in the in-app **Downloads** sheet. Removing an entry deletes the download record from Canopy's list while leaving the downloaded file in device storage. Share links from other Android apps directly into Canopy through the system share sheet (`ACTION_SEND`).
- **Search engine and browsing data.** Choose DuckDuckGo, Google, Kagi, Brave, Startpage, or a custom `%s` URL template in **Settings**. Clear cookies, WebView cache, site storage, and browsing data from **Settings → Clear browsing data**.
- **Ad and tracker blocking.** The shared Rust core blocks ads and trackers by default, with a global toggle in Settings and a per-site toggle in the page menu.
- **Reading memory.** Saved page text is searchable with FTS5 in the omnibox and readable offline in the **Saved text** sheet. When sync is enabled, captures up to 32 KiB each sync across devices within a 2 MiB aggregate synced capture budget. Larger captures stay on the device where you read them. When the 2 MiB budget fills, older captures prune from sync while local copies remain searchable on the device that saved them.
- **Navigation and page experience.** Canopy uses AndroidX `NavigationListener` when the installed system WebView supports it, and falls back to classic `WebViewClient` navigation callbacks on older WebView builds. Supports fullscreen video, background media playback, JavaScript and HTTP auth dialogs, pull-to-refresh, and explicit bypass for local or private-network certificate warnings.

## Current limits

- Page behavior depends on the Android System WebView version installed on the device.
- Installing `dev.binoui.canopy` installs side by side with any older `dev.canopy` build instead of upgrading it in place.

See the [Android Debug Bridge guide](https://developer.android.com/tools/adb)
for help connecting a device.
