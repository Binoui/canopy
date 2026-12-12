use anyhow::Result;
use canopy::{
    address::web_url,
    browser::{NavigationTarget, SourceContext, ThemeMode, TreeId},
    chrome::{ChromeHost, ChromeIntent},
    ui::Ui,
};
use gtk::prelude::*;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};
use webkit2gtk::WebViewExt;
mod common;
use common::*;

fn tree(ui: &Ui, root: canopy::browser::VisitId) -> TreeId {
    ui.pages
        .read(|b| b.tree_states())
        .unwrap()
        .into_iter()
        .find(|t| t.root.root() == root)
        .unwrap()
        .root
}

fn menu(ui: &Ui, selector: &str) -> Result<()> {
    hover_chrome(ui, selector)?;
    xdo(&["click", "3"])?;
    wait("context menu", || visible(ui, "#popover"))
}

fn start_page(ui: &Ui) -> Result<()> {
    wait("landing loaded", || {
        !ui.pages.selected_page().native.is_loading()
    })?;
    pump(200);
    settle(ui)?;
    key("ctrl+t")?;
    wait("start page focused and bookmarks rendered", || {
        chrome_focused(ui, "#start-search") && visible(ui, ".bm-band")
    })
}

/// The kind of row Enter runs, once the palette lists the rows for `words` with a page or
/// saved text of the forest among them.
fn enter_kind(ui: &Ui, words: &str) -> Result<String> {
    let listed = format!(
        "(rows => rows.some(r => r.kind === 'search' && r.title.includes({words:?})) && rows.some(r => r.kind === 'page' || r.kind === 'saved'))(canopy.state().rows)"
    );
    wait("rows for the typed words", || {
        chrome(ui, &listed).is_ok_and(|listed| listed == true)
    })?;
    let kind = chrome(
        ui,
        "document.querySelector('.palette-item[aria-selected=true]').dataset.kind",
    )?;
    key("Escape")?;
    Ok(kind.as_str().unwrap_or_default().to_owned())
}

fn shots(ui: &Ui, name: &str) -> Result<()> {
    if std::env::var_os("CANOPY_NEWTREE_SHOTS").is_some() {
        move_to(5, 590)?;
        pump(500);
        std::fs::create_dir_all(".cache/shots")?;
        save_window(ui, &format!(".cache/shots/newtree-{name}.png"))?;
    }
    Ok(())
}

