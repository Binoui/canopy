---
name: canopy-session
description: See what the user has open in Canopy, their tree-based web browser, and read what they have read - the page on screen, every open tree with its pages, trees saved for later, the text of any page by id, and a search over past pages. It can also open pages in the background, name a tree and put a tree away, when the user has allowed changes. Use when the user points at something in their browser ("this page", "the article I'm reading", "my open tabs", "what I was looking at", "the docs I have open", "that page I read last week"), when knowing their browsing would answer the question better than a web search, or when the user wants your sources collected in their browser as a named tree.
---

# Canopy session

Canopy is the user's browser. It keeps each tab as a tree of pages: a page opened from another page is its child. `canopy session` asks the running Canopy what it shows. It is read-only, takes about 40 ms, and never starts Canopy. Its `search`, `read` and `tree` commands reach every page Canopy remembers, and are read-only too. Its `open`, `name`, `close` and `save` commands change trees, and work only after the user turns them on in Settings.

```sh
canopy session                # text: shown page, open trees with pages indented, saved trees
canopy session --json         # the same as JSON, for jq
canopy session --text         # adds the shown page's visible text (up to 200,000 characters)
canopy session --json --text
```

Use the plain form first. Add `--text` only when you need what the page says, since it can hold mail, messages or anything else the user is reading. Quote from it only what the task needs.

## Reading the text form

```
Shown: Tokio tutorial · Async in depth — http://docs.example/async
  loading                              (only while the page loads)

Open trees (3):
  1. Ask HN · What are you working on? (21 pages, 14 waiting, pinned)
    Ask HN · What are you working on? — https://news.ycombinator.com/item?id=1
      A Rust browser — https://github.com/...  [in memory]
      Tiny SAT solver — https://...  [waiting]
* 2. Tokio tutorial (10 pages)
    ...
        Tokio tutorial · Async in depth — http://docs.example/async  [shown]

Saved for later (1):
    Trip planning (6 pages)
```

- `*` marks the tree on screen, and `[shown]` the page on screen.
- `[waiting]` is a page opened in the background and not read yet. `[waiting, loaded]` means it is already loaded.
- `[in memory]` is a page read earlier that is still loaded, so going back to it is instant.
- Indentation is the tree: each page sits under the page it was opened from. Siblings are oldest first.
- `Shown: nothing` means the New tree tab or the start page is on screen.
- `Opening: ...` means a load was asked for but has not committed yet.

Settled pages (closed branches) and history trees are left out, as the window leaves them out.

## JSON fields

`shown` (`id`, `title`, `url`, `tree`, `loading`, `path` from the root), `pending` (`{"page": ...}` or `{"new_tree": url}` or null), `tabs[]` (`id`, `name`, `pinned`, `shown`, `waiting`, `last_page`, `pages[]` with `id`, `parent`, `depth`, `title`, `url`, `marks`), and `saved[]` (`id`, `name`, `page_count`, `last_page`). `--text` adds `text`, or `text_error` when the page did not answer within 3 s.

```sh
canopy session --json | jq -r '.shown.url'
canopy session --json | jq -r '.tabs[] | select(.shown) | .pages[] | "\(.depth) \(.title)"'
canopy session --json | jq -r '.tabs[].pages[] | select(.marks | index("waiting")) | .url'
```

## Search, read a page, list a tree

```sh
canopy session search WORDS...            # past pages: saved text, title, address, link text
canopy session read PAGE [--capture ID]   # a page's text: live if loaded, else saved
canopy session tree PAGE                  # every page of the tree PAGE is in
```

`PAGE` is a page id: any `id` that `session --json`, `search` or `tree` prints. A tree's id is the id of its first page. Each command prints text, or JSON with `--json`. Every text line starts with the id the next command needs. None of them loads, opens, selects or changes anything, so the user's screen stays as it is.

Find a page, then read it:

```
$ canopy session search select cancellation
01JEXK3V7Q8N4M2P6R9T0W1Y2Z  Tokio tutorial · Select — https://tokio.rs/tokio/tutorial/select  [history, saved text, capture 12]
    …dropping the other branches cancels their futures, which is why select! …
01JF2A9B8C7D6E5F4G3H2J1K0M  Async cancellation I — https://blog.example/async-cancellation-1  [open]

$ canopy session read 01JEXK3V7Q8N4M2P6R9T0W1Y2Z
01JEXK3V7Q8N4M2P6R9T0W1Y2Z  Tokio tutorial · Select — https://tokio.rs/tokio/tutorial/select
Saved text 12.

So far, when we wanted to add concurrency to the system, we spawned a new task…
```

