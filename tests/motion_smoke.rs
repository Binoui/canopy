use anyhow::{ensure, Context, Result};
use canopy::{
    address::web_url,
    browser::{NavigationTarget, VisitId},
    pages::Go,
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::Value;
use std::{
    io::Write,
    net::TcpListener,
    thread,
    time::{Duration, Instant},
};
use webkit2gtk::WebViewExt;

mod common;
#[path = "common/http.rs"]
mod http;
use common::*;

fn fixture() -> Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let Ok(request) = http::request(&mut socket) else {
                continue;
            };
            let request = String::from_utf8_lossy(&request);
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let body = format!(
                "<!doctype html><title>{path}</title><h1>{path}</h1>
                 <p><a id='follow' href='/leaf'>Follow a link</a></p>
                 <p><a id='adjacent' href='/adjacent'>Later beside the current page</a></p>
                 <p><a id='first-later' href='/later-one'>First Later</a></p>
                 <p><a id='last-later' href='/later-two'>Other Later</a></p>"
            );
            let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    Ok(base)
}

fn go(ui: &Ui, base: &str, path: &str, parent: Option<VisitId>) -> Result<VisitId> {
    ui.pages.go(Go::Address {
        url: web_url(&format!("{base}/{path}"))?,
        target: parent.map_or(NavigationTarget::Root, NavigationTarget::ChildOf),
    })?;
    wait(path, || {
        ui.snapshot().is_ok_and(|s| {
            s.current_visit()
                .is_some_and(|visit| visit.url.path() == format!("/{path}"))
        }) && !ui.pages.selected_page().native.is_loading()
    })?;
    ui.snapshot()?.current.context("current page")
}

fn install_probe(ui: &Ui) -> Result<()> {
    chrome(
        ui,
        r#"(() => {
          const ids = new Map();
          const children = id => [...document.getElementById(id).children];
          const width = el => el.getBoundingClientRect().width;
          const norm = key => key?.replace(/[0-9A-HJKMNP-TV-Z]{26}/g, id => ids.get(id) ?? id) ?? null;
          const column = document.getElementById('tree-column');
          const state = window.motionSmoke = {
            everBusy: false,
            checkTabs: false,
            leavingWidths: null,
            laterFollow: null,
            tabGaps: [],
            crossings: [],
            openings: [],
            path(id) { return norm(id); },
            read() {
              for (const [id, visit] of Object.entries(S.frame.visits)) ids.set(id, new URL(visit.url).pathname);
              const active = document.activeElement;
              const strip = children('strip-track');
              const motion = canopy.state({sampleMotion: true}).motion;
              return {
                digest: {
                  strip: strip.map(el => [norm(el.dataset.key), el.dataset.role ?? null, width(el)]),
                  rows: children('column-rows').map(el => norm(el.dataset.key)),
                  tabs: children('tab-row').map(el => [norm(el.dataset.id), width(el), el.getAttribute('aria-selected') === 'true']),
                  focus: [active.localName, active.id, norm(active.dataset.id ?? active.closest('[data-key]')?.dataset.key),
                    norm(active.closest('[data-column-row]')?.dataset.columnRow)],
                },
                busy: motion?.busy ?? false,
                placement: S.layout.column.placement,
                columnWidth: width(column),
                panelEdge: motion?.panelEdge ?? null,
                liveClip: getComputedStyle(column).clipPath !== 'none',
                rowsDouble: !!motion?.sample.rows,
                moving: motion?.sample?.strip?.some(item => {
                  const live = strip.find(el => el.dataset.key === item.key);
                  return live && Math.abs(width(live) - item.w) > 2;
                }) ?? false,
                growingCurrent: motion?.sample?.strip?.some(item => {
                  const live = strip.find(el => el.dataset.key === item.key && el.dataset.role === 'current');
                  return live && item.w < width(live) - 2;
                }) ?? false,
                stripBoxesFit: motion?.sample?.strip?.every(item => item.w <= 350 && item.h <= 36) ?? true,
                clippedRow: motion?.sample?.rows?.some(item => item.clipped) ?? false,
                stages: document.querySelectorAll('[data-motion-stage]').length,
                residue: !!document.querySelector('[data-m-clip], [data-m-travel], .m-twin')
                  || !(motion?.busy) && getComputedStyle(column).clipPath !== 'none'
                  || ['strip-track','column-rows','tree-column','tab-row'].some(id => getComputedStyle(document.getElementById(id)).opacity !== '1'),
              };
            },
          };
          for (const type of ['pointerenter', 'pointerleave']) {
            column.addEventListener(type, () => state.crossings.push([type, performance.now()]));
          }
          new MutationObserver(() => {
            if (column.dataset.placement === 'railOverlay') state.openings.push(performance.now());
          }).observe(column, {attributes: true, attributeFilter: ['data-placement']});
          const tick = () => {
            state.everBusy ||= canopy.state().motion?.busy ?? false;
            if (state.leavingWidths) {
              const widths = canopy.state({sampleMotion: true}).motion.stripLeavingWidths;
              if (widths.length) state.leavingWidths.push(widths);
            }
            if (state.laterFollow && state.path(current()) === '/leaf') {
              const motion = canopy.state({sampleMotion: true}).motion;
              const items = motion.sample?.strip;
              const live = children('strip-track');
              const here = items?.find(item => item.key === current());
              const stayer = items?.find(item => state.path(item.key) === '/later-one');
              if (here && stayer) {
                const gap = parseFloat(getComputedStyle(live[0].parentElement).columnGap);
                state.laterFollow.push({
                  gap: stayer.x - here.x - here.w,
                  allowedGap: gap + motion.stripLeavingWidths.reduce((sum, width) => sum + width, 0),
                  widths: motion.stripLeavingWidths,
                });
              }
            }
            if (state.checkTabs) {
              const tabs = canopy.state({sampleMotion: true}).motion?.sample?.tabs;
              const live = children('tab-row').filter(tab => !tab.hidden);
              const visible = tabs ? tabs.filter(tab => tab.visibleWidth >= 16).length
                : live.filter(tab => width(tab) >= 16).length;
              const open = S.frame.tabs.length;
              if (visible < open) state.tabGaps.push({ visible, open });
            }
            requestAnimationFrame(tick);
          };
          requestAnimationFrame(tick);
          return true;
        })()"#,
    )?;
    Ok(())
}

