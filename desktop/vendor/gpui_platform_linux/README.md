# Canopy's GPUI Linux patch

This is the Apache-2.0 `gpui_platform_linux` 0.3.0 archive from crates.io,
published from `zed-industries/gpui` at `531fd5df2f7fb9c6f8406f885c5254dfa5755ba9`.
The archive SHA-256 is `661f1ddbc3dd778f083f4bdffc931dfc13ad02c6d4c1b6b434c4b85dbcf12f51`.
The import omits only the standalone Cargo.lock. Canopy uses the workspace lockfile.

The upstream X11 backend reads the same window property for every drag.
A failed or late selection reply can revive a previous file on the next click.
Canopy gives each offer one temporary request window and accepts only a matching,
complete `text/uri-list` of local files. A matching `XdndDrop` sends the
list and final position to GPUI together. Leaving or dropping before the
reply discards the request. The backend keeps the upstream 4 KiB property
read limit and refuses truncated lists. It accepts file offers only as
`text/uri-list` and sends no file events to GPUI before the drop.

Run the X11 state tests from the Canopy workspace with
`cargo test --locked --offline -p canopy-desktop --test xdnd`.
They exercise the offer code in `xdnd.rs` with simulated X11 requests and
replies. Test the integration in `client.rs` with a live X11 source to check
request window cleanup, coordinates, cancellation and replies to the source.
