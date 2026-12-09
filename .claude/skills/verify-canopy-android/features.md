# Android journeys

The milestone 1 journeys from the build plan, with how to drive each and the rows that prove it. `$A` is the skill script and `$D` the agent-device path from `device_open`. Start from `$A install --fresh`, `$A fixture` and a clean `$A doctor` unless a journey says otherwise.

Rows that most proofs read:

```sh
$A db "SELECT v.title, p.title AS parent, v.opened_at IS NULL AS waiting, v.later_at, v.dismissed_at FROM visits v LEFT JOIN visits p ON p.id = v.parent_id ORDER BY v.created_at" NN-rows
$A db "SELECT v.title FROM session s JOIN visits v ON v.id = s.current_id" NN-current
```

## P1. A typed address starts a tree

Fill the start screen's field (or the bar's "Search or go to" sheet) with `$A url Repotting`, then `$D keyboard enter`. Proof: the page and a new root row with no parent.

## P2. A tapped link becomes a child

`$D press 'text="A linked page number 1"' --settle`. Proof: `Repotting 1` with parent `Repotting`. The driver log shows `Requested`, `Started`, `HistoryChanged` and a frame with the new page id.

## P3. Later and Next

Long-press a link. The sheet lists Later first, then Open here, Open in a new tree, Copy link and Share link. Press Later. The page stays, an Undo snackbar shows, and the bar's chip reads "Next · N" with the newest queued page's name. Queue a second link, then press the Next chip by ref. Proof: queued rows have `waiting` 1 under the offering page, the opened one turns 0, and Undo sets `dismissed_at`.

## P4. Back

`$D back --system --settle` walks to the parent page. At the tree's first page it shows the Islands. One more back leaves the app, and reopening shows the page, not the Islands. Proof: screenshots and the `NN-current` row after each step.

## P5. Zoom

The bar swipe goes page, Flow map, Islands, and stops at each level. `gesture pinch 0.5` zooms out and `2.5` zooms in. Its labels show the level: Flow cards read "W, Repotting 1", and an island reads "W, Repotting, 4 pages · 1 waiting" beside the Map and List switch. Tap a card or island by ref. Proof: screenshots at each level, or a short clip.

## P6. Restart keeps the place

`adb -s $SERIAL shell am force-stop dev.binoui.canopy.debug`, then `$D open dev.binoui.canopy.debug`. Proof: the same page on screen and the same `NN-current` row as before the stop. For process death, press `$D home`, run `adb -s $SERIAL shell am kill dev.binoui.canopy.debug`, then open the app again.

## P7. Single-page-app routes

Needs the network. Open `https://m.youtube.com`, tap a video, and check that it is a child of the page you tapped from, named after the video. Since #138 a search on YouTube is recorded as its own page, so also search, open a result and read both rows. Proof: rows plus the driver log, whose `HistoryChanged` lines show the route.

## Android life and edges

- Rotation (`orientation landscape-left`), dark mode (`settings appearance dark`) and font size (`settings text-size`) keep the page, video position and tree without a reload.
- A video in a tree you switch away from stops. `adb -s $SERIAL shell dumpsys audio` lists no started player for the app.
- Three trees open retire the oldest live view (cap 2). Returning to the retired tree reloads its page from the database.
- A DNS failure (`http://canopy-check.invalid/`) stores no visit, and back returns to the previous page.
- `target=_blank` and `window.open` after a tap open in place as children. `mailto:` hands off to the mail app.

## Phone only

The phone's WebView reports navigations through AndroidX's navigation listener, and the emulator's does not. For a navigation change, run P1, P2, P4 and P7 on the phone too. In `$A log`, a view on the listener path logs `observation=Listening` and then `NavigationStarted` and `NavigationCompleted`. The classic path logs `Started` and `HistoryChanged`. Never touch `dev.binoui.canopy` there.
