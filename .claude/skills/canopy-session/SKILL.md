---
name: canopy-session
description: See what the user has open in Canopy, their tree-based web browser, and read what they have read - the page on screen, every open tree with its pages, trees saved for later, the text of any page by id, and a search over past pages. Use when the user points at something in their browser ("this page", "the article I'm reading", "my open tabs", "what I was looking at", "the docs I have open", "that page I read last week"), or when knowing their browsing would answer the question better than a web search.
---

# Canopy session

Canopy is the user's browser. It keeps each tab as a tree of pages: a page opened from another page is its child. `canopy session` asks the running Canopy what it shows. It is read-only, takes about 40 ms, and never starts Canopy. Its `search`, `read` and `tree` commands reach every page Canopy remembers, and are read-only too.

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

## When it fails

- `Canopy is not running on ...` — the user has no Canopy window open. Say so. Do not start it.
- `Canopy did not answer. A Canopy started before this version cannot; restart it.` — the window predates `canopy session`. Ask the user to restart Canopy, and do not restart it yourself.
- `The running Canopy is older than the canopy command. Restart it.` or `This Canopy does not understand the command ...` — the window was started before the command you used existed. Plain `canopy session` still works. Ask the user to restart Canopy for the rest.
- `command not found` — Canopy is usually installed at `~/.local/bin/canopy`.
- A Canopy using another data folder: add `--data-dir PATH` anywhere on the line.