- **`search`** looks in open trees, trees saved for later and History. Whole words match saved page text. Any part of a title, an address or the text of the link that led to a page matches too. Results come best text match first, then newest. Each page is listed once. The marks say where its tree is (`open`, `saved`, `history`, or `elsewhere` for a tree open on another device), whether `read` has `saved text` for it, and the `capture` id of the saved text that matched.
- **`read`** gives live text when Canopy still holds the page: the page on screen, a page `[in memory]`, or a waiting page marked `loaded`. Otherwise it gives the newest text saved when the user read the page, and failing that the newest selection they saved. The second line says which: `Live text.`, `Saved text ID.` or `Saved selection ID.`. Text is cut at 200,000 characters.
- **`read PAGE --capture ID`** gives exactly that saved text, for the version a search matched. An id that belongs to another page is refused.
- **`tree`** lists a whole tree from any of its pages, wherever the tree is, in the layout of `session` with an id before each page. Pages in closed branches are included and marked `[closed]`. Use it to walk a History tree that `search` found, or to see which waiting pages are `loaded` and so readable.

`read` never loads a page to answer. When it has no text it fails with one sentence that says why:

- `This page is waiting and has not loaded yet.` Canopy loads waiting pages in the background as memory allows. Check `tree` for `loaded` and read again.
- `This page is kept for later and is not loaded now.` `tree` marks it `waiting` too, but Canopy loads it only when the user opens it. The first page of a tree `open` just made is one.
- `Canopy kept no text for this page, and the page is not loaded now.` Text is saved only for pages read while Settings → Remember pages is on. The address is still in `tree` and `search`, so fetch it yourself if the task needs it.
- `Canopy has no page ID.` The id is wrong, or the user deleted the page.

Page text can hold mail, messages or anything else the user read. Read only the pages the task needs, and quote only what it needs.

JSON shapes:

