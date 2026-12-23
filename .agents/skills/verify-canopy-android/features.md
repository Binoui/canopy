# Android journeys

Follow [the Android setup](SKILL.md#boot) once. For the initial counts use `$A install --fresh` in place of `$A install` on a disposable emulator. This erases the debug profile. Keep that profile, the fixture and the same device through the run. Open the debug app with `$D open dev.binoui.canopy.debug` and refresh `$D snapshot -i` before using a ref. The counts in the tabs recipe assume you start it immediately after P2.

Use a new evidence name at each step. Compare IDs when titles change or repeat.

```sh
$A db "SELECT v.id, v.title, p.title AS parent, v.opened_at IS NULL AS waiting, v.later_at, v.dismissed_at FROM visits v LEFT JOIN visits p ON p.id = v.parent_id ORDER BY v.created_at" NN-rows
$A db "SELECT v.id, v.title FROM session s JOIN visits v ON v.id = s.current_id" NN-current
```

## P1. A typed address starts a tree

Fill the start screen’s **Search or type a web address** field with the output of `$A url Repotting`, then run `$D keyboard enter`. Check for a root with no parent. From a loaded page, use the bottom **+** and select **New session** to create another root. Tapping the host at the top edits the current address.

## P2. A tapped link becomes a child

`$D press 'text="A linked page number 1"' --settle`. Proof: `Repotting 1` with parent `Repotting`. On the classic WebView path, look for `Requested`, `Started`, `HistoryChanged` and a frame with the new page ID.

## Open tabs across sessions

1. Follow P1 and P2. The counter on the right stays at one. Tap **Session map** on the left. Both visits appear in the same session. Tap the parent to reopen it. The counter now reads two.
2. Tap **+** and type `$A url Travel`. Switch from **New tab** to **New session** and submit the same address. Open the counter. Expect three tabs in two sessions.
3. Fold the first session and search for `Repotting 1`. Its tab still appears. Choose **Exit search** to restore the previous folds. Use **+** beside the first session to open `$A url Tools`. The counter now reads four. The database shows Tools in the first tree.
4. Close **Repotting 1** with **×**. Check that the counter drops to three and the visit remains in the database. Tap **Undo** and check its position in the list.
5. Close the only tab in Travel. Choose **Open tabs menu → History** and find Travel. Verify `tree_state.place` changed to `history` for its root. Repeat P6 and check the remaining tab titles and count against the list before restart.

## P3. Later and Next

Long-press a link and choose **Later**. The page stays open and the counter goes up by one. Check for an amber dot beside the waiting tab in **Open tabs**. Queue a second link, tap **Session map** and long-press **Waiting · 2** to open the newest waiting page. The count falls to one. Match the visit by ID because its link label changes to the page title on load. Check that the queued rows have `waiting` 1 under the offering page and that the opened row turns 0. For a separate Undo check, save another link for Later, tap **Undo** and check its `dismissed_at`.

## P4. Back

Start on the child reached by tapping a link in P2. Run `$D back --system --settle` to return to its parent. At the tree's first page it shows the Islands. One more back leaves the app, and reopening shows the page, not the Islands. Proof: screenshots and the `NN-current` row after each step.

## P5. Zoom

The bar swipe goes page, Flow map, Islands, and stops at each level. `gesture pinch 0.5` zooms out and `2.5` zooms in. Flow shows the status above each card (**Current**, **Open**, **Visited** or **Waiting**). The snapshot can expose only the icon and title, such as “W, Repotting 1”. Use a screenshot for the status. Islands shows page and waiting counts beside a Map/List switch. Tap a card or island by ref. Proof: screenshots at each level, or a short clip.

## P6. Restart keeps the place

Save `$A tabs before-restart` and the current ID. Run `$D open dev.binoui.canopy.debug --relaunch`, then `$A doctor` and `$A tabs after-restart`. Compare each open root’s `ordered` array. A closed session can still have saved tab IDs. Check the page on screen, the `NN-current` row, the tab count and the order in **Open tabs** against the state before restart.

## P7. Single-page-app routes

**Offline.** Open `$A url Routes` in a new session. Tap **Search**, then **Result**. Each button calls `history.pushState`. Check that Search is a child of Routes and Result is a child of Search. Inspect `$A log 80 routes` for both URL changes on the same view. System Back should return to Search.

**On the web.** With network access, open `https://m.youtube.com`. A fresh profile may show only a search prompt. Search for a topic, wait for results and open a video. Verify the home page, search and video form a parent chain and the final title identifies the video. If a video is available on Home, also test opening it directly.

## Reading and bookmarks

Use a loaded standard fixture such as Tools. Swipe up inside **Page menu** to reveal the lower actions.

- Choose **Find in page** and enter `linked`. Check **1 / 8**, then **2 / 8** after **Next match**. Close Find and check the same current ID.
- With **Remember pages** enabled, choose **Read saved text**. Compare the reader with `$A db "SELECT title,kind,length(body) FROM captures WHERE visit_id=(SELECT current_id FROM session)" saved`. Look for a nonempty page capture.
- Choose **Bookmark**, then **Page menu → Bookmarks**. Use **Actions for Tools → Edit**, set the title to Field notes and the folder to Garden, then save. Check the folder chip and `$A db "SELECT title,url,folder FROM bookmarks" bookmarks`. The bookmark title changes while the page keeps its title.

## Settings and library

Open **Settings** from **Open tabs menu** or the address screen. Select Brave, return to **+** and enter a test query. Check that the search suggestion names Brave, then dismiss the query. Restore the original engine. Swipe up in Settings for more controls.

- **Downloads** shows the local download list. Compare an empty profile with `$A db "SELECT count(*) FROM downloads" downloads`.
- **Clear browsing data** lists cookies, site storage and cached files. Choose **Cancel** to check dismissal without clearing the profile.
- **Passwords** exposes the Canopy vault and its autofill switch. Check the empty vault on a disposable profile. A device lock or authentication may be needed for protected actions.
- **Sync** opens setup on a disconnected profile. Use a test server and test identities for end-to-end sync. Opening the sheet alone proves only that the entry point works.

## Android life and edges

- On an emulator, rotation (`orientation landscape-left`), dark mode (`settings appearance dark`) and font size (`settings text-size`) keep the page, video position and tree without a reload. If rotation reports “unconfirmed”, compare the screenshot dimensions and return to portrait.
- A video in a tree you switch away from stops. `adb -s $SERIAL shell dumpsys audio` lists no started player for the app.
- Opening a third live view retires the least recently used one (default cap 2). Returning to the retired tree reloads its page from the database.
- Enter `http://canopy-check.invalid/` and check that no visit is stored. When editing a loaded tab’s address, Back restores that page. Starting from **+ → New tab**, the failed view has no previous page and Back opens Islands. The last committed ID can stay unchanged in both cases.
- On the offline P7 page, tap **Open popup**. The script’s `window.open` shows **Close popup** over the original page. Check that the current ID stays put and no Popup visit appears. Press Back, then tap **Open link**. This matching `target="_blank"` link opens Linked as a child of the current page. For a `mailto:` handoff the device needs a mail handler.

## Local profiles

Run this on a disposable emulator with a WebView that supports multiple profiles. Use a single fixture port for all steps so every page has the same origin.

1. Open `$A url Profiles` in Personal and tap **Set Personal**. Both the cookie and local storage should read Personal. Bookmark the page.
2. Tap the colored initial and create Work. Check for an empty start page. Open the same URL. Both values should read empty and the page menu should offer **Bookmark**.
3. Tap **Set Work**, then **Open popup**. Both values in the popup should read Work. Close it and enable **Ask at startup** in the profile picker. Switch back to Personal and check its original tab, values and bookmark.
4. Run `$D open dev.binoui.canopy.debug "$($A url SharedLink)" --relaunch`. The picker should appear first. Choose Work. Check the SharedLink page shows Work and `$A db "SELECT count(*) FROM visits WHERE url LIKE '%/SharedLink'"` returns zero for Personal.
5. In Work, clear cookies and site storage in Settings and reload. Check both values are empty. Switch back to Personal and check both values remain Personal.

## Phone only

Use a connected test phone with a listener-capable WebView. Confirm the callback path from logs. The Pixel 8 emulator with WebView 134 uses classic callbacks. For a navigation change, run P1, P2, P4 and P7 on the phone too. In `$A log`, a view on the listener path logs `observation=Listening` and then `NavigationStarted` and `NavigationCompleted`. The classic path logs `Started` and `HistoryChanged`. Never touch `dev.binoui.canopy` there.
