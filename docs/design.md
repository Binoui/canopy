# A forest of visits

Canopy keeps the context of a browsing session. A visit has a title, an optional parent and a destination. Its destination is a web page, a note or an image. Each root starts a tree.

On the GPUI desktop, **New tree** (Ctrl+N) starts an independent tree. **New branch** (Ctrl+T) starts a separate navigation history in the current tree. Both open **New page**. Following a link replaces the current visit in that tab, even when a link after Back creates a fork. Opening a background link adds a tab to the same tree. A single tab takes one row. An arrow on the first row folds the linked tabs.

A session is an optional named group of trees. The shared database owns session names and membership. The desktop sidebar caches its ordered list of standalone trees and groups in the profile’s `sessions.json`. Each tree has one place in that list. Dragging a tree onto another creates a session. Grouping and ungrouping preserve visit IDs, parents, tabs, and panes. Dragging an indented branch to another tree moves its subtree under the destination root. The existing `sidebar.json` keeps linked tab order, tree folds, and navigation boundaries. Folds and sidebar positions stay on this device.

Map shows the current tree or all trees in its session. A closed tree stays on the session map while another member is open. Reopening a member from Map or History restores its place. Only navigation adds edges between visits.

On Android, the side pane lists the open trees and sessions of this device. The Rust core keeps its order, folds and tab names in the profile’s `pane-v1.json` and each tree’s ordered visit IDs in `tabs-v1.json`, because a tab can outlive its WebView. Closing a tab leaves the visit on the map. Closing the last tab moves the tree to History. The core arranges the map of a tree or session in rows and levels. The phone sizes and places the cards.

In the GTK Left layout each open tree is a browsing session. The compact outline keeps pinned, active, waiting and playing pages and the forks connecting them. Open trees sits above the outline in tab order. The list and outline scroll independently so switching trees keeps each row in place. Each row shows the resume page or site, its icon and up to two other sites, prioritizing pinned pages. Search and preview fetch the remaining page titles on demand. The Top layout keeps its two rows.

Schema 22 adds a local `visits.branch_start` flag. A separate path in an existing tree stores its first page under the tree root for membership. The GTK outline and Back, Forward and sibling navigation use the logical parent, which is absent at that boundary. Following a link, starting from the current page or starting from a pin creates an ordinary child. A reparenting clears the flag. Tree membership and page pins continue to sync. Other devices see that starting page as a child of the root.

Schema 24 adds a receipt for the one-time desktop session import and a local history of the ten previous note edits. A session has a stable ID. A separate record for each tree lifetime tracks membership. Moving a tree on one device and renaming its session on another are independent writes. An ungrouped tree keeps its pages and history.

The browser stores local destinations as checked identifiers in the visit address column. New web navigations still accept only HTTP and HTTPS. A native pane publishes the selected visit in the same navigation history without loading its content into a web engine. An image address names the digest of the stored bytes. A note address names a document shared across moves and Undo.

Sync reader 4 recognizes the new records. Each writer updates its own note version and records the versions it has seen. Concurrent versions remain available until a user chooses how to combine them. An oversized note collection travels in batches. The server keeps the previous complete snapshot until it can accept a new one.

Each profile stores imported image bytes and previews next to its database in `forest.sqlite3.images`. A hash identifies identical imports. The transfer worker uses account-specific opaque IDs, authenticated encryption and a separate quota. A missing original does not block the rest of the tree. Session pins follow membership on this device. The client can request removal of a synced object after 30 days without a reference, once it has pulled all available changes and verified the known deletions were acknowledged. Imported originals that have never uploaded stay local.

Schema 23 adds an optional `tree_state.note`. A tree's name and note sync independently. Clearing a note writes a null value so the removal reaches other devices.

The GTK start page has a **Continue** list. The most recently read eligible tree leads. Notes, pins and waiting pages give a tree priority for the other two spots. Selecting a preview leaves the cursor and device ownership alone. For a tree on another device the preview uses the newest arrival, the same page that **Continue here** opens.

After A then B, going back to A and following C gives A two children. Visit B stays reachable. Following a URL again can create another visit, because the context has changed.

## SQLite owns the forest and the cursor

The database holds the visits and the foreground cursor. Browser stays the only writer of SQLite. A foreground commit writes the visit, the cursor, the tree's target and the arrival log in one transaction. A hidden commit writes the visit without moving the other three.

Two structures were compared before implementation. The first gave ownership of the state to SQLite. The second also kept a forest in memory. The first was chosen to avoid a second write path and keeping the cursor in sync.

The alternative brought two things to the chosen design. The navigation intent stays explicit until the load actually happens. The tests check the behaviour with WebKit and compare the forest before and after reopening the database.

Schema 12 adds nullable `dismissed_at` and `branch_settled_at` marks to visits. The migration runs in a transaction and preserves version-11 rows. Selection clears dismissal on the selected visit and settlement on every ancestor in the same transaction as the arrival log and cursor. Schema 18 adds nullable `later_at` to store when an opened page was kept for later. Selection clears the stamp on arrival from a different page. The forest projection counts queued and kept dots and excludes dismissed links and settled subtrees. The column groups put-away branches under their parent.

Moving a branch changes only its head's parent and the two tree targets, in one transaction. Moving clears the new root's settled mark and preserves marks below it. Its `tree_state` target is the most recently opened page inside the subtree, ordered by arrival log. The old target moves to the most recently opened page left in the original tree. Native history bindings keep their visit IDs. The existing history guard resolves tree membership against SQLite, so Back cannot cross the detached root.

## An intent comes before a visit

Each view owns its Navigation, its pending load and its current Document. Browser owns no global load. A LoadTicket ties one incarnation of a view to an attempt number. Title, capture, context and scroll callbacks carry the Document they came from and check its epoch before writing. A failed transaction keeps the load and the Document until Finished. Finished abandons an attempt whose commit did not succeed. A same-document completion abandons a rejected commit immediately, because WebKit sends no Finished for it. The live page does not retry commits.

A new navigation records its parent before loading. A restore records the id of the visit to reuse. The live page accepts Started for an issued attempt only after WebKit accepts policy for its requested URL or history item. Earlier Started signals cannot adopt a replacement request. The live page then confirms the URL when the main document loads.
An initial Home Started notification with no document or navigation ticket does
not cancel an address candidate; a queued bootstrap notification may arrive after
Home was stopped. Started notifications for real page navigation retain ownership.

The live page distinguishes an issued request from a started load. Only a started load is stopped and drained before its replacement is issued. The queued replacement retains its own ticket. A same-document request needs no Finished signal. A page-started load cannot adopt a request the live page has not issued.

