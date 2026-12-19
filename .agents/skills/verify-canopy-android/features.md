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

## Open tabs across sessions

1. Follow P1 and P2. The counter on the right stays at one. Tap Map on the left. Both visits appear in the same session. Tap the parent to reopen it. The counter now reads two.
2. Tap **+** and type `$A url Travel`. Switch from **New tab** to **New session** and submit the same address. Open the counter. Expect three tabs in two sessions.
3. Fold the first session and search for `Repotting 1`. Its tab still appears. Clear the search and use **+** beside the first session to open `$A url Tools`. The counter now reads four. The database shows Tools in the first tree.
4. Close **Repotting 1** with **×**. Check that the counter drops to three and the visit remains in the database. Tap **Undo** and check its position in the list.
5. Close the only tab in Travel. Find Travel in **History**. Repeat P6 and check the remaining tab titles and count against the list before restart.

## P3. Later and Next

Long-press a link and choose **Later**. The page stays open and the counter goes up by one. Check for an amber dot beside the waiting tab in **Open tabs**. Queue a second link, tap Map and long-press **Waiting** to open the next page. Check that the queued rows have `waiting` 1 under the offering page and that the opened row turns 0. For a separate Undo check, save another link for Later, tap **Undo** and check its `dismissed_at`.

## P4. Back

`$D back --system --settle` walks to the parent page. At the tree's first page it shows the Islands. One more back leaves the app, and reopening shows the page, not the Islands. Proof: screenshots and the `NN-current` row after each step.

## P5. Zoom

The bar swipe goes page, Flow map, Islands, and stops at each level. `gesture pinch 0.5` zooms out and `2.5` zooms in. Its labels show the level: Flow cards read "W, Repotting 1", and an island reads "W, Repotting, 4 pages · 1 waiting" beside the Map and List switch. Tap a card or island by ref. Proof: screenshots at each level, or a short clip.

## P6. Restart keeps the place

Run `$D open dev.binoui.canopy.debug --relaunch`. Check the page on screen, the `NN-current` row, the tab count and the order in **Open tabs** against the state before restart.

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