fn main() -> Result<()> {
    let _runtime = common::private_runtime()?;
    let directory = tempfile::tempdir()?;
    start(directory.path())?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let address = listener.local_addr()?;
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { break };
            let mut request = [0; 4096];
            let Ok(n) = stream.read(&mut request) else {
                continue;
            };
            let request = String::from_utf8_lossy(&request[..n]);
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let body =
                format!("<!doctype html><title>Reading {path}</title><body>New tree fixture");
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let ui = Ui::new(directory.path())?;
    ui.window.resize(900, 600);
    ui.window.show_all();
    ready(&ui)?;
    wait("empty page", || visible(&ui, "#start-search"))?;
    assert!(!text(&ui, "#start-content").contains("Saved for later"));
    assert!(chrome_focused(&ui, "input#start-search"));
    assert!(!visible(&ui, "#start-matches"));
    assert!(!visible(&ui, "#search-pill"));
    key("ctrl+k")?;
    wait("empty search keeps bookmarks in view", || {
        chrome_focused(&ui, "#start-search") && visible(&ui, ".bm-band")
    })?;
    chrome(&ui, "intent('set-chrome-mode', {mode: 'top'})")?;
    wait("Top mode shows the new tree placeholder", || {
        visible(&ui, ".session-top-placeholder")
    })?;
    assert!(visible(&ui, "#new-tree-tab[aria-selected=true]"));
    assert!(!visible(&ui, "#new-tree-close"));
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        ui.dispatch(ChromeIntent::SetTheme(mode));
        pump(200);
        shots(
            &ui,
            if mode == ThemeMode::Dark {
                "empty-dark"
            } else {
                "empty-light"
            },
        )?;
    }
    assert!(text(&ui, "#start-content").contains("Ctrl+D bookmarks the page you are on."));
    assert!(!visible(&ui, ".sg-row"));
    assert!(!visible(&ui, ".continue-band"));
    click_chrome(&ui, "#trees-help-dismiss")?;
    wait("first-run help dismissed", || !visible(&ui, "#trees-help"))?;
    key("ctrl+d")?;
    wait("no current page toast", || {
        toast_text(&ui).is_some_and(|t| t == "No page to bookmark")
    })?;
    let mut roots = Vec::new();
    for name in ["Reading", "Recipes", "Weekend"] {
        ui.pages.selected_page().navigate(
            web_url(&format!("http://{address}/{name}"))?,
            NavigationTarget::Root,
        )?;
        wait("root loaded", || {
            ui.snapshot()
                .unwrap()
                .current_visit()
                .is_some_and(|v| v.title == format!("Reading /{name}"))
                && !ui.pages.selected_page().native.is_loading()
        })?;
        let root = ui.snapshot()?.current.unwrap();
        roots.push(root);
        ui.dispatch(ChromeIntent::RenameTree(tree(&ui, root), name.into()));
        ui.dispatch(ChromeIntent::PlaceTree {
            tree: tree(&ui, root),
            to: canopy::browser::Move::Pin(true),
        });
    }
    start_page(&ui)?;
    let before = ui.snapshot()?.current;
    let preview = chrome(
        &ui,
        "document.querySelector('.continue-preview').dataset.id",
    )?;
    click_chrome(&ui, ".continue-preview")?;
    wait("preview changed without navigating", || {
        chrome(
            &ui,
            "document.querySelector('.continue-primary')?.dataset.tree",
        )
        .is_ok_and(|id| id == preview)
    })?;
    assert_eq!(ui.snapshot()?.current, before);
    click_chrome(&ui, ".continue-note")?;
    wait("note editor focused", || chrome_focused(&ui, "#tree-note"))?;
    type_text("Check dates")?;
    key("Return")?;
    wait("note saved", || {
        text(&ui, ".continue-note") == "Check dates"
    })?;
    click_chrome(&ui, ".continue-toggle")?;
    wait("collapsed", || !visible(&ui, ".continue-card"))?;
    click_chrome(&ui, ".continue-toggle")?;
    wait("expanded", || visible(&ui, ".continue-card"))?;
    // Keep the bookmark grid within reach of the pointer at 900 × 600.
    click_chrome(&ui, ".continue-toggle")?;
    wait("preview folded", || !visible(&ui, ".continue-card"))?;
    key("ctrl+w")?;
    wait("returned to browsing", || !visible(&ui, "#new-tree-tab"))?;
    menu(&ui, &format!("#tab-row .tab[data-id={preview}]"))?;
    click_chrome(&ui, "[data-tab-action=note]")?;
    wait("tab menu edits the same note", || {
        chrome_focused(&ui, "#tree-note")
            && chrome(&ui, "$('tree-note').value").is_ok_and(|v| v == "Check dates")
    })?;
    key("ctrl+a")?;
    key("BackSpace")?;
    key("Return")?;
    wait("blank note removed", || {
        ui.pages
            .read(|b| b.tree_states())
            .unwrap()
            .iter()
            .all(|tree| tree.note.is_none())
    })?;
    new_tree_tab(&ui, directory.path())?;
    ctrl_d(&ui)?;
    bookmarks(&ui, directory.path(), &format!("http://{address}"))?;
    let root = roots[1];
    ui.pages.selected_page().navigate(
        web_url(&format!("http://{address}/recipes-child"))?,
        NavigationTarget::ChildOf(root),
    )?;
    wait("child loaded", || {
        ui.snapshot()
            .unwrap()
            .current_visit()
            .is_some_and(|v| v.title == "Reading /recipes-child")
            && !ui.pages.selected_page().native.is_loading()
    })?;
    key("ctrl+t")?;
    wait("new tree before Back", || {
        chrome_focused(&ui, "#start-search")
    })?;
    key("alt+Left")?;
    wait("owner Back uncovers page", || {
        ui.snapshot().unwrap().current == Some(root) && !visible(&ui, "#start-search")
    })?;
    println!("PASS owner_back_closes_new_tree");
    ui.pages.selected_page().navigate(
        web_url(&format!("http://{address}/recipes-child"))?,
        NavigationTarget::ChildOf(root),
    )?;
    wait("child restored after Back case", || {
        ui.snapshot()
            .unwrap()
            .current_visit()
            .is_some_and(|v| v.url.path() == "/recipes-child")
            && !ui.pages.selected_page().native.is_loading()
    })?;
    let last = ui.snapshot()?.current.unwrap();
    ui.pages.read(|b| b.snapshot())?;
    ui.dispatch(ChromeIntent::PlaceTree {
        tree: tree(&ui, root),
        to: canopy::browser::Move::Shelf(canopy::browser::Slot::First),
    });
    wait("settled", || {
        ui.pages.read(|b| b.tree_states()).unwrap().iter().any(|t| {
            t.root == tree(&ui, root) && matches!(t.place(), canopy::browser::Place::Shelf { .. })
        })
    })?;
    let source = SourceContext {
        page_url: web_url(&format!("http://{address}/Reading"))?,
        citation_url: None,
        link_text: "Waiting page".into(),
        excerpt: String::new(),
    };
    canopy::browser::Browser::open(&directory.path().join("forest.sqlite3"))?.queue_link(
        roots[0],
        web_url(&format!("http://{address}/waiting"))?,
        source,
    )?;
    // The fixture wrote through another connection; live landings do not reload to notify Ui.
    ui.dispatch(ChromeIntent::PlaceTree {
        tree: tree(&ui, roots[0]),
        to: canopy::browser::Move::Shelf(canopy::browser::Slot::First),
    });
    ui.dispatch(ChromeIntent::PlaceTree {
        tree: tree(&ui, roots[2]),
        to: canopy::browser::Move::Shelf(canopy::browser::Slot::End),
    });
    start_page(&ui)?;
    let expected: Vec<_> = roots.iter().map(ToString::to_string).collect();
    assert_eq!(
        chrome(&ui, "canopy.state().start.shelf.map(t=>t.id)")?,
        serde_json::json!(expected)
    );
    assert!(text(&ui, ".band-head").contains("Bookmarks"));
    assert!(text(&ui, "#start-content").contains("Saved for later"));
    assert_eq!(
        chrome(
            &ui,
            "new Set([...document.querySelectorAll('.tree-card')].map(e=>e.offsetTop)).size"
        )?,
        1
    );
    assert!(
        text(&ui, ".tree-card .count").contains('1'),
        "waiting count text={}",
        text(&ui, ".tree-card .count")
    );
    assert!(text(&ui, ".tree-card .pc-meta").contains("pages"));
    assert_eq!(
        chrome(&ui, "document.querySelectorAll('.tree-card .last').length")?,
        3
    );
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        ui.dispatch(ChromeIntent::SetTheme(mode));
        pump(200);
        shots(
            &ui,
            if mode == ThemeMode::Dark {
                "three-dark"
            } else {
                "three-light"
            },
        )?;
    }
    println!("PASS empty page, placeholder, headings, shelf order, three columns, waiting count and last-page rings.");
    let other = *roots.iter().find(|id| **id != root).unwrap();
    chrome(
        &ui,
        &format!("(() => {{ document.querySelector(\".tree-card[data-id='{root}']\")?.scrollIntoView({{ block: 'center' }}); return true; }})()"),
    )?;
    let (x, y) = chrome_point(&ui, &format!(".tree-card[data-id='{root}']"))?;
    move_to(x, y)?;
    xdo(&["mousedown", "1"])?;
    wait("chrome received the held card press", || {
        chrome(&ui, "canopy.state().buttons").is_ok_and(|buttons| buttons == 1)
    })?;
    ui.dispatch(ChromeIntent::RenameTree(tree(&ui, other), "Held".into()));
    wait("a refresh while the button is down", || {
        chrome(&ui, "canopy.state().deferred.includes('present')").is_ok_and(|held| held == true)
    })?;
    xdo(&["mouseup", "1"])?;
    wait("settled card reopens last page", || {
        ui.snapshot().unwrap().current == Some(last)
            && !ui.pages.selected_page().native.is_loading()
    })?;
    ui.dispatch(ChromeIntent::RenameTree(tree(&ui, other), String::new()));
    wait("reopened tab", || {
        visible(&ui, &format!(".tab[data-id='{root}']"))
    })?;
    assert!(!visible(&ui, ".session-top-placeholder"));
    pump(200);
    settle(&ui)?;
    key("ctrl+k")?;
    wait("palette from a page", || {
        chrome_focused(&ui, "#start-search")
    })?;
    type_text("Recipes")?;
    assert_ne!(
        enter_kind(&ui, "Recipes")?,
        "search",
        "from a page Enter opens the first result"
    );
    start_page(&ui)?;
    type_text("q")?;
    wait("inline search", || visible(&ui, "#start-matches"))?;
    assert_eq!(
        chrome(&ui, "document.getElementById('start-search').value")?,
        "q"
    );
    type_text("uokka")?;
    assert_eq!(
        chrome(&ui, "document.getElementById('start-search').value")?,
        "quokka"
    );
    assert!(!visible(&ui, "[role=dialog][aria-label=Search]"));
    assert!(visible(&ui, "#start-google"));
    assert!(!visible(&ui, "#start-content"));
    wait("no local matches", || {
        text(&ui, "#start-status").contains("No matches")
    })?;
    key("Escape")?;
    wait("Escape clears the query and returns bookmarks", || {
        chrome_focused(&ui, "#start-search")
            && visible(&ui, "#start-content")
            && chrome(&ui, "$('start-search').value").is_ok_and(|v| v == "")
    })?;
    for (words, kind) in [("Recipes", "search"), ("Weekend", "bookmark")] {
        wait("start page focused again", || {
            chrome_focused(&ui, "#start-search")
        })?;
        type_text(&words[..1])?;
        wait("inline search", || visible(&ui, "#start-matches"))?;
        type_text(&words[1..])?;
        assert_eq!(enter_kind(&ui, words)?, kind);
    }
    println!("PASS in a new tree Enter searches the web for words and opens the bookmark they name; from a page it opens the first result.");
    click_chrome(&ui, "#start-search")?;
    assert!(chrome_focused(&ui, "#start-search"));
    assert!(!visible(&ui, "[role=dialog][aria-label=Search]"));
    key("ctrl+k")?;
    wait("Ctrl K uses the same search field", || {
        chrome_focused(&ui, "#start-search") && visible(&ui, ".bm-band")
    })?;
    key("Escape")?;
    wait("empty search returns to reading", || {
        visible(&ui, "#search-pill")
    })?;
    start_page(&ui)?;
    key("ctrl+alt+x")?;
    key("ctrl+x")?;
    assert!(!visible(&ui, "[role=dialog][aria-label=Search]"));
    key("Tab")?;
    assert!(chrome_focused(&ui, ".continue-toggle"));
    key("Tab")?;
    assert!(chrome_focused(&ui, "[data-start=add-bookmark]"));
    chrome(
        &ui,
        "(() => { document.querySelector('.tree-card')?.focus(); return true; })()",
    )?;
    assert!(chrome_focused(&ui, ".tree-card"));
    key("space")?;
    wait("Space activates card", || {
        chrome(&ui, "canopy.state().surface").is_ok_and(|s| s == "reading")
    })?;
    start_page(&ui)?;
    chrome(
        &ui,
        "(() => { document.querySelector('.tree-card').focus(); return true; })()",
    )?;
    assert!(chrome_focused(&ui, ".tree-card"));
    key("Return")?;
    wait("Enter activates card", || {
        chrome(&ui, "canopy.state().surface").is_ok_and(|s| s == "reading")
    })?;
    println!("PASS settled card restores last page, typing appends in new-tree scope, search, Ctrl+K, modifiers, Tab, Space and Enter.");
    ui.pages.go(canopy::pages::Go::Tree(tree(&ui, roots[0])))?;
    settle(&ui)?;
    let tab = format!(".tab[data-id='{}']", roots[0]);
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        ui.dispatch(ChromeIntent::SetTheme(mode));
        pump(200);
        menu(&ui, &tab)?;
        assert_eq!(
            chrome(
                &ui,
                "[...document.querySelectorAll('#popover [data-tab-action]')].map((el) => el.textContent).join('\\n')"
            )?,
            "Pin tree\nSave for later\nRename\nAdd a note\nMute tree\nPut away tree\nDelete tree"
        );
        key("Escape")?;
    }
    menu(&ui, &tab)?;
    click_chrome(&ui, "[data-tab-action=rename]")?;
    type_text("Reading renamed")?;
    key("Return")?;
    menu(&ui, &tab)?;
    click_chrome(&ui, "[data-tab-action=pin]")?;
    // The pinned tree being read keeps its name.
    wait("pinned and named", || {
        visible(
            &ui,
            &format!("{tab}.pinned:not(.icon-only) .tab-pinned-mark"),
        )
    })?;
    menu(&ui, &tab)?;
    click_chrome(&ui, "[data-tab-action=unpin]")?;
    wait("unpinned", || !visible(&ui, &format!("{tab}.pinned")))?;
    menu(&ui, &tab)?;
    click_chrome(&ui, "[data-tab-action=save]")?;
    wait("saved off bar", || !visible(&ui, &tab))?;
    start_page(&ui)?;
    assert!(text(&ui, "#start-content").contains("Saved for later"));
    let card = format!(".tree-card[data-id='{}']", roots[0]);
    menu(&ui, &card)?;
    assert_eq!(
        chrome(
            &ui,
            "[...document.querySelectorAll('#popover [data-tab-action]')].map((el) => el.textContent).join('\\n')"
        )?,
        "Open\nRename\nAdd a note\nPut away tree\nDelete tree"
    );
    key("Escape")?;
    click_chrome(&ui, &card)?;
    wait("reopened on bar", || visible(&ui, &tab))?;
    settle(&ui)?;
    for root in &roots {
        ui.dispatch(ChromeIntent::PlaceTree {
            tree: tree(&ui, *root),
            to: canopy::browser::Move::Shelf(canopy::browser::Slot::End),
        });
        pump(100);
    }
    println!("PASS tab menu Pin, Unpin, Save for later and shelf Open, with disjoint membership.");
    ui.dispatch(ChromeIntent::PlaceTree {
        tree: tree(&ui, roots[2]),
        to: canopy::browser::Move::History,
    });
    ui.pages.go(canopy::pages::Go::Tree(tree(&ui, roots[2])))?;
    settle(&ui)?;
    chrome(&ui, "(uncover(),true)")?;
    suggested(&ui, directory.path(), &format!("http://{address}"))?;
    {
        let mut browser = canopy::browser::Browser::open(&directory.path().join("forest.sqlite3"))?;
        let urls = (0..12)
            .map(|i| web_url(&format!("http://{address}/extra-{i}")))
            .collect::<Result<Vec<_>>>()?;
        let extra = browser.add_roots(&urls)?;
        for id in extra {
            let tree = browser
                .tree_states()?
                .into_iter()
                .find(|t| t.root.root() == id)
                .unwrap()
                .root;
            browser.place_tree(
                tree,
                canopy::browser::Move::Shelf(canopy::browser::Slot::End),
            )?;
        }
    }
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    start_page(&ui)?;
    wait("extra cards", || {
        chrome(&ui, "canopy.state().start.shelf.length").is_ok_and(|v| v == 15)
    })?;
    assert_eq!(chrome(&ui, "document.getElementById('start').scrollHeight > document.getElementById('start').clientHeight")?, true);
    chrome(&ui, "document.getElementById('start').scrollTop=10000")?;
    pump(100);
    assert_eq!(chrome(&ui, "document.querySelector('#start-content section:last-child').getBoundingClientRect().bottom <= innerHeight")?, true);
    shots(&ui, "scroll-dark")?;
    println!("PASS 900 by 600 scrolls and the final band remains reachable.");
    let trees = ui.pages.read(|b| b.tree_states())?;
    for tree in trees.into_iter().filter(|t| t.place().is_tab()) {
        ui.dispatch(ChromeIntent::PlaceTree {
            tree: tree.root,
            to: canopy::browser::Move::History,
        });
        pump(150);
    }
    wait("placeholder with trees on the shelf", || {
        visible(&ui, ".session-top-placeholder")
    })?;
    chrome(&ui, "document.getElementById('start').scrollTop=0")?;
    pump(100);
    click_chrome(&ui, ".tree-card")?;
    wait("placeholder leaves", || {
        !visible(&ui, ".session-top-placeholder")
    })?;
    println!("PASS all-settled placeholder clears on card click.");
    chrome_fill(&ui, directory.path())?;
    google_actions(&ui)?;
    ui.window.close();
    Ok(())
}