fn read_when(ui: &Ui, label: &str, when: &str) -> Result<Value> {
    let script = format!(
        "(() => {{ const state = motionSmoke.read(); return ({when}) ? state : null; }})()"
    );
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        let state = chrome(ui, &script)?;
        if !state.is_null() {
            return Ok(state);
        }
        ensure!(Instant::now() < deadline, "{label} never matched: {when}");
        pump(3);
    }
}

fn landed(ui: &Ui, label: &str) -> Result<Value> {
    let deadline = Instant::now() + Duration::from_millis(850);
    loop {
        let state = chrome(ui, "motionSmoke.read()")?;
        if state["busy"] == false {
            ensure!(
                state["stages"] == 0 && state["residue"] == false,
                "motion residue after {label}: {state}"
            );
            return Ok(state);
        }
        ensure!(
            Instant::now() < deadline,
            "motion did not settle after {label}"
        );
        pump(5);
    }
}

fn step(ui: &Ui, label: &str, when: &str, proof: bool) -> Result<Value> {
    let immediate = read_when(ui, label, when)?;
    let settled = landed(ui, label)?;
    ensure!(
        immediate["digest"] == settled["digest"],
        "{label} live state changed during handover\nimmediate: {}\n  settled: {}",
        immediate["digest"],
        settled["digest"],
    );
    if proof {
        ensure!(immediate["busy"] == true, "{label} did not start motion");
    }
    println!("DIGEST {label} {}", settled["digest"]);
    Ok(immediate)
}

fn press(combo: &str) -> Result<()> {
    xdo(&["key", "--clearmodifiers", combo])
}

fn click(ui: &Ui, selector: &str) -> Result<()> {
    let (x, y) = chrome_point(ui, selector)?;
    move_to(x, y)?;
    xdo(&["click", "1"])
}

fn page_click(ui: &Ui, id: &str, button: &str) -> Result<()> {
    let (x, y) = element_point(ui, id)?;
    move_to(x, y)?;
    xdo(&["click", button])
}

fn keyboard_later(ui: &Ui) -> Result<()> {
    ui.pages.selected_page().focus();
    key("F6")?;
    wait("strip focus", || chrome_focused(ui, CURRENT_TAB))?;
    key("End")?;
    wait("Later focus", || {
        chrome_focused(ui, ".strip-later .strip-page")
    })?;
    press("Return")
}