A return to a live form result is held at navigation policy, before normal history
handling accepts an issue or records a restore. A main-document BackForward POST
or FormResubmitted decision asks “Return to a form result?” in the HTML chrome.
This includes page-cache returns: WebKit exposes the same policy action whether
it will reuse a document or send its form again. First submissions, GET history,
and Canopy's GET-based Reload do not ask. Checkpoint entries with POST provenance
still take the existing GET revival path before this guard.

Frame form-result returns remain an unsupported case. A local no-store fixture
with the WebKit page cache disabled measured BackForward POST policy actions for
iframe-only Back and Forward, main-document Back restoring an iframe POST, and
`history.back()` in either the frame or its parent. NavigationAction supplied no
frame name for these unnamed frames; the fixture identifies the target frame.
An iframe `location.reload()` instead reported Reload GET and sent no POST.

Extending the hold to these actions prevents the POST, but does not provide the
same Cancel contract. Measured iframe-only reproduction:

1. Load a parent with an iframe containing a POST form.
2. Submit it to a no-store result, then navigate that iframe to a GET page with
   a text input. Type a value into the input; save the native current history item.
3. Go Back in the WebView and hold the iframe's BackForward POST policy decision.
4. Click Cancel and ignore the decision. The iframe still displays the GET page,
   but WebKit's back-list position has moved from index 2 to 1, and Forward is
   now available. The cursor remains there after three seconds.
5. Traverse to the saved history item to restore the cursor. The iframe is
   recreated and the typed value is lost, even with no additional network GET.

Main-document Back is worse: the parent has already committed by the time its
iframe's POST policy arrives. Ignoring it leaves the parent selected with an
empty iframe instead of preserving the outgoing page. These are measurements of
an experimental guard, which was removed. Frame support must preserve both the
native cursor and the existing documents before that guard can be enabled;
merely grouping policy decisions cannot undo an already committed parent.

The live view retains one policy decision with a window-unique question number.
Continue takes it out of the slot, runs the ordinary policy handler once, and
uses the decision if that handler leaves it to WebKit. Cancel takes it out and
ignores it, discarding the owning ticket, issue, traversal, response bookkeeping
and continuation. It creates no visit or event and never selects the target.
The chrome defaults focus to Cancel; Escape and the scrim cancel too. Replies
carry the question number, so a delayed reply cannot permit another decision.

A replacement page command cancels the question before registering its own
attempt. It resumes after WebKit restores the native cursor
to the document on screen: Back, Forward and visit picks proceed as Cancel followed
by that command. A main-frame navigation also cancels an older question; iframe
navigation and new-window requests leave it open. Selection, settling, release,
window close and web-process death close the question.

When an owner-requested switch reaches a form result in an older entry of a hidden
live view, Pages selects and shows that view's current document before asking.
This includes Back from a branch to its parent's older entry. Cancel leaves that
document selected and usable; Continue traverses to the form result. The switch
candidate is removed before asking, so neither answer strands a pending candidate.
Other traversals keep loading out of sight until commit. Hidden script returns
and never-seen views still refuse form-result decisions silently.

Tab and Shift+Tab stay inside the question, with a focus guard against controls
behind it. Dialog buttons, Escape and the scrim return focus to the page. A chrome
command that cancels keeps its own focus destination, including the search pill
and palette shortcuts. While held, the forest's selected Document continues to
supply the address, title, strip selection and window title. Chrome has no native
loading indicator; WebKit's provisional URI and loading flag do not supply these
visible fields. Only Continue enters the existing recording path.

Server redirects belong to a single navigation. A reload or a restore does not create a visit. A failure keeps the last recorded position and shows an error.

Persistent ids are ULIDs. URLs are not visit ids. Subresources and embedded frames do not become children. A native Reload is a candidate only when its request URL equals the current document URL. It becomes a restore only at main-frame Started, so an iframe reload cannot suspend document writes. A title updates the visit only while the document URL equals its stored URL.

## GTK and WebKit stay on their thread

