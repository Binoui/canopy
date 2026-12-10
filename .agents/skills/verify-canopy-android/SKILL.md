---
name: verify-canopy-android
description: Build Canopy for Android, install a debug copy on the Pixel 8 emulator or the owner's phone, drive it through T3's device tools, and prove a change with screenshots, database rows and driver logs. Use when reviewing or verifying an Android change in the real app, reproducing a phone bug, or checking the P1 to P7 milestone journeys.
---

# Verify Canopy for Android

The app is a Kotlin shell around Android's own WebView, and the tree rules live in the Rust core (`src/views/`) behind the UniFFI door in `android/core/`. You prove behavior by driving the real app on a device, then reading the debug copy's `forest.sqlite3` and the driver log.

Every build, install and read goes through one script. Run it from the checkout you are verifying:

```sh
A=.agents/skills/verify-canopy-android/scripts/canopy-android-verify
```

Repeat the `A=` assignment in each tool call, since shell variables do not survive between calls.

## Pick the device

| Device | Serial | Use it for |
| --- | --- | --- |
| AVD `Pixel_8_API_36` | `emulator-5554` when booted first | Default. Android 16, WebView 134, classic navigation callbacks |
| AVD `Pixel_8_API_36_b` | the next free `emulator-55xx` | A second emulator when another session holds the first |
| Owner's Nothing Phone (2) | `55784a39` over USB | Real touch, speed and WebView 158 with the navigation listener. Only when the owner has it plugged in |

Serials follow boot order, so always address an emulator by its AVD name. `$A target AVD` finds the running emulator with that name, or takes a serial as is, and records it with a new evidence folder in `.cache/verify-android/`. Never drive an emulator that runs another AVD; another session owns it.

The phone's `dev.binoui.canopy` is the owner's own browser with their trees. Install and read only `dev.binoui.canopy.debug` there, never clear or uninstall `dev.binoui.canopy`, and never change phone settings. The script refuses a release install on a phone.

## Boot

1. Run `$A boot Pixel_8_API_36` (or pass `Pixel_8_API_36_b`). It reuses a running instance of that AVD, or boots it with `JAVA_HOME` and `ANDROID_HOME` set, records the target, waits for boot completion, and prints the serial. This avoids the `JAVA_HOME` boot error from calling `device_open` on a cold AVD name.
2. Call T3's `device_open` with `hostId: local` and the serial `$A boot` printed (so the Device panel attaches). Keep the `agent-device` path it returns as `D` for this session. It changes each time the device opens.
3. For a plugged-in phone, skip `boot`, run `$A target 55784a39`, and call `device_open` with that serial.

Load the device tools with ToolSearch `select:mcp__t3-code__device_list,mcp__t3-code__device_open,mcp__t3-code__device_screenshot,mcp__t3-code__device_close`.

An idle emulator burns CPU, and the owner's stuck-watch alert fires at 30 minutes. Keep one stretch under 25 minutes. `$A doctor` fails past that. Shut it down between batches with `device_close` and `shutdown: true`.

## Build and install

```sh
$A build                 # debug APK, prints its path
$A build --release       # R8 release APK, for release-only changes
$A install [--fresh]     # installs dev.binoui.canopy.debug on the target
$A install --release     # dev.binoui.canopy, emulators only
$A doctor
```

`build` sets `JAVA_HOME`, `ANDROID_HOME` and `ANDROID_NDK_HOME` and builds the Rust core for both ABIs. It uses one Cargo target folder per worktree in `~/.cache/canopy-android/`, because a shared one runs another branch's library. A cold folder takes several gigabytes and about ten minutes. Point `CARGO_TARGET_DIR` at a warm folder from the same base commit when the disk is tight.

`--fresh` uninstalls the debug copy first, which wipes its trees. Use it to start a journey from an empty forest, and when `install` says the signing key changed.

`doctor` prints one `ok` or `FAIL` line per check. It checks that the device is online and runs the recorded AVD, the emulator's age, the boot, that the installed debug APK is the checkout's APK, and that the APK is newer than the last commit. Run it before the first drive and after any drive that surprised you.

