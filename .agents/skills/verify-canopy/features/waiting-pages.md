# Background tabs and waiting pages

A queued link appears as another tab with a waiting dot, and in the window that hangs from the waiting button at the top right. It loads behind the current page, which stays in front until you switch.

## Sub-features

Queue a link, switch tabs and mark the page opened. Load the page behind the current one. Preview, open, open beside, drag or close it from the window, and pin the window.

## How to get to it (user POV)

Middle-click or Ctrl+click a web link, or choose Read later from its menu. Click the new row, use Ctrl+Tab, or click it in the window. Point at the waiting button to bring the window back after it folds.

## Driving it with canopy-verify

Preconditions: GPUI. Start a fresh session with `$V open "$($V url Waiting)"`. Wait for the page to load.

1. Take `$V shot before-queue`. Middle-click link 3 with `$V click X Y middle` and take `$V shot queued`. Expect two tabs and Waiting still selected.
2. Run `$V db "SELECT id,opened_at,id=current_id AS shown FROM visits,session WHERE url LIKE '%/p/Waiting_3'" queued`. Expect one row, a blank timestamp and shown = 0. Check the same ID in `sidebar.json`.
3. Press Ctrl+Tab, wait for Waiting 3 and repeat the query as `opened`. Expect a timestamp and shown = 1. Press Alt+Left and check that Waiting 3 stays selected.

## Gotchas

Ctrl+Tab cycles visible tabs. Use a two-tab session to make the destination predictable. For Ctrl+click and closing a background row, run `desktop/check-session-tabs`. For the window and background loading, run `desktop/check-waiting-window`.

The window folds about four seconds after a link arrives and stays folded if it would cover that link. Read later and pages left waiting by an earlier run stay unloaded until opened.
