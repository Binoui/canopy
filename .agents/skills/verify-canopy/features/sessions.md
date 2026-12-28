# Sessions and tabs

The GPUI sidebar shows standalone tabs by default. Following a link replaces the page in one tab. A background link adds a linked tab to the same tree. A named session groups independent trees.

## Sub-features

Tree and session folding, tab cycling, session membership, local nicknames, close and undo.

## How to get to it (user POV)

Use Ctrl+1 through Ctrl+9 or F6 and the arrow keys to select a tree. Ctrl+Shift+E focuses its pages. F2 renames the selected row. Hover over a tab for its menu and close button.

Ctrl+T starts a branch in the current tree. Ctrl+N starts a fresh tree. Both open **New page**. Right-click empty space to create a session. Point at a session or a tree and click its **+** to add a branch there. Use the arrow beside a tree or a session to fold it without changing pages.

## Driving it with canopy-verify

Start GPUI with the stress seed and run `$V doctor`. Read the [profile evidence instructions](../SKILL.md#evidence).

1. Run `$V key ctrl+4` and check for NuPhy Halo75 V2. Fold and unfold the Tokio tabs while NuPhy stays selected. Return with `$V key ctrl+3`.
2. Run `$V key ctrl+shift+e F2`, `$V type "Async internals"`, and `$V key Return`. Take `$V shot nickname`. Check the current visit ID and its entry under `labels` in `sidebar.json`.
3. Run `$V open "$($V url Trains)"`, `$V key ctrl+n`, `$V type "$($V url Hotels)"`, and `$V key Return`. Save `$V db "SELECT id,title,parent_id,id=current_id AS shown FROM visits,session WHERE title IN ('Trains','Hotels') ORDER BY id" before-group`. Both visits have null parents.
4. Drag Hotels onto Trains. Check that the session appears immediately. Right-click the folder and choose **Rename session**. Type Trip and press Return. Repeat the query as `after-group`. Check that both IDs belong to Trip in `sessions.json`. Hotels stays selected.
5. Press Ctrl+E. Check that the map shows both trees with no connecting edge. Close Hotels and reopen it from the Trip map. Restart, choose **Ungroup** on Trip, and compare the IDs and parents again.

## Gotchas

F2 after F6 edits the tree name. Rename a session from its **…** menu. Names and session membership sync. Session folds, sidebar order and page nicknames stay on this device. Inspect `sync_ledger` rows with `field='workspace'` in the private profile for the shared records. Run `desktop/check-session-tabs` and `desktop/check-sessions` for the private profile checks.
