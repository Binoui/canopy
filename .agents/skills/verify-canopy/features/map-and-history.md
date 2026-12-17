# Map and History

Map shows the active session’s branches. History lists closed sessions. Undo restores a recently closed session with its available panes.

## Sub-features

Map search, Fit, opening past visits, closing a session and undo.

## How to get to it (user POV)

Use Ctrl+E or Map, 0 for Fit, arrow keys or Tab to select a result and Enter to open. Use Ctrl+H for History and Ctrl+Shift+T to undo a close.

## Driving it with canopy-verify

Preconditions: GPUI stress seed, clean doctor.

1. Press Ctrl+5 for Bonsai, Ctrl+E and 0. Capture `$V shot bonsai-fit`. Pan by dragging blank space. Run `$V type Lycopene`, capture the matching cards and press Return. Check `$V db "SELECT id,title FROM visits JOIN session ON current_id=id" selected` against the selected card.
2. Run `$V open "$($V url Meadow)"`. After the page loads press Ctrl+Shift+W, then Ctrl+H. Take `$V shot closed`. Run `$V db "SELECT place FROM tree_state JOIN visits ON root_id=id WHERE title='Meadow'" closed`. Expect history.
3. Press Escape, then Ctrl+Shift+T. Expect Meadow and `place='tab'`. Capture the reopened page and repeat the query as `reopened`.

## Gotchas

Ctrl+W closes just the focused tab when others remain. Reopening from History starts a fresh layout. For map interaction and close coverage see `desktop/check-window-map` and `desktop/check-tree`.