fn google_actions(ui: &Ui) -> Result<()> {
    use webkit2gtk::{NetworkProxyMode, NetworkProxySettings, WebsiteDataManagerExt};
    // Hold each HTTPS connection locally, before WebKit can send the query.
    let proxy = TcpListener::bind("127.0.0.1:0")?;
    proxy.set_nonblocking(true)?;
    let url = format!("http://{}", proxy.local_addr()?);
    let mut settings = NetworkProxySettings::new(Some(&url), &[]);
    let manager = ui
        .pages
        .selected_page()
        .native
        .website_data_manager()
        .unwrap();
    manager.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut settings));
    for shortcut in [false, true] {
        start_page(ui)?;
        type_text("example.org")?;
        wait("Enter still opens the address", || {
            visible(ui, "#start-results [data-kind=go][aria-selected=true]")
        })?;
        if shortcut {
            key("shift+Return")?;
        } else {
            click_chrome(ui, "#start-google")?;
        }
        let connection = std::cell::OnceCell::new();
        wait("explicit Google search", || {
            if let Ok((stream, _)) = proxy.accept() {
                connection.set(stream).unwrap();
                return true;
            }
            false
        })?;
        let mut stream = connection.into_inner().unwrap();
        stream.set_read_timeout(Some(std::time::Duration::from_secs(3)))?;
        let mut request = [0; 512];
        let count = stream.read(&mut request)?;
        assert!(request[..count].starts_with(b"CONNECT www.google.com:443 "));
        assert!(ui.pages.stop());
    }
    manager.set_network_proxy_settings(NetworkProxyMode::Default, None);
    println!("PASS Google button and Shift+Enter search even for a typed address.");
    Ok(())
}

