# GTK sidebar

The GTK Left layout shows open trees and the active tree’s pages. The sidebar can stay open, shrink to a rail or hide.

## Sub-features

Sidebar modes, hover, row selection and viewport size.

## How to get to it (user POV)

Choose the gear, **Layout → Left**, then **Sidebar → Open**, **Rail** or **Hidden**. Hover the rail to see the tree list. Choose a page from the lower section.

## Driving it with canopy-verify

Preconditions: `$V launch --gtk` with the stress seed, then `$V doctor`. Start in Left and Open.

1. Save `$V shot left-open`. Press Ctrl+4, then Ctrl+3 and compare the selected page with `$V db "SELECT id,title FROM visits JOIN session ON current_id=id" left-current`.
2. Open `$V open "$($V url 'Column proof')"`. Capture the page’s viewport readout. Choose Rail and close the menu. Move over the page, then run `$V hover 20 175` and `$V shot rail-hover`. Check that the flyout covers the page without resizing it.
3. Choose Open and capture the narrower page. Scroll, quit, start and run doctor. Compare the viewport readout and saved mode. In Hidden, use the sidebar toggle to reopen the list.

## Gotchas

Sidebar modes apply to Left. Top has separate [tabs and strip](tabs-and-strip.md). The Column proof fixture records resize, scroll and click events in `fixture.log`. Xvfb only covers X11.
