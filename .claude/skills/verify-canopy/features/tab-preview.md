# Tab preview

An inactive tree tab opens a preview after a short hover. The preview shows the tree's resting page and its nearby rows, with counts for pages, waiting pages, and sites.

## Sub-features

- The card shows up to seven rows with a picture of the resting page and up to ten without one. It folds branches and counts omitted rows above or below the resting page.
- Clicking the picture opens the resting page. The picture can survive eviction of its page view.
- Moving to another tab retargets the card. The current tab keeps its tooltip.
- Clicking a row opens that page and clears its waiting dot.

## How to get to it (user POV)

- Hover an inactive tab, including an icon-only tab.
- With an inactive tab focused, press Down. Use Up, Down, Home, and End to move, Enter to open a page, or Escape to return to the tab.

## Driving it with canopy-verify

Preconditions: Launch with the stress seed. Run `$V doctor` and capture the tab positions.

1. Hover Bonsai while Tokio is current. Capture the 46-page count, highlighted resting page, and the folded or omitted rows.
2. Point to the keyboard research tab and then an icon-only tab near the right edge. Capture the green waiting count and the card's leftward shift.
3. Point to Tokio and capture its tooltip. Reopen a preview, then click the page outside the card. Check that the page receives the click and the card closes.
4. Use F6 to focus Current, then Shift+Tab until the tab row takes focus. Move to an inactive tab with a horizontal arrow. Use Down, Up, Enter, and Escape in the card.
5. Open a different tree's preview and click a row. Read the committed page from `session.current_id` and the tree's stored rest from `tree_state.last_visit_id`.

6. Scroll a fixture page to a recognisable position. Switch trees, then hover the page's tab. Check for a 300 × 150 picture above the head with the full title and host. Click the picture and check that the stored rest opens.
7. Reduce the window height until fewer than three rows would fit with the picture. Hover the same tab and check that the card shows rows without a picture. Restore the height and repeat in light theme.
8. Run `check.sh "$PWD" tab_preview_smoke` to exercise real view eviction. The test waits for the native release event before checking the picture and clicks it to reopen the resting page.

## Capture diagnostics

Set `G_MESSAGES_DEBUG=canopy-tab-preview` before launch. Inspect `$V log` after leaving a painted page and hovering its tab. Each capture reports the view state, raw allocation, scale, result, JPEG bytes, total stored bytes, and elapsed milliseconds. The isolated verifier uses X11. To check a native Wayland session, start Canopy from the desktop's usual launcher with the same environment variable and inspect its output.

## Gotchas

- A drag, menu, fullscreen transition, or window exit dismisses the card.
- The preview draws over the strip. Use the resting highlight in the card to find the page the tab will open.