fn new_tree_tab(ui: &Ui, data: &std::path::Path) -> Result<()> {
    let before = ui.snapshot()?;
    let connection = rusqlite::Connection::open(data.join("forest.sqlite3"))?;
    type StoredSession = (Option<String>, Vec<(String, String)>);
    let stored = || -> rusqlite::Result<StoredSession> {
        let current = connection.query_row("SELECT current_id FROM session", [], |r| r.get(0))?;
        let mut statement =
            connection.prepare("SELECT root_id, place FROM tree_state ORDER BY root_id")?;
        let trees = statement
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok((current, trees))
    };
    let original = stored()?;
    let selected = chrome(
        ui,
        "document.querySelector('#tab-row [aria-selected=true]').dataset.id",
    )?;
    for close in ["shortcut", "cross", "tab", "escape"] {
        key("ctrl+t")?;
        wait("selected New tree tab", || {
            visible(ui, "#new-tree-tab[aria-selected=true]")
        })?;
        assert_eq!(text(ui, "#new-tree-tab .tab-title"), "New tree");
        assert_eq!(
            chrome(
                ui,
                "document.querySelectorAll('#tab-row [aria-selected=true]').length"
            )?,
            0
        );
        assert!(visible(ui, ".session-top-placeholder"));
        assert!(!visible(ui, "#session-top-row .page-main"));
        assert!(visible(ui, "#new-tree-close"));
        assert_eq!(chrome(ui, "(() => { const tabs=[...document.querySelectorAll('#tab-row .tab')]; return tabs.filter(t=>!t.hidden && t.tabIndex===0).length===1; })()")?, true);
        assert_eq!(stored()?, original);
        key("ctrl+t")?;
        assert!(chrome_focused(ui, "#start-search"));
        match close {
            "shortcut" => key("ctrl+w")?,
            "cross" => click_chrome(ui, "#new-tree-close")?,
            "tab" => click_chrome(
                ui,
                &format!("#tab-row [data-id='{}']", selected.as_str().unwrap()),
            )?,
            _ => key("Escape")?,
        }
        wait("previous tree restored", || {
            !visible(ui, "#new-tree-tab") && visible(ui, "#session-top-row .page-main")
        })?;
        assert!(!visible(ui, ".session-top-placeholder"));
        assert_eq!(
            chrome(
                ui,
                "document.querySelector('#tab-row [aria-selected=true]').dataset.id"
            )?,
            selected
        );
        assert_eq!(stored()?, original);
        assert_eq!(ui.snapshot()?.current, before.current);
        assert_eq!(ui.snapshot()?.visits.len(), before.visits.len());
    }
    key("ctrl+t")?;
    wait("selected New tree tab", || {
        visible(ui, "#new-tree-tab[aria-selected=true]")
    })?;
    key("ctrl+shift+k")?;
    key("Escape")?;
    wait("previous tree restored after Keep for later", || {
        !visible(ui, "#new-tree-tab") && visible(ui, "#session-top-row .page-main")
    })?;
    assert_eq!(
        ui.snapshot()?.current_visit().unwrap().later_at,
        None,
        "Keep for later from New tree leaves the previous page unmarked"
    );
    println!("PASS Keep for later from New tree leaves the previous page unmarked.");
    println!("PASS New tree tab selection, empty strip, repeated Ctrl+T focus, Ctrl+W, cross, tab click and Escape restore the unchanged session without settling trees.");
    Ok(())
}

