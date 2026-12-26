---
name: verify-canopy
description: Drive a private Canopy desktop on Xvfb. Verify GPUI and CEF sessions, tabs, Map, panes and web pages with screenshots and profile reads. Also covers the session CLI on both desktops and the GTK smoke tests.
---

# Verify Canopy

Use **GPUI + CEF** for desktop verification and routine feature map maintenance. Include the **GTK + WebKitGTK** fallback only when explicitly requested. Both read the same forest format, but they have different controls. Use `verify-canopy-android` for Android.

Use `dispatch key`, `dispatch type`, `dispatch click` or `dispatch open` in scripted sequences that wait for an observable result. These skip the usual post-input pause. Keep the ordinary commands for manual checks, screenshots and actions without a state transition.

## Launch

Run from the checkout root. Use `run` for a single command or a whole script. It builds, launches a private session, checks it with `doctor`, then runs the command with `V` and `CANOPY_RUN` exported. It cleans up on exit and returns the command's status.

```sh
V=.agents/skills/verify-canopy/scripts/canopy-verify
"$V" run --seed empty -- "$V" shot first
"$V" run -- bash -ec '"$V" open "$("$V" url Repotting)"; "$V" shot article'
```

For manual steps, keep one Bash shell alive through cleanup, including after `start`. Use `--private` to leave the checkout's shared pointer in `.cache/verify/current` alone.

```bash
V=.agents/skills/verify-canopy/scripts/canopy-verify
CANOPY_RUN=$("$V" launch --private) || exit 1
export CANOPY_RUN
trap '"$V" cleanup' EXIT
"$V" doctor && "$V" shot 01-start
```

Both commands build `target/debug/canopy` and prepare CEF with `desktop/cef/build` by default. The first run may download the SDK. Choose `--seed empty` for first run, `--release` for an optimized build, or `--gtk` for the fallback. Unset foreign Cargo directory overrides. Keep the target directory inside this checkout.

`--bin PATH` skips both build steps. Use a copy of an executable that this checkout's verifier has built. An unknown binary fails `doctor`. To establish its origin, run without `--bin` for the matching profile first.

Launch creates a private `rt/` and `data/` in `~/.cache/canopy-test-rt/v-<id>`, starts Xvfb on a free display from :200 up, and serves the fixtures on a free port. For the default stress seed it opens Canopy, quits, runs `fixtures/seed.py` and reopens the profile. The first fresh GPUI launch waits for a session reply. For visual checks, wait for the expected page content to paint.

The seed has 135 visits, 20 open trees and three History trees. Ask HN and Pull requests are pinned first. Ctrl+3 selects Tokio (the initial tree), Ctrl+4 the keyboard research with nine waiting pages and Ctrl+5 Bonsai with 46 visits. A sidebar count can be smaller than the tree. Open Map to see past visits.

## Doctor

Run `$V doctor` before driving, after every restart and after any unexpected result. It checks Xvfb, the fixture server, process, profile, socket, window and database. It compares the running executable, desktop sources and GPUI's CEF helper with the build record. Cleanup saves `build.json` with the evidence. On failure, check `$V log 40` and `$V env`. Clean up and rebuild if the sources changed.

## Drive

Use the [feature map](features/README.md) to choose a recipe. The [desktop guide](../../../desktop/README.md) lists GPUI controls. On GPUI, Ctrl+T starts a branch, Ctrl+N starts a tree, and Ctrl+K opens Quick Open. Right-click the sidebar to create a session. Ctrl+E opens Map. Ctrl+W closes a tab while reading and Ctrl+Shift+W closes a tree.

```sh
$V open "$($V url Repotting)"       # external URL, standalone tab
$V key ctrl+t
$V type "$(CANOPY_HOST=wiki $V url Within)"
$V key Return
$V shot 02-within
$V key alt+Left
$V key ctrl+e
$V key 0                             # Fit
$V hover 500 350 1.2
$V wheel 500 350 up 2
$V drag 780 250 700 225              # choose blank map space first
$V key Escape
$V quit && $V start && $V doctor     # same private profile
```

