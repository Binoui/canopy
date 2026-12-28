# Page windows

GPUI can show pages side by side or keep a reference floating. The focused pane receives navigation and has the accent line.

## Sub-features

Add a pane, switch focus, restore a split, float and dock.

## How to get to it (user POV)

Click the split button at the right of the page header or press Ctrl+Alt+S. With two panes, use **Add pane** in the pane’s **…** menu. Click a page or use Ctrl+Alt+Left and Ctrl+Alt+Right to focus it. Drag the pane’s title to move the page, or choose **Move page…** in the **…** menu. A green line under the title marks the focused pane.

## Driving it with canopy-verify

Preconditions: Page windows on in Settings, one loaded pane, no other reference. Use `$V open "$($V url First)"`.

1. Run `$V key ctrl+alt+s`, `$V type "$($V url Beside)"` and `$V key Return`. Capture the two headings and numbered rows with `$V shot split`.
2. Run `$V key ctrl+alt+Left` and `$V db "SELECT id,title FROM visits JOIN session ON current_id=id" left`. Repeat with Right and a new evidence name. Check First then Beside.
3. Run `$V quit && $V start && $V doctor`. Capture both pages and check the focused ID. Compare both IDs to `slots` in `page-splits.json`.
4. In a single-pane session press Ctrl+Alt+F, capture the floating page, then press it again to dock. Check that the visit ID is unchanged.

## Gotchas

With two panes already open, adding a third can open a page picker. See `desktop/check-pane-launcher`, `desktop/check-pane-restore`, `desktop/check-floating-page` and `desktop/check-reference-window`.
