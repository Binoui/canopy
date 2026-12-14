use anyhow::Result;
use canopy::{
    browser::{Browser, ThemeMode, VisitId},
    chrome::{ChromeHost, ChromeIntent},
    ui::Ui,
};
use gtk::prelude::*;
use webkit2gtk::WebViewExt;
mod common;
use common::*;
fn open(ui: &Ui) -> Result<()> {
    key("ctrl+e")?;
    wait("Canopy in position", || {
        visible(ui, "#forest-canopy .canopy-item")
            && chrome(ui, "mapView?.zoom === null").is_ok_and(|v| v == true)
    })?;
    Ok(())
}
fn level(ui: &Ui, name: &str) -> Result<()> {
    click_chrome(ui, &format!("#canopy-zoom [data-level={name}]"))?;
    wait(&format!("zoom preset {name}"), || {
        chrome(ui, "mapView.drawn").is_ok_and(|v| v == name)
    })?;
    Ok(())
}
fn page(ui: &Ui, id: VisitId) -> Result<String> {
    let selector = format!("#forest-canopy [data-page='{id}']");
    chrome(
        ui,
        &format!("(focusItem(canopyValue().items.find(i=>i.pages?.includes('{id}')).k),true)"),
    )?;
    pump(50);
    Ok(selector)
}
fn stress_anchor(source: &std::path::Path) -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::copy(source, dir.path().join("forest.sqlite3"))?;
    std::fs::write(dir.path().join("canopy-layout"), "islands")?;
    start(dir.path())?;
    std::fs::write(dir.path().join("experimental-page-windows"), "on")?;
    let ui = Ui::new(dir.path())?;
    ui.window.show_all();
    ready(&ui)?;
    ui.window.resize(1440, 900);
    pump(200);
    let current = ui.snapshot()?.current.unwrap();
    open(&ui)?;
    for (width, height) in [(1440, 900), (1920, 1000)] {
        ui.window.resize(width, height);
        pump(200);
        for zoom in ["far", "middle", "near"] {
            level(&ui, zoom)?;
            println!(
                "stress geometry {width} {zoom}: {}",
                chrome(
                    &ui,
                    r#"(()=>{const v=canopyValue(),n=v.items.findIndex(i=>i.go && i.up===null),r=v.items[n],c=v.items.find(i=>i.up===n);return {firstEdge:c?Math.hypot(c.x-r.x,c.y-r.y):null,scale:scaleNow()};})()"#
                )?
            );
        }
        page(&ui, current)?;
        let mut max_error = 0_f64;
        let mut seen = std::collections::HashSet::new();
        for button in ["5", "4"] {
            for _ in 0..12 {
                chrome(
                    &ui,
                    &format!(
                        r#"(()=>{{const i=canopyValue().items.find(i=>i.pages?.includes('{current}')),r=mapView.nodes.get(i.k).el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();const x=Math.round(r.left+r.width*.58),y=Math.round(r.top+r.height*.47);globalThis.proof={{page:'{current}',f:[(x-r.left)/r.width,(y-r.top)/r.height],at:[x-v.left,y-v.top]}};return true;}})()"#
                    ),
                )?;
                let at = chrome(&ui, "proof.at")?;
                let v = rect(&ui, "#forest-canopy")?;
                move_to(
                    (v.0 + at[0].as_f64().unwrap()).round() as i32,
                    (v.1 + at[1].as_f64().unwrap()).round() as i32,
                )?;
                xdo(&["click", button])?;
                pump(100);
                let error=chrome(&ui,r#"(()=>{const i=canopyValue().items.find(i=>i.pages?.includes(proof.page)),r=mapView.nodes.get(i.k).el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();return Math.hypot(r.left-v.left+r.width*proof.f[0]-proof.at[0],r.top-v.top+r.height*proof.f[1]-proof.at[1]);})()"#)?.as_f64().unwrap();
                max_error = max_error.max(error);
                assert!(error <= 1., "stress wheel anchor error {error}");
                seen.insert(chrome(&ui, "mapView.drawn")?.as_str().unwrap().to_owned());
            }
        }
        assert_eq!(seen.len(), 3);
        println!("PASS stress Islands real wheel across both thresholds both ways at {width}x{height}, maximum error {max_error:.6} CSS px.");
    }
    ui.window.close();
    Ok(())
}
fn main() -> Result<()> {
    let _runtime = private_runtime()?;
    if let Some(path) = std::env::var_os("CANOPY_STRESS_FIXTURE") {
        return stress_anchor(std::path::Path::new(&path));
    }
    let layout = std::env::var("CANOPY_TEST_LAYOUT").unwrap_or_else(|_| "islands".into());
    assert!(matches!(layout.as_str(), "flow" | "islands"));
    let dir = tempfile::tempdir()?;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut buf = [0; 4096];
            let _ = stream.read(&mut buf);
            let body = "<!doctype html><title>Local conversation and test</title>Local page";
            let _=write!(stream,"HTTP/1.1 200 OK\r\nContent-Type:text/html\r\nContent-Length:{}\r\nConnection:close\r\n\r\n{body}",body.len());
        }
    });
    let path = dir.path().join("forest.sqlite3");
    let mut b = Browser::open(&path)?;
    let roots = b.add_roots(
        &(0..5)
            .map(|n| url::Url::parse(&format!("http://hub{n}.localhost:{port}/{n}")).unwrap())
            .collect::<Vec<_>>(),
    )?;
    let trees: Vec<_> = b.tree_states()?.into_iter().map(|t| t.root).collect();
    b.place_tree(
        trees[3],
        canopy::browser::Move::Shelf(canopy::browser::Slot::First),
    )?;
    b.place_tree(trees[4], canopy::browser::Move::History)?;
    let db = rusqlite::Connection::open(&path)?;
    let mut ids = vec![roots[0]];
    for n in 1..=8 {
        let id: VisitId = ulid::Ulid::new().to_string().parse()?;
        db.execute(
            "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?,?,?,?,?,?)",
            rusqlite::params![
                id.to_string(),
                ids.last().unwrap().to_string(),
                format!("http://test.localhost:{port}/{n}"),
                format!("Question {n}"),
                n,
                (n <= 6).then_some(n)
            ],
        )?;
        if n <= 6 {
            db.execute(
                "INSERT INTO visit_events(visit_id,kind,at) VALUES(?,'new',1)",
                [id.to_string()],
            )?;
        }
        ids.push(id);
    }
    db.execute(
        "INSERT INTO visit_events(visit_id,kind,at) VALUES(?,'return',1)",
        [roots[0].to_string()],
    )?;
    drop(db);
    drop(b);
    start(dir.path())?;
    std::fs::write(dir.path().join("experimental-page-windows"), "on")?;
    let ui = Ui::new(dir.path())?;
    ui.window.resize(1240, 800);
    ui.window.show_all();
    ready(&ui)?;
    ui.dispatch(ChromeIntent::Restore(ids[6]));
    wait("deep page", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(ids[6]))
            && !ui.pages.selected_page().native.is_loading()
    })?;
    open(&ui)?;
    assert_eq!(chrome(&ui, "canopyValue().layout")?, "flow");
    for layout in ["islands", "flow", layout.as_str()] {
        click_chrome(&ui, &format!("#canopy-layout [data-layout={layout}]"))?;
        wait("layout switch", || {
            chrome(&ui, "canopyValue().layout").is_ok_and(|v| v == layout)
        })?;
        assert!(chrome(&ui,"(()=>{const r=document.querySelector('#forest-canopy [data-current=true][data-page]').getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();return r.left>=v.left && r.right<=v.right && r.top>=v.top && r.bottom<=v.bottom;})()")?==true);
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("canopy-layout"))?.trim(),
        layout
    );
    key("ctrl+e")?;
    open(&ui)?;
    println!("PASS layout switch keeps the current page visible and writes the choice.");
    assert_eq!(chrome(&ui, "typeof canopy.canopyPinch")?, "function");
    let before = chrome(&ui, "mapView.k")?.as_f64().unwrap();
    chrome(&ui,"(()=>{const r=$('forest-canopy').getBoundingClientRect();canopy.canopyPinch(1.02,r.left+r.width/2,r.top+r.height/2);return true;})()")?;
    assert!((chrome(&ui, "mapView.k")?.as_f64().unwrap() - before * 1.02).abs() < 1e-9);
    chrome(&ui,"(()=>{const r=$('forest-canopy').getBoundingClientRect();canopy.canopyPinch(1/1.02,r.left+r.width/2,r.top+r.height/2);return true;})()")?;
    println!("PASS pinch bridge applies incremental scale; physical delivery remains unproven.");
    assert_eq!(text(&ui, "#forest-button"), "Canopy");
    assert_eq!(chrome(&ui, "mapView.drawn")?, "near");
    assert_eq!(
        chrome(
            &ui,
            "canopyValue().items.filter(i=>i.kind==='tree').map(i=>i.id)"
        )?,
        serde_json::json!(roots[..3]
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>())
    );
    assert_eq!(
        chrome(&ui, "document.activeElement.dataset.current")?,
        "true"
    );
    pump(600);
    assert!(!visible(&ui, "#canopy-tip"));
    let step = chrome(
        &ui,
        "(['Left','Right','Up','Down'])[canopyValue().items[+document.activeElement.dataset.index].nav.findIndex(n=>n!==null)]",
    )?;
    key(step.as_str().unwrap())?;
    pump(600);
    assert!(visible(&ui, "#canopy-tip"));
    println!("PASS initial focus has no tooltip; keyboard movement shows it.");
    println!("PASS Canopy opens with page previews, current first, tabs only, named counts, current focus.");
    let hub = page(&ui, roots[0])?;
    click_chrome(&ui, &format!("{hub} .lb"))?;
    wait("hub click", || {
        !visible(&ui, "#forest") && ui.snapshot().is_ok_and(|s| s.current == Some(roots[0]))
    })?;
    open(&ui)?;
    assert_eq!(chrome(&ui, "S.forest.canopy.back.id")?, ids[6].to_string());
    click_chrome(&ui, "#canopy-back")?;
    wait("Back deep", || {
        !visible(&ui, "#forest") && ui.snapshot().is_ok_and(|s| s.current == Some(ids[6]))
    })?;
    open(&ui)?;
    let hub = page(&ui, roots[0])?;
    click_chrome(&ui, &hub)?;
    wait("hub again", || !visible(&ui, "#forest"))?;
    open(&ui)?;
    level(&ui, "far")?;
    let run = page(&ui, ids[6])?;
    click_chrome(&ui, &run)?;
    wait("folded return", || {
        !visible(&ui, "#forest") && ui.snapshot().is_ok_and(|s| s.current == Some(ids[6]))
    })?;
    println!("PASS owner journey deep to hub to Back and folded run returns to the deep page.");
    open(&ui)?;
    level(&ui, "near")?;
    assert_eq!(chrome(&ui,"canopyValue().items.filter(i=>i.pages?.length).filter(i=>i.pages.includes(S.frame.current)).length")?.as_u64(),Some(1));
    page(&ui, ids[6])?;
    for button in ["5", "4"] {
        for _ in 0..12 {
            chrome(
                &ui,
                &format!(
                    r#"(()=>{{const item=canopyValue().items.find(i=>i.pages?.includes('{}')),node=mapView.nodes.get(item.k),r=node.el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();const x=Math.round(r.left+r.width*.58),y=Math.round(r.top+r.height*.47);globalThis.proof={{page:'{}',f:[(x-r.left)/r.width,(y-r.top)/r.height],at:[x-v.left,y-v.top]}};return true;}})()"#,
                    ids[6], ids[6]
                ),
            )?;
            let at = chrome(&ui, "proof.at")?;
            let v = rect(&ui, "#forest-canopy")?;
            move_to(
                (v.0 + at[0].as_f64().unwrap()).round() as i32,
                (v.1 + at[1].as_f64().unwrap()).round() as i32,
            )?;
            xdo(&["click", button])?;
            pump(80);
            let error=chrome(&ui,r#"(()=>{const i=canopyValue().items.find(i=>i.pages?.includes(proof.page)),r=mapView.nodes.get(i.k).el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();return Math.hypot(r.left-v.left+r.width*proof.f[0]-proof.at[0],r.top-v.top+r.height*proof.f[1]-proof.at[1]);})()"#)?.as_f64().unwrap();
            assert!(error <= 1., "fractional wheel anchor error {error}");
            assert!(
                chrome(
                    &ui,
                    &format!(
                        "canopyValue().items.find(i=>i.k===mapView.focus).pages?.includes('{}')",
                        ids[6]
                    )
                )? == true
            );
        }
    }
    println!("PASS real wheel keeps an off-centre page point within 1 CSS px across both thresholds both ways.");

    level(&ui, "middle")?;
    page(&ui, ids[6])?;
    chrome(
        &ui,
        &format!(
            r#"(()=>{{const i=canopyValue().items.find(i=>i.pages?.includes('{}')),r=mapView.nodes.get(i.k).el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();const x=Math.round(r.left+r.width*.58),y=Math.round(r.top+r.height*.47);globalThis.proof={{page:'{}',f:[(x-r.left)/r.width,(y-r.top)/r.height],at:[x-v.left,y-v.top]}};return true;}})()"#,
            ids[6], ids[6]
        ),
    )?;
    let at = chrome(&ui, "proof.at")?;
    let viewport = rect(&ui, "#forest-canopy")?;
    move_to(
        (viewport.0 + at[0].as_f64().unwrap()).round() as i32,
        (viewport.1 + at[1].as_f64().unwrap()).round() as i32,
    )?;
    eval(
        &ui,
        "setTimeout(()=>{document.title='A refreshed test page'},40);true",
    )?;
    xdo(&["click", "--repeat", "12", "--delay", "8", "4"])?;
    wait("continuous wheel Near", || {
        chrome(&ui, "mapView.drawn === 'near' && mapView.asked === null").is_ok_and(|v| v == true)
    })?;
    wait("incoming page title", || {
        ui.snapshot().is_ok_and(|s| {
            s.visits
                .iter()
                .any(|v| v.id == ids[6] && v.title == "A refreshed test page")
        })
    })?;
    assert!(
        chrome(
            &ui,
            r#"(()=>{const i=canopyValue().items.find(i=>i.pages?.includes(proof.page)),r=mapView.nodes.get(i.k).el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();return Math.hypot(r.left-v.left+r.width*proof.f[0]-proof.at[0],r.top-v.top+r.height*proof.f[1]-proof.at[1])<=1;})()"#
        )? == true
    );
    xdo(&["click", "--repeat", "20", "--delay", "8", "5"])?;
    wait("continuous wheel Far", || {
        chrome(&ui, "mapView.drawn === 'far' && mapView.asked === null").is_ok_and(|v| v == true)
    })?;
    assert!(
        chrome(
            &ui,
            r#"(()=>{const i=canopyValue().items.find(i=>i.pages?.includes(proof.page)),r=mapView.nodes.get(i.k).el.getBoundingClientRect(),v=$('forest-canopy').getBoundingClientRect();return Math.hypot(r.left-v.left+r.width*proof.f[0]-proof.at[0],r.top-v.top+r.height*proof.f[1]-proof.at[1])<=1;})()"#
        )? == true
    );
    level(&ui, "middle")?;
    let viewport = rect(&ui, "#forest-canopy")?;
    move_to(
        (viewport.0 + viewport.2 - 16.) as i32,
        (viewport.1 + viewport.3 - 16.) as i32,
    )?;
    xdo(&["mousedown", "1"])?;
    wait("held background", || {
        chrome(&ui, "canopy.state().buttons").is_ok_and(|v| v == 1)
    })?;
    xdo(&["click", "--repeat", "5", "--delay", "8", "4"])?;
    wait("pending Near reply", || {
        chrome(&ui, "mapView.asked === 'near'").is_ok_and(|v| v == true)
    })?;
    let request = chrome(&ui, "mapView.request")?.as_u64().unwrap();
    xdo(&["click", "--repeat", "5", "--delay", "8", "5"])?;
    assert!(chrome(&ui, "mapView.request")?.as_u64().unwrap() > request);
    xdo(&["mouseup", "1"])?;
    wait("reversal supersedes held reply", || {
        chrome(&ui, "mapView.drawn === 'middle' && mapView.asked === null").is_ok_and(|v| v == true)
    })?;
    assert!(visible(&ui, "#forest"));
    println!("PASS continuous real wheel, title refresh and reversal of a held threshold reply preserve the page anchor.");
    level(&ui, "middle")?;
    page(&ui, ids[6])?;
    // A wheel over empty space: the nearest page must not jump when a new level is laid out.
    // Start from the point farthest from every item, so it stays empty through the wheel.
    chrome(
        &ui,
        r#"(()=>{const v=$('forest-canopy').getBoundingClientRect(),c=[...mapView.nodes.values()].map(n=>screenOf(n));let best=null;for(let x=40;x<v.width-40;x+=10)for(let y=40;y<v.height-40;y+=10){if(document.elementFromPoint(v.left+x,v.top+y)?.closest('.canopy-item'))continue;const d=Math.min(...c.map(p=>Math.hypot(p[0]-x,p[1]-y)));if(!best||d>best.d)best={d,x,y};}globalThis.empty=[best.x,best.y];return true;})()"#,
    )?;
    let viewport = rect(&ui, "#forest-canopy")?;
    let at = chrome(&ui, "empty")?;
    move_to(
        (viewport.0 + at[0].as_f64().unwrap()).round() as i32,
        (viewport.1 + at[1].as_f64().unwrap()).round() as i32,
    )?;
    chrome(&ui, "(()=>{const v=$('forest-canopy').getBoundingClientRect();empty=[Math.round(v.left+empty[0])-v.left,Math.round(v.top+empty[1])-v.top];return true;})()")?;
    let mut crossed = 0;
    for button in ["4", "4", "4", "5", "5", "5", "5", "5"] {
        if chrome(&ui, "(()=>{const v=$('forest-canopy').getBoundingClientRect();return !!document.elementFromPoint(v.left+empty[0],v.top+empty[1])?.closest('.canopy-item');})()")? == true {
            break;
        }
        chrome(&ui, "(()=>{const n=nearestPage(empty);globalThis.before={page:n.page,off:n.off,k:mapView.k,drawn:mapView.drawn};return true;})()")?;
        xdo(&["click", button])?;
        wait("empty wheel reply", || {
            chrome(&ui, "mapView.asked === null").is_ok_and(|v| v == true)
        })?;
        pump(40);
        if chrome(&ui, "mapView.drawn !== before.drawn")? == true {
            crossed += 1;
        }
        let error = chrome(&ui, r#"(()=>{const n=nodeOfPage(before.page),[x,y]=screenOf(n),f=mapView.k/before.k;return Math.hypot(empty[0]-x-before.off[0]*f,empty[1]-y-before.off[1]*f);})()"#)?.as_f64().unwrap();
        assert!(
            error <= 1.5,
            "empty-space wheel moved the nearest page by {error} CSS px"
        );
    }
    assert!(
        crossed >= 2,
        "empty-space wheel crossed only {crossed} thresholds"
    );
    println!("PASS real wheel over empty space keeps the nearest page in place when the map is laid out again, in and out.");
    level(&ui, "middle")?;
    let target = page(&ui, ids[6])?;
    let (x, y) = chrome_point(&ui, &target)?;
    move_to(x, y)?;
    let pan = chrome(&ui, "mapView.pan")?;
    xdo(&["mousedown", "1"])?;
    wait("held map button", || {
        chrome(&ui, "canopy.state().buttons").is_ok_and(|v| v == 1)
    })?;
    ui.dispatch(ChromeIntent::RenameTree(
        trees[0],
        "A refreshed conversation".into(),
    ));
    wait("held forest paint", || {
        chrome(&ui, "canopy.state().deferred.includes('forest')").is_ok_and(|v| v == true)
    })?;
    for n in 1..=8 {
        move_to(x + n * 5, y + 2)?;
    }
    xdo(&["mouseup", "1"])?;
    pump(200);
    assert!(visible(&ui, "#forest"));
    assert_eq!(ui.snapshot()?.current, Some(ids[6]));
    assert!(
        (chrome(&ui, "mapView.pan[0]")?.as_f64().unwrap() - pan[0].as_f64().unwrap() - 40.).abs()
            < 2.
    );
    println!("PASS real stepped drag holds refresh, moves the map and suppresses activation.");
    page(&ui, ids[6])?;
    key("Left")?;
    assert!(
        chrome(
            &ui,
            "document.activeElement.closest('#forest-canopy')!==null"
        )? == true
    );
    for _ in 0..14 {
        key("Tab")?;
        assert!(chrome(&ui, "document.activeElement.closest('#forest')!==null")? == true);
    }
    page(&ui, ids[6])?;
    key("plus")?;
    key("minus")?;
    let target = page(&ui, roots[0])?;
    hover_chrome(&ui, &target)?;
    pump(500);
    assert!(visible(&ui, "#canopy-tip"));
    key("shift+F10")?;
    wait("page menu", || visible(&ui, "#popover [data-node-action]"))?;
    key("Escape")?;
    let label = format!("#forest-canopy [data-id='{}']", roots[0]);
    chrome(&ui, &format!("(focusItem('t:{}'),true)", roots[0]))?;
    hover_chrome(&ui, &label)?;
    xdo(&["click", "3"])?;
    wait("tree menu", || visible(&ui, "[data-tab-action=pin]"))?;
    click_chrome(&ui, "[data-tab-action=pin]")?;
    assert!(visible(&ui, "#forest"));
    println!(
        "PASS arrows, Tab trap, plus/minus, in-map hover, page and tree menus keep map usable."
    );
    std::fs::create_dir_all(".cache/shots/canopy-islands")?;
    for width in [1920, 728, 390] {
        ui.window.resize(width, 900);
        pump(200);
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            key("Escape")?;
            open(&ui)?;
            ui.dispatch(ChromeIntent::SetTheme(mode));
            pump(100);
            for zoom in ["far", "middle", "near"] {
                println!("capture width={width} theme={mode:?} zoom={zoom}");
                level(&ui, zoom)?;
                ui.window.resize(width + 1, 900);
                pump(50);
                ui.window.resize(width, 900);
                pump(100);
                save_window(
                    &ui,
                    &format!(
                        ".cache/shots/canopy-islands/smoke-{layout}-{width}-{}-{zoom}.png",
                        if mode == ThemeMode::Dark {
                            "dark"
                        } else {
                            "light"
                        }
                    ),
                )?;
            }
        }
    }
    ui.window.resize(1240, 800);
    pump(150);
    level(&ui, "near")?;
    let current = page(&ui, ids[6])?;
    let before = ui.pages.read(|b| b.showings())?.times(ids[6]);
    click_chrome(&ui, &current)?;
    wait("current click closes", || !visible(&ui, "#forest"))?;
    assert_eq!(ui.pages.read(|b| b.showings())?.times(ids[6]), before);
    open(&ui)?;
    let current = page(&ui, ids[6])?;
    hover_chrome(&ui, &current)?;
    key("Menu")?;
    click_chrome(&ui, "[data-node-action=copy]")?;
    assert!(visible(&ui, "#forest"));
    chrome(&ui, &format!("(focusItem('t:{}'),true)", roots[0]))?;
    key("Menu")?;
    click_chrome(&ui, "[data-tab-action=rename]")?;
    type_text("Messenger map")?;
    key("Return")?;
    wait("map renamed", || {
        text(&ui, "#forest-canopy")
            .to_lowercase()
            .contains("messenger map")
    })?;
    chrome(&ui, &format!("(focusItem('t:{}'),true)", roots[0]))?;
    key("Menu")?;
    click_chrome(&ui, "[data-tab-action=unpin]")?;
    assert!(visible(&ui, "#forest"));
    chrome(&ui, &format!("(focusItem('t:{}'),true)", roots[2]))?;
    click_chrome(&ui, &format!("#forest-canopy [data-id='{}']", roots[2]))?;
    wait("tree name resumes its page", || {
        !visible(&ui, "#forest") && ui.snapshot().is_ok_and(|s| s.current == Some(roots[2]))
    })?;
    open(&ui)?;
    assert!(!visible(&ui, "#canopy-back"));
    let deep = page(&ui, ids[6])?;
    click_chrome(&ui, &deep)?;
    wait("return from another tree", || !visible(&ui, "#forest"))?;
    open(&ui)?;
    for (id, action) in [(roots[1], "save"), (roots[2], "settle")] {
        chrome(&ui, &format!("(focusItem('t:{id}'),true)"))?;
        key("Menu")?;
        click_chrome(&ui, &format!("[data-tab-action={action}]"))?;
        wait("tree leaves open map", || {
            chrome(&ui, &format!("!canopyValue().items.some(i=>i.id==='{id}')"))
                .is_ok_and(|v| v == true)
        })?;
        assert!(visible(&ui, "#forest"));
    }
    level(&ui, "near")?;
    page(&ui, ids[7])?;
    key("Menu")?;
    click_chrome(&ui, "[data-node-action=dismiss]")?;
    wait("dismissed waiting leaves map", || {
        chrome(
            &ui,
            &format!(
                "!canopyValue().items.some(i=>i.pages?.includes('{}'))",
                ids[7]
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    page(&ui, ids[5])?;
    key("Menu")?;
    click_chrome(&ui, "[data-node-action=put-away-branch]")?;
    wait("put-away branch leaves map", || {
        chrome(
            &ui,
            &format!(
                "!canopyValue().items.some(i=>i.pages?.includes('{}'))",
                ids[5]
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    assert!(visible(&ui, "#forest"));
    println!("PASS current activation adds no showing; tree names resume pages; absent Back, Copy, Rename, Unpin, Save, Settle, Dismiss and Put away work in the map.");
    key("Escape")?;
    assert!(!visible(&ui, "#forest"));
    key("ctrl+h")?;
    wait("History", || visible(&ui, "#forest-history"))?;
    key("ctrl+e")?;
    wait("History to Canopy", || visible(&ui, "#forest-canopy"))?;
    key("ctrl+e")?;
    wait("zoom back to the page", || !visible(&ui, "#forest"))?;
    println!("PASS responsive dark/light captures, Escape, Ctrl+H and Ctrl+E transitions.");
    ui.window.close();
    drop(ui);
    pump(200);
    let restarted = Ui::new(dir.path())?;
    restarted.window.show_all();
    ready(&restarted)?;
    restarted.window.resize(1240, 800);
    pump(200);
    open(&restarted)?;
    assert_eq!(chrome(&restarted, "canopyValue().layout")?, layout);
    assert_eq!(chrome(&restarted, "mapView.drawn")?, "near");
    println!("PASS restarted app restores the chosen layout with page previews.");
    restarted.window.close();
    drop(restarted);
    pump(200);
    dormant_rail_journey(&layout, port)?;
    Ok(())
}

fn dormant_rail_journey(layout: &str, port: u16) -> Result<()> {
    let dir = tempfile::tempdir()?;
    std::fs::write(dir.path().join("canopy-layout"), layout)?;
    let path = dir.path().join("forest.sqlite3");
    let mut b = Browser::open(&path)?;
    let root = b.add_roots(&[url::Url::parse(&format!(
        "http://hub.localhost:{port}/root"
    ))?])?[0];
    let db = rusqlite::Connection::open(&path)?;
    let day_ms = 86_400_000_i64;
    let base = 1_765_000_000_000_i64;
    db.execute(
        "UPDATE visits SET title='Daily Hub', created_at=?1, opened_at=?1 WHERE id=?2",
        rusqlite::params![base - 6 * day_ms, root.to_string()],
    )?;
    db.execute(
        "UPDATE visit_events SET at=?1 WHERE visit_id=?2",
        rusqlite::params![base - 6 * day_ms, root.to_string()],
    )?;
    let old_specs = [
        ("Archive Alpha", base - 5 * day_ms),
        ("Archive Beta", base - 5 * day_ms + 60_000),
        ("Archive Gamma", base - 5 * day_ms + 120_000),
    ];
    let mut old_ids = Vec::new();
    for (idx, (title, at)) in old_specs.iter().enumerate() {
        let id: VisitId = ulid::Ulid::new().to_string().parse()?;
        db.execute(
            "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?5,?5)",
            rusqlite::params![
                id.to_string(),
                root.to_string(),
                format!("http://archive{idx}.localhost:{port}/{idx}"),
                title,
                at,
            ],
        )?;
        db.execute(
            "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'new',?2)",
            rusqlite::params![id.to_string(), at],
        )?;
        old_ids.push(id);
    }
    db.execute(
        "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'return',?2)",
        rusqlite::params![root.to_string(), base - 1_800_000],
    )?;
    let recent: VisitId = ulid::Ulid::new().to_string().parse()?;
    db.execute(
        "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?5,?5)",
        rusqlite::params![
            recent.to_string(),
            root.to_string(),
            format!("http://recent.localhost:{port}/now"),
            "Current Topic",
            base,
        ],
    )?;
    db.execute(
        "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'new',?2)",
        rusqlite::params![recent.to_string(), base],
    )?;
    db.execute("UPDATE session SET current_id=?1", [recent.to_string()])?;
    db.execute(
        "UPDATE tree_state SET last_visit_id=?1",
        [recent.to_string()],
    )?;
    drop(db);
    drop(b);

    start(dir.path())?;
    std::fs::write(dir.path().join("experimental-page-windows"), "on")?;
    let ui = Ui::new(dir.path())?;
    ui.window.resize(1240, 800);
    ui.window.show_all();
    ready(&ui)?;
    open(&ui)?;

    assert_eq!(
        chrome(
            &ui,
            "document.querySelectorAll('#forest-canopy .canopy-item[data-kind=day]').length"
        )?
        .as_u64(),
        Some(1)
    );
    assert_eq!(
        chrome(
            &ui,
            "document.querySelector('#forest-canopy .canopy-item[data-kind=day]').hasAttribute('data-page')"
        )?,
        false
    );
    assert_eq!(
        chrome(
            &ui,
            "canopyValue().items.filter(i=>i.pages?.includes(S.frame.current)).length"
        )?
        .as_u64(),
        Some(1)
    );

    let before = chrome(
        &ui,
        r#"(()=>{const el=document.querySelector('#forest-canopy .canopy-item[data-kind=day]'),r=el.getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2];})()"#,
    )?;
    click_chrome(&ui, "#forest-canopy .canopy-item[data-kind=day]")?;
    wait("day chip unfolds", || {
        chrome(
            &ui,
            "document.querySelector('#forest-canopy .canopy-item[data-kind=day]')?.dataset.open === 'true' && mapView.motion === null",
        )
        .is_ok_and(|v| v == true)
    })?;
    assert!(
        chrome(
            &ui,
            "document.querySelectorAll('#forest-canopy .canopy-item[data-dormant=true]').length >= 3"
        )? == true
    );
    let after = chrome(
        &ui,
        r#"(()=>{const el=document.querySelector('#forest-canopy .canopy-item[data-kind=day]'),r=el.getBoundingClientRect();return [r.left+r.width/2,r.top+r.height/2];})()"#,
    )?;
    let drift = (after[0].as_f64().unwrap() - before[0].as_f64().unwrap())
        .hypot(after[1].as_f64().unwrap() - before[1].as_f64().unwrap());
    assert!(drift <= 1.5, "day chip drifted {drift} CSS px on unfold");

    click_chrome(&ui, "#forest-canopy .canopy-item[data-kind=day]")?;
    wait("day chip folds", || {
        chrome(
            &ui,
            "document.querySelector('#forest-canopy .canopy-item[data-kind=day]')?.dataset.open === 'false' && mapView.motion === null",
        )
        .is_ok_and(|v| v == true)
    })?;
    assert_eq!(
        chrome(
            &ui,
            "document.querySelectorAll('#forest-canopy .canopy-item[data-dormant=true]').length"
        )?
        .as_u64(),
        Some(0)
    );
    println!("PASS day chip toggles unfold/fold cleanly while staying anchored under the pointer.");

    key("slash")?;
    type_text("archive alpha")?;
    wait("find highlights closed chip", || {
        chrome(
            &ui,
            "document.querySelector('#forest-canopy[data-finding] .canopy-item[data-kind=day][data-hits=\"1\"] .hits') !== null",
        )
        .is_ok_and(|v| v == true)
    })?;
    key("Return")?;
    wait("reveal unfolds and focuses hit", || {
        chrome(
            &ui,
            &format!(
                "mapView.motion === null && document.activeElement?.dataset.hit === 'true' && canopyValue().items[+document.activeElement.dataset.index]?.pages?.includes('{}')",
                old_ids[0]
            ),
        )
        .is_ok_and(|v| v == true)
    })?;
    key("Escape")?;
    wait("first escape clears find", || {
        chrome(
            &ui,
            "$('forest-find').value === '' && !('finding' in $('forest-canopy').dataset)",
        )
        .is_ok_and(|v| v == true)
    })?;
    assert!(visible(&ui, "#forest"));
    println!("PASS Find highlights closed chip, Enter unfolds and focuses hit, and Escape clears query first.");

    key("0")?;
    wait("fit settles", || {
        chrome(&ui, "mapView.motion === null && mapView.asked === null").is_ok_and(|v| v == true)
    })?;
    assert!(
        chrome(
            &ui,
            r#"(()=>{const v=$('forest-canopy').getBoundingClientRect();return [...mapView.nodes.values()].every(n=>{const r=n.el.getBoundingClientRect(),cx=r.left+r.width/2,cy=r.top+r.height/2;return cx>=v.left&&cx<=v.right&&cy>=v.top&&cy<=v.bottom;});})()"#
        )? == true
    );
    println!("PASS 0 fits the tree inside the viewport.");

    chrome(
        &ui,
        "(focusItem(document.querySelector('#forest-canopy .canopy-item[data-kind=day]').dataset.key),true)",
    )?;
    key("Menu")?;
    wait("chip menu", || {
        visible(&ui, "#popover [data-tab-action=put-away]")
    })?;
    click_chrome(&ui, "#popover [data-tab-action=put-away]")?;
    wait("day put away shows undo", || {
        chrome(
            &ui,
            "document.querySelectorAll('#forest-canopy .canopy-item[data-kind=day]').length === 0",
        )
        .is_ok_and(|v| v == true)
            && visible(&ui, "#toast button")
    })?;
    assert!(visible(&ui, "#forest"));
    println!("PASS chip context menu Put away settles the day, shows Undo, and keeps Canopy open.");

    key("ctrl+h")?;
    wait("switch to history rehomes find", || {
        chrome(&ui, "$('forest-find').parentElement?.id === 'history-top'").is_ok_and(|v| v == true)
    })?;
    key("ctrl+e")?;
    wait("switch back to canopy rehomes find", || {
        chrome(
            &ui,
            "$('forest-find').parentElement?.classList.contains('forest-toolbar')",
        )
        .is_ok_and(|v| v == true)
    })?;
    println!("PASS switching between History and Canopy re-homes #forest-find cleanly.");

    ui.window.close();
    Ok(())
}