fn name_tree(ui: &Ui, root: VisitId, name: &str) -> Result<()> {
    let tree = ui
        .pages
        .read(|browser| browser.tree_states())?
        .into_iter()
        .find(|tree| tree.root.root() == root)
        .context("tree for the fixture root")?;
    ui.pages.rename_tree(tree.root, name)
}

fn follow_past_moving_later(ui: &Ui, base: &str) -> Result<()> {
    let root = go(ui, base, "motion-root", None)?;
    let leaf = go(ui, base, "leaf", Some(root))?;
    page_click(ui, "adjacent", "2")?;
    read_when(
        ui,
        "queue the first Later stayer",
        "document.querySelector('.strip-later')",
    )?;
    page_click(ui, "first-later", "2")?;
    read_when(
        ui,
        "queue the second Later stayer",
        "document.querySelectorAll('.strip-later').length === 2",
    )?;
    ui.pages.go(Go::Visit(root))?;
    read_when(
        ui,
        "return before the follow",
        "motionSmoke.path(current()) === '/motion-root'",
    )?;
    wait("root loads for the follow", || {
        !ui.pages.selected_page().native.is_loading()
    })?;
    page_click(ui, "last-later", "2")?;
    read_when(
        ui,
        "queue the Later mover before both stayers",
        "Array.from(document.querySelectorAll('.strip-later'), tab => motionSmoke.path(tab.dataset.page)).join() === '/later-two,/later-one,/adjacent'",
    )?;
    landed(ui, "before following past a Later mover")?;

    chrome(ui, "(motionSmoke.laterFollow = [], true)")?;
    ui.pages.go(Go::Visit(leaf))?;
    read_when(
        ui,
        "follow makes the Later tabs trade places",
        "motionSmoke.path(current()) === '/leaf' && Array.from(document.querySelectorAll('.strip-later'), tab => motionSmoke.path(tab.dataset.page)).join() === '/later-one,/adjacent,/later-two'",
    )?;
    landed(ui, "follow past a Later mover")?;
    let samples = chrome(ui, "motionSmoke.laterFollow")?;
    chrome(ui, "(motionSmoke.laterFollow = null, true)")?;
    let frames = samples.as_array().context("samples of the moving strip")?;
    ensure!(
        frames.iter().all(|frame| {
            frame["gap"]
                .as_f64()
                .zip(frame["allowedGap"].as_f64())
                .is_some_and(|(gap, allowed)| gap <= allowed + 0.1)
        }),
        "the moving Later left an unexplained gap in the strip: {samples}"
    );
    ensure!(
        frames.iter().any(|frame| {
            frame["widths"].as_array().is_some_and(|widths| {
                !widths.is_empty() && widths.iter().all(|width| width.as_f64() == Some(0.0))
            })
        }),
        "the Later leavers never reached zero width before handoff: {samples}"
    );
    println!("PASS following past a moving Later collapses its old slot before handoff");
    Ok(())
}

fn column_rest(ui: &Ui, rest: &str) -> Result<()> {
    click_chrome(ui, "#settings-button")?;
    let button = format!("[data-column-rest='{rest}']");
    wait("Column settings", || visible(ui, &button))?;
    click_chrome(ui, &button)?;
    wait("column rest is applied", || {
        chrome(ui, "S.layout.column.rest").is_ok_and(|value| value == rest)
    })?;
    key("Escape")?;
    wait("Settings closed", || !visible(ui, "#popover"))?;
    wait("motion settled", || {
        chrome(ui, "canopy.state().motion.busy").is_ok_and(|value| value == false)
    })
}

