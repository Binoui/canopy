# GTK tabs and strip

In GTK’s Top layout the tab row switches whole trees. The strip beneath it shows pages of the current tree.

## Sub-features

Tree selection, page navigation, hover previews and waiting links.

## How to get to it (user POV)

Choose **Layout → Top** in the gear menu. Use Ctrl+3 and Ctrl+4 to switch trees. Hover tabs to preview them and click pages in the strip to navigate.

## Driving it with canopy-verify

Preconditions: `$V launch --gtk`, stress seed and a clean doctor. Change the default Left layout to Top.

1. Switch to the keyboard tree with Ctrl+4 and return to Tokio with Ctrl+3. Capture the two rows with `$V shot top` and read `$V db "SELECT id,title FROM visits JOIN session ON current_id=id" tokio`.
2. Hover an inactive tree for the [preview](tab-preview.md). Move over the page to dismiss it.
3. Locate the first link and middle-click it. Capture the strip. Run `$V db "SELECT id,opened_at FROM visits WHERE url LIKE '%depth_1'" waiting`. Expect a blank timestamp.
4. Press Ctrl+Tab and check the shown visit ID against the queued one. Use Alt+Left and Alt+Right to return to the parent and child.

## Gotchas

Use the current screenshot for positions. Changing the layout moves both the header and the links. Run `strip_smoke` or `tabs_smoke` through the GTK check script for detailed coverage.
