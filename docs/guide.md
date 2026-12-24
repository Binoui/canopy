# Using Canopy

This guide covers everything Canopy does today, feature by feature. For installing and a first run, see the [README](../README.md).

Open **How trees work** under the search field on the new-tree page for a short introduction. The **×** beside it hides the introduction across restarts. **Settings → Trees → How trees work** or **F1** brings it back and opens it. A green dot means there is a page to visit later.

## Try a fork

1. Press **Ctrl+K**, type an address and press **Enter**.
2. Follow a link to a second page.
3. Use **Back** to return to the first page.
4. Follow another link. Both visits appear under the first page.
5. Close the browser, then start it again with the same data folder. The tree and the current page are kept.

Returning to a page still open preserves its forms, scripts and scroll position. Released pages reload when reopened. A restart restores the recorded scroll position, but not forms or scripts.

A page playing sound is never released to save memory. Wherever its icon appears (its tab, the strip, menus, Canopy) it wears a violet speaker, and in the strip a violet ring. When it is not the page on screen, a violet **playing** button at the right of the strip shows its icon, in any tree. Clicking it goes to that page. With several pages playing, the button counts them and goes to the one shown most recently. The marks follow the sound, so they leave when it stops.

In a page menu, **New branch here** opens the start page with that page selected as the parent. You can type an address to add a child without loading the parent first. A tree's tab reopens the page you were last reading in that tree.

## Find your way around

In the default **Left** layout, the sidebar follows the tree you are reading. A tree takes its name from the search or page that started it. Use the menu beside its name to rename it. Click a page in the outline to return to that visit. The highlighted row is your current page. **+N** reveals just the skipped pages above that row and puts keyboard focus on the first one. **Show whole tree** reveals the full outline and **Compact tree** folds it again.

Click **×** beside a tree name or middle-click the name or its rail icon to close the whole tree. Closing a background tree keeps you on the page you’re reading. **History** at the bottom of the sidebar keeps every page. When you close the last tree, **History** moves to the start page toolbar. Choose **Reopen** to resume where you left off, or press **Ctrl+Shift+T** to undo a close.

Use **Pin page** beside the address to keep a page in the outline as you follow links from it. Pin several pages to keep different starting points handy. Click the pin count next to the tree name to see just those pages and the current page. Select a page to return to the full outline.

Choose **New branch** to open the start page for a separate path in this tree. Pick a bookmark, type an address or search and press **Enter**. Back stops at the first page of this path on this device. To grow the path from an existing page, choose **From current page** or **From pin** under the search field. **New tree** starts a separate task.

**Open trees** appears at the top of the sidebar when you have more than one tree open. The list scrolls independently of the page outline below it. Each row shows the page or site you’ll return to and icons for up to two other sites. Pinned trees appear first. The order stays the same as you switch.

