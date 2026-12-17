# Find in page

GPUI shows a Find panel below the toolbar. CEF highlights matches and reports the active match and total.

## Sub-features

Count, step forward and back, close, and check that Find adds no visits.

## How to get to it (user POV)

Press Ctrl+F. Enter and Shift+Enter step in the field. F6 returns focus to the page. F3 and Ctrl+G continue searching with Shift for reverse. Escape closes Find.

## Driving it with canopy-verify

Preconditions: Loaded Tokio fixture at the top of the page on GPUI. Each standard fixture has eight links containing “linked”.

1. Run `$V db "SELECT count(*) FROM visits" find-before`, `$V key ctrl+f`, `$V type linked` and `$V shot find-first`. Wait for 1 of 8.
2. Run `$V key Return` and `$V shot find-next`. Expect 2 of 8 and the second highlight selected. Use `$V key shift+Return` to return to 1 of 8.
3. Press Escape and capture the cleared page. Run `$V db "SELECT count(*) FROM visits" find-after`. Expect the original count.

## Gotchas

Wait for the result to update before taking each capture. `desktop/check-everyday` also checks the active highlight. GTK uses `find_smoke`.