## Drive

Every launch, tap, text entry, gesture, rotation, setting and screenshot goes through `$D`, so the owner can watch in the Device panel. Never send them with `adb shell input`. `adb` stays fine for install, logcat, `run-as`, `am kill`, `am force-stop` and `dumpsys`.

```sh
$D open dev.binoui.canopy.debug --foreground          # starts the session and prints @refs
$D snapshot -i                                 # fresh refs before each tap
$D fill @e2 "$($A url Repotting)" --settle     # start screen address field
$D keyboard enter
$D press 'text="A linked page number 1"' --settle        # a link in the page
$D longpress 'text="A linked page number 2"' 800 --settle  # link sheet, Later first
$D press @e9 --settle                          # Canopy controls by ref: Next, cards, Undo
$D back --system --settle                      # Android back
$D swipe 640 2260 640 1300                     # bar swipe up: page, Flow map, Islands
$D gesture pinch 0.5 540 1200                  # pinch in, 2.5 pinches out
$D orientation landscape-left                  # portrait to return
$D settings appearance dark                    # light to return
$D home
$D screenshot "$EVIDENCE/03-child.png"
$D record start --scope device "$EVIDENCE/zoom.mp4"   # record stop; clips under five minutes
```

`$D help <command>` gives the exact flags. Tap page links with a `text="..."` selector, because the first snapshot after a load can miss the WebView's links. Tap Canopy's own controls by ref. Their labels merge several texts ("W, Next · 2, A linked page number 3"), and a `label=` selector does not match them. Use coordinates from a screenshot only when neither works. Screenshots are 1080 × 2400 device pixels.

`$A fixture` serves the desktop skill's fixture site from this machine and reverses its port to the device. `$A url Title` prints `http://wiki.localhost:PORT/p/Title`. Each fixture page has eight links named "A linked page number N" to children titled from the parent, so tree journeys run without the network. Use real sites (Wikipedia, YouTube, Hacker News, GitHub) for the single-page-app, media and sign-in cases.

`features.md` lists the journeys with their steps and the rows that prove them. Drive every entry point it lists for the behavior you claim.

## Evidence

```sh
$A db "SELECT id, parent_id, title, opened_at, later_at, dismissed_at FROM visits ORDER BY created_at DESC LIMIT 5" 04-rows
$A log --clear                 # before an action whose log you want
$A log 80 05-driver            # CanopyDriver, crashes, picture errors
```

`db` copies the debug copy's database through `run-as` and queries the copy, so it never locks the app. A name saves the output as `NAME.txt` in the evidence folder. `log` reads the `CanopyDriver` lines the debug build writes: each `Input` and `Update` is a replay line that the tests in `src/views/` can load. Run `. .cache/verify-android/current` to get `$SERIAL` and `$EVIDENCE` in a shell. Name screenshots by number in the order you took them, in `$EVIDENCE`.

A proof is the user action, a screenshot after it, and the stored effect in `db`. For a navigation bug, add the driver log. Report a journey you could not reach with the command you tried and what blocked it, never as verified.

## Cleanup

```sh
$A cleanup
```

It stops the fixture server and its port reverse, saves the driver logcat into the evidence folder, and stops the Gradle daemon. Then call `device_close` with `shutdown: true` for an emulator you booted. No process you started may outlive the task.

## Gotchas

- Emulator jank and frame numbers are noise from software rendering. Judge smoothness on the phone.
- The emulator's WebView 134 has no navigation listener, so it exercises only the classic callback path. The phone uses the listener. A navigation change needs both.
- Release builds have no driver log and no `run-as`. Verify behavior on the debug build and use release only for R8, signing and size.
- Debug builds are signed with this machine's debug key, which changed on 2026-12-07. An older `dev.binoui.canopy.debug` copy needs `--fresh` once.
- Keyboard Enter goes through agent-device's input helper, not Gboard's Go key. Check the real Go key on the phone when it matters.