fn rail(ui: &Ui, proof: bool) -> Result<()> {
    column_rest(ui, "rail")?;
    landed(ui, "rail rest")?;
    let (x, y) = page_point(ui, 22, 153)?;
    let (outside_x, outside_y) = page_point(ui, 22, 85)?;
    let (x_arg, y_arg) = (x.to_string(), y.to_string());
    let (outside_x_arg, outside_y_arg) = (outside_x.to_string(), outside_y.to_string());
    move_to(outside_x, outside_y)?;
    if proof {
        chrome(
            ui,
            "(motionSmoke.crossings = [], motionSmoke.openings = [], true)",
        )?;
        xdo(&[
            "mousemove",
            "--sync",
            &x_arg,
            &y_arg,
            "sleep",
            "0.025",
            "mousemove",
            "--sync",
            &outside_x_arg,
            &outside_y_arg,
        ])?;
        pump(150);
        ensure!(
            chrome(
                ui,
                r#"(() => {
              const [enter, leave] = motionSmoke.crossings;
              return enter?.[0] === 'pointerenter' && leave?.[0] === 'pointerleave'
                && leave[1] - enter[1] < CanopyMotionPlan.TIMINGS.dwell
                && S.layout.column.placement === 'rail' && motionSmoke.openings.length === 0;
            })()"#
            )? == true,
            "crossing the rail opened it or did not complete inside the dwell",
        );
    }

    chrome(ui, "(motionSmoke.crossings = [], motionSmoke.openings = [], motionSmoke.everBusy = false, true)")?;
    move_to(x, y)?;
    let opened = read_when(ui, "rail hover opens", "state.placement === 'railOverlay'")?;
    let elapsed = chrome(ui, "motionSmoke.openings[0] - motionSmoke.crossings[0][1]")?
        .as_f64()
        .context("rail hover to open time")?;
    ensure!(
        opened["columnWidth"] == 308,
        "the live column must open at once: {opened}"
    );
    ensure!(
        opened["busy"] == proof
            && opened["panelEdge"].is_number() == proof
            && opened["liveClip"] == proof
            && opened["rowsDouble"] == false,
        "unexpected unfold stage: {opened}"
    );
    ensure!(
        if proof {
            elapsed >= 90.0
        } else {
            elapsed < 90.0
        },
        "hover took {elapsed:.1} ms with motion enabled = {proof}",
    );
    landed(ui, "rail hover")?;
    move_to(outside_x, outside_y)?;
    let folded = read_when(ui, "rail leave folds", "state.placement === 'rail'")?;
    ensure!(
        folded["columnWidth"] == 44
            && folded["panelEdge"].is_number() == proof
            && folded["liveClip"] == false
            && folded["rowsDouble"] == false,
        "live rail must take its final width in the fold's first poll: {folded}",
    );
    landed(ui, "rail fold")?;

    key("ctrl+shift+e")?;
    let shortcut = read_when(
        ui,
        "shortcut opens rail without hovering",
        "state.placement === 'railOverlay'",
    )?;
    ensure!(
        shortcut["columnWidth"] == 308 && shortcut["panelEdge"].is_number() == proof,
        "unexpected shortcut handover: {shortcut}",
    );
    landed(ui, "rail shortcut")?;
    key("Escape")?;
    read_when(ui, "shortcut rail closes", "state.placement === 'rail'")?;
    landed(ui, "shortcut rail closes")?;

    column_rest(ui, "hidden")?;
    landed(ui, "hidden rest")?;
    let (x, y) = chrome_point(ui, "#column-toggle")?;
    move_to(x, y)?;
    xdo(&["click", "1"])?;
    let hidden = read_when(
        ui,
        "Hidden button opens",
        "state.placement === 'hiddenOverlay'",
    )?;
    ensure!(
        hidden["columnWidth"] == 264 && hidden["panelEdge"].is_number() == proof,
        "unexpected Hidden unfold: {hidden}",
    );
    landed(ui, "Hidden opens")?;
    key("Escape")?;
    let hidden = read_when(ui, "Hidden closes", "state.placement === 'hidden'")?;
    ensure!(
        hidden["columnWidth"] == 0 && hidden["panelEdge"].is_null(),
        "Hidden must close at once: {hidden}"
    );
    ensure!(
        chrome(ui, "motionSmoke.everBusy")? == proof,
        "unexpected rail motion activity for GTK preference"
    );
    println!("PASS rail hover in {elapsed:.1} ms, fold at final live width, shortcut and Hidden (motion enabled = {proof})");
    Ok(())
}

