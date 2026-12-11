# Canopy verification map

The maintained list of user-facing features and how to prove each one in the real window. Read this index, then the feature file that matches your change.

## Baseline

- `$V launch` with the default stress seed, then `$V doctor` with every line `ok`. `$V` is `.agents/skills/verify-canopy/scripts/canopy-verify`.
- Start each recipe from a fresh launch unless it says otherwise. Recipes change the forest (new pages, settled trees), so a second recipe on the same run must not assume the seed is untouched.
- Positions are for the default 1240x800 window. Take a screenshot before trusting one.

## Proof

- A screenshot after the action, and a `$V db` read of the stored result, both saved to the evidence folder.
- Record which entry point you drove. Driving the shortcut does not verify the button, and the reverse.
- A path you could not reach is reported with the command you tried and what was missing, never as verified.

## Feature entry contract

Each feature file opens with an H1 and one paragraph of user-visible behavior, then four H2s in this order: `Sub-features`, `How to get to it (user POV)`, `Driving it with canopy-verify` (starting with `Preconditions:`), and `Gotchas`.

## Features

- [Ads and trackers](./blocking.md) covers first-list preparation, both switches, and restart persistence.
- [Page size](./page-scale.md) covers keyboard and wheel scaling, the reset badge, per-site policy and restart persistence.
- [Fork a tree](./fork.md) covers starting a tree, following links, going back, branching, and keeping the tree across a restart.
- [Tabs and the strip](./tabs-and-strip.md) covers switching trees, strip previews, keyboard navigation, and the counts that open the column.
- [Tab preview](./tab-preview.md) covers tree previews, row selection, keyboard focus, and native input coverage.
- [The column](./column.md) covers rest modes, rail hover, folds, put-away rows, Tidy, keyboard navigation, and native click routing.
- [Later pages](./waiting-pages.md) covers queued links, kept dots, strip overflow, and Ctrl+Tab.
- [Settle and the forest](./settle-and-forest.md) covers settling a tree, undo, and finding it again in the forest view.
- [Back and forward](./back-and-forward.md) covers same-page history, parent and child navigation, and the other-child count.
- [Find in page](./find-in-page.md) covers the find bar: counting matches, stepping, closing, and closing when the page changes.
- [Loading and Stop](./loading.md) covers foreground progress, Escape, and the current page's Stop action.
- [Window shortcuts](./shortcuts.md) covers recording, labels, reset, and restart persistence.
