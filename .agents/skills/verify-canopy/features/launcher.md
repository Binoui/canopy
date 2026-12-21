# New page and Quick Open

GPUI keeps the current session visible while you choose where to open a page. Changing the destination keeps the address you typed.

## Sub-features

Destination selection, address editing, bookmarks and sidebar favorites.

## How to get to it (user POV)

Ctrl+T opens **New page** for a branch. Ctrl+N opens **New page** for a fresh tree. Ctrl+K opens Quick Open. Click a pane title to select its URL in Quick Open. Ctrl+L edits the address in the current tab.

## Driving it with canopy-verify

Preconditions: GPUI stress seed, a loaded page, Page windows on and no existing Separate bookmark.

1. Save `$V db "SELECT count(*) FROM tree_state WHERE place='tab'" before-session`. Run `$V key ctrl+t`, `$V type "$($V url Separate)"` and `$V shot new-tab`. Press Ctrl+N. Check that the address stays in the field and the heading changes to **New tree**.
2. Press Return. The open tree count increases by one. Click the pane title, capture the selected URL and press Escape.
3. Press Ctrl+D then Ctrl+N. Capture the Separate shortcut and save `$V db "SELECT title,url FROM bookmarks" bookmarks`. Right-click the shortcut and choose **Add to favorites**. Check the new row above Sessions and `favorites.json`.
4. Click the favorite. In the session it opens, use Ctrl+T to open the fixture address for Within. Switch to Tokio with Ctrl+3 and click the favorite again. Confirm Within resumes with the same `session.current_id` as before the switch.

## Gotchas

An unanchored favorite can open a fresh session on first use. Launcher pins, bookmarks and favorites have separate storage. See `desktop/check-launcher` and `desktop/check-favorites`.
