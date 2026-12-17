# Change page size

Zoom scales the web content and persists for the same scheme, host and port. The percentage button resets it.

## Sub-features

Keyboard, Ctrl+wheel, page menu and per-origin persistence.

## How to get to it (user POV)

Use Ctrl+= or Ctrl+−, Ctrl+wheel over a page, or the page context menu. Ctrl+0 and the percentage button reset the size.

## Driving it with canopy-verify

Preconditions: GPUI stress seed with Tokio loaded at 100%.

1. Run `$V key ctrl+equal`, `$V shot zoom` and `$V db "SELECT origin,percent FROM site_page_scale" zoom`. Expect 110 for the docs origin and larger content.
2. Switch sessions with Ctrl+4. Expect the other site at 100%. Return with Ctrl+3. Use `$V quit && $V start && $V doctor` and check the remembered size.
3. Run `$V key ctrl+0`. Repeat the query as `reset`. Expect the docs row to disappear.
4. Point inside the page. Run `$V keydown Control_L`, `$V wheel 644 500 up`, then `$V keyup Control_L`. Check for 110 again. Click the percentage to reset.

## Gotchas

Map has its own zoom. `desktop/check-everyday` checks the rendered CEF scale through the fixture’s device pixel ratio. `page_scale_smoke` covers GTK.