fn ctrl_d(ui: &Ui) -> Result<()> {
    let snapshot = ui.snapshot()?;
    let current = snapshot.current_visit().unwrap();
    for context in ["page", "chrome", "start"] {
        match context {
            "page" => ui.pages.selected_page().native.grab_focus(),
            "chrome" => {
                key("F6")?;
                wait("chrome has keyboard", || ui.chrome.native().has_focus())?;
            }
            _ => start_page(ui)?,
        }
        key("ctrl+d")?;
        wait("Bookmarked toast", || {
            toast_text(ui).is_some_and(|t| t == "Bookmarked")
        })?;
        let saved = ui.pages.read(|b| b.bookmarks())?;
        assert_eq!(saved.len(), 1);
        assert_eq!(
            (&saved[0].url, &saved[0].title),
            (&current.url, &current.title)
        );
        if context != "start" {
            wait("bookmark button pressed", || {
                chrome(ui, "$('bookmark-button').getAttribute('aria-pressed')")
                    .is_ok_and(|v| v == "true")
            })?;
        }
        key("ctrl+d")?;
        wait("Bookmark removed undo toast", || {
            toast_text(ui).is_some_and(|t| t.starts_with("Bookmark removed") && t.contains("Undo"))
        })?;
        assert!(ui.pages.read(|b| b.bookmarks())?.is_empty());
        if context == "page" {
            click_chrome(ui, "#toast button")?;
            wait("Undo restores bookmark", || {
                ui.pages
                    .read(|b| b.bookmarks())
                    .is_ok_and(|rows| rows.len() == 1)
            })?;
            key("ctrl+d")?;
            wait("removed again", || {
                ui.pages
                    .read(|b| b.bookmarks())
                    .is_ok_and(|rows| rows.is_empty())
            })?;
        }
        assert_eq!(ui.snapshot()?.current, snapshot.current);
        assert_eq!(ui.snapshot()?.visits.len(), snapshot.visits.len());
        if context == "start" {
            key("Escape")?;
        }
    }
    click_chrome(ui, "#bookmark-button")?;
    wait("bookmark editor opens from toolbar button", || {
        visible(ui, "#bm-editor-form")
    })?;
    assert_eq!(ui.pages.read(|b| b.bookmarks())?.len(), 1);
    chrome(ui, "(() => { $('bm-title').value = 'Edited Current'; $('bm-folder').value = 'Toolbar'; return true; })()")?;
    click_chrome(ui, "#bm-save")?;
    wait("editor closes after save", || {
        !visible(ui, "#bm-editor-form")
    })?;
    let edited = ui.pages.read(|b| b.bookmarks())?;
    assert_eq!(edited[0].title, "Edited Current");
    assert_eq!(edited[0].folder.as_deref(), Some("Toolbar"));
    click_chrome(ui, "#bookmark-button")?;
    wait("editor reopens for bookmarked page", || {
        visible(ui, "#bm-editor-form")
    })?;
    click_chrome(ui, "#bm-remove")?;
    wait("remove from editor closes and removes", || {
        !visible(ui, "#bm-editor-form")
            && ui
                .pages
                .read(|b| b.bookmarks())
                .is_ok_and(|rows| rows.is_empty())
    })?;
    println!("PASS real Ctrl+D, Undo restore, and toolbar #bookmark-button add/edit/remove work without navigation.");
    Ok(())
}