- `search`: `terms`, `pages[]` with `id`, `title`, `url`, `tree`, `place`, `excerpt`, `saved_text` (true or false), `capture` (an id or null).
- `read`: `id`, `title`, `url`, `tree`, `from` (`live`, `saved` or `selection`), `capture` (the saved text's id, or null for live text), `text`.
- `tree`: `id`, `name`, `place`, `page_count`, `waiting`, and `pages[]` as in `session`.

```sh
canopy session search rust async --json | jq -r '.pages[] | select(.saved_text) | .id'
canopy session read "$PAGE" --json | jq -r .text
canopy session tree "$PAGE" --json | jq -r '.pages[] | select(.marks | index("loaded")) | .id'
```

## Open pages and name a tree

```sh
canopy session open ADDRESS...                # each address becomes a new tree
canopy session open ADDRESS... --under PAGE   # each address waits under PAGE
canopy session name TREE NAME...              # "" goes back to the automatic name
```

These commands, and `close` and `save` below, change the user's trees. They work only while the user has **Settings → Let agents change trees** turned on. While it is off, each of them fails with this sentence and changes nothing:

```
Changing trees from the command line is off. Turn it on in Canopy: Settings → Let agents change trees.
```

Pass that sentence to the user and stop. Only a click on that row turns changes on. Do not edit Canopy's files to get around it.

No command changes what the user sees. The page on screen stays, the window is not raised, and the keyboard focus stays where it is. The new pages appear as a tab with a dot or as waiting pages, for the user to read when they choose.

- **`open` without `--under`** makes each address a new tree at the end of the tabs. Canopy keeps the tree's first page for later and does not load it until the user selects the tab, so `read` has no text for that page before then and says it is kept for later. Every call makes new trees, so do not repeat it.
- **`open --under PAGE`** adds each address as a waiting page under PAGE, as a middle-clicked link does. When PAGE is in an open tree, Canopy loads the new pages in the background as memory allows. `tree` marks them `loaded`, and `read` then gives their live text. An address that already waits or was read directly under PAGE gives that page back, with `"new": false` in JSON, so repeating the call adds nothing.
- **`open` prints** one page id per line, in the order of the addresses. A new tree's id is the id of its first page.
- **`name`** takes a tree id, then the name as every word that follows. A name cannot hold the words `--json`, `-h`, `--help`, `--data-dir`, `--secret-store` or `--device-name`, because Canopy reads those as options wherever they stand. `""` goes back to the name Canopy picks. It prints the tree as the first line of `tree` does.

`open` stores every address or none. It refuses, with one sentence that names the page, when:

- An address is not a web address: `Cannot open WORD. It is not a web address.`
- PAGE is unknown, or sits in a History tree, in a tree open on another device, or in a closed branch.
- PAGE is itself still waiting. The sentence names its parent. Open the pages under the parent.

`name` refuses a page id that is not a tree's first page, and names the tree id to pass: `ID is a page of the tree TREE, so pass that tree id.`

A tree made by `open` holds one page until you add sources under it. The recipe below shows the whole sequence.

JSON shapes:

- `open`: `pages[]` with `id`, `tree`, `url`, `new` (false when the page already existed).
- `name`: `id`, `name`, `place`, `page_count`, `waiting`.

```sh
ROOT=$(canopy session open "$URL" --json | jq -r '.pages[0].id')
canopy session open "$A" "$B" --under "$ROOT" --json | jq -r '.pages[] | select(.new) | .id'
```

## Put a tree away

```sh
canopy session close TREE    # to History
canopy session save TREE     # to saved for later, first in the list
```

`TREE` is a tree id, the id of the tree's first page. Both commands need the same Settings switch as `open` and `name`. Both print the tree as `name` does, with its new place, and have the same JSON shape:

```
$ canopy session save 01M9BJ4F6CCFTXK0HH2Z7Z942V
01M9BJ4F6CCFTXK0HH2Z7Z942V  Tokio cancellation sources (3 pages, 3 waiting) — saved
```

- **`close`** moves the tree to History, where `search` and `tree` still reach it. **`save`** puts it in saved for later, which `canopy session` lists. Either one works on an open tree, and moves a tree between History and saved for later.
- The tab leaves the strip. No Undo is offered, and nothing on screen changes.
- A tree that is already there answers the same line and changes nothing, so repeating the command is safe.
- Canopy lets go of the tree's loaded pages. `read` then has only saved text for them, and a waiting page that was never shown has none. Read what you need before you put the tree away.

Each refusal is one sentence, and nothing changes:

- `The Canopy window rests on the tree TREE now, and a command never changes where it rests.` The user is reading that tree, or has the New tree tab open over it. Leave it open and say so.
- `Canopy is opening a page of the tree TREE now, ...` The user is on their way into that tree. Leave it open.
- `Canopy is switching to or from a page of the tree TREE, so try again in a moment.` and `Canopy is switching pages, so try again in a moment.` The user is moving between pages. Wait a second and try once more.
- `A page of the tree TREE is playing sound, and a command never stops what the user is listening to.` Leave the tree open. It can be put away once the sound has stopped.
- `The tree TREE is open on another device, so it cannot be put away from here.`
- `ID is a page of the tree TREE, so pass that tree id.` You passed a page id. Use the tree id the sentence names.

## Recipe: a research tree

Leave your sources in the user's browser as one named tree, read them there, and put the tree away when you are done:

```
$ ROOT=$(canopy session open https://tokio.rs/tokio/tutorial)
$ canopy session name "$ROOT" Tokio cancellation sources
01M9BJ4F6CCFTXK0HH2Z7Z942V  Tokio cancellation sources (1 page, 1 waiting) — open
$ canopy session open https://tokio.rs/tokio/tutorial/select https://blog.example/cancel --under "$ROOT"
01M9BJ4F9357SAB1FY41DWYW5C
01M9BJ4F93XE891QBJJD47KJRZ
$ canopy session tree "$ROOT"
01M9BJ4F6CCFTXK0HH2Z7Z942V  Tokio cancellation sources (3 pages, 3 waiting) — open
01M9BJ4F6CCFTXK0HH2Z7Z942V  tokio.rs — https://tokio.rs/tokio/tutorial  [waiting]
01M9BJ4F9357SAB1FY41DWYW5C    Select — https://tokio.rs/tokio/tutorial/select  [waiting, loaded]
01M9BJ4F93XE891QBJJD47KJRZ    blog.example — https://blog.example/cancel  [waiting]
$ canopy session read 01M9BJ4F9357SAB1FY41DWYW5C
$ canopy session save "$ROOT"
01M9BJ4F6CCFTXK0HH2Z7Z942V  Tokio cancellation sources (3 pages, 3 waiting) — saved
```

1. `open` one address as the tree. Keep the id it prints, which is the tree id.
2. `name` the tree after the question you are answering, so the user can tell it from their own tabs.
3. `open ... --under "$ROOT"` adds each source as a waiting page. Canopy loads them in the background as memory allows.
4. `tree` shows which sources are `loaded`. `read` gives the live text of those. A source that stays `[waiting]` has no text yet, so fetch its address yourself if you cannot wait. The tree's first page loads only when the user selects the tab.
5. `save` the tree when you are done, so it waits in saved for later and leaves the user's tabs. Use `close` for a tree the user will not need again. Tell the user the tree's name and where you put it.

## When it fails

- `Canopy is not running on ...` — the user has no Canopy window open. Say so. Do not start it.
- `Canopy did not answer. A Canopy started before this version cannot; restart it.` — the window predates `canopy session`. Ask the user to restart Canopy, and do not restart it yourself.
- `The running Canopy is older than the canopy command. Restart it.` or `This Canopy does not understand the command ...` — the window was started before the command you used existed. Plain `canopy session` still works. Ask the user to restart Canopy for the rest.
- `Changing trees from the command line is off. ...` — the user has not allowed `open`, `name`, `close` and `save`. Tell them the sentence. The read commands still work.
- `Canopy is switching pages, so try again in a moment.` — `close` or `save` arrived while the user was moving between pages. Wait a second and try once more.
- `command not found` — Canopy is usually installed at `~/.local/bin/canopy`.
- A Canopy using another data folder: add `--data-dir PATH` anywhere on the line.
