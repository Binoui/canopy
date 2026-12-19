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

1. Call T3’s `device_list` to check availability. Use an unclaimed AVD. For an already running test AVD, run `$A target Pixel_8_API_36` and `$A wait`.
2. For a cold AVD run `$A boot Pixel_8_API_36` (or use `Pixel_8_API_36_b`). The script supplies the JDK and boots without a separate Qt window. This also handles a cold `device_open` reporting a missing `JAVA_HOME`. On runners that reap background processes, keep the shell that starts the emulator and fixture alive through cleanup.
3. Refresh `device_list`. Call `device_open` with the local host and the running serial printed by the verifier. Check the AVD name in the result. Save the returned `agent-device` command as `D` for this session. Use `device_screenshot` to inspect the screen.
4. For a connected phone, skip boot, confirm the serial in `device_list`, run `$A target 55784a39` and open that device in T3. Never change phone settings.

An idle emulator burns CPU, and the owner's stuck-watch alert fires at 30 minutes. Keep one stretch under 25 minutes. `$A doctor` fails past that. Shut it down between batches with `device_close` and `shutdown: true`.

## Build and install

```sh
$A build                 # debug APK, prints its path
$A install               # debug, preserves the existing test profile
$A fixture
$A doctor
. .cache/verify-android/current   # SERIAL and EVIDENCE for this shell
```

`build` sets `JAVA_HOME`, `ANDROID_HOME` and `ANDROID_NDK_HOME` and builds the Rust core for both ABIs. It uses one Cargo target folder per worktree in `~/.cache/canopy-android/`, because a shared one runs another branch's library. A cold folder takes several gigabytes and about ten minutes. Point `CARGO_TARGET_DIR` at a warm folder from the same base commit when the disk is tight.

Use `$A build --release` and `$A install --release` only for release checks on an emulator. The evidence commands and doctor target debug.

`$A install --fresh` uninstalls the debug copy first, which wipes its trees. Use it to start a journey from an empty forest, and when `install` says the signing key changed.

`doctor` prints one `ok` or `FAIL` line per check. It checks that the device is online and runs the recorded AVD, the emulator's age, the boot, that the installed debug APK is the checkout's APK, and that the APK is newer than the last commit. With a fixture it also checks the server and port reverse. A failed check returns a nonzero exit status. Run doctor before the first drive, after each relaunch and after surprises. Reset a stuck UI before proceeding.

## Drive

Use `$D` for app launches, taps, text entry, gestures and evidence screenshots. Run rotation and settings commands only on the emulator. Never send them with `adb shell input`. `adb` stays fine for install, logcat, `run-as`, `am kill`, `am force-stop` and `dumpsys`.

```sh
$D open dev.binoui.canopy.debug                # starts the session and prints @refs
$D snapshot -i                                 # refresh refs after every action
$D fill @e2 "$($A url Repotting)" --settle     # start screen address field
$D keyboard enter
$D press 'text="A linked page number 1"' --settle        # a link in the page
$D longpress 'text="A linked page number 2"' 800           # link sheet, Later first
$D snapshot -i                                 # find Later in the new sheet
$D press @e4 --settle                          # substitute the current Later ref
$D back --system --settle                      # Android back
$D swipe 640 2260 640 1300                     # bar swipe up: page, Flow map, Islands
$D gesture pinch 0.5 540 1200                  # pinch in, 2.5 pinches out
$D orientation landscape-left                  # portrait to return
$D settings appearance dark                    # light to return
$D screenshot "$EVIDENCE/03-page.png"
$D record start --scope device "$EVIDENCE/zoom.mp4"   # record stop; clips under five minutes
```

`$D help <command>` gives the exact flags. Wait for the page to paint before selecting a WebView link by text. Use fresh refs for Canopy controls such as **Session map**, **New tab or session** and **Open tabs, 3**. Even when a field keeps the same number, switching destinations expires the previous snapshot. Use coordinates from a screenshot only when neither works. The Pixel 8 captures 1080 × 2400 in portrait.

`$A fixture` serves the desktop skill's fixture site from this machine and reverses its port to the device. `$A url Title` prints `http://wiki.localhost:PORT/p/Title`. Each standard fixture page has eight links named "A linked page number N" to children titled from the parent, so tree journeys run without the network. The Android fixture wrapper also serves `$A url Routes` for offline History API and popup checks. See P7 for the separate live YouTube check.

See [Android journeys](features.md) for steps and evidence. Drive every entry point it lists for the behavior you claim.

## Evidence

```sh
$A db "SELECT id, parent_id, title, opened_at, later_at, dismissed_at FROM visits ORDER BY created_at DESC LIMIT 5" 04-rows
$A tabs 04-tabs                # ordered visit IDs per session, saved as JSON
$A log 80 05-driver            # CanopyDriver, crashes, picture errors
```

`db` copies the debug copy's database through `run-as` and queries the copy, so it never locks the app. A name saves the output as `NAME.txt` in the evidence folder. `log` reads the `CanopyDriver` lines the debug build writes: each `Input` and `Update` is a replay line that the tests in `src/views/` can load. Run `. .cache/verify-android/current` to get `$SERIAL` and `$EVIDENCE` in a shell. Name screenshots by number in the order you took them, in `$EVIDENCE`.

`$A tabs [NAME]` reads `files/tabs-v1.json` through the debug package and formats it with `jq`. Run it after opening the first page. Each root has an `ordered` array of tab IDs. Saved entries can outlive a session in Open tabs. Sum the lengths of `ordered` only for roots returned by `$A db "SELECT root_id FROM tree_state WHERE place='tab'" 04-open-roots`.

A proof is the user action, a screenshot after it, and the stored effect in `db`. For a navigation bug, add the driver log. Report a journey you could not reach with the command you tried and what blocked it, never as verified.

## Cleanup

```sh
$A cleanup
```

It stops the fixture server and its port reverse, saves the driver logcat into the evidence folder, and stops the Gradle daemon. Then call `device_close` with `shutdown: true` for an emulator you booted. Check the named files in `$EVIDENCE` and confirm your AVD stopped in `device_list`.

## Gotchas

- Emulator jank and frame numbers are noise from software rendering. Judge smoothness on the phone.
- The emulator's WebView 134 has no navigation listener, so it exercises only the classic callback path. The phone uses the listener. A navigation change needs both.
- Release builds have no driver log and no `run-as`. Verify behavior on the debug build and use release only for R8, signing and size.
- Debug builds are signed with this machine's debug key, which changed on 2026-12-07. An older `dev.binoui.canopy.debug` copy needs `--fresh` once.
- Keyboard Enter goes through agent-device's input helper, not Gboard's Go key. Check the real Go key on the phone when it matters.
