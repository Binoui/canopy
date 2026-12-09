# Canopy

Press **Ctrl+E** or click **Canopy** at the left of the tabs to open the map. It starts at Middle with the current page in view. The current tree comes first, followed by the other tabs in their stored order. Each tree has its name and page count. Saved and settled trees remain available on the new-tree page and in History.

**You are here** marks the current page. **Back** marks the last other page shown in this tree. The header's **Back to** button returns to that page and closes the map. It can alternate between a conversation and a test opened several pages deep. Returning through a folded site mark opens its most recently shown page, or its first page if none has been shown.

The map distinguishes pages still open, visited pages whose view was released, and waiting pages never opened. A page playing sound gets a violet ring and speaker, and keeps its own item at every zoom level, never folded into its site. A waiting page stays waiting after loading in the background. A page grows with its new and return showings, slowly and up to a cap. Reloads affect recency but do not make it bigger. Rest the pointer on an item for its full title, site, state and showing count, and to highlight its ancestor path back to the tree root.

## Focus and older days

On trees that span several days, root branches untouched for more than 48 hours relative to the tree's newest activity fold onto a dated timeline rail beneath the tree (when at least two such branches exist). Branches holding the current page, the previous page, a playing page, a waiting page, or a kept-for-later dot stay active in the main tree.

Each rail chip names a local civil day, shows its branch and page counts with a miniature branch-depth sparkline, and stays anchored under the pointer when clicked to unfold or fold its branches in place. Unfolded older branches render with muted favicons and dashed edges. Zooming into Near over a closed chip unfolds that day automatically. Right-click or press **Menu** on a day chip to show/hide it or **Put away** every dormant branch from that day in one atomic Undo-able action.

Use the wheel, **+**, **-**, or **Far**, **Middle** and **Near** to zoom. Press **0** or click **Fit** to frame the active tree in the viewport. The point of the page under the pointer stays in place when a site unfolds or folds. Drag to move the map; fast flicks glide to a stop, while precise drags stop where released. A drag does not open a page.

- **Far** folds every connected run on one site into an icon and page count. Both current and previous marks remain visible. Only You are here has a text tag.
- **Middle** keeps runs folded, places labels inline beside each mark so wide hubs stay compact, and names the current page, the previous page, and recently shown pages (shown at least three times within 48 hours of the tree's newest activity). Runs show their site and page count.
- **Near** shows every drawn page with its title, site and state.

## Find in Canopy

Press **/** or start typing to filter open trees in the toolbar's Find box. Matching items stay bright, non-matches dim, and closed day chips display their match count. Press **Enter** in Find to cycle through matches in paint order, automatically unfolding any closed day chip that holds the next match. Press **Escape** once to clear Find, and again to close Canopy.

Flow runs left to right. Far and Middle arrange trees beside and below one another. Near stacks trees. A tree too large to fit can be panned. Put-away branches and dismissed waiting pages stay off the map.

Click a page, a folded mark or a tree name to go there and close Canopy. A tree name resumes its last page. Arrow keys move focus in the requested direction. **Enter** opens the focused item. **Tab** stays in the pop-in. **Escape** closes it. Right-click, **Menu** or **Shift+F10** opens the shared page or tree menu. Actions that do not navigate keep Canopy open.

**Ctrl+H** switches to History. **Ctrl+E** from History switches to Canopy. Pressing the shortcut for the view already showing closes it.

## Choose a layout

The header offers **Flow** and **Islands**. Flow runs each tree left to right. Islands puts its first page in the middle, with branches around it. Children stay within their branch's share of the island. Short chains follow one spoke. After six items, a long chain coils within that share. Islands trees sit beside one another and wrap at every zoom. Larger trees pan at readable sizes.

Switching keeps the current page in view. The choice survives restarts in the `canopy-layout` file beside the database. Missing or unreadable choices start in Flow. The map still opens at Middle each time.

Pinch on a touchpad zooms around the gesture centre. Wheel, keys and zoom buttons remain available. The GTK pinch route needs a trial on a physical desktop; the private X display cannot produce touchpad gestures.
