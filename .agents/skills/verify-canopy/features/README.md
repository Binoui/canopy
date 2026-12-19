# Canopy verification map

Start with [Launch and Doctor](../SKILL.md#launch). Use `V=.agents/skills/verify-canopy/scripts/canopy-verify` from the repository root. Unless a recipe says otherwise, use the stress seed. Check for an untouched seed before reusing a run. Recheck doctor after restarts or surprises.

Save a screenshot and a named `$V db` query for the action. Capture local profile files when they hold the result. Record the entry point you drove and any missing prerequisite. A shortcut does not prove a pointer action. Run `$V cleanup` and confirm the evidence survived.

## GPUI and CEF (default)

Use `$V launch`. The sidebar lists sessions and tabs. Map contains the full visit tree.

- [Sessions and tabs](./sessions.md) covers folding sessions, moving tabs to new sessions, renaming, closing and undo.
- [Launcher and Quick Open](./launcher.md) covers Ctrl+T, Ctrl+N, pane titles, bookmarks and favorites.
- [Fork a tree](./fork.md) checks two branches in one tab and restart.
- [Back and Forward](./back-and-forward.md) checks pane controls and tab boundaries.
- [Background tabs](./waiting-pages.md) checks queued links, waiting dots and Ctrl+Tab.
- [Map and History](./map-and-history.md) covers search, Fit, closing sessions and recovery.
- [Page windows](./panes.md) covers splits, focus, restart, floating and docking.
- [Find in page](./find-in-page.md) checks the active CEF match and total.
- [Page size](./page-scale.md) checks zoom, reset and origin policy.
- [Loading and Stop](./loading.md) checks pending navigation and Escape.
- [Ads and trackers](./blocking.md) checks network filtering, live requests and site exceptions.

For keyboard routing, try Ctrl+E, Escape, then Ctrl+J on a fixture with no downloads. Capture Map and the empty downloads notice. Compare `session.current_id` before and after. GPUI handles these keys directly.

For specialized desktop checks, run the matching script from the checkout root. `desktop/check-themes` covers the theme editor, `desktop/check-everyday` includes downloads, `desktop/check-background-audio` covers background players, `desktop/check-desktop` covers permissions and notifications, and `desktop/check-logins` covers saved logins.

## GTK and WebKitGTK (optional fallback)

Use these recipes only for explicit GTK requests. Launch with `$V launch --gtk`. The default **Left** layout and the optional **Top** layout have different controls. Use the gear to change Layout.

- [Sidebar](./column.md) covers Left with Open, Rail or Hidden.
- [Tabs and strip](./tabs-and-strip.md) covers Top and waiting pages.
- [Tab preview](./tab-preview.md) covers Top hover cards and row selection.
- [Settle and forest](./settle-and-forest.md) covers GTK tree placement, History and moves.
- [Shortcut editor](./shortcuts.md) covers recording, conflicts, reset and persistence.

## Adding a recipe

Start with an H1 and a paragraph of visible behavior. Use the H2s **Sub-features**, **How to get to it (user POV)**, **Driving it with canopy-verify** and **Gotchas** in order. Start the driving section with `Preconditions:`. Index each feature once under its desktop.