Click a tree to resume where you left off. Hover over a row or press **Right** on it to preview its pages, then choose a page to go straight there. In a narrow window, use the arrow on the row. Click **Open trees** or the current tree heading to search by tree name, page title or site. With focus in the sidebar, **/** also opens search. **Escape** closes the preview, clears a search or returns to the current tree.

Choose **Settings → Layout** to switch between Left and Top. The **Top** layout shows open trees along the top bar and the current tree's pinned and active pages below. Hover over an inactive tab to preview the tree. Open **Whole tree** in the second row to see the map.

In the Left layout, choose how the sidebar rests in **Settings → Sidebar**. Canopy remembers your choice after a restart.

- **Rail** keeps tree icons in a 44 px strip. Click an icon to switch trees. Hover to open the sidebar beside the icons. The icons and page stay in place.
- **Hidden** gives the page the full window width. Use the sidebar button beside Back to open it.
- **Open** docks the 264 px sidebar beside the page. Below 900 px it behaves like Rail.

Each **New tree** opens with **All** bookmarks, newest saved first. Pick a folder or **Unfiled** to narrow the list. Click **Newest first** to switch to **Custom order** in any view. Drag cards in custom order to rearrange them, or drop a card on a folder tab or **Unfiled** to move it.

Click **+ Add** to save an address with an optional title and folder. Hover over a card to edit it or remove it with **×**. You can also right-click the card or use the bookmark button on the page. Select a folder to rename it or delete it along with its bookmarks. **Undo** brings back a removed bookmark or folder.

Below your bookmarks, **Saved for later** shows any trees you set aside. Opening one resumes its last page and takes it off the shelf. **Suggested** offers up to three picks from your history. A page starts a new tree, a tree reopens where you left it, and a path opens its first two pages. Hover to **Keep** a page or the first page of a path as a bookmark, save a tree for later, or dismiss a suggestion permanently with **×**.

The tab row has one Tab stop. **Left** and **Right** move between visible tabs, and **Home** and **End** move to the ends. **Tab** from the current tab reaches **Later** and **Saved text**. **F6** from the strip returns to the page.

Chrome menus take focus when opened. Arrow keys walk menu actions, Home and End move to the first and last action, and Tab stays inside the menu. Escape returns to the trigger. Canopy and saved text also keep Tab inside their overlay and return focus when closed. Focus has a text-coloured outline distinct from selection. Click a strip **+N**, or press **Enter** with it focused, to show the column and focus the current row. **Escape** returns focus to the page.

Window shortcuts require the listed modifiers. Caps Lock and Num Lock do not affect them.

When you type the name of a site Canopy knows, such as `reddit` for `www.reddit.com`, **Enter** opens its home page. Choose a specific page from the results to return to it. If several domains share the name, Canopy highlights a web search. Typing a full address always takes you there directly.

- **Ctrl+K** or a click in the address bar opens the same start page as **Ctrl+T**. The **From** label shows which page a new address or web search will grow from. **Enter** opens the highlighted result. **Alt+Enter** opens it in a new tree. **Escape** returns to the page or control you came from.
- On the start page, **Ctrl+K** selects the search field and keeps your destination. With the field empty, press **↓** to see waiting pages and suggestions.
- **Ctrl+D** bookmarks the current page or removes its bookmark, including while the new-tree page shows over it.
- **Ctrl+L** selects the current address in the same field. Use the clear button to see all your bookmarks.
- **Ctrl+E** or the Canopy button opens the map on the current tree. Choose **Flow** or **Islands** in the header. Canopy remembers the layout after a restart. Wheel or pinch to zoom, drag to move, and click a page or folded site to go there. **Back to** returns to the page you just left. **Ctrl+H** opens **History**. The shortcuts switch between the views and close the one already showing. See [Canopy](canopy.md) and [History](forest-history.md).
- **Ctrl+T** or **+** opens **New tree**. Type or paste to search every bookmark folder, trees, notes, pages, saved text and imported history. Use the arrow keys to choose a result and **Enter** to open it. An exact bookmark name takes priority over a site name. For other words, **Enter** searches with your chosen engine unless a single word starts a bookmark’s name or site. Click **Google** or press **Shift+Enter** to search Google for exactly what you typed. **Escape** clears the search. With the search closed, **Escape**, **Ctrl+W** or the tab’s **×** returns to your previous page.
- **Menu**, **Shift+F10** or right-click on a tab offers **Pin tree** or **Unpin tree**, **Save for later**, **Rename**, **Add a note** or **Edit note**, **Mute tree** or **Unmute tree**, **Put away tree** and **Delete tree**. Pinned tabs are icons at the front of the bar. Save for later removes the tab and keeps its tree on the shelf. Opening it again appends an unpinned tab. The shelf and History menus also let you rename a tree and edit its note. Use **Open** on the shelf or **Reopen** in History to return to the tree. A page's menu ends with **Delete page**, or **Delete branch** when pages were opened from it, or **Delete tree** on a root. In History, hover a page of an unfolded tree for the same button, or press **Delete** on it. Deleting a page removes every page opened from it. If the page on screen goes, Canopy shows the nearest page left above it. Delete removes visits, saved text and download records; bookmarks and files on disk stay. **Undo** restores the last deletion until another delete replaces it. It sits in the forest while the forest is open, otherwise in a six-second toast.
- **Ctrl+W** closes the trail you followed after the last fork, pin or open page. Canopy opens the next unread page in this tree, newest first. If nothing is waiting, you return to the page where the trail began. With the start page or the forest open, **Ctrl+W** closes that surface first.
- The root, pinned pages and pages with open, playing or waiting pages below them stay in the tree. On one of these pages **Ctrl+W** goes straight to the next unread page, checking below you first. To put away a specific branch including everything below it, right-click its first page and choose **Put away branch**.
- **Ctrl+Shift+W** closes the whole tree and keeps it in History. You can also use **Put away tree** in the tree menu or the **×** beside the tree name in the sidebar or tab bar. A tree leaving Open trees loses its tab pin.
- **Ctrl+Shift+T** undoes the latest put-away, Tidy, or tree settle action, even after its toast disappears. The toast shows this shortcut beside **Undo**. Opening a new tree dismisses the visible toast; the shortcut still works.
- **Ctrl+1** to **Ctrl+9** switch to a tab. Shift is also accepted for layouts such as AZERTY.
- **F6** moves focus between the page and the current strip tab. **Left** and **Right** move between visible page tabs. **Enter** activates the focused tab. **Tab** reaches the column button in Hidden mode, **Later**, **Saved text**, and the counts. **Delete** on a Later tab dismisses a queued page or removes the dot from a kept page.
- **Alt+Left**, mouse Back or the Previous tab goes back. Back may open the parent or a step in the page’s own history. **Alt+Right**, mouse Forward or the Next tab opens the most recently shown available child. A kept child can appear here with its dot. **Alt+Up** and **Alt+Down** open siblings and skip dismissed pages and branches you put away.
- **Ctrl+Shift+Tab** switches to the previously shown open tree. Repeating it alternates between the two trees. Settled trees are skipped.
- **Ctrl+Tab** opens the first Later tab. Pages marked for Later below the current page come first, newest first. Marked pages elsewhere in the tree follow, newest first. When there are no Later tabs, it opens the most recently read page without a dot, so pressing it again flips between the two. Keep holding **Ctrl** after pressing **Tab** to see a filmstrip. Press **Tab** again to show it immediately and take a step. **You are here** comes first, then up to five Later pages and eight read pages, most recently read first. The selected page appears large above its thumbnail. Pages outside memory show a **Not loaded** card. Use **Tab** or **Right** to go forward and **Shift+Tab** or **Left** to go back. Rest the pointer on a thumbnail to select it, then release **Ctrl** or click to open it. **Delete** dismisses the selected queued page and any queued pages below it. On a kept page it removes the dot. **Escape**, another unrelated key, or leaving the window closes the filmstrip. Put-away branches are left out of the read cards. With the filmstrip closed, **Ctrl+Shift+Tab** switches trees. Queuing a link pulses its tab or the **+N** button once, unless reduced motion is enabled, and announces **Waiting · link text** for 2.6 seconds. Several links queued together show **N waiting from this page**.
- **Ctrl+Shift+E** shows the column and focuses the current row. **Up** and **Down** move between rows. **Home** and **End** move to the first and last row. **Enter** opens the focused page or expands a group. **Delete** does what the row's cross does. **Menu** or **Shift+F10** opens the page menu. **Escape** returns focus to the page and closes the column in Rail and Hidden.
- **Ctrl+R**, **F5**, and **Ctrl+Shift+R** reload the current page. Canopy has no hard reload, so all three perform a plain reload.
- **Escape** closes the open chrome surface first. Next it closes the find bar, then dismisses an error while the chrome has focus, then closes a revealed column, then stops the current load. Each press does one thing. A thin line along the bottom of the strip shows loading progress, including a page loading off-screen before it replaces the one you are reading. The current page menu offers **Stop loading** during a load and **Reload** afterwards. Stopping keeps the last committed page usable.
- **Ctrl+Shift+L** fills the saved login for the page.
- **Ctrl+Shift+V** pastes plain text into a page field, even where the page blocks pasting.
- **Ctrl+F** opens a find bar at the right of the tab row. Matches are highlighted as you type, and the bar shows which one is selected, such as **3 of 12**, or **No matches**. Matching ignores case. **Enter** and **Shift+Enter** in the bar, or **Ctrl+G**, **Ctrl+Shift+G**, **F3** and **Shift+F3** anywhere, go to the next or previous match and wrap at either end. A click in the page does not move the count: the next match follows the one counted. If the page changes and the number of matches with it, the count starts again at the first match. **F6** gives the keyboard back to the page and leaves the bar open. **Ctrl+F** again selects the text in the bar. **Escape** closes the bar and clears the highlights. Find belongs to the page it was opened on: switching pages or loading another document closes it. An address change inside the same document, such as a fragment, keeps it open.
- **Ctrl+Q** quits Canopy.

Drag a tab in the bar to reorder it. A drop among pinned tabs pins it, a drop among other tabs unpins it, and a drop on their border keeps its pin. **Ctrl+Shift+PageUp** and **Ctrl+Shift+PageDown** move the active tab within its pinned or unpinned group. The order survives a restart.

A named tab shows the tree name and the page it opens on. The second line shows the site's address when the tree rests on its first page or the page has the same name as the tree. A small second icon marks a resting page on a different site, even when the tab folds to an icon. While the tree plays sound, the violet speaker takes that corner and the second icon is hidden. The overflow list shows both lines for each hidden tree.

## Change keyboard shortcuts

Open **Settings → Keyboard shortcuts**. Search by command name or key, such as
**reload** or **Ctrl E**. Select a key chip to replace it, or select **Add** and
press the new combination. You can tab or use the arrow keys to reach the
controls. Press **Enter** to start recording and **Delete** or **Backspace** to
remove a focused chip.

If another command uses the combination, **Move it here** transfers it.
Select **Reset** on a row to reclaim all of its default keys. **Reset all**
restores the full set after you confirm. **Escape** and the area outside the
panel back out of the current step, then close the editor. Escape and the
Ctrl+1 to Ctrl+9 tree keys are fixed.

New keys work as soon as you close the editor. A rebound page switcher stays
open while you hold its Ctrl, Alt, or Super modifiers. Release any required
modifier to open the selected page. When the combination has none of those
modifiers, it opens the next page directly.

Canopy stores changed rows in `shortcuts` beside `forest.sqlite3` in your data
folder. To edit it by hand, quit Canopy and use one line per command, such as
`forest = Ctrl+j, F8`. Use an empty right side to clear a command and `#` to
start a comment. Canopy reads the file at startup and shows a summary of
skipped lines in **Settings → Recent errors**.

## Change page size

Press **Ctrl+=** or **Ctrl+plus** to make the page larger, and **Ctrl+-** to make it smaller. Shifted plus works too. The keypad's Add and Subtract keys do the same. Hold **Ctrl** and turn the wheel over the page to change its size one step at a time, from 25% to 500%.

A percentage button appears in the top row when the size is not 100%. Click it, or press **Ctrl+0** or **Ctrl+keypad 0**, to reset to 100%. On AZERTY, **Ctrl+à** and **Ctrl+Shift+0** also reset.

Canopy remembers the size for each site, including after a restart. Pages on the same scheme, host and port share it across trees and waiting pages. Different paths share a size; a different scheme or port has its own. The tabs, strip and forest keep their usual size.

## Act on a page or branch

Hold **Shift** and right-click in the page to open the browser's context menu when the site hides it.

Press **Menu** or **Shift+F10** on a focused page in the strip or column. A right-click opens the same menu. The keys also open menus on saved cards and bookmarks. Its heading shows the page icon and short name. Up and Down move between menu rows, Home and End select the first and last rows, Enter runs the focused row, and Escape returns to the trigger. The same menu offers **Open**, **Open in a new tree**, **New branch here**, and **Copy address**. The remaining rows appear when they apply.

Click **Later** on the current tab, use **Ctrl+Shift+K**, or choose **Keep for later** from a page menu. A green dot marks the page for later. It appears in the Later group when you move on, unless it is the Previous or Next tab. Opening it clears the dot. Its cross, **Delete**, middle click, and **Remove dot** clear the mark and leave the page in its tree.

**Dismiss** marks a queued page as skipped. **Dismiss N waiting** skips queued pages inside a branch. Skipped links disappear from the column, waiting counts, and **Ctrl+Tab**. Their background views stop. Opening a skipped page clears its mark.

Hover over a column row and click its **×** to put the page and its branch away. A queued page's **×** dismisses it. You can also choose **Put away** from the page menu. If you were reading inside that branch, the column returns you to its parent. The first page stays in the tree. The toast says **Put away** and shows the branch name and any pages with dots it contains. Use **Undo** to bring the branch back. If Canopy moved you to the parent, **Undo** also returns you to the page you were reading.

Hover over **Tidy** in the column header to see how many pages it will put away. Click it to put away eligible branches off your current path, including branches below your current page. Branches containing a dot or a page playing sound stay visible. One **Undo** brings back all the pages Tidy put away.

**Move to its own tree** detaches a branch into the last tab. It appears when the branch and its source tree will each have an opened page after the move. The new tree remembers the most recently opened page in the branch, or the page you are reading if it moved with the branch. The moved head is visible again, while settled branches below it stay put away.

**Move to tree…** puts the page and its branch under the first page of a tab you choose. The picker includes eligible tabs behind the overflow arrow. A root's menu offers **Merge into tree…** and explains which tree details the merge drops. Live pages follow the move, and the destination tab becomes active if you are reading a page that moved.

Drag a column row or a Later tab to move its branch. Drop it on a column row or a strip page to move it under that page. Drop it on a tree tab to move it under that tree's first page. To reorder a tree, drag its first page to a gap in the tab row. To move an eligible branch into its own tree, drop it on empty strip space. The branch must contain an opened page, and an opened page must stay in the source tree. Press Escape to cancel a drag.

Settling a tree shows **Settled ‘name’ · N waiting kept**. The toast appears at the bottom of the window for six seconds. **Undo** reopens the tree and returns to the page you were reading. Canopy keeps the links you queued in that tree.

## Resume reading

Open **New tree** with **Ctrl+T**. **Continue** previews up to three open trees. Your most recently read trail comes first. Trees with notes, pins or waiting pages get priority for the other two spots. Select a smaller row to preview another tree. **Resume** returns to the last open page. You can also open the source page or a waiting link directly. When a tree is open on another device, **Continue here** moves it to this device. The page comes with it. Scroll positions stay on each device.

Choose **Add a note** on the preview or in a tree's menu to leave yourself a reminder of up to 160 characters. Search for the note with **Ctrl+K**. Notes sync with the tree when sync is enabled. To remove a note, clear the field and save.

1. Middle-click or Ctrl+click a link to queue it in Later. The source page stays open. Hover over the tab for its title, site, and preview. Click to open it, or click its cross to dismiss it. A hollow dot means the page is out of memory. A full dot means it is loaded.
2. Click a waiting page to read it. The visit keeps its parent and the link's context when it is available.
3. Let **Remember pages** save the text of the open page, or select a passage and press **Ctrl+S**. These live in the **Saved text** menu, on the current tab. **Remember selection** in that menu does the same as Ctrl+S.
4. Close the browser, then start it again with the same data folder.
5. Search a few words of the saved text with **Ctrl+K**. Open a **Saved text** result to read the passage offline, or go back to the source to find the links that are still waiting.

Results cover titles, URLs, saved text and source context. Saved text carries its date. Select reader text and right-click for **Copy**. Reading saved text and loading the live page are two separate actions. In the current page menu, **Return to source page** and **Open source comment** lead back to where the page was found.

Turn off **Remember pages** in the Saved text menu to stop automatic capture. Remembering a selection stays available. **Read saved text** shows the text saved for the current page. Errors stay at the bottom centre of the window until you close them with **×** or press **Escape** while the chrome has focus. Escape closes an open surface or find bar first; a second press dismisses the error. **Ctrl+W** leaves errors visible. A newer error replaces the message; **· N more** opens the list. **Settings → Recent errors** keeps the last ten errors, newest first, with their age and a **Clear** button. A red dot on Settings means there are errors you have not seen in that list. Opening the list clears the dot. Error history lasts until you quit.

Form fields and editable areas are left out of saved text. Visible password forms block automatic capture.

Recovering the comment or permalink depends on the site's DOM. When that context is missing, the parent page is still kept. The imported Chrome corpus stays separate from live browsing.

For a post that appears later in a dynamic feed, select the passage and press **Ctrl+S**. Automatic capture does not keep saving everything that appears while you scroll.

Without `--data-dir`, Canopy keeps its database and WebKit profile in `$XDG_DATA_HOME/canopy`, or in `~/.local/share/canopy`. Canopy starts dark. The gear at the end of the tab row opens the menu. **This page** offers Find, Bookmark, Copy address, Reload and page size. **Trees** offers Back, Forward, New tree, Forest and How trees work. **Settings** offers **Theme**, **Column**, **Keyboard shortcuts**, **Passwords**, **Remember pages**, **Block ads and trackers**, and **Recent errors**. **Quit** closes Canopy. The chrome follows the desktop reduced-motion preference. Right-clicking its background shows no menu. Text fields keep their copy and paste menu.

The theme persists in the `theme_mode` session setting and applies immediately. With **System**, it follows the desktop's dark preference.

## Ads and trackers

Canopy blocks requests to ads and trackers and hides matching page elements by
default. Canopy fetches EasyList, EasyPrivacy, and Liste FR from their publishers
at startup when needed and refreshes each list about once a week. On a fresh
profile, pages can load while the first lists are prepared. YouTube's in-video
ads and cookie banners are outside the scope of blocking.

- Use **Settings → Block ads and trackers** to turn blocking off or on in
  every open page. The change applies to future requests without a reload.
  Hidden elements can reappear the next time the page loads.
- Use **This page → Block on this site** in the same menu to make an exception
  for the site's scheme, host, and port. Canopy reloads the page you are viewing.
  The exception applies to that site in every tree and follows the top page.
  If another site embeds the excepted site, the embedding page's setting applies.

Canopy remembers both switches across restarts.

## Download files

A link to a file Canopy cannot show, such as an archive or a file the site marks as an attachment, is saved instead of opened. **Download Linked File** and **Save Image As** in the page's context menu save too. Canopy does not ask where to save. Files go to your download folder, the XDG download directory or `~/Downloads`, which Canopy creates when it is missing.

Canopy keeps only the last part of the name the site suggests, so a file always lands directly in that folder. It never replaces a file. A second `report.pdf` is saved as `report (1).pdf`. While a download runs, its data sits in a hidden `.canopy-download-…` folder there, and the file appears under its name once it is complete.

A message under the tab row says when a download starts, when it is saved, with its file name, and when it fails, with the reason. A failed download leaves no partial file behind. A download adds no page to your forest and keeps the page you are reading.

A saved file stays attached to the page it was downloaded from. Right-click that page in the column or strip and select **Downloads**.

The list includes each file’s size and when it was saved. Click a file to open it with your desktop's app for that kind of file. The folder button beside it opens the folder it was saved in.

Canopy records where the file was saved and leaves the file there. If you move or delete it, the list says **Moved or deleted**. Canopy notices this the next time it redraws the strip or when you try to open the file. A file whose address you type, or that another app hands to Canopy, attaches to the page on screen. A file saved with no page open is not attached to any page.

Canopy has no list of all downloads yet, and it cannot pause or resume one.

## Read unread mail

Open **Settings → Mail** to control how Canopy checks unread mail. By default, Gmail starts in **Auto** mode and checks only after you visit Gmail in Canopy; switch to **Always check Gmail** to poll on startup or **Off** to disable Gmail. You can also enable external `canopy-mail-*` helpers in **Settings → Mail** or with `canopy --mail-helper NAME` (`canopy --mail-helper off` disables all helpers). Canopy ships reference helpers for [Fastmail (JMAP)](#fastmail-jmap) and [IMAP and Proton Bridge](#imap-and-proton-bridge).

When an active source finds unread mail, the mail button shows the total unread count. Open it to see the newest messages first, under day headings. For multiple accounts, choose **All** or an account tab. The colored dots identify each account. A green dot on a sender tile marks mail that arrived since you last opened the list. If a helper reports that it is locked, open the mail popup and select **Unlock** for that provider.

Canopy gets site sender logos from Google's favicon service for Gmail accounts when you open the list, sending only the sender's site name and caching each logo for 30 days. External mail helpers never contact Google's favicon service and always display letter monograms.

Turn on **Group by sender** to put messages from the same sender together. Select a sender with several messages to expand or fold the group. Canopy remembers your grouping after a restart.

Select a message to open it when the source provides a link. Hover over a message or focus it with Tab to reveal **Mark read** when the source supports it. Select an account at the bottom to open its inbox.

## Sign in with a saved login

When a page asks you to sign in and the vault holds a login for that site, a key button appears in the top row with the account name. Click it, or press **Ctrl+Shift+L**, and Canopy types the user name and password into the page. With several accounts for the site, the button opens a list to choose from. You then sign in yourself: Canopy does not submit the form.

Nothing is filled until you ask. A login is offered only on the exact site it was saved for, with the same scheme, host and port, and never to a frame embedded in the page. On a sign-in that asks for the user name first and the password on the next page, use the button on each page.

The keyring may ask you to unlock it the first time a login is filled. Sign-up and change-password forms are not filled. Fields that a site keeps in a closed component or in a frame are not found.

### Save a login

When you sign in or sign up with a login the active provider does not hold, the key button names the destination once the site has let you in, for example **Save to Canopy vault?** or the active helper's name. For a saved account with a different password, it offers to update the password in that provider. Click the button and confirm the destination to keep the login, choose **Never for this site** to stop Canopy from asking on that origin, or choose **Not now** to let it go. Nothing is saved until you choose. An offer you do not answer goes away after five minutes.

Canopy waits for the page to stop asking for a password before it offers. If the site sends you back to its sign-in page, or nothing happens for a minute, there is no offer. A site that keeps its sign-in form on screen after letting you in gets no offer either.

With **Canopy vault** selected, a login you save stays in the encrypted vault on this computer, next to the ones brought in from Chrome, and replaces the imported copy of the same account. Importing from Chrome again does not bring the old password back.

### Manage saved logins

Open **Settings → Passwords → Manage passwords…** to view and edit logins in the Canopy vault. Search by site or username, add a new login with **Add login**, or edit an existing login's site, username, or password.

Each row lets you reveal the password, copy it to the clipboard, edit it, or delete it. Copied passwords clear from the clipboard automatically after 30 seconds. Deleting a login offers **Undo** in the toast.

Origins where you chose **Never for this site** appear under **Never saved**, where you can remove any origin to re-enable save offers.

Click **Import CSV…** to import standard RFC 4180 password exports from Chrome, Brave, Firefox, Bitwarden, or 1Password (`url`, `username`, and `password` columns). Canopy previews how many logins are new, already exist, or invalid before writing anything, and lets you choose whether to keep existing passwords or overwrite them. Click **Export CSV…** and confirm to save all Canopy vault passwords as an unencrypted plaintext CSV file.

### Keep logins in your password manager

Open **Settings → Passwords** to choose how Canopy handles logins. Canopy lists **Canopy vault** for encrypted storage on this computer, **Off** to stop autofill and save offers, and every executable `canopy-login-NAME` helper found next to Canopy or on `PATH`. Reserved names `vault` and `off`, non-executable files, and backup file suffixes are skipped during discovery.

Switching in **Settings → Passwords** takes effect immediately across the main window and open sign-in popups, with no restart needed. Choosing **Off** stops autofill and save offers while keeping **Manage passwords…** available for Canopy vault entries, the never-save list, and CSV import and export. Existing logins stay with their original provider.

To select a provider from the command line, run:

```sh
canopy --login-helper NAME
```

Pass a helper name or path, `vault` for the built-in vault, or `off` to disable autofill and save offers. The command-line choice takes effect the next time Canopy starts. Canopy uses one active provider at a time. When a helper is active, Canopy vault logins are not offered.

When the external manager is locked, the key button reads **Unlock** with the helper's name. Click it, or press **Ctrl+Shift+L**, and the helper asks for what it needs. The helper decides which of its logins match a page. Canopy asks it only about pages loaded over HTTPS, or from this computer.

#### Bitwarden reference helper

This repository includes `helpers/canopy-login-bitwarden` as an optional reference helper that wraps `bw`, Bitwarden's command-line tool. Install it manually if you want `bw` integration:

```sh
sudo pacman -S bitwarden-cli   # or your system's package for bw
bw login
install -Dm755 helpers/canopy-login-bitwarden ~/.local/bin/canopy-login-bitwarden
```

Once the script is executable on `PATH` or next to Canopy, select **bitwarden** in **Settings → Passwords**, or run `canopy --login-helper bitwarden` for your next session.

The helper asks for your master password in a dialog the first time you unlock in a session. It needs `zenity` or `kdialog` for that dialog, and Python 3. Canopy keeps the session in memory only, so the vault locks again when Canopy quits. Logins you save go to your Bitwarden vault and reach your other devices from there. Changes made on other devices arrive at the next unlock.

`bw` is slow to start. The key button appears about four seconds after a sign-in page has loaded, and unlocking takes about six seconds after you type your password. Logins that ask for the master password again are not offered, because `bw` cannot ask for it.

#### Write a helper

A helper is run once per question, with the question as its only argument. It reads a JSON request on its input and writes a JSON answer on its output.

| Question | Request | Answer |
| --- | --- | --- |
| `get` | `url`, `origin`, `state` | `{"logins": [{"username": "…", "password": "…"}]}` |
| `store` | `url`, `origin`, `username`, `password`, `state` | `{}` |
| `unlock` | `state` | `{"state": "…"}` or `{"cancelled": true}` |

Any answer can instead be `{"locked": true}` or `{"error": "why"}`. `state` is the text the last `unlock` answered, or null. Canopy keeps it in memory only and sends it back with every request, so a helper can hold an unlocked session without writing it to disk. `get` has 30 seconds to answer, `store` 60 seconds, and `unlock` five minutes.

#### Fastmail (JMAP)

`helpers/canopy-mail-jmap` talks to any JMAP server using Python 3's standard library. Install it on your `PATH` and create `$XDG_CONFIG_HOME/canopy/mail-jmap.json` (or `~/.config/canopy/mail-jmap.json`) with non-secret settings:

```sh
install -Dm755 helpers/canopy-mail-jmap ~/.local/bin/canopy-mail-jmap
mkdir -p ~/.config/canopy
cat > ~/.config/canopy/mail-jmap.json <<'EOF'
{
  "session_url": "https://api.fastmail.com/jmap/session",
  "provider": "Fastmail"
}
EOF
```

Enable **Jmap** in **Settings → Mail** or run `canopy --mail-helper jmap`. Open the mail popup and select **Unlock Fastmail** to enter your JMAP API token via `zenity` or `kdialog`. Canopy keeps the token in memory only and never writes it to disk. To supply the token from your keyring without prompting, add `"secret_command": ["secret-tool", "lookup", "service", "fastmail-jmap"]` to `mail-jmap.json`. For non-Fastmail JMAP servers, set `"session_url"`, optional `"inbox_url"`, and optional `"ca_file"` for a custom PEM certificate authority.

#### IMAP and Proton Bridge

`helpers/canopy-mail-imap` talks to any IMAP server using Python 3's standard library. It opens mailboxes read-only with `EXAMINE` and fetches headers and snippets with `BODY.PEEK`, so checking mail never marks unread messages read. Install it on your `PATH` and create `$XDG_CONFIG_HOME/canopy/mail-imap.json` (or `~/.config/canopy/mail-imap.json`):

```sh
install -Dm755 helpers/canopy-mail-imap ~/.local/bin/canopy-mail-imap
mkdir -p ~/.config/canopy
cat > ~/.config/canopy/mail-imap.json <<'EOF'
{
  "host": "imap.example.com",
  "port": 993,
  "security": "tls",
  "username": "you@example.com",
  "provider": "Work IMAP",
  "inbox_url": "https://webmail.example.com/"
}
EOF
```

For Proton Bridge, set `"host": "127.0.0.1"`, `"port": 1143`, `"security": "starttls"`, `"provider": "Proton"`, and `"ca_file"` to the Bridge certificate exported from Proton Bridge's settings. Leave `"inbox_url"` unset if you have no webmail URL; unread rows remain readable and mark-read still works. Enable **Imap** in **Settings → Mail** or run `canopy --mail-helper imap`. Passwords come from **Unlock** (`zenity` or `kdialog`) or an optional `"secret_command"` array and are never written to disk.

#### Write a mail helper

A mail helper is an executable named `canopy-mail-NAME` next to Canopy or on your `PATH`. Enable it in **Settings → Mail** or with `canopy --mail-helper NAME` (`canopy --mail-helper off` disables all helpers). Canopy runs the helper once per verb, with the verb as its only argument, a JSON request on stdin, and a JSON answer on stdout.

| Verb | Request | Answer |
| --- | --- | --- |
| `check` | `{"state": "…" \| null}` | `{"provider": "Fastmail", "capabilities": {"markRead": true}, "accounts": [{"address": "…", "unread": 3, "inbox": "https://…" \| null, "messages": [{"id": "…", "from": "…", "fromAddress": "…" \| null, "subject": "…", "snippet": "…", "issued": 1794906753000 \| null, "link": "https://…" \| null}]}]}` |
| `mark_read` | `{"address": "…", "id": "…", "state": "…" \| null}` | `{}` |
| `unlock` | `{"state": "…" \| null}` | `{"state": "…"}` or `{"cancelled": true}` |

Any verb may instead answer `{"locked": true}` (with an optional `"provider"` label) or `{"error": "why"}`. `state` stays in Canopy's memory only and is wiped when the helper stops or Canopy exits. `check` and `mark_read` have 30 seconds to answer; `unlock` has five minutes. Canopy accepts only `http` and `https` links, caps output at 512 KiB (up to 10 accounts and 50 messages per account), and uses letter monograms for helper senders so sender domains never leave the machine.

## Sign in through a popup

Buttons such as **Continue with Google** open a small window above Canopy. The site's address is shown at the top of the window, so check it before you type a password. When your vault or helper holds a login for the popup's site, the bar at the top offers to unlock or fill it. After you sign in with a new or changed password, the popup offers to save or update the login, or lets you pick **Never for this site** or **Not now**. The window closes by itself when the site is done, or press **Ctrl+W** to close it. Popup windows are not saved in your trees.

A site that opens a window without giving it a size gets a waiting page instead, after the current page, like a link opened with a middle click.

## Import and export

Open **Settings → Import & export…** to import or export bookmarks and read local browser profiles from Chrome, Chromium, Brave, or Firefox.

### Import and export bookmarks as HTML

Canopy reads and writes standard Netscape Bookmarks HTML (`NETSCAPE-Bookmark-file-1`), preserving folder hierarchies, titles, URLs, and add dates. Use **Import bookmarks from HTML…** and **Export bookmarks as HTML…** in **Settings → Import & export…**, or run the CLI commands:

```sh
canopy --import-bookmarks bookmarks.html
canopy --export-bookmarks canopy-bookmarks.html
```

### Import from Chrome, Chromium, Brave, or Firefox

To import from another browser on the command line, run one of:

```sh
canopy --import-chrome [PROFILE]
canopy --import-chromium [PROFILE]
canopy --import-brave [PROFILE]
canopy --import-firefox [PROFILE]
```

When you omit `PROFILE`, Canopy selects the browser's default profile on this computer. Add `--data-dir PATH` to import into a separate data folder. Canopy copies each SQLite database to a temporary snapshot before reading, so your other browser can stay open.

Imports replace previously imported history for that profile and add missing bookmarks while keeping existing Canopy bookmarks intact. **Ctrl+K** shows **Bookmarks** and imported history alongside your forest. Until Canopy has history of its own, the new-tree page offers your most visited imported sites. Imported pages plant no trees and add no tabs.

For Chrome, Chromium, and Brave profiles, Canopy also imports cookies and saved passwords. Cookies reach Canopy immediately if it is running, or at next start, keeping active sessions signed in. Partitioned and expired cookies are skipped. Passwords go into the encrypted Canopy vault protected by your system keyring.

For Firefox profiles, Canopy reads `places.sqlite` (including active WAL files) for history and bookmarks with nested folders. To bring Firefox passwords over as well, export them as CSV from Firefox and import the CSV in **Settings → Passwords → Manage passwords…**.

## Search engine, site permissions, and browsing data

- **Search engine.** Open **Settings → Search engine** to pick DuckDuckGo, Google, Kagi, Brave, or Startpage, or enter a custom URL template containing `%s` for the query.
- **Site permissions.** When a site requests permissions such as camera, microphone, location, or notifications, Canopy prompts you and remembers your choice. Review or revoke grants in **Settings → Site permissions**.
- **Clear browsing data.** Open **Settings → Clear browsing data…** to remove cookies, cache, site storage, or browsing data across all sites, or choose **Clear site data…** in the page menu for the current site. The confirmation names the current host and warns when clearing it can also clear other sites on the same domain.

## Open links from other apps

Pass one or more addresses to open each one as a new tree. The last one is shown, and the others load when you open their tree:

```sh
canopy https://example.org https://www.rust-lang.org
```

When Canopy is already open on the same data folder, a second launch hands its addresses to that window, brings it forward and exits. Without addresses it only brings the window forward. A different `--data-dir` is a separate browser with its own window. Canopy opens only HTTP and HTTPS addresses and refuses anything else with an error.

The installed `canopy.desktop` declares Canopy as a handler for `http` and `https` links. To make Canopy your default browser, run this command after installing it:

```sh
xdg-settings set default-web-browser canopy.desktop
```

`xdg-settings get default-web-browser` shows the current choice. Links clicked in other apps then open in Canopy.

The running window holds a lock on `instance.lock` in its data folder and listens on `instance.sock` next to it. The system releases the lock when Canopy quits or crashes, so a crash never blocks the next start. If the window cannot open the addresses, the second launch prints the reason and exits with an error.

## Notes and images

A note or image can start a tree or sit under any other tab. Open, move, close and reopen it like a page. Closing a tab keeps its content in the tree. Deleting the branch removes it on paired devices too.

On the Linux desktop, press **Ctrl+N** or **Ctrl+T** and choose **Note**, **Image…** or **Paste image**. On Android, tap **+**, choose a new tab or tree, then tap **New note** or **Add image**. Both work offline without an account. The optional GTK fallback can open web pages only.

### Edit a note

The first nonempty line becomes the title. Canopy saves plain text up to 128 KiB when you pause typing. Open the clock on desktop or **History** on Android to restore one of the ten previous autosaves on this device. Several short pauses can fill that history in one sitting. These local edits are separate from the short reminder you can leave on a tree.

If two devices edit the same note offline, both versions stay available. Choose **Review versions** to read them before you decide which to keep. Android also lets you combine the text. A web link you follow from a note opens as its child.

### Keep images available

Import JPEG, PNG, GIF or WebP files up to 32 MiB each. Very large dimensions can exceed the decode limit. Canopy copies the original into the profile and creates a preview. Tabs that use the same bytes share one copy. You can move the source file after import.

With sync on, previews upload automatically. **Upload original images** is on by default. Turning it off stops future original uploads on this device. It leaves existing uploads in place and still sends previews. Each preview and original travels encrypted, separately from your trees. Update the [sync server](../server/README.md) to enable these transfers.

Choose **On demand**, **Wi-Fi only** or **Always** for automatic downloads. Opening an image requests its original. Use **Keep offline** for one image or **Keep session images offline** for a whole group, including new images that join it. These choices apply to this device. An original needs to finish uploading before another device can download it.

**Clear cached images** removes downloaded originals you haven't pinned. It keeps imports and previews. An image upload can wait for storage space while tabs and notes continue to sync.

## Sync across devices

Sync is off by default. Linux and Android can use the same [Canopy sync server](../server/README.md). If your build has no preset address, ask the person who runs your server for the URL. You can also run your own. Canopy encrypts your named sessions, trees, note text, images, bookmarks, Canopy vault logins and reading memory captures on your device before upload, so the server stores only encrypted items and account metadata. Reading memory sync caps each capture at 32 KiB within a 2 MiB aggregate synced capture budget. Larger captures stay on the device where you read them. When the 2 MiB budget fills, older captures prune from sync while local copies remain searchable on the device that saved them.

**Before you upgrade**, back up each profile, update the sync server, then update the paired apps before you open the new desktop version. Older builds cannot open a profile after the upgrade to schema 24.

On first launch the desktop imports existing session folders. If sync is on, it can send those folders right away. An older app pauses all incoming changes from that device, including ordinary tabs, when it reaches a session, note or image that needs sync reader 4. Update the older app to resume.

For both sync codes and email accounts, use the final HTTPS address. Canopy no longer follows redirects. If your old address redirects, ask the server operator for the direct address.

### Connect without an email address

1. Open **Sync** with **Ctrl+Shift+S** on Linux or **Settings → Sync** on Android. Check the server address. You can replace the preset with your own server.
2. On the first device, choose **Create a new sync code** on Linux or **Create** and **Generate sync code** on Android. Save the **server address and code** together in a password manager outside Canopy. Anyone who has both can join and read your synced data, including saved logins.
3. Enter an invite if your server requires one. Confirm that you saved the code to start syncing. Canceling before you confirm leaves the server untouched.
4. On another device, choose **Join** on Android or open **Sync** on Linux. Enter the same server address and paste your own saved code to connect. Never enter a code someone else sent you. That would share your data with them. If the server address is wrong or you mistype the code, Canopy asks you to check both before connecting.

Keep the code. Canopy cannot show it again after setup. If setup was interrupted, try connecting with the saved code before creating another group. A new code starts a separate group. It cannot recover an old one.

### Pair an Android device by QR

On the device that already syncs, open **Sync**. Choose **Pair with QR code** on Linux or **Show pairing QR code** on Android. On the new Android device, open **Settings → Sync → Join → Scan QR code**. Check the server and account before you confirm. Only scan from your own device. Joining shares saved passwords and browsing data with that account.

**Email accounts.** Canopy generates a one-time QR for your existing account. You do not need your password to pair. Anyone with a copy can join once within one minute, even if you hide the QR. Generating a new QR on the same device invalidates the previous one. If your server needs an update, choose **Use email instead** on Android and sign in with your original server, email and password. Creating a sync code would start a separate group.

**Sync code groups.** Enter your saved sync code when prompted. This QR contains the server address and the reusable sync code. It disappears after a minute, but anyone with a copy can join until you replace the code. You can also enter the address and code manually, including when adding a Linux device.

### Replace a sync code

On a connected device, open **Sync** and choose **Replace sync code**. If Canopy asks for a server update, your server operator needs to install the [current server](../server/README.md). Enter the current code and save the proposed replacement outside Canopy. Keep the old one until Canopy confirms the change. Canceling before you confirm leaves the original code active. If the connection drops during confirmation, keep both codes. Try the new one on another device before discarding either.

After a successful replacement, the old code and its QR stop working. This device stays connected. Reconnect your other devices with the new code. Your synced data stays in the same group.

Removing a device stops its current server access. If someone else has the code, replace it too. Neither action erases data already downloaded to another device. Replacing a code changes access to the server. It keeps the same encryption key, so a device that retained the key could still read encrypted items if it obtained them elsewhere.

### Use an existing email account

Choose email sign-in and enter the original server, email and password. Android and the optional GTK desktop also support email registration, password changes and recovery keys. A recovery key restores an email account and preserves its data. An administrator reset code erases the server copy. Neither is a sync code.

Trees open on your other devices appear in Canopy under their device name. Click **Continue here** to move a tree to this device, or open a waiting page from that tree directly.

## Let agents see what is open

`canopy session` prints what the running window shows: the page on screen, each open tree with its pages indented under the page they came from, and the trees saved for later. Marks say which page is shown, which pages are waiting, and which are still in memory.

```sh
canopy session                 # text
canopy session --json          # the same as JSON
canopy session --text          # adds the shown page's visible text
```

Three more commands read past what is on screen. Each takes `--json`, and none of them loads, opens or changes anything.

```sh
canopy session search WORDS...            # past pages: saved text, title, address, link text
canopy session read PAGE [--capture ID]   # a page's text: live if loaded, else saved
canopy session tree PAGE                  # every page of the tree PAGE is in
```

`PAGE` is a page id, as `canopy session --json` and `search` print them. `search` covers open trees, trees saved for later and History. `read` gives the page's text as it is now when Canopy still holds the page, shown or in the background. Otherwise it gives the text saved when you read the page, which exists only for pages read while Settings → Remember pages was on. `tree` also lists the pages of closed branches, marked `closed`.

All of them go through `instance.sock`, so they answer only for a running Canopy on the same data folder and never start one. A window started before a command existed says so, and needs one restart. Only processes running as you can reach the socket. `--text` and `read` give page text, mail included, so give them only to tools you would show those pages to. Coding agents learn the commands from the `canopy-session` skill in `.agents/skills`.

### Let agents open pages and name trees

Four commands change trees, so an agent can leave its sources in your browser as a named tree and put that tree away when it is done. They are off until you turn on **Settings → Let agents change trees**.

```sh
canopy session open ADDRESS...                # each address becomes a new tree
canopy session open ADDRESS... --under PAGE   # each address waits under PAGE
canopy session name TREE NAME...              # "" goes back to the automatic name
canopy session close TREE                     # to History
canopy session save TREE                      # to saved for later
```

None of them changes the page on screen, raises the window or takes the keyboard focus. A new tree is added at the end of the tabs with a dot, and its first page loads when you select the tab. With `--under`, each address becomes a waiting page under `PAGE`, as a middle-clicked link does, and Canopy loads it in the background as memory allows. `open` prints the id of each page. Opening an address that is already directly under `PAGE` gives that page back and adds nothing. `TREE` is the id of a tree's first page.

`close` moves a tree to History and `save` puts it first in saved for later, as the tree card's own actions do, and both sync to your other devices the same way. Its tab leaves the strip and Canopy lets go of the tree's loaded pages. No Undo is offered. To bring the tree back, open it from History or from saved for later. The tree you are in is refused, and so is a tree you are on your way into, a tree with a page playing sound or a tree open on another device. A form question that is open stays open. While you are moving between pages, the command fails with a sentence that says to try again.

While the switch is off, these commands fail with one sentence that says where to turn it on, and nothing is stored. Canopy keeps the switch in the file `agent-writes` in its data folder and reads that file only when it starts. No command and no message on the socket changes it. A program running as you can still edit your files, so the switch guards against an agent that follows the rules, not against a hostile program.

## Sandbox and video

Canopy runs page and chrome processes inside WebKit's Linux sandbox, which needs `bubblewrap` and `xdg-dbus-proxy`. If the sandbox cannot start, WebKit stops with a fatal error. Setting `WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS=1` starts Canopy without it, and Canopy then prints a warning.

NVIDIA's video decoders cannot start inside the sandbox, so on a machine with NVIDIA's driver pages decode video in software. Canopy sets `GST_PLUGIN_FEATURE_RANK` and `WEBKIT_GST_DISABLE_GL_SINK` at startup to keep that video from painting green. A value you set yourself for either variable is kept.
