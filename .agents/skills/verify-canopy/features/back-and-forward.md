# Back and Forward

Back and Forward follow the focused pane’s navigation. Back stops at a background tab’s starting page.

## Sub-features

Pane controls, keyboard navigation, native page history and tab boundaries.

## How to get to it (user POV)

Use the pane arrows or Alt+Left and Alt+Right. The page menu also offers navigation.

## Driving it with canopy-verify

Preconditions: GPUI with Page windows on.

1. Run `$V open "$($V url Start)"` and `$V shot start`. Read `$V db "SELECT id,title FROM visits JOIN session ON current_id=id" root`. Repeat with a different evidence name after each step.
2. Click link 1. Run `$V key alt+Left` and `$V key alt+Right`. Expect the original Start and Start 1 IDs in turn.
3. Click the pane’s Back arrow, follow link 2, then click Back and Forward. Expect Start 2. Capture both branches in Ctrl+E Map.
4. For a tab boundary, follow the [background tab recipe](waiting-pages.md).

## Gotchas

Forward follows the current path. Map keeps earlier branches. For same-document entries, forms and redirects, run `desktop/check-native-history`.