fn bookmarks(ui: &Ui, data: &std::path::Path, base: &str) -> Result<()> {
    use canopy::browser::{Browser, ImportedBookmark};
    let mut browser = Browser::open(&data.join("forest.sqlite3"))?;
    let make = |path: &str, title: &str, folder: &str, visits| -> Result<ImportedBookmark> {
        Ok(ImportedBookmark {
            added_at: None,
            url: web_url(&format!("{base}/{path}"))?,
            title: title.into(),
            folder: folder.into(),
            visits,
        })
    };
    browser.import_pages(
        "test",
        &[],
        &[make(
            "folder-only",
            "Folder Only",
            "Other bookmarks › Reading",
            1,
        )?],
    )?;
    start_page(ui)?;
    wait("folder-only bookmark renders immediately", || {
        chrome(ui, "document.querySelectorAll('.bm-card').length").is_ok_and(|v| v == 1)
    })?;
    for bm in browser.bookmarks()? {
        browser.remove_bookmarks(&canopy::browser::BookmarkSelection::One(bm.id))?;
    }

    let mut imported = Vec::new();
    for i in 0..17 {
        imported.push(make(
            &format!("bookmark-{i}"),
            if i == 0 {
                ""
            } else {
                "Bookmark with a very long title that should be cut"
            },
            "Bookmarks bar",
            100 - i,
        )?);
    }
    for folder in ["Work", "Reading", "Weekend"] {
        imported.push(make(
            &format!("folder-{folder}"),
            folder,
            &format!("Bookmarks bar › {folder}"),
            1,
        )?);
    }
    browser.import_pages("test", &[], &imported)?;
    start_page(ui)?;
    wait(
        "repeated Ctrl+T picks up an external bookmark import",
        || chrome(ui, "canopy.state().start.bookmarks.total").is_ok_and(|v| v == 20),
    )?;
    assert_eq!(
        chrome(ui, "document.querySelectorAll('.bm-card').length")?,
        20
    );
    assert!(text(ui, "[data-start=bookmark] .bm-title").contains("127.0.0.1"));
    assert_eq!(text(ui, "[data-start=sort-bookmarks]"), "Newest first");
    let page = ui.snapshot()?.current.unwrap();
    chrome(ui, "(window.startField = document.activeElement, true)")?;
    for action in ["ctrl+k", "ctrl+l", "#search-pill"] {
        key("Escape")?;
        wait("reading again", || visible(ui, "#search-pill"))?;
        if action.starts_with('#') {
            click_chrome(ui, action)?;
        } else {
            key(action)?;
        }
        wait("same start field as Ctrl+T", || {
            chrome_focused(ui, "#start-search")
                && chrome(ui, "document.activeElement === window.startField")
                    .is_ok_and(|v| v == true)
                && visible(ui, "#palette-context")
        })?;
        if action == "ctrl+l" {
            assert_eq!(chrome(ui, "startField.value.substring(startField.selectionStart, startField.selectionEnd)")?, ui.snapshot()?.current_visit().unwrap().url.as_str());
            click_chrome(ui, "#start-clear")?;
        }
        wait("same full bookmark grid", || {
            visible(ui, ".bm-grid[data-order=recent]")
                && chrome(ui, "document.querySelectorAll('.bm-card').length").is_ok_and(|n| n == 20)
        })?;
        if action == "ctrl+k" {
            type_text("bookmark-")?;
            wait("all folders from a page too", || {
                chrome(
                    ui,
                    "document.querySelectorAll('#start-results [data-kind=bookmark]').length",
                )
                .is_ok_and(|n| n == 17)
            })?;
        }
        assert_eq!(ui.snapshot()?.current, Some(page));
    }
    start_page(ui)?;
    wait("Ctrl+T resets the destination", || {
        !visible(ui, "#palette-context")
    })?;
    println!(
        "PASS Ctrl+T, Ctrl+K, Ctrl+L and the address bar share one field and all 20 bookmarks."
    );
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        ui.dispatch(ChromeIntent::SetTheme(mode));
        pump(200);
        shots(
            ui,
            if mode == ThemeMode::Dark {
                "bookmarks-dark"
            } else {
                "bookmarks-light"
            },
        )?;
    }
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    click_chrome(ui, "[data-start=sort-bookmarks]")?;
    assert!(visible(ui, ".bm-grid[data-order=manual]"));
    assert_eq!(text(ui, "[data-start=sort-bookmarks]"), "Custom order");
    click_chrome(ui, "[data-start=sort-bookmarks]")?;
    assert!(visible(ui, ".bm-grid[data-order=recent]"));

    click_chrome(ui, "[data-bm-filter=folder][data-bm-folder=Work]")?;
    assert_eq!(
        chrome(ui, "document.querySelectorAll('.bm-card').length")?,
        1
    );
    assert_eq!(text(ui, "[data-start=bookmark] .bm-title"), "Work");
    type_text("bookmark-")?;
    wait(
        "all matches outside the selected folder, including those past the old limit",
        || {
            chrome(
                ui,
                "document.querySelectorAll('#start-results [data-kind=bookmark]').length",
            )
            .is_ok_and(|v| v == 17)
        },
    )?;
    click_chrome(ui, "#start-clear")?;
    assert_eq!(text(ui, "[data-start=bookmark] .bm-title"), "Work");

    let before_tile = ui.snapshot()?.visits.len();
    click_chrome(ui, "[data-start=bookmark]")?;
    wait("folder bookmark plants root", || {
        ui.snapshot().unwrap().visits.len() == before_tile + 1
            && !ui.pages.selected_page().native.is_loading()
    })?;
    let chosen = ui.snapshot()?.current_visit().unwrap().url.clone();
    assert!(ui.snapshot()?.current_visit().unwrap().parent.is_none());
    start_page(ui)?;
    wait("a fresh page returns to all bookmarks", || {
        visible(ui, "[data-bm-filter=all][aria-selected=true]")
            && chrome(ui, "document.querySelectorAll('.bm-card').length").is_ok_and(|n| n == 20)
    })?;
    click_chrome(ui, "[data-bm-filter=folder][data-bm-folder=Work]")?;
    click_chrome(ui, "[data-start=bookmark]")?;
    wait("existing address still plants root", || {
        ui.snapshot().unwrap().visits.len() == before_tile + 2
            && !ui.pages.selected_page().native.is_loading()
    })?;
    assert_eq!(ui.snapshot()?.current_visit().unwrap().url, chosen);
    assert!(ui.snapshot()?.current_visit().unwrap().parent.is_none());

    start_page(ui)?;
    click_chrome(ui, "[data-bm-filter=all]")?;
    click_chrome(ui, "[data-start=add-bookmark]")?;
    wait("add bookmark editor opens", || {
        visible(ui, "#bm-editor-form")
    })?;
    chrome(
        ui,
        "(() => { $('bm-url').value = 'not a url'; return true; })()",
    )?;
    click_chrome(ui, "#bm-save")?;
    wait("invalid URL inline error", || visible(ui, "#bm-error"))?;
    assert!(visible(ui, "#bm-editor-form"));
    chrome(
        ui,
        &format!("(() => {{ $('bm-url').value = '{base}/bookmark-0'; return true; }})()"),
    )?;
    click_chrome(ui, "#bm-save")?;
    wait("duplicate URL inline error", || {
        text(ui, "#bm-error").contains("already bookmarked")
    })?;
    assert!(visible(ui, "#bm-editor-form"));
    chrome(
        ui,
        &format!(
            "(() => {{ $('bm-url').value = '{base}/added-new'; $('bm-title').value = 'Added New'; $('bm-folder').value = 'Reading'; return true; }})()"
        ),
    )?;
    click_chrome(ui, "#bm-save")?;
    wait("valid add closes editor and persists", || {
        !visible(ui, "#bm-editor-form") && browser.bookmarks().unwrap().len() == 21
    })?;

    wait(
        "newly saved bookmark appears first, even inside a folder",
        || text(ui, "[data-start=bookmark] .bm-title") == "Added New",
    )?;
    click_chrome(ui, "[data-bm-filter=folder][data-bm-folder=Reading]")?;
    assert_eq!(text(ui, "[data-start=bookmark] .bm-title"), "Added New");
    click_chrome(ui, "[data-start=sort-bookmarks]")?;
    assert_eq!(text(ui, "[data-start=bookmark] .bm-title"), "Reading");
    click_chrome(ui, "[data-start=edit-bookmark]")?;
    wait("edit bookmark editor opens", || {
        visible(ui, "#bm-editor-form")
    })?;
    chrome(
        ui,
        "(() => { $('bm-title').value = 'Renamed Reading'; return true; })()",
    )?;
    click_chrome(ui, "#bm-save")?;
    wait("edit persists", || {
        !visible(ui, "#bm-editor-form")
            && browser
                .bookmarks()
                .unwrap()
                .iter()
                .any(|b| b.title == "Renamed Reading")
    })?;

    click_chrome(ui, "[data-start=remove-bookmark]")?;
    wait("card removed with undo toast", || {
        browser.bookmarks().unwrap().len() == 20
            && toast_text(ui).is_some_and(|t| t.contains("Undo"))
    })?;
    click_chrome(ui, "#toast button")?;
    wait("card restored by undo", || {
        browser.bookmarks().unwrap().len() == 21
    })?;

    menu(ui, "[data-start=bookmark]")?;
    assert!(text(ui, "#popover").contains("Edit bookmark"));
    assert!(text(ui, "#popover").contains("Remove bookmark"));
    click_chrome(ui, "[data-remove-bookmark]")?;
    wait("context menu removes bookmark", || {
        browser.bookmarks().unwrap().len() == 20
    })?;

    chrome(
        ui,
        "(() => { document.querySelector('[data-start=bookmark]').focus(); return true; })()",
    )?;
    key("Delete")?;
    wait("Delete key removes bookmark", || {
        browser.bookmarks().unwrap().len() == 19
    })?;

    key("ctrl+k")?;
    type_text("folder-Weekend")?;
    wait("bookmark palette group", || {
        chrome(
            ui,
            "S.palette?.shown === 'folder-Weekend' && document.querySelectorAll('#start-results [data-kind=bookmark]').length === 1",
        )
        .is_ok_and(|v| v == true)
    })?;
    assert!(text(ui, "#start-results").contains("Bookmarks"));
    key("Escape")?;

    for i in 0..10 {
        browser.import_pages(
            "test",
            &[],
            &[make(
                &format!("overflow-{i}"),
                "Overflow",
                &format!("Bookmarks bar › Extra folder {i}"),
                0,
            )?],
        )?;
    }
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    start_page(ui)?;
    wait("folder expand button visible", || {
        visible(ui, "[data-start=toggle-bookmark-folders]")
    })?;
    let collapsed_tabs = chrome(ui, "document.querySelectorAll('.bm-folder-tab').length")?
        .as_u64()
        .unwrap();
    click_chrome(ui, "[data-start=toggle-bookmark-folders]")?;
    let expanded_tabs = chrome(ui, "document.querySelectorAll('.bm-folder-tab').length")?
        .as_u64()
        .unwrap();
    assert!(expanded_tabs > collapsed_tabs);
    for bm in browser.bookmarks()? {
        if bm.title != "Weekend" {
            browser.remove_bookmarks(&canopy::browser::BookmarkSelection::One(bm.id))?;
        }
    }
    println!("PASS bookmark grid, folder-only render, folder tabs, all bookmarks, save dates, inline search, + Add validation, edit, remove+Undo, Delete/F2, palette, and dark/light shots.");
    Ok(())
}

