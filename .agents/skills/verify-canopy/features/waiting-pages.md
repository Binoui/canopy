# Background tabs and waiting pages

A queued link appears as another tab with a waiting dot. The current page stays in front until you switch.

## Sub-features

Queue a link, switch tabs and mark the page opened.

## How to get to it (user POV)

Middle-click or Ctrl+click a web link, or choose Read later from its menu. Click the new row or use Ctrl+Tab.

## Driving it with canopy-verify

Preconditions: GPUI. Start a fresh session with `$V open "$($V url Waiting)"`. Wait for the page to load.

1. Take `$V shot before-queue`. Middle-click link 3 with `$V click X Y middle` and take `$V shot queued`. Expect two tabs and Waiting still selected.
2. Run `$V db "SELECT id,opened_at,id=current_id AS shown FROM visits,session WHERE url LIKE '%/p/Waiting_3'" queued`. Expect one row, a blank timestamp and shown = 0. Check the same ID in `sidebar.json`.
3. Press Ctrl+Tab, wait for Waiting 3 and repeat the query as `opened`. Expect a timestamp and shown = 1. Press Alt+Left and check that Waiting 3 stays selected.

## Gotchas

Ctrl+Tab cycles visible tabs. Use a two-tab session to make the destination predictable. For Ctrl+click and closing a background row, run `desktop/check-session-tabs`.