The fixture serves `*.localhost` and `/p/Title_with_underscores`. Standard pages have eight links named “A linked page number N”. The child title appends a space and N. Wait for the heading or the committed visit before continuing.

`$V shot NAME` captures the display. Use it to locate targets for `$V click X Y [left|middle|right]`. X and Y are display coordinates. The default **display** is 1240 × 800. GPUI can center a smaller window, and split panes, page zoom or extra fixture controls move links. `$V shot NAME window` crops to the largest visible Canopy window. `$V resize 1150 740` changes the window only. For a held modifier use `$V keydown Control_L` and `$V keyup Control_L` around the action.

## Evidence

Save numbered screenshots and named read-only queries before cleanup. Compare visit IDs when titles repeat. A transient panel may leave the cursor unchanged.

```sh
$V db "SELECT id,parent_id,title,url FROM visits JOIN session ON current_id=id" 03-current
$V db "SELECT root_id,last_visit_id,name,place,position,pinned FROM tree_state" 04-trees
```

The seed expects schema 24. `tree_state.place='tab'` means an open **tree** on GPUI. `visits.opened_at IS NULL` marks an unopened page. `later_at` marks an opened page kept for later. Allow writes to commit. Never modify the database to set up a journey.

GPUI also keeps local files beside `forest.sqlite3`. Read the relevant one after the action that creates it. In Bash, use the run's own paths.

```bash
source <("$V" env)
jq '{tabs,labels,hidden}' "$RUN/data/sidebar.json" > "$EVIDENCE/05-sidebar.json"
```

`tabs` maps tree roots to ordered visit IDs. `sessions.json` keeps the local order and folds of named sessions. The database holds their shared titles and membership. Page nicknames are in `labels`. For pane slots and split positions, run `$V quit` before reading `page-splits.json`. GPUI saves the layout on shutdown. Look in `favorites.json` for sidebar favorites and `launcher.json` for shortcut pins and sort order. Copy relevant evidence before teardown.

On GPUI and GTK, `$V cli session --json` reads the shown page and trees. Add `--text` for visible text. See [Canopy session](../canopy-session/SKILL.md) for the other commands. Use `$V cli WORD ARGS...` for supported command lines on the run's binary. It supplies the private data and runtime directories.

## Cleanup

`run` and failed launches clean up automatically. Do not call `cleanup` afterward. The current pointer may belong to another session.

After a successful manual launch, run `$V cleanup` with that session's `CANOPY_RUN` or exit the shell with its cleanup trap. Cleanup stops the recorded browser, fixture server and Xvfb, copies logs, and deletes the private profile. Check the named artifacts in `.cache/verify/<id>/` afterward. `$V prune` removes stale dead runs.

## Checks

- For core and GPUI, run `cargo fmt --check && cargo test --locked && cargo clippy --locked --all-targets -- -D warnings`. For core changes, also run `cargo test --locked -p canopy --lib`.
- For scripts that source `desktop/check-profile.sh`, set `CANOPY_PROFILE=release` to test an optimized build with a private Secret Service keyring. Debug uses a private file store by default.
- For real desktop input, run the relevant `desktop/check-*` script from the map, for example `desktop/check-session-tabs` or `desktop/check-tree`. These scripts own their private runs. Use `desktop/check-continuity` for profile continuity.
- For GTK, `.agents/skills/verify-canopy/scripts/check.sh` runs formatting, clippy, unit tests, GTK GUI smoke suites under Xvfb and a clean-worktree check. Append `"$PWD" tab_preview_smoke` for one suite or list several names. Cargo builds the selected binaries together. Two suites run concurrently with separate displays and runtime folders. Set `CANOPY_SMOKE_JOBS=1` to serialize them or choose up to eight workers. Compare a failure with the base commit and retry an isolated timeout once. GTK smoke tests do not exercise CEF.

## Isolation

- Always use the verifier. Running either browser directly can contact the owner's live profile.
- Never use `-displayfd`, low display numbers or `pkill -f Xvfb`. Other X11 sessions share this host.
- Keep runtime and data paths short for Unix sockets. If the schema changes, check `fixtures/seed.py`.
- Launch disables filter lists by default. See [Ads and trackers](features/blocking.md) for a local list.
