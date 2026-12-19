# GTK settle and forest

A tree is in Tabs, Saved for later or History. Pins belong only to Tabs. Leaving Tabs retires its pages and clears its pin. Closing a branch leaves the tree in Tabs. Putting away the whole tree moves it to History, even if it was pinned.

## Sub-features

Settle and undo, forest layouts, History and moving a branch.

## How to get to it (user POV)

While reading, Ctrl+W closes the current trail when possible and gives priority to the next waiting page. Ctrl+Shift+W puts away the whole tree. Use the Undo toast or Ctrl+Shift+T to undo either action. Ctrl+E opens the forest and Ctrl+H opens History.

## Driving it with canopy-verify

Preconditions: Run `$V launch --gtk` with the stress seed, then `$V doctor`. Choose **Layout → Top** for tab gestures.

### Branch or whole tree

1. From Tokio, follow the [waiting link recipe](tabs-and-strip.md) through opening the queued child. Press Ctrl+W. Capture the **Closed branch** notice and check that Tokio stays open. Press Ctrl+Shift+T and compare `session.current_id` with the child ID.
2. Press Ctrl+1 for the pinned Ask HN tree. Run `$V db "SELECT root_id,title,place,pinned FROM tree_state JOIN visits ON root_id=id WHERE title LIKE 'Ask HN%'" before-close`. Expect `tab` and 1.
3. Press Ctrl+Shift+W and repeat the query as `closed`. Expect `history` and 0. Press Ctrl+H and take `$V shot history`. Press Escape and Ctrl+Shift+T. Repeat the query as `reopened`. The same root returns to `tab` with its pin cleared.

### Canopy

See [Canopy](../../../../docs/canopy.md). Open with Ctrl+E and the Canopy button. From a deep linked page, click the hub, reopen and return through Back to or a folded site. Repeat in Flow and Islands. Switch layouts with the current page in view, then quit, start the same private profile and run doctor to check the remembered choice at Middle. Resize after every start. On a physical touchpad, pinch over a page across both thresholds and back, then check wheel, keys and preset buttons. Pinch delivery cannot be proven on Xvfb. In Islands, check that a three-item chain follows one spoke and that the current tree opens clear of the header and footer. Check all three zooms, current and previous marks, waiting and visited state, showing sizes, hover text, wheel anchoring, native stepped drag, arrows, Enter, Tab containment, Escape and both menus. Non-navigation menu actions keep the map open. Saved trees reopen from the new-tree shelf. Check stored tab order across a restart.

### History

See [History](../../../../docs/forest-history.md). Drive Ctrl+H and select a row to unfold its pages in place. Choose an outline page and confirm the tree reopens there. Check the time, miniature, title, page trail, sites and page count. Drive page-name Find and its marked trail, Escape, When jumps with loading at both edges, site filters and narrow site chips. Check a tall window fills. Drive Reopen, Save for later, Delete, Delete day and Undo. Check captures and download records disappear, bookmarks and files remain, and restored captures are searchable. Delete without Undo persists across restart.

### Move a branch

Open a page's menu, choose **Move to tree…**, and select a tab. Check that the page and its descendants appear in that tree and the current page stays selected if it moved. Open a root's **Merge into tree…** picker and check the warning. After restarting, check the new parent and tree in the private database.

Drag a Later tab onto a tree tab, then drag a tab among the pinned tabs. Open the Canopy map and find the moved page under its new tree. Restart and check the parent and pin order. Use native `canopy-verify drag` gestures.

## Gotchas

Use `$V db "SELECT place,position,pinned FROM tree_state" places` with the schema 23 seed. Check narrow and wide layouts and both themes. Run `tree_places_smoke`, `canopy_smoke` and `forest_history_smoke` through the GTK check script. Keep the owner’s profile untouched.
