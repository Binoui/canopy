# Sessions and tabs

The GPUI sidebar groups open tabs by session. Following a link replaces the page in one tab. Other visits remain in Map.

## Sub-features

Session switching and folding, tab cycling, moving a tab to a new session, local nicknames, close and undo.

## How to get to it (user POV)

Use Ctrl+1 through Ctrl+9 or F6 and the arrow keys to select a session. Ctrl+Shift+E focuses its pages. F2 renames the selected row. Hover a row for its menu and close button.

Switching sessions leaves the previous session expanded. Click its arrow to fold or expand it. Drag a tab onto **New session** at the bottom of the list to move it.

## Driving it with canopy-verify

Preconditions: Stress seed, GPUI, clean doctor. Read the [profile evidence instructions](../SKILL.md#evidence).

1. Run `$V key ctrl+4` and check for NuPhy Halo75 V2. Capture both sets of tabs with `$V shot expanded`. Click the arrow beside Tokio twice, checking that its tabs disappear and return while NuPhy stays selected. Return with `$V key ctrl+3`. Save `$V db "SELECT id,title,parent_id FROM visits JOIN session ON current_id=id" before-name`.
2. Run `$V key ctrl+shift+e`, `$V key F2`, `$V type "Async internals"` and `$V key Return`. Take `$V shot nickname`. Repeat the query with a new name. The visit stays the same and `sidebar.json` contains the nickname under `labels` for that ID.
3. Start a session with `$V open "$($V url Separate)"`. Press Ctrl+T, run `$V type "$($V url Within)"` and press Return. Save `$V db "SELECT v.title,p.title AS root,v.branch_start FROM visits v JOIN visits p ON v.parent_id=p.id WHERE v.title='Within'" within`. Expect Within, Separate and 1.
4. Check the two IDs in `sidebar.json` under `tabs` for the Separate root. Ctrl+W returns to Separate. Ctrl+Shift+T restores Within. Capture the restored rows.
5. Scroll the sidebar until **Within** and **New session** are both visible. Take `$V shot before-move` and save `$V db "SELECT id,title,parent_id,id=current_id AS shown,(SELECT count(*) FROM tree_state WHERE place='tab') AS sessions FROM visits,session WHERE title IN ('Separate','Within')" before-move`.
6. Use `$V drag FROM_X FROM_Y TO_X TO_Y` from Within to **New session**. Repeat the query as `after-move`. Expect one more session. Within keeps its ID, has no parent and stays selected. In `sidebar.json`, Separate and Within now each have their own entry under `tabs`.

## Gotchas

Use an opened child with another tab in the session for the ID check. Moving the root, a waiting page or the only tab reopens its address as a new visit.

F2 on a session edits `tree_state.name`. A page nickname is local. For tab ordering and persistence run `desktop/check-session-tabs` and `desktop/check-sessions`.
