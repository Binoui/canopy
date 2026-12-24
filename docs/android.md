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

- **Profiles.** Tap the colored initial to switch profiles, create one or rename one. **Personal** keeps your existing data. Each profile has its own tabs, history, bookmarks, site logins, passwords and sync settings. Turn on **Ask at startup** to choose a profile before Canopy opens a page on a cold start. Anyone using the device can switch profiles. If **Create profile** is unavailable, update Android System WebView.
- **Map.** Tap the left button in the bottom bar to see where you’ve been in the current tree. A link or Back changes the page in the same tab. Tap an earlier page on the map to return to its tab or reopen it.
- **New tab or tree.** Tap **+** and choose **New tab** for the current tree or **New tree** for a separate one. Enter an address, tap **New note** or tap **Add image**. Back cancels.
- **Open tabs.** Tap the number on the right to see the trees on this device, grouped by session. Tap a tree name to fold its tabs. Tap **+** beside the tree to add a tab there.
- **Named sessions.** Open a tree's actions and choose **Manage session** to group trees, rename a session, keep its images offline or ungroup it. Paired devices share session names and membership. **Elsewhere** shows trees open on another device.
- **Notes and images.** Notes autosave. **History** shows recent edits on this device. Tap a link below the note to open a child tab. Pinch an image to zoom. See [Notes and images](guide.md#notes-and-images) for offline storage and sync.
- **Close a tab.** Tap **×** beside a tab. Its page stays on the map. Closing the last tab moves the tree to **History**. Tap **Undo** to bring it back.
- **Later.** Long-press a link and choose **Later**. Its tab has an amber dot. Closing the tab keeps the link in **Waiting** on the map. Tap **Waiting** for the queue or long-press it to open the next page.
- **Continue.** Tap a tree on Start to preview its last open page and waiting links. Tap **Resume** to open that page or **Continue here** to move an open tree from another device. Tap **Add a note** on the preview or in a tree's menu to leave a searchable reminder. Notes sync with the tree. Scroll positions stay on each device.
- **Trees and maps.** Browse with the Flow map, Islands map, Open list, Shelf, and History. Long-press a page or tree, or tap the tree menu, for actions including **Delete page**, **Delete branch**, and **Delete tree**.
- **Sync and Elsewhere.** In **Settings → Sync**, check the server URL or enter a custom one. Choose **Create** to generate a sync code without email. Save the code and server URL together. On the next device, choose **Join** and enter both or use **Scan QR code**. Check the server before joining. Connected devices can **Show pairing QR code** or **Replace sync code** using the saved code. [Pairing and replacement](guide.md#pair-an-android-device-by-qr) explain how to reconnect other devices. **Use email instead** opens the existing account flows. Trees open on your other devices appear under **Elsewhere** so you can continue a tree or open a waiting page on your phone. You can remove devices from the same screen. Email accounts also support password changes and recovery keys.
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
