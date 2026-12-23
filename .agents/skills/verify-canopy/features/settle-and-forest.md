# GTK settle and forest

A tree is in Tabs, Saved for later or History. Pins belong only to Tabs. Leaving Tabs retires its pages and clears its pin. Ctrl+W settles even pinned tabs. Settle keeps its existing toast Undo and Ctrl+Shift+T recovery.

## Sub-features

Settle and undo, forest layouts, History and moving a branch.

## How to get to it (user POV)

Use Ctrl+W to settle a tree, Ctrl+Shift+T to undo, Ctrl+E to open the forest and Ctrl+H for History.

## Driving it with canopy-verify

Preconditions: Run `$V launch --gtk` with the stress seed, then `$V doctor`. Choose **Layout → Top** for tab gestures.

### Canopy

See [Canopy](../../../../docs/canopy.md). Open with Ctrl+E and the Canopy button. From a deep linked page, click the hub, reopen and return through Back to or a folded site. Repeat in Flow and Islands. Switch layouts with the current page in view, then quit, start the same private profile and run doctor to check the remembered choice at Middle. Resize after every start. On a physical touchpad, pinch over a page across both thresholds and back, then check wheel, keys and preset buttons. Pinch delivery cannot be proven on Xvfb. In Islands, check that a three-item chain follows one spoke and that the current tree opens clear of the header and footer. Check all three zooms, current and previous marks, waiting and visited state, showing sizes, hover text, wheel anchoring, native stepped drag, arrows, Enter, Tab containment, Escape and both menus. Non-navigation menu actions keep the map open. Saved trees reopen from the new-tree shelf. Check stored tab order across a restart.

### History

See [History](../../../../docs/forest-history.md). Drive Ctrl+H and select a row to unfold its pages in place. Choose an outline page and confirm the tree reopens there. Check the time, miniature, title, page trail, sites and page count. Drive page-name Find and its marked trail, Escape, When jumps with loading at both edges, site filters and narrow site chips. Check a tall window fills. Drive Reopen, Save for later, Delete, Delete day and Undo. Check captures and download records disappear, bookmarks and files remain, and restored captures are searchable. Delete without Undo persists across restart.

### Move a branch

Open a page's menu, choose **Move to tree…**, and select a tab. Check that the page and its descendants appear in that tree and the current page stays selected if it moved. Open a root's **Merge into tree…** picker and check the warning. After restarting, check the new parent and tree in the private database.

Drag a Later tab onto a tree tab, then drag a tab among the pinned tabs. Open the Canopy map and find the moved page under its new tree. Restart and check the parent and pin order. Use native `canopy-verify drag` gestures.

## Gotchas

Use `$V db "SELECT place,position,pinned FROM tree_state" places` with the schema 24 seed. Check narrow and wide layouts and both themes. Run `tree_places_smoke`, `canopy_smoke` and `forest_history_smoke` through the GTK check script. Keep the owner’s profile untouched.