This section describes the GTK fallback. See [Desktop platforms](development.md#desktop-platforms) for the GPUI and CEF implementation.

WebKitGTK builds the page view inside a GTK container. wry still builds the chrome view. The native signals tell apart the start, the commit and the failure of a load.

Pages in src/pages/mod.rs owns the window's Browser, PageContext and the branch registry. Ui owns the window, HTML chrome and cookie inbox. It translates navigation intents into Go commands and reads the forest through Pages::read, which exposes only a shared Browser reference. Pages owns settling and startup selection, including blanking the live page when the last tree is settled.

PageContext in src/pages/context.rs holds the page engine as an `Rc<dyn Engine>` (src/pages/engine/mod.rs), with content blocking and the window's page events. The engine is WebKitGTK, in src/pages/engine/webkit/: it owns the content WebContext, its persistent data and cookie manager, favicon database, side fetches, download handler and content rule store. It makes every page view, errand views included. Only that folder, the chrome and src/lib.rs name WebKit's crates; `tests/engine_boundary.rs` checks it. LivePage in src/pages/live.rs asks the engine for each page's view and keeps navigation and native history. Every engine signal on a page view reaches it as a `ViewEvent`, through one observer per view, synchronously and in WebKit's order; GTK input events stay on the view's widget. Its callbacks enter Pages through a weak state reference. A callback guard retains the owner for the entire callback, including reentrant observer calls, and reaches the sole Browser writer. Ui applies cookie batches through Pages with its existing startup gate and serialized drain. The chrome keeps its separate wry context.

Pages keeps branch-palette and path continuations by LoadTicket. A continuation waits for its matching commit, then for that attempt to finish loading. A same-document commit is ready immediately. Once ready, it runs exactly once on a GTK idle after the native document has been bound, even if the page starts another navigation first. The path's second address attaches to the visit committed by its first attempt, including when that page refreshes itself. A native replacement before readiness, a failure of the waiting attempt, an explicit cancellation, blanking, or settling discards it. A Pages command cancels when it starts a new attempt; Back and reload also clear a path continuation when they do nothing. A no-op Back or reload preserves a pending branch palette. Pages issues the path's second address itself, or reports OpenBranchPalette to Ui through its one PageEvent observer.

Downloads find their source with WebKit's download webview lookup. PageContext asks that view's weakly registered state for the visit at transfer start. A transfer retains the context, which reports through a weak Pages reference to record the saved file. Saving and recording do not depend on the source view surviving while the window owner remains alive. Its event sink retains no page. Favicons retains the database and observes database changes and page icon notifications through weak cache references.

Pages clones a live-page handle or observer before calling it. Browser, navigation and continuation borrows end before WebKit or GTK operations or observer callbacks that can reenter. The native adapter clones a document before binding its JavaScript epoch. Read closures contain database queries only. Each live branch has one view. Dropped branches retain in-memory native history checkpoints; visits outside those histories stay in SQLite.

Back uses an entry still present in WebKit's history only when its visit belongs to the current open tree, otherwise the parent in the forest. Page-script and mouse Back cannot reopen a settled tree or cross into another open tree. Back from the blank start page does nothing. The list's changed signals drop the bindings of removed entries and bind same-document entries to their visit. One exception: when a page script adds an entry for another resource (not only another `#part`) within 4 s of a left click or Enter in the page, as YouTube does when a video is opened, that entry becomes a child visit with the route's title. Each press counts for the first added entry only, so routes a page makes on its own, replaceState, and `#part` links stay on the visit. Each entry also keeps its native document group, because a return can move the list before Started. This group tells a return within the same document from a full load, even at an identical URL. A full commit gets a fresh group unless it is a back or forward traversal. A traversal onto an unbound entry falls back to the forest parent. The native cursor is read at changed or Committed, never at notify::uri. A restore only traverses an entry from another native document. On a pushState route, F5 and a visit-node click load the stored visit URL, so neither leaves an attempt waiting for load signals that a same-document traversal never sends. A cold resume reloads the URL and restores the recorded scroll. WebKit's page cache can keep the DOM and the forms of an entry still present.

## Blocking follows the top page

Each content profile has one blocking controller in `PageContext`. It follows
the top-frame load stages of live views, including background views. The live
page's observer hands each stage to blocking before its own handlers. Canopy sets
the destination before it issues a native load. The controller applies the
engine's shared compiled rule sets to each eligible view. Errand views are never
filtered. A site exception uses the same origin definition
as page size. While a form-return confirmation is open, the shown page keeps
its filters. Continue applies the form result's site policy before navigation.

The controller fetches lists through the engine's cookie-free fetch and converts
them on a worker into WebKit's content rule format. The engine's rule store
compiles one list at a time. Each new compiled list has
a fresh identifier. An atomic manifest update publishes successful replacements
together and keeps the previous version of any failed list. Preferences live in
`content-blocking` beside the database. The source files, compiled lists, and
manifest live in the profile's `blocklists/` folder.

The first browsing commands wait for stored lists to open, with a one-second
limit. If the store is empty or unreadable, Canopy starts browsing and adds
the filters when they are ready. Changes to the global switch refit open pages.
A site switch also queues one reload for the document that owned the menu row.

## The chrome is an HTML view above the page

The tabs, strip, column, menus, start page, forest and reader are drawn in a transparent WebView above the page. The chrome loads from the `canopy://` scheme. Rust sends the layout and browsing state over IPC. The document measures the column's row space, fits rows and reports actions and floating input.

`Ui` builds a `WindowLayout` with the window, band, page and column rectangles. Page widgets, scroll restore, the error view, form-return placement and filmstrip all use that geometry. Fullscreen hides the chrome and gives the selected widget the window rectangle. Hidden pages keep their regular allocation.

GTK allocates the chrome to the whole window while the column shows. Rust applies the band and column hit rectangles before changing the column's width in the document. It adds the popup and toast button rectangles reported by the document. Menus and hover cards can paint outside their hit areas. Modal surfaces take input across the window. In Hidden mode at rest, the chrome allocates only the band and any space needed for floating paint. A capture-phase press on the selected page dismisses the Hidden pop-out or a Rail opened by request. The page receives the press.

Window shortcuts are declared in `src/shortcuts.rs`. Each command has a stable ID,
a name, a group, and an ordered list of default combinations or a fixed digit
rule. `ShortcutSettings` loads `shortcuts` beside the database. The active
bindings reserve fixed keys first, then explicit assignments, then available
defaults. Retaining explicit assignments lets an inherited default return when
the entry displacing it is removed. An edit atomically replaces the file before
the window uses the resulting bindings.

The window checks the editor session before dispatching a shortcut. Rust owns
the recording, conflict, and reset confirmation. It checks the session and
revision on each editor action. The window remembers which hardware keys are
down so Enter can activate a chip without recording itself. A GTK
capture-phase pointer press cancels recording before WebKit handles the click.
Fullscreen and form questions can dismiss the editor and take the keyboard.
The filmstrip owns its separate hold and uses the modifiers of the combination
that opened it.

The first active combination supplies each command's primary label. The chrome
receives a separate shortcut projection at startup and after an edit. Frequent
frames refer to commands by ID when they need a label. The CLI formats its help
from the defaults.

Chrome frames carry the current tree, open-tab summaries, waiting pages and the
open palette's scope page. The start page requests its saved and suggested miniature data when shown. The
forest requests its independent value after allocation. `ForestPane` owns Closed or Open and either Canopy or History. History owns Find, its selection anchor and loaded reach. A fresh `Index` derives sites and dated history from the in-memory projection.

The chrome band is 94 px high, including the 52 px strip. `strip::Reading` takes the pending visit when it exists and the committed visit otherwise. For pending visits, Previous is the target's parent. For committed visits, Previous follows the same WebKit history or parent lookup as Back. A native step inside the visit supplies its own title. The page becomes current in the strip before the load completes. A failed load restores the committed strip. The store clears a dot when the page is shown and preserves it on reload.

`strip::Strip` adds the Forward target, the count of other available read children, and two ordered Later lists. `Browser::forward` reads the same arrival log for the strip and for navigation. The last shown available child may be kept. The count includes other dot-free read children. `Waiting` groups dots under the shown page first, then the rest of its tree. Each group starts with the newest dot. The strip and Ctrl+Tab exclude the pages already shown as Previous or Next. When Later is empty, Ctrl+Tab uses the latest dot-free read page.

Rust sends page IDs, faces, pins, and a fit. `StripFit` chooses the visible prefix and the shorter named prefix. Shared CSS widths account for the divider, pin widths, and digits in each count. The strip gives up names from the right, then omits icons behind a count. Both counts open the column and focus its current row. The browser lays the strip out with flex and keeps the playing and mail pins at the right. The strip preserves tab elements by visit ID through selection and fit changes. The existing press and drag guards defer frames until the gesture ends.

The column and strip follow the same pending visit. The Rust slice sends creation-ordered pages, recent showing ranks, visible children, and put-away heads with descendant counts. Dismissed pages pass their surviving children to the nearest visible ancestor. A dismissed root stays in the slice. Put-away heads have one row per parent until the group is expanded. The column flattens chains, indents at forks and keeps the current row in view.

The Column setting is saved in the `column` file beside the database. Rail is the default and reserves 44 px. Hovering opens the 264 px panel alongside the rail. The rail keeps the same buttons and scroll position, and the page keeps its width. Hidden has a toggle at the left of the strip. Open docks at 264 px. `WindowColumn` owns disclosure and rejects pointer reports from old rail sessions. The document keeps opened folds by visit or tree ID for the window session. It folds old off-path branches first, protects recent and playing pages, and folds the older middle of the path last.

The hover preview shows a tab's title, site and saved text excerpt. It sends a numbered preview request so a late result cannot update a different tab. Its paint extends below the band while the native input region stays unchanged. The page menu provides Reload, Stop, source and downloads when available. The Saved text button lives on the current tab.

The column owns group disclosure. Its header counts regular pages before folding and toggles all put-away groups together. A row cross dismisses a queued page or puts the branch away. Closing the current branch lands on its parent, or the nearest visible ancestor if the parent was dismissed. Reopen selects the recorded branch head through the regular restore route.

Tidy skips the current path and protects branches that contain a dot or a playing page. The header and store use the same eligibility walk. The store rechecks the selection and playing pages during the action and stamps all changed heads in one transaction. One Undo record covers the batch. Undo clears only heads carrying the action's mark. The bottom toast receives clicks on its Undo button while the surrounding page still takes input.

The **Show the tree** command keeps the `tree-workbench` ID so existing remaps still work. It opens the column and focuses the current row. Enter opens a row. The docked column keeps the keyboard. In Rail and Hidden the column closes and the page gets the keyboard. Delete invokes the cross. The Menu key and right-click share the page menu. Escape returns focus to the page and closes a transient column. The column and strip share the existing branch move resolver.

Alt+Right chooses the opened direct child with the latest arrival among available branches. Sibling keys exclude dismissed pages and settled branches. Moving a branch clears the settled mark on its head and preserves marks below it. `Browser::move_branch` applies moves in one transaction and rebuilds the forest before committing. The shared resolver also supplies the eligible open trees in the page menu. A move keeps the destination tree's place. Detaching appends an unpinned tab, and merging a root removes its tree state.

The start page, tree cards, and History rows share the miniature renderer in `miniature.rs`.

Tree menus come from `tree_card::acts` for the tree’s stored place. Activation is independent of menu membership. `Place` separates Tabs, Saved for later and History. Schema 16 stores position and tab pin in `tree_state`, with checks rejecting invalid combinations. The schema 15 upgrade stays intact. The schema 16 rebuild preserves `tab_order` within each pin group and removes that column. The column, strip and tab bar share a native drag controller. It holds refreshes until the drag ends. Page drags use the resolver's eligible targets to mark drops in the strip and tab bar. Tab drags send `place-tree` with a before-tree anchor. Keyboard moves in the bar use `Browser::tree_step` and apply `Move::Tabs` within the pin group. `Browser::place_tree` and branch moves use the same place operations. A place change preserves the first settlement time, appends new or reopened tabs, and computes a landing when a tree leaves Tabs. The tab bar draws pinned tabs as icons first and retains the current tab and overflow access when pins exceed available room.

`Browser::delete_trees` hard-deletes History trees and `Browser::delete_branch` deletes a page with its descendants from any place (a root takes its tree, a tab included); both return a memory record with a `DeleteId`. A branch delete moves a tree's last page to the nearest opened ancestor and lands an open tree's window on the nearest unsettled ancestor; Undo puts the last page back. `Pages` owns the last record. Undo restores old integer keys when all are free; otherwise that table’s restored rows receive fresh keys in old order. Capture triggers maintain FTS. Foreign-key coverage tests audit the record against the schema. Runtime deletion drops affected queues, native histories, checkpoints and continuations. Download completion skips records for absent visits. Both deletion and Undo rerank frozen suggestions. The pane’s feedback follows successful replies, with no timer.

[Canopy](canopy.md) and [History](forest-history.md) own their independent values. The map folds only drawn pages of open trees, with current and previous roles independent of memory state. One batch query in `Browser::showings` counts new and return events and reads both the latest event id and latest wall-clock timestamp (`MAX(e.at)`), including reloads, for recency. The previous page follows the post-pending frame's current tree, matching the Ctrl+Tab rule.

`forest_pane/canopy` owns the three zoom levels, dormancy focus (`canopy/focus.rs`), folds, Flow and Islands geometry, dated timeline rails, Fit bounds, in-Canopy Find/Reveal, item bounds, labels, menus, targets and directional neighbours. Root branches older than 48 hours relative to the tree's newest activity (excluding current, previous, playing, waiting, and kept-dot subtrees) group onto local civil day chips when at least two are dormant, preserving an exactly-once partition of drawn pages across items and closed chips. Per-day put-away re-checks tab placement, direct parent, and protection inside one `IMMEDIATE` transaction in `Browser::put_away_dormant_branches`, producing one Undo batch. `Layout` selects left-to-right Flow (with orthogonal rail routes and active-span root alignment) or radial Islands (with untethered rail rows below the island). Middle places labels inline beside the mark so Middle stays shorter than Near on wide hubs. Islands gives each branch a nested angular share weighted by subtree size and item width. Short chains keep their direction. Asymmetric item rectangles, labels and tags set clearance at each band minimum. Ordinary branches choose a compact ellipse and rotation with clear straight edges. After six items, long chains coil within their share; broad leaf fans use arc rows. Islands centres a fitting current tree in its opening room. Both layouts wrap tree rectangles at the resting zoom; only Flow stacks at Near. `Ui` alone owns the layout preference, reads `canopy-layout` beside the database and atomically replaces that file on a choice. Missing, unreadable or invalid files select Flow. The schema stays unchanged. A changed layout brings the current page into view once. The map path does not build the whole-forest History index. The HTML shell is laid out invisibly before its first request, which carries its room. The map painter retains keyed controls and edges, and owns continuous zoom, translation, explicit rAF world-space glides (snapped synchronously by any gesture), flick-gated drag inertia, hover/focus ancestor path tracing, Fit framing, drag suppression and in-map hover text. It rejects obsolete numbered threshold replies and preserves a page's fractional box point through refolding, refresh and resize. The existing press guard holds incoming forest paints until release. A capture-phase GTK zoom gesture is retained by the chrome owner and forwards incremental scale and its centre to the same pointer-anchor path as wheel input. Physical touchpad delivery still requires a desktop trial.

Transient views retain their trigger in a focus-return record. Menus, search, saved text and the forest take focus and contain Tab. Closing returns focus to the trigger, with a stable DOM locator when a refresh replaced it. Tab buttons retain identity across frames. F6 focuses the current tab or returns focus to the page. Left and Right move between visible page tabs. Enter activates the focused tab. Tab reaches secondary controls. Delete dismisses a queued Later page or clears a kept dot. Focus moves to the successor, last Later tab, count, or current tab. Menu and Shift+F10 use the same page menu as right-click.

The tab row and strip use roving focus. Current pages and toggle states use ARIA attributes. The palette keeps DOM focus on its combobox and exposes the selected result through `aria-activedescendant`. Separate live regions announce status and errors.

The chrome suppresses WebKit navigation context menus outside editable fields and selected text. GTK tooltip queries are refused while a chrome layer is open, so cached tooltips cannot cover menus even with a stationary pointer. Tooltips work again after the layer closes.

Rust sizes the active tab first from its title width, icon, padding and settle cross, between 110 and 200 px, capped at the room left after the overflow arrow. Other tabs share the remaining room as titles, down to about six characters with their cross overlaid on hover. Tabs become icons one at a time, farthest from the active tree first, then hide behind the arrow. Icon tabs keep a small green waiting count. The active waiting count sits at the icon corner too, preserving title room. Pinned tabs are 34 px icons first in stored order, with titles in their tooltips. A settle click requires the cross to have been visible under the pointer at press time and a click count of one. The cross draws a 16 px hover shape inside its 24 px hit area. The overflow list includes waiting counts, pin marks and a settle button. Rust remembers the room measured by the view and sends a new tab fit in every frame. The view applies that fit in the same presentation call as the active aria-selected state, without another round trip. Ctrl+Shift+Tab uses the visit log in descending event order to find the most recently shown other open tree. Ctrl+Tab uses the projected current page, the strip's waiting order, and the current tree's read visits from the visit log. Rust keeps the current page separate from the candidates for a quick press. A 160 ms hold or a second Tab opens the filmstrip, adds the current page at the front, and lets the window route keys to the selection. The chrome paints the layout and reports pointer actions by visit and opening ID. Modifier keys are matched by keyval because GDK under Xvfb does not mark them as modifiers. Delete prunes the filmstrip after the page dismissal completes.

Pages resolves each capture to the committed document in a retained WebKit view. Rust checks the document when requesting its snapshot and again before making the picture available. A worker encodes a large JPEG and a smaller thumbnail. The chrome decodes both as they arrive so stepping can show the selected preview on the next paint. The existing chrome scheme serves the opening's pictures from memory with `Cache-Control: no-store`. Closing the filmstrip cancels outstanding requests and drops the opening's pictures.


This choice replaces the GTK and cairo chrome. It costs a second WebKit process, measured at about 124 MB of PSS. The HTML chrome can be reused for a future macOS or Windows port. On Linux, GTK remains the invisible host of both webviews, as in Tauri. The page engine and the host window stay tied to WebKitGTK until the port to macOS and Windows.

## Saved logins are filled on request

A `LoginProvider` answers which accounts are saved for a page, what an account's password is,
and keeps a login. The encrypted vault in `src/logins.rs` is the built-in provider. `Ui` owns
the active provider, so a password manager helper can stand in for the vault, or autofill can
be turned off, without the page or the chrome changing.

A helper in the page's isolated world, src/login_fields.js, finds the sign-in fields of the
top frame, including fields inside open shadow roots. It posts an empty message when they
appear or go away. The live page then asks the helper for its state against the document it
knows, and reports the page address only while that document is still on screen and of the
page's own origin. It asks again when a load finishes, and each new document starts with no
fields. Page script cannot post that message or read the helper.

Ui looks the accounts up and numbers each offer it sends to the chrome. The chrome sends
back the offer number with the chosen row, so a choice made on a replaced offer fills
nothing. The password leaves the provider only then. The live page refuses to fill a
document of another origin, and the helper checks the origin again in the same turn as it
sets the fields. Nothing is filled without that choice, which keeps a hidden form from
collecting a password on load.

The same helper hears the user send a login: a form submission, a press on a button or
Enter in a field, while a password field holds a value. It posts the user name and password
at once, because the document may be gone a moment later. The live page accepts them only
for the origin of its committed document. SaveWatch in src/ui/save_watch.rs holds that
login as a candidate. It offers it when the page reports that it shows no password field
any more, drops it when a new document shows one, and drops it after a minute. Ui then
compares it with the provider: an identical saved login brings no offer, a different
password brings an update. The password is written only when the user accepts, and an
unanswered offer is dropped after five minutes. In the vault, a login saved in Canopy has
its own source and stands in for imported copies of the same account.

A provider answers through a callback, at once or later on the GTK thread, and can answer
that it is locked. `Ui` numbers each lookup and drops an answer that arrives for an earlier
page or an earlier provider. `LoginHelper` in `src/login_helper.rs` is the provider for an
external password manager. It runs an executable named `canopy-login-NAME` once per question,
with JSON on its input and output, through GIO's asynchronous subprocess calls, so a slow
manager never blocks the window. `LoginHelper::discover()` scans the directory beside the
Canopy binary and `PATH` for executable `canopy-login-*` programs, returning `InstalledHelper`
entries while skipping reserved names (`vault`, `off`), non-executable files, and backup
suffixes. The helper decides which accounts match a page, and Canopy asks only about HTTPS
and loopback pages. The text a helper answers at unlock stays in memory and goes back with
each request, which lets a helper keep a session without storing it. The passwords of the last
four lookups stay at hand for the fill that follows.

`ConfiguredProvider` (`Vault`, `Off`, `Helper(String)`) records the user's persisted selection
in the data folder's `login-helper` file, and `ActiveProvider` holds the running provider
instance. `PasswordSettingsView` renders **Settings → Passwords** from the active choice and
the discovered `InstalledHelper` list, emitting `PasswordChoice` (`Vault`, `Off`,
`Helper(String)`) when the user switches providers. Switching updates the active provider
immediately across the main window and every open sign-in popup. The switch clears in-flight
`SaveWatch` candidates and pending offers, bumps the lookup and unlock generation guards so
stale async unlock or lookup responses from the previous provider are ignored, and re-queries
any open login forms under the new provider. In `Off` mode, Canopy makes no fill or save
offers while keeping **Manage passwords…** available for Canopy vault CRUD, search,
never-save management, and CSV import and export. Canopy links no password manager's code.
`helpers/canopy-login-bitwarden` stays in the repository as an optional reference helper
driving Bitwarden's `bw` CLI.

Unread mail uses the same process boundary. MailWatch in src/mail/watch.rs merges snapshots
from MailSource implementations: the built-in GmailSource in src/mail/gmail.rs and any
enabled HelperSource in src/mail/helper.rs. Each mail helper is an executable named
canopy-mail-NAME driven over JSON stdin/stdout via GIO's asynchronous subprocess APIs with
bounded stdout reads, per-verb timeouts, and memory-only unlock state. Helper accounts use
LogoPolicy::MonogramOnly so sender domains never hit external favicon services.

## The MVP1 scope

The first milestone checks navigation, forks and resuming after a restart.

The forest and current-tree layouts and saved-text extraction are built. Summaries and the agent wait for a later milestone. The live page has no generic trait. The [GPUI desktop](../desktop/README.md) uses CEF for page rendering and reopens the existing forest in place.

In-app changes inside web applications remain a separate case. The MVP does not promise to turn every JavaScript state change into a visit.

## Branch registry and switching

Pages owns one selected live branch, hidden live branches ordered by their last
shown stamp, dormant checkpoints, and at most one candidate. The window increments
its own counter at selection. There is no visit-to-branch index and routing never
compares URLs. Routing checks a candidate's pending Restore, the selected document
and history, then hidden live and dormant histories in MRU order. A tree-tab return
uses the most recently shown branch's current document, including hidden redirects;
a specific visit-node selection still requests that historical visit. A view follows
links and forks in place. Queued visits can load in the background under the memory
budget, but become read only on first selection.

Returning to the current document in a hidden live branch selects its existing
Document in Browser's selection transaction, with no load or request. Forms,
JavaScript, scroll and audio survive. A different history entry traverses that
branch's existing native history. Dormant and cold targets use hidden candidates;
only their commit changes the cursor. Cancelled checkpoint revivals keep their
checkpoint. Selected events refresh address, title, loading, Back and login offers;
focus follows the page only if the outgoing page owned it. Selected-document
notifications publish the chrome frame immediately; background changes remain
coalesced. A deferred old cursor frame cannot hide a newly opened chrome editor.

Candidate switches keep the outgoing real page above the incoming page until the
existing snapshot/frame handshake completes, with its one second cap. Returning
to a retained document shows it directly and hides the outgoing view; the live
view already owns rendered content. An initial Xvfb comparison found medians of 17.4 ms for direct live returns and
34.7 ms with the hold, without observed blank pixels in 20 direct returns. After
synchronous chrome bookkeeping, final medians were 17.7 ms live and 239.0 ms dormant. Only real
page views cover pages. After the hold the outgoing page is hidden and retained;
the blank startup view is discarded. Pages::place_view remains the sole owner of
all page allocations, including hidden views, at creation, resize, show and map.

Hidden pages keep running. Their native Navigation records redirects, scripts,
titles, icons and scroll against their own visits. Hidden commits never select a
window visit, and hidden loading, error and login events never reach the chrome.
Tree changes still refresh the forest. Native history is restricted to the page's
own open tree. Hidden script dialogs are dismissed (confirm and beforeunload answer
false; prompt cancels). Permissions and fullscreen are denied; file choosers cancel;
printing is handled without presenting a dialog. New-window links retain the existing
queue-without-selection policy; unhandled WebKit creates have no window factory.
Downloads keep the source view's visit and proceed through PageContext. A dead hidden
web process leaves a checkpoint if possible, otherwise its visits are cold.

The memory budget is one eighth of MemTotal in /proc/meminfo. Set
CANOPY_MEMORY_BUDGET_MB to an integer MiB value before launch to override it (1
forces pressure for desktop checks). Configuration is read once at desktop startup.
Malformed or overflowing CANOPY_MEMORY_BUDGET_MB values print one stderr line naming
the variable and value, then use the default budget. There is no page-count limit. A worker samples PSS plus SwapPss of Canopy and its
own descendants only, following each known process's /proc/PID/task/TID/children
files rather than scanning other processes. Exited processes are skipped; any other
read failure makes the sample incomplete, and no drop follows it.

Sampling starts after a switch or committed navigation settles and every five seconds while hidden pages
exist, and on queued-page admission even with only one live page. Sample starts are at least two seconds apart;
requests during that interval collapse into one trailing sample. GTK uses the fresh complete result to drop the
least recently shown hidden page. It reads is_playing_audio at that decision. The
selected page, candidate, held outgoing page, every audible seen page and any seen page
waiting for WebKit to hand over a download are excluded. A load awaiting its main
response is also protected until policy can distinguish a document from a download. After handover the transfer
survives destruction of its source view.
One budget drop is checkpointed and destroyed at a time across all windows; a
shared permit remains held through the teardown grace. Samples started before a drop are
invalidated. A one second teardown grace follows destruction before sampling again;
protected-only registries wait for the ordinary slow period. Checkpointing uses the
existing scroll capture (500 ms cap), native session bytes and history bindings.
Commands queue during holds or checkpoint capture and drain afterward.

Settling immediately disables the selected page's input and native recording,
mutes its audio, and clears its login offer, including when a landing is still loading. The real page
may remain as the visual cover. All the tree's hidden pages are checkpointed and
destroyed, even if audible. The selected page follows after its landing is shown;
a live landing selects immediately. A retired cover never receives commands.
Addresses, citations, saved pages and Back/Parent wait in the FIFO until the landing
shows; deferred addresses become children of that landing. Reload during landing is
ignored. Visits, trees, new trees and another settle replace the pending landing.
An empty, failed, downloaded or cancelled landing with no replacement falls back to
the start page, clears the cursor and releases the retired cover before draining
commands. Download attribution uses the initiating view's own current visit even
when hidden; a source view never falls back to the window cursor. Settled checkpoints remain available for an
explicit later reopening. A reopening requested during the settled branch's scroll
capture waits for that checkpoint; live landings still select immediately. No
checkpoint is persisted to SQLite.

A checkpoint owns session bytes, native-order entry bindings and current position,
without native objects. Revival validates every position, URL and stored visit URL
before rebinding the newly created item objects. Invalid bindings, absent targets,
fall back to cold GET. Restored POST entries require GET before
native traversal. No checkpoint is written to SQLite. Restart creates only the
cursor's cold page and restores stored scroll.

Revived hidden pages defer scroll restoration until visible. The helper waits for
two equal frame sizes before restoring scroll. WebKit retains scroll for other
history entries; SQLite supplies the checkpoint's current entry. Forms and scripts
are lost when a branch is released. Shared PageContext services survive source-view
destruction. Continuation cancellation checks the owning view's ticket.

Hidden seen pages expose their current Document visit as a live set in the existing
chrome frame. Building it scans hidden handles once (O(hidden pages), no database
queries). The column and tree tabs mark that visit with a grey dot. A tree tab
uses its last visit. The selected page, native back entries, and dormant checkpoints
carry no live mark. The strip and column use a green dot for pages to visit later. Hold completion, pressure removal and hidden process death
notify Changed; candidate history routing and cancellation also notify when a page
leaves or rejoins the hidden registry. Selection, hidden navigation and settling use
existing refreshes.

### Switch cancellation and page Back

Tree and branch settling share one scoped command. Its membership predicate selects queued work, never-seen views, hidden live views, candidates and the selected cover. Putting away a branch from its menu returns to its nearest unsettled ancestor. Ctrl+W closes the unshared trail up to a fork, pin, open or playing page, or the tree root. It preserves any open, pinned, playing or queued descendants. It prefers the next unread page in Waiting order over the ancestor. At a protected page it only advances if a page is waiting. Ctrl+Shift+W puts away the whole tree. Both use the existing checkpoint, retirement and landing path. If startup finds the cursor inside a settled branch whose landing did not commit, it resumes at the nearest unsettled ancestor. The latest settle record keeps the head and the page to reopen until another settle replaces it or Undo consumes it. It reopens the previous cursor when it was inside the target, otherwise the settled tree's last page or the branch head. Ctrl+Shift+T reopens that tree or branch after the six-second toast disappears. Explicitly opening New tree dismisses existing visual feedback so its Undo button cannot intercept start-page controls. Undo clears that head's settle mark and returns through normal visit routing. A return to the retired current page waits for its checkpoint even after Undo clears the mark. It does not recreate released live documents.

Starting a candidate fails all pending foreground work in the old view and invalidates
its asynchronous link decisions. The old committed document remains usable. At
navigation policy, WebKit's user-gesture flag cancels the candidate for a foreground
navigation, including forms and full loads to the current address. Fragment steps
and history state changes keep it. NavigationAction has no main-frame boolean;
Canopy uses its absent target-frame name (or `_top`) as the closest available
signal. Unnamed subframes cannot be distinguished reliably at this point. URI
equality is not a frame signal: the native URI still names the outgoing page.
A page timer, automatic refresh or redirect without a gesture keeps the switch.
Started alone does not establish user intent. Background link commands keep it too.
The new-tree editor stays open across page-driven cursor updates in the outgoing
tree; owner Back, Reload and visit commands uncover the page explicitly. Settling cancels
only a candidate targeting that tree. Settling the last tree creates a fresh home view, so the next branch cannot inherit settled history. Release
keeps valid checkpoints, including those of settled trees.

A restored POST that is current at initial revival is fetched by GET. Its duplicate
native entry is skipped by page Back; the GET drops forward entries, retaining the
back list. A noncurrent restored POST opens by GET in a fresh branch instead of
appending into the revived list. Its Back routes to its forest parent, reviving the
previous branch at that entry. The checkpoint and its forward entries remain dormant;
no form is resubmitted. This preserves the existing current-POST revival behavior.
Back selects the nearest previous page visit, skipping same-page frame and alias
entries. If none exists, it routes to the forest parent. Only when neither exists
may it traverse an earlier same-page state. Mouse Back runs this same command;
mouse Forward runs the tree Forward that Alt+Right uses. Saved captures route by visit identity.
A citation uses its parent's current view only when that parent is the current document;
otherwise it opens a fresh branch with that parent. Failed candidates emit the error
and Loading(false), allowing chrome to refresh.

When a saved capture identifies a more precise citation URL, its visit is routed
first. The existing ticket continuation then opens that citation as a child in the
routed branch, preserving both the capture branch and the previously selected branch.
The URL comparison chooses capture content only; branch ownership still uses visits.

Foreground cancellation returns a request that has not passed policy immediately
to Idle: WebKit sends no Finished when that policy-phase request is stopped.
A policy-accepted or already started load is drained through Finished instead.
Its delayed Started cannot become a new native request or cancel the candidate.
A subsequent user load queues behind that drain with its own ticket. This includes
a policy-accepted load waiting for beforeunload to return.

Pages::place_view owns page allocation and stacking. Every page view, including
hidden candidates and releasing views, uses the content rectangle (window width,
window height minus the fixed 94 px header). Pages stores that rectangle and applies
it at creation, show, map and every resize, without waiting for a container signal.
The widget's size request and Fixed position also equal this rectangle. Thus the
container's own allocation pass agrees with Pages; cover changes and view churn
cannot briefly allocate a different viewport before a corrective handler runs.
The external-policy ScrolledWindow takes the window's allocation independently
of these requests, including when shrinking; page positions do not introduce a
scroll offset.
GTK child visibility unmaps dormant candidates while retaining their visible flag,
so GTK accepts allocations for them; ordinary hide() rejects those allocations.
Expanded chrome covers overlay content rather than shrinking the page viewport.
Chrome stays above every page view, including immediately when a native view maps.
An unchanged forest frame preserves its interactive DOM nodes, so a press and release
can span a refresh without losing the click. renderForest owns that identity rule.
Adding, removing, showing or hiding page views never changes chrome allocation;
its persistent size request still matches the window width and cover height. These
independent allocations let the same GtkFixed preserve both rules.

The Fixed is a CanopyPageStack subclass. GtkFixed draws its private insertion
list even when GDK child windows have been raised into a different order. A
view realized after chrome therefore used to cover an opened forest or palette
while clicks still reached chrome. PageStack uses GtkContainer’s standard draw
propagation and orders its traversal: ordinary pages, the held outgoing page,
then chrome. Chrome explicitly allocates its bounds because wry’s exact-type
GtkFixed check skips subclasses. Pages::place_view supplies those roles and applies the same order
to GDK windows. No widget is reparented or unrealized, and no page image is painted.
The composed root-window pixel case in branch_widget_smoke checks both the opaque
pop-ins and page colour transmitted through their scrims; widget snapshots do
not test this composition.

Nothing but a real page view may cover a page. Canopy never paints an image
over a page or draws into its window. Pages::select_candidate switches bookkeeping,
events, focus and sign-in ownership at commit. Pages::hold_page maps the incoming
view in the same rectangle beneath the outgoing view and below chrome. The
outgoing window remains non-native; PageStack’s traversal draws the real outgoing
widget after the incoming widget and before chrome. The outgoing
window passes pointer input through; the event filter rejects nonselected input.
The commit transfers logical GTK page focus even when the host window is inactive,
without activating that window; global input focus alone cannot identify its focus owner.

The hold ends after an isolated-world script sees a body and two animation frames,
a visible-region snapshot completes (its image is discarded), and one further
animation frame completes. It also ends at 1000 ms, another commit or cancellation,
a queued switch or settle, or unmapping of the incoming view. Pages::end_hold
cancels readiness and removes the cap timer before hiding and retaining the
outgoing page. At most one outgoing view is held. The FIFO drains after the hold;
in-place navigation proceeds when that queue is empty. A short blank after the
cap when a page is busy is accepted. No stale image is retained. Smoke
instrumentation reports Holding, Hidden, Checkpointing and Released independently.
The hold remains bounded by 1000 ms and checkpoint scroll capture by 500 ms;
a memory-policy decision, rather than a switch, now separates those phases.
Pages derives the content rectangle from the host window even when a late Fixed
allocation still reflects the old child requests, preventing a shrink from being
undone by the Fixed's own size-allocate signal.

Response state belongs to a LoadTicket. Only the main response policy decision
that calls download marks that ticket for handover. NativeState::end_response
clears response bookkeeping on replacement or cancellation. No-content responses
end normally and discard empty candidates immediately. Download-started consumes
the matching response metadata and emits completion without a view-wide timer.

Forward cannot leave a POST result opened by GET in a fresh revived branch, because
that fresh native view has no forward history.

### Queued pages loading before first showing

A middle-click queues the visit as before, then Pages admits that session's queued
visit to `Branches::background`, a registry separate from hidden seen pages and
from the switch candidate. `Branches::queued` is a newest-first pending stack;
three loads at most run across windows, from start until first commit. Adopted
pages and committed documents still fetching resources hold no slot. A load with
no document after 20 seconds is silently destroyed without retry.
A weak window registry dispatches the newest eligible pending visit globally. Admission needs
a first complete memory sample. Admission requires that sample plus 256 MiB
for each background start since sampling began, including the proposed start,
fit the budget. Queuing and background commits request a sample, limited to once
per two seconds. Waiting links remain unloaded and are reconsidered newest first
on each sample; admission never drops another page to make room.
The latest over-budget sample blocks admission. Pending work survives switches;
startup does not enroll waiting visits from earlier sessions. Failed and dropped
views are removed without retry.

A never-seen view is muted before loading and uses the same hidden-page refusals
for dialogs, permission, fullscreen, print, file pickers, focus and login offers.
Downloads are refused both at response policy and the context download callback;
204/205 and failures without a document destroy the view silently. Basic-auth
challenges are immediately cancelled. A self-replacing navigation or window.stop()
cancellation preserves an already committed document. Its queued visit is
pinned through script navigation and redirects. Hidden commits update its URL,
title and favicon while preserving NULL opened_at, selection, last visit and the
arrival log. The existing coalesced chrome refresh reads committed background
visits into ChromeFrame::loaded; destruction clears the mark without losing metadata.

The GPUI desktop keeps the same admission rules in `desktop/src/app/background.rs`. The CEF
helper holds the never-seen page: it allows the page's own redirects and icon, refuses
downloads and dialogs, and sends one picture per document for the preview. Opening a page
that is still loading takes over that load. The waiting window (`chrome/waiting.rs`) hangs
from a button that exists only while the current tree has waiting pages. It never takes
focus, folds after four seconds, and stays folded when it would cover the link just used.

Opening a committed background page selects and shows the same view immediately,
records its first opening and arrival, unmutes it and stamps last shown. Opening
before commit transfers the same view to the candidate slot and uses the ordinary
commit hold. Adoption immediately ends background-only refusals: downloads are
saved and recorded, 204/205 follow the cold-open path, and load and certificate
errors are reported. It also unmutes the view; opened_at, current visit, tree last
visit and arrival remain tied to first showing. Cancelling that switch preserves
the request in the background registry. A cold
queued visit retains the existing loading path.

Pressure destroys never-seen views without checkpoints before dropping any seen
page, oldest queued first, ignoring WebKit's audio flag for never-seen pages. The
existing shared drop permit, fresh sample between drops, two-second sampling
limit and teardown grace apply. Settling removes that tree's pending stack entries
and destroys its never-seen views, including an adopted candidate; queueing in a
settled tree enrolls no work. Seen-page checkpoints, holds and revival are unchanged.

Favicon revisions follow the cache's exact hostname, including pages borrowing a
site icon. An arriving icon refreshes retained images on every chrome surface.
Start cards carry miniature icon URLs independently of the current-tree visit
map. Reopening clears the old cards. Rust sends saved trees and bookmarks first;
the view acknowledges two animation frames before asking Rust to rank suggestions.
Forest values carry only the shown view. Canopy lays out the open trees and History lists settled trees. History groups settled trees by local settlement day and starts with twenty rows, extending at either edge on scroll, after a When jump, or to fill a tall window. Its index is transient per call, with no retained History cache. Each row shows its time, miniature, title, page-name trail, sites and page count. Selecting a row unfolds its outline in place, capped at forty pages; choosing a page reopens the tree there. Find matches tree titles, sites and page names and marks matching title and trail text. The When rail jumps by period, and Sites filters by site, with chips on narrow windows. Selected or hovered rows offer Reopen, Save for later and Delete. Delete and Delete day keep Undo available until the next delete or the forest closes. Shared frames omit inactive trees’ page details. Closing clears each view’s state and Delete Undo. The shared parser forwards view-specific messages to the corresponding module, so the two views can evolve independently.

New tree, New branch, the address bar, Ctrl+K and Ctrl+L share one start page and one search field. New tree opens addresses at the root. From a page, addresses grow from the selected page. New branch starts an independent path in the current tree unless the user chooses the current page or a pin as parent. The destination survives clearing the query. Ctrl+L selects the current address. Google uses the selected destination and leaves the configured search engine unchanged.

The empty field shows every bookmark in descending save time across folders. Equal dates retain the user’s order. Custom order uses the stored positions. Switching the sort never writes to the database. Search includes bookmarks across folders, named trees, pages, saved text and imported history. Branches offer only results that can open as a new visit.

The new-tree page shows a collapsed How trees work introduction until its close button updates session.trees_help. Settings and F1 restore the introduction and expand it on the start surface. Rust sends its static lines and legend once when the chrome is ready; the view reuses the page marks and miniature drawing. Admitting a queued link sends its page ID after the new frame. The visible tab or overflow button glows once for 320 ms, with no animation under reduced motion. The queued-link context callback supplies the separate announcement text. HtmlChrome groups feedback from the same current parent within 2.6 seconds.

HtmlChrome owns a session-only error history (newest ten), its unread mark and the count behind the persistent error toast. Reading the list acknowledges the mark; dismissing a toast leaves history. Errors use a lazily created bottom-centred WebKit view, allocated only to the message and its shadow; a persistent error does not extend the main chrome view beyond its usual cover. Only the error buttons enter its input region. The error keeps its own alert live region, and status and settle feedback keep their positions. Error controls and their positions survive replacements during a press. Rust chooses one Escape target: an open surface or modal, the find bar (closed synchronously), an error with chrome focus, then Stop in Ui. Closing find keeps chrome focus when an error remains so a second Escape can dismiss it. Ctrl+W closes a surface or a branch and leaves errors visible.
