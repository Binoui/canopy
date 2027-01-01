# Keep CEF for Canopy desktop

On 1 January 2027, Benji chose the Chromium Embedded Framework (CEF) for production and active desktop development. The 30 December maintenance-only freeze is over. Build new desktop features on CEF.

This supersedes earlier guidance to move to CanopyCore or a derivative. Work on the CanopyCore DevTools bridge has stopped. ArdiaCore and a Chromium fork are on hold.

## Why keep CEF?

[Ardia's earlier macOS app](https://github.com/ardia-browser/ardia/blob/68f6b61d9049b51d618ad98b06779dcc5b879fd6/docs/architecture-review.md#L214-L236) put its interface inside windows that Chrome owned. It had to adopt Chrome-created tabs and patch CEF to retain POST metadata and bodies. Its external message pump also needed patches.

In Canopy `50fc2e3`, GPUI owns the window. A separate sandboxed helper runs [windowless CEF and its message loop](https://github.com/Binoui/canopy/blob/50fc2e32875fcd9e7e4602690964838f0241501f/desktop/cef/main.cc#L2305-L2369). It sends accelerated frames to GPUI [via DMA-BUF](https://github.com/Binoui/canopy/blob/50fc2e32875fcd9e7e4602690964838f0241501f/desktop/README.md#L557-L559).

In Canopy `917a993` from 30 December 2026, the [URL queue](https://github.com/Binoui/canopy/blob/917a993ad8f2d1adcb42e526f2b92be27ec7e278/desktop/cef/main.cc#L691-L701) turned a new-tab POST into a GET. A CEF 158.0.7 experiment on that revision preserved the POST by keeping Chromium's child browser alive. Canopy now keeps that browser for [new-tab form submissions](../desktop/check-form-tabs) and attaches the result to the visit that submitted the form. Chromium sends the body directly to the site. Ordinary links still use the URL queue.

## What the alternatives showed

With the CanopyCore DevTools bridge on Chrome 158 and 159, typing reached the page behind the screen-sharing picker. Both the X11 and Wayland GPUI shells used a Wayland picker.

Ardia [proposed separate shell and engine processes](https://github.com/ardia-browser/ardia/blob/e22a3b57c03093ef267e08691eee02457b02e873/spec/engine/out-of-process-architecture.md#L3-L19). At `e22a3b5`, the [Linux shell dropped DMA-BUF frames](https://github.com/ardia-browser/ardia/blob/e22a3b57c03093ef267e08691eee02457b02e873/crates/app/src/page_surfaces.rs#L265-L271).

The native Linux experiment used ArdiaCore `engine-5f9cdc9fd28c`, built from `a3f679b`. Two live pages shared one GPUI window and the picker kept typing out of both pages. Chromium ran the UI in its browser process, so a crash in that process would take the shell down too. The picker still said "Ardia Tab".

A new POST result replaced an earlier one in the forward history slot. The [history snapshots](https://github.com/ardia-browser/ardia/blob/a3f679bf5ab594f56192a29b4ac1bded1b45c0c9/crates/ardia-engine/src/types.rs#L604-L613) were identical before and after replacement. Without stable entry IDs, the adapter mapped both results to one visit. The app received no capture state events and couldn't [stop capture](https://github.com/ardia-browser/ardia/blob/a3f679bf5ab594f56192a29b4ac1bded1b45c0c9/engine/desktop-unsupported-ops.json#L255-L259). Chromium's banner could stop sharing on X11.

[Ardia's notice](https://github.com/ardia-browser/ardia/blob/a3f679bf5ab594f56192a29b4ac1bded1b45c0c9/NOTICE#L4-L9) lists GPL-3.0 for the combined app and engine. Canopy uses MIT. How Canopy could distribute that combination remains open. Independent review advised stopping before adoption or a fork.

## When to reconsider

Revisit the decision only when all four conditions hold.

- Ardia ships an out-of-process engine whose Linux shell displays DMA-BUF frames.
- Ardia exposes stable history entry IDs.
- The app receives capture state events and can stop sharing.
- Canopy has resolved the GPL-3.0 distribution question.

## Windows and macOS ports

Distribution on both platforms remains a goal. Expect GPUI external texture patches for IOSurface and Metal on macOS and D3D11 shared handles on Windows. Each port needs IME, trackpad, and popup handling plus an accessibility bridge.

Plan to use Chromium's native sandbox in place of bubblewrap and build CEF ourselves for H.264 and AAC.

On macOS, sign the helper bundles. If offscreen input or accessibility proves unworkable, evaluate native CEF child views.

## Recover the prototypes

The local Preview branch is `t3/keep-the-preview-split-open-through-a` at `c0ea285812bb6612391830ce516a7d30618f1e83`. The coordinator's local `brigade/canopy/` store holds both archives.

| Experiment | Relative path | SHA-256 |
| --- | --- | --- |
| DevTools bridge | `canopy-t13/evidence/T13.tar.gz` | `d112f8ec2a13047b430b3b076534d15a2fbe595cde4c91c29f3a24567837be3d` |
| Native ArdiaCore | `canopy-t14/evidence/T14.tar.gz` | `bed5537c7d1ff8bdb4656af66a551313940379263158c63136beccc47b0d2892` |