fn prove_flights(base: &str, reduced: bool) -> Result<()> {
    let directory = tempfile::tempdir()?;
    let ui = Ui::new(directory.path())?;
    ui.window.resize(1240, 800);
    ui.window.show_all();
    ready(&ui)?;
    let root = go(&ui, base, "flight-root", None)?;
    column_rest(&ui, "rail")?;
    chrome(
        &ui,
        r#"(() => {
      const probe = window.flightProbe = { first: {}, pulses: [], peak: 0, travelled: false };
      document.addEventListener('animationstart', event => {
        if (event.animationName === 'waiting-pulse') {
          probe.pulses.push([event.target.dataset.id, !!document.querySelector('[data-motion-flights]')]);
        }
      });
      const tick = () => {
        const {flights, flightSample} = canopy.state({sampleMotion: true}).motion;
        probe.peak = Math.max(probe.peak, flights);
        for (const flight of flightSample) {
          probe.first[flight.page] ??= flight;
          const initial = probe.first[flight.page].at;
          probe.travelled ||= Math.hypot(flight.at[0] - initial[0], flight.at[1] - initial[1]) > 4;
        }
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
      return true;
    })()"#,
    )?;

    let (x, y) = element_point(&ui, "first-later")?;
    let (origin_x, origin_y) = screen_point(&ui, &ui.chrome.native(), 0, 0)?;
    move_to(x, y)?;
    xdo(&["click", "2"])?;
    wait("rail middle click queues its Later page", || {
        chrome(&ui, "canopy.state().waiting.length").is_ok_and(|value| value == 1)
    })?;
    if !reduced {
        wait(
            "rail flight lands before starting the waiting pulse",
            || chrome(&ui, "flightProbe.pulses.length").is_ok_and(|value| value == 1),
        )?;
        let proof = chrome(
            &ui,
            "[Object.values(flightProbe.first), flightProbe.pulses]",
        )?;
        let flight = &proof[0][0];
        let from = &flight["from"];
        ensure!(proof[0].as_array().unwrap().len() == 1, "{proof}");
        ensure!(
            (from[0].as_f64().context("flight origin x")? - f64::from(x - origin_x)).abs() <= 2.,
            "rail flight missed click x: {proof}"
        );
        ensure!(
            (from[1].as_f64().context("flight origin y")? - f64::from(y - origin_y)).abs() <= 2.,
            "rail flight missed click y: {proof}"
        );
        ensure!(
            proof[1] == serde_json::json!([[flight["page"], false]]),
            "pulse started before landing: {proof}"
        );
        ensure!(
            chrome(&ui, "flightProbe.travelled")? == true,
            "the icon did not move on screen"
        );
        println!("PASS rail middle click starts one flight at the click point and pulses its Later tab after landing");
    }
    pump(500);
    ensure!(
        chrome(&ui, "!document.querySelector('[data-motion-flights]')")? == true,
        "flight host survived landing"
    );

    column_rest(&ui, "hidden")?;
    page_click(&ui, "last-later", "2")?;
    wait("hidden middle click queues its Later page", || {
        chrome(&ui, "canopy.state().waiting.length").is_ok_and(|value| value == 2)
    })?;
    if !reduced {
        wait(
            "hidden middle click pulses without waiting for a flight",
            || chrome(&ui, "flightProbe.pulses.length").is_ok_and(|value| value == 2),
        )?;
        let proof = chrome(
            &ui,
            "[Object.keys(flightProbe.first).length, flightProbe.pulses[1]]",
        )?;
        ensure!(
            proof[0] == 1 && proof[1][1] == false,
            "hidden column flew: {proof}"
        );
        println!("PASS Hidden rest pulses the Later tab at once");
    }
    column_rest(&ui, "rail")?;
    let old = go(&ui, base, "flight-branch", Some(root))?;
    let incoming = chrome(&ui, "canopy.state().waiting.at(-1)")?;
    click(
        &ui,
        &format!(
            ".strip-later [data-id='{}']",
            incoming.as_str().context("Later tab id")?
        ),
    )?;
    wait("open a Later tab from another branch", || {
        chrome(&ui, "current()").is_ok_and(|value| value == incoming)
    })?;
    if !reduced {
        let icon = format!("[data-column-page='{old}'] .fav");
        wait("old page's row plays its landing ring", || {
            chrome(&ui, &format!(r#"document.querySelector("{icon}")?.getAnimations().some(a => a.effect.getTiming().duration === 460) ?? false"#))
                .is_ok_and(|value| value == true)
        })?;
        let end = chrome(&ui, &format!("flightProbe.first['{old}']?.to ?? null"))?;
        let (x, y, w, h) = rect(&ui, &icon)?;
        ensure!(
            (end[0].as_f64().context("drop target x")? - (x + w / 2.)).abs() <= 2.
                && (end[1].as_f64().context("drop target y")? - (y + h / 2.)).abs() <= 2.,
            "drop missed the old page's row: {end}"
        );
        println!(
            "PASS cross-branch Later opens drop the old page icon onto its row and play a ring"
        );
    }

    let before = chrome(&ui, "canopy.state().waiting.length")?
        .as_u64()
        .unwrap();
    let (x, y) = element_point(&ui, "adjacent")?;
    move_to(x, y)?;
    let started = Instant::now();
    xdo(&["click", "--repeat", "10", "--delay", "90", "2"])?;
    ensure!(
        started.elapsed() < Duration::from_secs(2),
        "middle-click burst exceeded two seconds"
    );
    wait("ten queued pages appear", || {
        chrome(&ui, "canopy.state().waiting.length").is_ok_and(|value| value == before + 10)
    })?;
    pump(500);
    let peak = chrome(&ui, "flightProbe.peak")?
        .as_u64()
        .context("peak flights")?;
    ensure!(
        (if reduced {
            peak == 0
        } else {
            (1..=6).contains(&peak)
        }) && chrome(&ui, "!document.querySelector('[data-motion-flights]')")? == true,
        "unexpected flight count or residue: {peak}"
    );
    println!(
        "PASS ten middle clicks settle without flight residue (GTK animations {}, peak {peak})",
        if reduced { "off" } else { "on" }
    );
    ui.window.close();
    Ok(())
}

fn main() -> Result<()> {
    let _runtime = private_runtime()?;
    let directory = tempfile::tempdir()?;
    std::env::set_var("XDG_CACHE_HOME", directory.path().join("cache"));
    std::env::set_var("XDG_DATA_HOME", directory.path().join("data"));
    let base = fixture()?;
    start(directory.path())?;
    let reduced = std::env::var_os("CANOPY_MOTION_OFF").is_some();
    let settings = gtk::Settings::default().context("GTK settings")?;
    settings.set_property("gtk-enable-animations", !reduced);
    prove_flights(&base, reduced)?;
    if std::env::args().nth(1).as_deref() == Some("flights") {
        return Ok(());
    }
    let ui = Ui::new(directory.path())?;
    ui.window.resize(900, 800);
    ui.window.show_all();
    ready(&ui)?;
    ensure!(
        chrome(&ui, "reducedMotion.matches")? == reduced,
        "GTK animation setting did not reach WebKit"
    );
    let proof = chrome(&ui, "!!canopy.state().motion")? == true && !reduced;

    let root = go(&ui, &base, "root", None)?;
    name_tree(&ui, root, "Alpha")?;
    let other_side = go(&ui, &base, "side-one", Some(root))?;
    let side = go(&ui, &base, "side-two", Some(root))?;
    let beta = go(&ui, &base, "beta", None)?;
    name_tree(&ui, beta, "Beta")?;
    let middle = go(&ui, &base, "middle", Some(root))?;
    click_chrome(&ui, "#settings-button")?;
    click_chrome(&ui, "[data-column-rest=open]")?;
    key("Escape")?;
    wait("open column", || {
        visible(&ui, "#tree-column[data-placement=docked]")
    })?;
    install_probe(&ui)?;
    landed(&ui, "setup")?;
    step(
        &ui,
        "setup",
        "motionSmoke.path(current()) === '/middle'",
        false,
    )?;
    if proof {
        let idle = chrome(
            &ui,
            r#"(() => {
            const counts = () => canopy.state({sampleMotion: true}).motion.counts;
            const before = counts();
            for (let frame = 0; frame < 10; frame++) {
              canopy.layout({ ...S.layout });
              canopy.strip(S.strip);
              canopy.tabsFit(S.frame.tabFit);
            }
            const after = counts();
            return {reads: after.layoutReads - before.layoutReads, writes: after.domWrites - before.domWrites};
          })()"#,
        )?;
        ensure!(
            idle["reads"] == 0 && idle["writes"] == 0,
            "idle frames touched the motion DOM: {idle}"
        );
        println!("PASS ten unchanged frames, zero motion layout reads and DOM writes");
    }

    page_click(&ui, "adjacent", "2")?;
    step(
        &ui,
        "queue-adjacent",
        "!!document.querySelector('.strip-current + .strip-later')",
        proof,
    )?;
    keyboard_later(&ui)?;
    step(
        &ui,
        "open-adjacent",
        "motionSmoke.path(current()) === '/adjacent'",
        proof,
    )?;
    ui.pages.go(Go::Visit(middle))?;
    read_when(
        &ui,
        "middle before following",
        &format!("current() === '{middle}'"),
    )?;
    landed(&ui, "middle before following")?;
    wait("middle page loaded", || {
        !ui.pages.selected_page().native.is_loading()
    })?;

    if proof {
        chrome(&ui, "(motionSmoke.leavingWidths = [], true)")?;
    }
    page_click(&ui, "follow", "1")?;
    let follow = step(&ui, "follow", "motionSmoke.path(current()) === '/leaf' && document.querySelector('.strip-previous')?.dataset.page", proof)?;
    if proof {
        let widths = chrome(&ui, "motionSmoke.leavingWidths")?;
        chrome(&ui, "(motionSmoke.leavingWidths = null, true)")?;
        ensure!(
            widths
                .as_array()
                .is_some_and(|samples| samples.iter().any(|sample| {
                    sample.as_array().is_some_and(|widths| {
                        !widths.is_empty()
                            && widths
                                .iter()
                                .all(|width| width.as_f64().is_some_and(|w| w <= 4.0))
                    })
                })),
            "leaving strip tiles held layout space until handoff: {widths}"
        );
        println!("PASS leaving strip tiles shrink before handoff");
        ensure!(
            follow["moving"] == true
                && follow["stripBoxesFit"] == true
                && follow["growingCurrent"] == true,
            "the strip double must move within its tile sizes: {follow}"
        );
    }
    press("alt+Left")?;
    step(
        &ui,
        "back",
        &format!("current() === '{middle}' && !!document.querySelector('.strip-next')"),
        proof,
    )?;
    press("alt+Right")?;
    step(
        &ui,
        "forward",
        "motionSmoke.path(current()) === '/leaf'",
        proof,
    )?;
    press("alt+Left")?;
    read_when(
        &ui,
        "middle for queueing",
        &format!("current() === '{middle}'"),
    )?;
    landed(&ui, "middle for queueing")?;
    wait("middle page loaded", || {
        !ui.pages.selected_page().native.is_loading()
    })?;

    page_click(&ui, "first-later", "2")?;
    step(
        &ui,
        "queue-one",
        "document.querySelectorAll('.strip-later').length === 1",
        proof,
    )?;
    page_click(&ui, "last-later", "2")?;
    step(
        &ui,
        "queue-two",
        "document.querySelectorAll('.strip-later').length === 2",
        proof,
    )?;
    for (width, height) in [(820, 740), (900, 800)] {
        chrome(&ui, "(motionSmoke.everBusy = false, true)")?;
        ui.window.resize(width, height);
        wait("window resize reached the chrome", || {
            chrome(
                &ui,
                &format!("innerWidth === {width} && S.windowHeight === {height}"),
            )
            .is_ok_and(|value| value == true)
        })?;
        pump(230);
        ensure!(
            chrome(&ui, "motionSmoke.everBusy")? == false,
            "window refit played motion"
        );
    }
    let later = ".strip-later[data-page] .strip-page";
    let last = chrome(
        &ui,
        &format!("[...document.querySelectorAll('{later}')].at(-1).dataset.id"),
    )?;
    keyboard_later(&ui)?;
    step(&ui, "open-later", &format!("current() === {last}"), proof)?;

    let side_cross = format!("[data-column-close='{side}']");
    let (x, y) = chrome_point(&ui, &side_cross)?;
    move_to(x, y)?;
    xdo(&["click", "1"])?;
    let away = read_when(
        &ui,
        "row removed",
        &format!("!document.querySelector(\"{side_cross}\")"),
    )?;
    let (left, top, width, height) = rect(&ui, &format!("[data-column-close='{other_side}']"))?;
    let (other_x, other_y) = screen_point(
        &ui,
        &ui.chrome.native(),
        (left + width / 2.) as i32,
        (top + height / 2.) as i32,
    )?;
    ensure!(
        (x, y) == (other_x, other_y),
        "the second cross must land at the first one's point"
    );
    xdo(&["click", "1"])?;
    let after_repeat = chrome(&ui, "motionSmoke.read()")?;
    let repeat = landed(&ui, "repeated row cross")?;
    ensure!(
        away["digest"]["rows"] == repeat["digest"]["rows"],
        "the second click removed another row"
    );
    ensure!(
        away["digest"]["strip"] == repeat["digest"]["strip"],
        "the repeat changed the strip"
    );
    ensure!(
        after_repeat["digest"] == repeat["digest"],
        "the repeat changed the live state during handover"
    );
    if proof {
        ensure!(away["busy"] == true, "put away did not animate the rows");
    }
    println!("DIGEST put-away {}", repeat["digest"]);

    click(&ui, ".column-row [data-column-away]")?;
    let reveal = step(
        &ui,
        "reveal-away",
        &format!("!!document.querySelector(\"[data-column-row='{side}']\")"),
        proof,
    )?;
    if proof {
        ensure!(
            reveal["clippedRow"] == true,
            "the growing column row must clip its content"
        );
    }
    hover_chrome(&ui, ".strip-later .strip-page")?;
    click(&ui, ".strip-later .strip-cross")?;
    step(
        &ui,
        "dismiss-later",
        "!document.querySelector('.strip-later')",
        proof,
    )?;
    let beta = chrome(
        &ui,
        "S.frame.tabs.find(tab => motionSmoke.path(tab.id) === '/beta').id",
    )?;
    click(
        &ui,
        &format!("#tab-row [data-id='{}']", beta.as_str().unwrap()),
    )?;
    let before_open = step(
        &ui,
        "switch-tree",
        "motionSmoke.path(current()) === '/beta'",
        proof,
    )?;

    chrome(&ui, "(motionSmoke.checkTabs = true)")?;
    press("ctrl+t")?;
    read_when(
        &ui,
        "new tree placeholder",
        "!document.getElementById('new-tree-tab').hidden",
    )?;
    xdo(&["type", "--", &format!("{base}/gamma")])?;
    press("Return")?;
    wait("gamma page loaded", || {
        !ui.pages.selected_page().native.is_loading()
            && chrome(
                &ui,
                "S.surface === 'reading' && document.activeElement.id !== 'start-search'",
            )
            .is_ok_and(|value| value == true)
    })?;
    let opened = step(&ui, "open-tree", "document.querySelectorAll('#tab-row .tab').length === 3 && [...document.querySelectorAll('#tab-row .tab')].every(tab => tab.style.width) && motionSmoke.path(current()) === '/gamma'", false)?;
    pump(200);
    let gaps = chrome(&ui, "(motionSmoke.checkTabs = false, motionSmoke.tabGaps)")?;
    ensure!(
        gaps == serde_json::json!([]),
        "a new tree tab went missing: {gaps}"
    );
    ensure!(
        before_open["digest"]["tabs"][0][1] != opened["digest"]["tabs"][0][1],
        "the existing tree tab must refit when a new one opens"
    );
    press("ctrl+shift+w")?;
    step(&ui, "settle-tree", "document.querySelectorAll('#tab-row .tab').length === 2 && motionSmoke.path(current()) === '/beta'", proof)?;

    let root_tab = format!("#tab-row [data-id='{root}']");
    click(&ui, &root_tab)?;
    read_when(
        &ui,
        "back to root tree",
        &format!("document.querySelector(\"{root_tab}\").getAttribute('aria-selected') === 'true'"),
    )?;
    ui.pages.go(Go::Visit(middle))?;
    read_when(
        &ui,
        "middle for the burst",
        &format!("current() === '{middle}'"),
    )?;
    press("alt+Right")?;
    read_when(
        &ui,
        "forward branch for burst",
        "current() !== null && motionSmoke.path(current()) !== '/middle'",
    )?;
    for _ in 0..5 {
        press("alt+Left")?;
        read_when(&ui, "burst back", &format!("current() === '{middle}'"))?;
        press("alt+Right")?;
        read_when(
            &ui,
            "burst forward",
            "current() !== null && motionSmoke.path(current()) !== '/middle'",
        )?;
    }
    step(
        &ui,
        "burst",
        "document.querySelectorAll('#strip-track [aria-current=page]').length === 1",
        false,
    )?;
    ensure!(
        chrome(&ui, "motionSmoke.everBusy")? == proof,
        "unexpected motion activity for GTK preference"
    );
    rail(&ui, proof)?;
    if proof {
        column_rest(&ui, "open")?;
        press("alt+Left")?;
        read_when(
            &ui,
            "Back starts before preference change",
            &format!("current() === '{middle}' && canopy.state().motion.busy"),
        )?;
        settings.set_property("gtk-enable-animations", false);
        read_when(
            &ui,
            "preference lands motion",
            "reducedMotion.matches && !state.busy && state.stages === 0",
        )?;
    }
    if proof {
        settings.set_property("gtk-enable-animations", true);
        read_when(&ui, "restore GTK motion", "!reducedMotion.matches")?;
        follow_past_moving_later(&ui, &base)?;
    }
    println!("PASS final geometry, twin motion, repeated cross, burst and desktop preference");
    ui.window.close();
    Ok(())
}
