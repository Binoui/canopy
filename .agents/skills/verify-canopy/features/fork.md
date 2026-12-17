# Fork a tree

Following two different links from the same page leaves two branches in Map and one open tab.

## Sub-features

New session, child navigation, Back, branching and restart.

## How to get to it (user POV)

Use Ctrl+N for a session, follow a link, go Back, then follow a different link. Choose Map beside the session name or press Ctrl+E.

## Driving it with canopy-verify

Preconditions: GPUI with a clean doctor and no fixture page called Repotting.

1. Run `$V key ctrl+n`, `$V type "$(CANOPY_HOST=wiki $V url Repotting)"` and `$V key Return`. Capture the loaded page and locate its links.
2. Click link 1 with `$V click X Y`. Check Repotting 1. Run `$V key alt+Left`, wait for Repotting and click link 2.
3. Press Ctrl+E then 0. Take `$V shot fork-map`. Both cards branch from Repotting. The sidebar has one tab showing Repotting 2.
4. Save `$V db "SELECT v.title,p.title AS parent FROM visits v JOIN visits p ON p.id=v.parent_id WHERE p.title='Repotting' ORDER BY v.created_at" branches`. Expect two children.
5. Press Escape, then `$V quit && $V start && $V doctor`. Check `$V db "SELECT title FROM visits JOIN session ON current_id=id" restored` and reopen Map to confirm both branches.

## Gotchas

Ctrl+T with an active session adds a tab. An address submitted with Ctrl+K and Enter opens a child. Alt+Enter starts a session.
