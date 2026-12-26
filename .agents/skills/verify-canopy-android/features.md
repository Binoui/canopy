# Android journeys

Follow [the Android setup](SKILL.md#boot) once. For the initial counts use `$A install --fresh` in place of `$A install` on a disposable emulator. This erases the debug profile. Keep that profile, the fixture and the same device through the run. Open the debug app with `$D open dev.binoui.canopy.debug` and refresh `$D snapshot -i` before using a ref. The counts in the side pane recipe assume you start it immediately after P2.

Use a new evidence name at each step. Compare IDs when titles change or repeat.

```sh
$A db "SELECT v.id, v.title, p.title AS parent, v.opened_at IS NULL AS waiting, v.later_at, v.dismissed_at FROM visits v LEFT JOIN visits p ON p.id = v.parent_id ORDER BY v.created_at" NN-rows
$A db "SELECT v.id, v.title FROM session s JOIN visits v ON v.id = s.current_id" NN-current
```

## P1. A typed address starts a tree

Fill the New page’s **Search or enter an address** field with the output of `$A url Repotting`, then run `$D keyboard enter`. Check for a root with no parent. From a loaded page, tap the bottom **+** and submit an address with **New tree** selected to create another root. Tapping the host at the top edits the current address.

## P2. A tapped link becomes a child

`$D press 'text="A linked page number 1"' --settle`. Proof: `Repotting 1` with parent `Repotting`. On the classic WebView path, look for `Requested`, `Started`, `HistoryChanged` and a frame with the new page ID.

## The side pane

1. Follow P1 and P2. The bar’s right button reads **Tabs and sessions, 1 open**. Tap **Map** on its left. Both visits appear in the same tree and Repotting reads **Closed**. Tap it. The button now reads 2 open.
2. Tap **+** and submit `$A url Travel` with **New tree** selected. Open the pane with a swipe right on the bar. Expect three tabs in two trees and the highlight on Travel.
3. Fold the first tree with **Hide linked tabs**. Tap **Find an open page** and enter `Repotting 1`. Its tab still appears. **Close search** shows the tree folded as before. Unfold it, long-press its first row and choose **Branch**. Submit `$A url Tools`. The button now reads 4 open and the database shows Tools under Repotting.
4. Close **Repotting 1** with **×**. Check that the count drops to three and the visit remains in the database. Tap **Undo** and check its position in the pane.
5. Hold the Travel row until it lifts and drop it on the first tree. Both move into a new session. Long-press the session’s name, choose **Rename session** and enter Garden. Check `$A pane` for one `Group` holding both trees, and the session’s name in the title of **Map**.
6. Close the only tab in Travel. Tap **History** in the pane and find Travel. Verify `tree_state.place` changed to `history` for its root. Repeat P6 and check the remaining rows and count against the pane before restart.

For the docked pane, give an emulator a tablet’s size with `adb -s $SERIAL shell wm size 1600x2560` and `wm density 320`. The pane stays beside the page and **Hide tabs and sessions** puts it away. Reset both when you are done.

## P3. Later and Waiting pages

Long-press a link and choose **Later**. The page stays open and the count goes up by one. Check for an amber dot beside the waiting tab in the pane. Queue a second link, then open **Page menu → Waiting pages** and tap the first row. Match the visit by ID because its link label changes to the page title on load. Check that the queued rows have `waiting` 1 under the offering page and that the opened row turns 0. For a separate Undo check, save another link for Later, tap **Undo** and check its `dismissed_at`.

## P4. Back

Start on the child reached by tapping a link in P2. Run `$D back --system --settle` to return to its parent. At the tree’s first page Back opens the side pane. One more back leaves the app, and reopening shows the page, not the pane. With a docked pane, Back at the first page leaves at once. Proof: screenshots and the `NN-current` row after each step.

## P5. Map

Swipe up on the bar or use `gesture pinch 0.5` on the page to reach the map. A swipe down on the bar or `gesture pinch 2.5` returns to the page. The map shows the whole session. Its cards read **Current page**, **Open**, **Closed** or **Not read yet** as their state. The snapshot can expose only the icon and title, such as “W, Repotting 1”. Use a screenshot for the state. Drag the map away and check that **Fit** brings every card back. Tap a card by ref. Proof: screenshots of both, or a short clip.

## P6. Restart keeps the place

Save `$A tabs before-restart` and the current ID. Run `$D open dev.binoui.canopy.debug --relaunch`, then `$A doctor` and `$A tabs after-restart`. Compare each open root’s `ordered` array. A closed tree can still have saved tab IDs. Compare `$A pane` for the order, sessions, folds and tab names. Check the page on screen, the `NN-current` row and the tab count against the state before restart.

## P7. Single-page-app routes

**Offline.** Open `$A url Routes` in a new tree. Tap **Search**, then **Result**. Each button calls `history.pushState`. Check that Search is a child of Routes and Result is a child of Search. Inspect `$A log 80 routes` for both URL changes on the same view. System Back should return to Search.

**On the web.** With network access, open `https://m.youtube.com`. A fresh profile may show only a search prompt. Search for a topic, wait for results and open a video. Verify the home page, search and video form a parent chain and the final title identifies the video. If a video is available on Home, also test opening it directly.

## Reading and bookmarks

Use a loaded standard fixture such as Tools. Swipe up inside **Page menu** to reveal the lower actions.

- Choose **Find in page** and enter `linked`. Check **1 / 8**, then **2 / 8** after **Next match**. Close Find and check the same current ID.
- With **Remember pages** enabled, choose **Read saved text**. Compare the reader with `$A db "SELECT title,kind,length(body) FROM captures WHERE visit_id=(SELECT current_id FROM session)" saved`. Look for a nonempty page capture.
- Choose **Bookmark** in the page menu. Open the pane, tap the colored initial and choose **Bookmarks**. Use **Actions for Tools → Edit**, set the title to Field notes and the folder to Garden, then save. Check the folder chip and `$A db "SELECT title,url,folder FROM bookmarks" bookmarks`. The bookmark title changes while the page keeps its title.

## Settings and library

Open the pane, tap the colored initial and choose **Settings**. Select Brave, return to **+** and enter a test query. Check that the search suggestion names Brave, then dismiss the query. Restore the original engine. Swipe up in Settings for more controls.

- **Downloads** shows the local download list. Compare an empty profile with `$A db "SELECT count(*) FROM downloads" downloads`.
- **Clear browsing data** lists cookies, site storage and cached files. Choose **Cancel** to check dismissal without clearing the profile.
- **Passwords** exposes the Canopy vault and its autofill switch. Check the empty vault on a disposable profile. A device lock or authentication may be needed for protected actions.
- **Sync** opens setup on a disconnected profile. Use a test server and test identities for end-to-end sync. Opening the sheet alone proves only that the entry point works.

## Android life and edges

- On an emulator, rotation (`orientation landscape-left`), dark mode (`settings appearance dark`) and font size (`settings text-size`) keep the page, video position and tree without a reload. If rotation reports “unconfirmed”, compare the screenshot dimensions and return to portrait.
- A video in a tree you switch away from stops. `adb -s $SERIAL shell dumpsys audio` lists no started player for the app.
- Opening a third live view retires the least recently used one (default cap 2). Returning to the retired tree reloads its page from the database.
- Enter `http://canopy-check.invalid/` and check that no visit is stored. When editing a loaded tab’s address, Back restores that page. Starting from **+**, the failed view has no previous page and Back opens the side pane. The last committed ID can stay unchanged in both cases.
- On the offline P7 page, tap **Open popup**. The script’s `window.open` shows **Close popup** over the original page. Check that the current ID stays put and no Popup visit appears. Press Back, then tap **Open link**. This matching `target="_blank"` link opens Linked as a child of the current page. For a `mailto:` handoff the device needs a mail handler.

## Local profiles

Run this on a disposable emulator with a WebView that supports multiple profiles. Use a single fixture port for all steps so every page has the same origin.

1. Open `$A url Profiles` in Personal and tap **Set Personal**. Both the cookie and local storage should read Personal. Bookmark the page.
2. Open the pane, tap the colored initial and choose **Manage profiles**. Create Work. Check for an empty New page and a pane without tabs. Open the same URL. Both values should read empty and the page menu should offer **Bookmark**.
3. Tap **Set Work**, then **Open popup**. Both values in the popup should read Work. Close it and enable **Ask at startup** in **Manage profiles**. Switch back to Personal and check its original tab, values and bookmark.
4. Run `$D open dev.binoui.canopy.debug "$($A url SharedLink)" --relaunch`. The picker should appear first. Choose Work. Check the SharedLink page shows Work and `$A db "SELECT count(*) FROM visits WHERE url LIKE '%/SharedLink'"` returns zero for Personal.
5. In Work, clear cookies and site storage in Settings and reload. Check both values are empty. Switch back to Personal and check both values remain Personal.

## Phone only

Use a connected test phone with a listener-capable WebView. Confirm the callback path from logs. The Pixel 8 emulator with WebView 134 uses classic callbacks. For a navigation change, run P1, P2, P4 and P7 on the phone too. In `$A log`, a view on the listener path logs `observation=Listening` and then `NavigationStarted` and `NavigationCompleted`. The classic path logs `Started` and `HistoryChanged`. Never touch `dev.binoui.canopy` there.
