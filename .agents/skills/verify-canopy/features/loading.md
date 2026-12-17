# Loading and Stop

GPUI shows an opening message during pending navigation. Escape can cancel it before the new page commits.

## Sub-features

Pending address, cancellation and retention of the last committed page.

## How to get to it (user POV)

Open a slow address and press Escape while it loads. Dismiss any open overlay first.

## Driving it with canopy-verify

Preconditions: GPUI, a loaded fixture and no open menu or palette. Use Bash for the substitution below.

1. Save `$V db "SELECT current_id FROM session" before-load` and `$V shot before-load`.
2. Run `url=$($V url Slow_page)` then `$V open "${url/\/p\//\/slow\/}"`. The fixture delays headers for 12 seconds.
3. Within that delay take `$V shot pending`, run `$V key Escape` and take `$V shot stopped`. Check for “Opening page…” before cancellation and the original page afterward.
4. Run `$V db "SELECT current_id FROM session" stopped`. The ID should match the first query. Follow a link to check that the page still accepts input.

## Gotchas

Stopping after commit cannot restore the preceding document. `desktop/check-background-audio` exercises cancellation while audio plays. GTK’s Stop action and progress are covered by `loading_smoke`.