fn suggested(ui: &Ui, data: &std::path::Path, base: &str) -> Result<()> {
    let show_suggestions = || {
        chrome(
            ui,
            "document.querySelector('.sg-row').scrollIntoView({block:'nearest'})",
        )
    };
    key("Escape")?;
    use canopy::browser::{Browser, VisitId};
    use rusqlite::{params, Connection};
    let connection = Connection::open(data.join("forest.sqlite3"))?;
    connection.execute("DELETE FROM visit_events", [])?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_millis() as i64;
    let seed = |url: &str, title: &str, count: usize, parent: Option<VisitId>| -> Result<VisitId> {
        let id: VisitId = ulid::Ulid::new().to_string().parse()?;
        connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?5,?5)",params![id.to_string(),parent.map(|v|v.to_string()),url,title,now])?;
        if parent.is_none() {
            connection.execute(
                "INSERT INTO tree_state(root_id,last_visit_id,library,library_at,place) VALUES(?1,?1,'settled',?2,'history')",
                params![id.to_string(), now],
            )?;
        }
        for _ in 0..count {
            connection.execute(
                "INSERT INTO visit_events(visit_id,from_visit_id,kind,at) VALUES(?1,?2,'new',?3)",
                params![id.to_string(), parent.map(|v| v.to_string()), now],
            )?;
        }
        Ok(id)
    };
    let page = seed(&format!("{base}/suggest-page"), "Daily reading", 8, None)?;
    let waiting = seed(&format!("{base}/suggest-tree"), "Dinner plans", 1, None)?;
    for i in 0..5 {
        let child = seed(
            &format!("{base}/tree-{i}"),
            "Dinner detail",
            1,
            Some(waiting),
        )?;
        connection.execute(
            "UPDATE visit_events SET from_visit_id=NULL WHERE visit_id=?1",
            [child.to_string()],
        )?;
    }
    let first = seed(
        &format!("{}/path-first", base.replace("127.0.0.1", "localhost")),
        "First",
        1,
        None,
    )?;
    seed(&format!("{base}/path-second"), "Second", 4, Some(first))?;
    let challenger = seed(&format!("{base}/challenger"), "New arrival", 1, None)?;
    let mut browser = Browser::open(&data.join("forest.sqlite3"))?;
    browser.queue_link(
        waiting,
        web_url(&format!("{base}/suggest-waiting"))?,
        SourceContext {
            page_url: web_url(base)?,
            citation_url: None,
            link_text: "Waiting".into(),
            excerpt: String::new(),
        },
    )?;
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    start_page(ui)?;
    wait("three suggested kinds", || {
        chrome(ui, "canopy.state().start.suggested.map(s=>s.kind)")
            .is_ok_and(|v| v == serde_json::json!(["page", "tree", "path"]))
    })
    .map_err(|error| {
        let forest = ui.pages.read(|b| {
            canopy::forest::ForestProjection::from_snapshot(b.snapshot()?, b.tree_states()?)
        });
        anyhow::anyhow!(
            "{error}; painted {:?}; fresh {:?}; surface {:?}",
            chrome(ui, "canopy.state().start.suggested"),
            forest.as_ref().map(|f| ui.suggestions(f)),
            chrome(ui, "canopy.state().surface")
        )
    })?;
    let keys = chrome(ui, "canopy.state().start.suggested.map(s=>s.key)")?;
    assert_eq!(
        chrome(
            ui,
            "new Set([...document.querySelectorAll('.sg')].map(e=>e.offsetTop)).size"
        )?,
        1
    );
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        ui.dispatch(ChromeIntent::SetTheme(mode));
        pump(250);
        show_suggestions()?;
        hover_chrome(ui, ".sg-main")?;
        pump(100);
        assert_eq!(
            chrome(
                ui,
                "getComputedStyle(document.querySelector('.sg-actions')).opacity"
            )?,
            "1"
        );
        assert_eq!(chrome(ui, "(() => { const el = document.querySelector('.sg-act'); const r = el.getBoundingClientRect(); return [-11, 11].every(dx => [-11, 11].every(dy => el.contains(document.elementFromPoint(r.x+r.width/2+dx, r.y+r.height/2+dy)))) })()")?, true);
        if std::env::var_os("CANOPY_NEWTREE_SHOTS").is_some() {
            std::fs::create_dir_all(".cache/shots")?;
            save_window(
                ui,
                if mode == ThemeMode::Dark {
                    ".cache/shots/suggested-dark.png"
                } else {
                    ".cache/shots/suggested-light.png"
                },
            )?;
        }
    }
    key("ctrl+k")?;
    wait("Ctrl+K keeps bookmarks in view", || {
        chrome_focused(ui, "#start-search")
            && visible(ui, ".bm-band")
            && !visible(ui, "#start-matches")
    })?;
    key("Down")?;
    wait("suggestions in palette", || {
        visible(ui, "#start-results [data-kind=suggestion]")
    })?;
    assert_eq!(
        chrome(
            ui,
            "canopy.state().rows.filter(r=>r.kind==='suggestion').map(r=>r.title)"
        )?,
        chrome(ui, "canopy.state().start.suggested.map(s=>s.title)")?
    );
    key("Escape")?;
    for _ in 0..20 {
        connection.execute(
            "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'return',?2)",
            params![challenger.to_string(), now],
        )?;
    }
    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        ui.dispatch(ChromeIntent::SetTheme(mode));
        pump(250);
        assert_eq!(
            chrome(ui, "canopy.state().start.suggested.map(s=>s.key)")?,
            keys
        );
        assert_eq!(
            chrome(
                ui,
                "[...document.querySelectorAll('[data-start=suggestion]')].map(e=>e.dataset.id)"
            )?,
            keys
        );
    }
    show_suggestions()?;
    click_chrome(ui, "[data-start=suggestion]")?;
    wait("painted page opens", || {
        ui.snapshot()
            .unwrap()
            .current_visit()
            .is_some_and(|v| v.url.path() == "/suggest-page")
            && !ui.pages.selected_page().native.is_loading()
    })?;
    assert!(ui.snapshot()?.current_visit().unwrap().parent.is_none());
    start_page(ui)?;
    wait("arrival reranks next entry", || {
        chrome(ui, "canopy.state().start.suggested[0].title").is_ok_and(|v| v == "New arrival")
    })?;
    let chosen = web_url(&format!("{base}/challenger"))?;
    let lefts =
        "[...document.querySelectorAll('.sg')].map(e=>Math.round(e.getBoundingClientRect().left))";
    let before = chrome(ui, lefts)?;
    show_suggestions()?;
    hover_chrome(ui, ".sg-main")?;
    click_chrome(ui, "[data-start=keep]")?;
    wait("Keep page bookmarks", || {
        browser.bookmarks().unwrap().iter().any(|b| b.url == chosen)
    })?;
    wait("Keep removes without filling", || {
        chrome(ui, "canopy.state().start.suggested.length").is_ok_and(|v| v == 2)
    })?;
    assert_eq!(
        chrome(ui, lefts)?,
        serde_json::json!([before[1], before[2]]),
        "the chips that stay keep their places"
    );
    let declined: canopy::suggest::SuggestionKey =
        chrome(ui, "canopy.state().start.suggested[0].key")?
            .as_str()
            .unwrap()
            .parse()?;
    assert!(
        !visible(ui, "#toast"),
        "opening a new tree dismisses the previous page toast"
    );
    show_suggestions()?;
    hover_chrome(ui, ".sg-main")?;
    click_chrome(ui, "[data-start=decline]")?;
    wait("cross persists", || {
        browser.declined().unwrap().contains(&declined)
    })?;
    wait("cross removes without filling", || {
        chrome(ui, "canopy.state().start.suggested.length").is_ok_and(|v| v == 1)
    })?;
    key("Escape")?;
    start_page(ui)?;
    wait("tree suggested", || {
        chrome(
            ui,
            "canopy.state().start.suggested.some(s=>s.kind==='tree')",
        )
        .is_ok_and(|v| v == true)
    })?;
    let tree_key = format!("tree {waiting}");
    let selector = format!("[data-start=keep][data-id='{tree_key}']");
    show_suggestions()?;
    hover_chrome(
        ui,
        &format!("[data-start=suggestion][data-id='{tree_key}']"),
    )?;
    click_chrome(ui, &selector)?;
    wait("Keep tree saves for later", || {
        browser.tree_states().unwrap().iter().any(|t| {
            t.root.root() == waiting && matches!(t.place(), canopy::browser::Place::Shelf { .. })
        })
    })?;
    wait("kept tree leaves", || !visible(ui, &selector))?;
    assert!(!chrome(ui, "canopy.state().start.suggested.map(s=>s.key)")?
        .as_array()
        .unwrap()
        .contains(&serde_json::json!(declined.to_string())));
    let path_key = "path localhost 127.0.0.1";
    show_suggestions()?;
    click_chrome(
        ui,
        &format!("[data-start=suggestion][data-id='{path_key}']"),
    )?;
    let opened_path = wait("suggested path loads its child", || {
        ui.snapshot()
            .unwrap()
            .current_visit()
            .is_some_and(|v| v.url.path() == "/path-second" && v.parent.is_some())
            && !ui.pages.selected_page().native.is_loading()
    });
    if let Err(error) = opened_path {
        anyhow::bail!(
            "{error}; current {:?}; native {:?}; loading {}; surface {:?}; chips {:?}",
            ui.snapshot()?.current_visit(),
            ui.pages.selected_page().native.uri(),
            ui.pages.selected_page().native.is_loading(),
            chrome(ui, "canopy.state().surface")?,
            chrome(ui, "canopy.state().start.suggested")?
        );
    }
    let snapshot = ui.snapshot()?;
    let second = snapshot.current_visit().unwrap();
    let root = snapshot
        .visits
        .iter()
        .find(|v| Some(v.id) == second.parent)
        .unwrap();
    assert_eq!(root.url.path(), "/path-first");
    assert!(root.parent.is_none());
    start_page(ui)?;
    wait("path offered again", || {
        visible(
            ui,
            &format!("[data-start=suggestion][data-id='{path_key}']"),
        )
    })?;
    show_suggestions()?;
    hover_chrome(
        ui,
        &format!("[data-start=suggestion][data-id='{path_key}']"),
    )?;
    click_chrome(ui, &format!("[data-start=keep][data-id='{path_key}']"))?;
    wait("Keep path bookmarks first page", || {
        browser
            .bookmarks()
            .unwrap()
            .iter()
            .any(|b| b.url.path() == "/path-first")
    })?;
    wait("kept path leaves", || {
        !visible(
            ui,
            &format!("[data-start=suggestion][data-id='{path_key}']"),
        )
    })?;
    key("Escape")?;
    ui.dispatch(ChromeIntent::PlaceTree {
        tree: tree(ui, waiting),
        to: canopy::browser::Move::History,
    });
    start_page(ui)?;
    wait("settled tree offered again", || {
        visible(
            ui,
            &format!("[data-start=suggestion][data-id='{tree_key}']"),
        )
    })?;
    show_suggestions()?;
    click_chrome(
        ui,
        &format!("[data-start=suggestion][data-id='{tree_key}']"),
    )?;
    wait("suggested tree restores last page", || {
        ui.snapshot().unwrap().current == Some(waiting)
            && !ui.pages.selected_page().native.is_loading()
    })?;
    assert!(browser
        .tree_states()?
        .iter()
        .any(|t| t.root.root() == waiting && t.place().is_tab()));
    ui.dispatch(ChromeIntent::PlaceTree {
        tree: tree(ui, waiting),
        to: canopy::browser::Move::Shelf(canopy::browser::Slot::First),
    });
    assert!(browser.snapshot()?.visits.iter().any(|v| v.id == page));
    println!("PASS three suggestion kinds, reasons and hover actions, frozen keys across two refreshes, painted-key activation, new-entry ranking, Keep page/tree, persisted cross, path activation and Keep, tree restoration and no backfill.");
    Ok(())
}

fn chrome_fill(ui: &Ui, data: &std::path::Path) -> Result<()> {
    use canopy::browser::{Browser, ImportedPage};
    let mut browser = Browser::open(&data.join("forest.sqlite3"))?;
    let connection = rusqlite::Connection::open(data.join("forest.sqlite3"))?;
    connection.execute("DELETE FROM visit_events", [])?;
    let pages: Vec<_> = (0..12)
        .map(|i| ImportedPage {
            url: web_url(&format!("https://chrome{i}.test/")).unwrap(),
            title: format!("Chrome {i}"),
            visits: 100 - i,
            typed: 0,
            last_visit: None,
            source: None,
        })
        .collect();
    browser.replace_imported("test", &pages)?;
    for page in &pages[..8] {
        browser.add_bookmark(canopy::browser::BookmarkDraft::new(
            canopy::browser::BookmarkUrl::try_from_url(page.url.clone())?,
            &page.title,
            None,
        ))?;
    }
    browser.decline(&canopy::suggest::SuggestionKey::Page(pages[8].url.clone()))?;
    ui.dispatch(ChromeIntent::SetTheme(ThemeMode::Dark));
    start_page(ui)?;
    wait("Chrome fills every remaining place", || {
        chrome(ui, "canopy.state().start.suggested.map(s=>s.why)").is_ok_and(|v| {
            v == serde_json::json!(["Often in Chrome", "Often in Chrome", "Often in Chrome"])
        })
    })?;
    assert_eq!(
        chrome(ui, "canopy.state().start.suggested.map(s=>s.title)")?,
        serde_json::json!(["Chrome 9", "Chrome 10", "Chrome 11"])
    );
    println!("PASS Chrome history fills all three places after eight bookmarked pages and a declined key.");
    Ok(())
}
