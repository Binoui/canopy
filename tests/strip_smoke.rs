use anyhow::{Context, Result};
use canopy::{
    browser::{NavigationTarget, VisitId},
    pages::Go,
    ui::Ui,
};
use gtk::prelude::*;
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
    thread,
};
use webkit2gtk::WebViewExt;

mod common;
use common::*;

fn main() -> Result<()> {
    let directory = tempfile::tempdir()?;
    start(directory.path())?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        for mut socket in listener.incoming().flatten() {
            let mut request = [0; 2048];
            let Ok(len) = socket.read(&mut request) else {
                continue;
            };
            let request = String::from_utf8_lossy(&request[..len]);
            let path = request.split_whitespace().nth(1).unwrap_or("/");
            let title = match path {
                "/parts" => "Part 1 · Part 2 · Part 3",
                "/part-1" => "Reading notes for the long winter break · Part 1",
                "/part-2" => "Reading notes for the long winter break · Part 2",
                "/part-3" => "Reading notes for the long winter break · Part 3",
                _ => path.trim_matches('/'),
            };
            let links: String = (1..=9)
                .map(|i| format!("<p><a id='later-{i}' href='/queued-{i}'>Later page {i}</a></p>"))
                .collect();
            let body = format!("<!doctype html><title>{title}</title><h1>{title}</h1>{links}");
            let _ = write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    let ui = Ui::new(directory.path())?;
    ui.window.resize(1240, 800);
    ui.window.show_all();
    ready(&ui)?;
    let go = |path: &str, parent: Option<VisitId>| -> Result<VisitId> {
        ui.pages.go(Go::Address {
            url: canopy::address::web_url(&format!("{base}/{path}"))?,
            target: parent.map_or(NavigationTarget::Root, NavigationTarget::ChildOf),
        })?;
        wait("page committed", || {
            ui.snapshot().is_ok_and(|s| {
                s.current_visit()
                    .is_some_and(|v| v.url.path() == format!("/{path}"))
            }) && !ui.pages.selected_page().native.is_loading()
        })?;
        ui.snapshot()?.current.context("missing current page")
    };

    let parts = go("parts", None)?;
    for part in 1..=3 {
        go(&format!("part-{part}"), Some(parts))?;
        click_chrome(&ui, ".strip-keep")?;
        wait("part is kept for later", || {
            ui.snapshot()
                .is_ok_and(|s| s.current_visit().is_some_and(|v| v.later_at.is_some()))
        })?;
    }
    ui.window.resize(850, 800);
    ui.pages.go(Go::Visit(parts))?;
    wait("Next and two Later tabs are named at 850 px", || {
        ui.window.allocated_width() == 850
            && visible(&ui, ".strip-next .strip-name")
            && chrome(
                &ui,
                "document.querySelectorAll('.strip-later .strip-name').length",
            )
            .is_ok_and(|count| count == 2)
    })?;
    let labels = chrome(
        &ui,
        "[...document.querySelectorAll('.strip-next .strip-name, .strip-later .strip-name')].map(el => el.textContent)",
    )?;
    anyhow::ensure!(
        labels == json!(["3", "2", "1"]),
        "Next and Later show the differing words at 850 px, got {labels}"
    );
    assert_eq!(
        chrome(&ui, "[...document.querySelectorAll('.strip-next .strip-name, .strip-later .strip-name')].every(el => el.clientWidth > 0 && el.scrollWidth <= el.clientWidth)")?,
        true,
        "the differing words fit without clipping"
    );
    println!("PASS Next and Later show the differing words without clipping at 850 px.");
    ui.window.resize(1240, 800);

    let root = go("origin", None)?;
    wait("root strip", || {
        chrome_focused(&ui, CURRENT_TAB) || visible(&ui, CURRENT_TAB)
    })?;
    assert!(!visible(&ui, ".strip-previous"));
    eval(
        &ui,
        "history.pushState({}, '', '#step'); JSON.stringify(true)",
    )?;
    wait("native Back step on the same page", || {
        visible(&ui, ".strip-previous")
    })?;
    assert_eq!(text(&ui, ".strip-previous .strip-name"), "origin");
    click_chrome(&ui, ".strip-previous .strip-page")?;
    wait("native Back removes fragment", || {
        ui.pages
            .selected_page()
            .native
            .uri()
            .is_some_and(|uri| uri.ends_with("/origin"))
    })?;
    assert_eq!(ui.snapshot()?.current, Some(root));

    let return_to_root = || -> Result<()> {
        ui.pages.go(Go::Visit(root))?;
        wait("root selected again", || {
            ui.snapshot().is_ok_and(|s| s.current == Some(root))
        })
    };
    let other = go("read-sibling", Some(root))?;
    return_to_root()?;
    let kept = go("kept-child", Some(root))?;
    wait("Later button enabled", || {
        visible(&ui, ".strip-keep:not(:disabled)")
    })?;
    click_chrome(&ui, ".strip-keep")?;
    wait("current kept", || {
        ui.snapshot()
            .is_ok_and(|s| s.current_visit().is_some_and(|v| v.later_at.is_some()))
    })?;
    key("ctrl+r")?;
    wait("reload finished", || {
        !ui.pages.selected_page().native.is_loading()
    })?;
    assert!(ui.snapshot()?.current_visit().unwrap().later_at.is_some());
    return_to_root()?;
    let away = go("put-away-child", Some(root))?;
    click_chrome(&ui, ".strip-previous .strip-page")?;
    wait("Back visits parent", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(root))
    })?;
    ui.pages.put_away_branch(away)?;
    wait("kept Forward dot", || {
        visible(
            &ui,
            &format!(".strip-next[data-page='{kept}'] .pending-dot"),
        )
    })?;
    assert_eq!(text(&ui, "[data-key=other-read]"), "+1");
    assert!(!visible(&ui, &node(other)));
    click_chrome(&ui, "[data-key=other-read]")?;
    wait("other read count opens the column", || {
        chrome_focused(&ui, "#tree-column [aria-current=page]")
    })?;
    eval(&ui, "window.countPageClicks=0; addEventListener('click', () => countPageClicks++); JSON.stringify(true)")?;
    let (x, y) = page_point(&ui, 320, 235)?;
    click_at(x, y)?;
    wait(
        "page press closes the requested rail and reaches the page",
        || {
            !chrome_input(&ui).contains(50, 200)
                && eval(&ui, "JSON.stringify(countPageClicks)").is_ok_and(|count| count == 1)
        },
    )?;
    click_chrome(&ui, ".strip-next .strip-page")?;
    wait("Forward visits kept child and clears dot", || {
        ui.snapshot().is_ok_and(|s| {
            s.current_visit()
                .is_some_and(|v| v.id == kept && v.later_at.is_none())
        })
    })?;
    println!("PASS Previous opens native history and parent pages. Next skips put-away children and can open a kept child.");

    wait("later available", || {
        chrome(&ui, "S.strip.steps.canKeep").is_ok_and(|v| v == true)
    })?;
    click_chrome(&ui, ".strip-keep")?;
    wait("kept child persisted", || {
        ui.snapshot()
            .unwrap()
            .current_visit()
            .unwrap()
            .later_at
            .is_some()
    })?;
    ui.pages.go(Go::Visit(other))?;
    wait("read sibling is selected and loaded", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(other))
            && !ui.pages.selected_page().native.is_loading()
    })?;
    wait("kept sibling is in Later", || {
        visible(&ui, &format!(".strip-later[data-page='{kept}']"))
    })?;
    let _ = go("first-child", Some(other))?;
    ui.pages.go(Go::Visit(other))?;
    let _ = go("next-child", Some(other))?;
    ui.pages.go(Go::Visit(other))?;
    wait("previous, current, next and another read child", || {
        visible(&ui, ".strip-previous")
            && visible(&ui, ".strip-next")
            && text(&ui, "[data-key=other-read]") == "+1"
    })?;
    for i in 1..=9 {
        let (x, y) = element_point(&ui, &format!("later-{i}"))?;
        move_to(x, y)?;
        xdo(&["click", "2"])?;
        wait("queued page stored", || {
            ui.snapshot().is_ok_and(|s| {
                s.visits
                    .iter()
                    .filter(|v| v.parent == Some(other) && v.opened_at.is_none())
                    .count()
                    == i
            })
        })?;
    }
    wait(
        "Later divider appears between descendant and other pages",
        || visible(&ui, ".strip-divider"),
    )?;
    wait("queued and kept pages included", || {
        chrome(&ui, "canopy.state().waiting.length === 10").is_ok_and(|v| v == true)
    })?;
    ui.pages.selected_page().focus();
    key("F6")?;
    wait("F6 focuses the current page tab", || {
        chrome_focused(&ui, CURRENT_TAB)
    })?;
    key("End")?;
    wait("End focuses a Later tab", || {
        chrome_focused(&ui, ".strip-later .strip-page")
    })?;
    key("Return")?;
    wait("Enter opens the kept sibling", || {
        ui.snapshot().is_ok_and(|s| s.current == Some(kept))
    })?;
    wait("Enter on Later focuses the current page tab", || {
        chrome_focused(&ui, CURRENT_TAB)
    })?;
    key("Left")?;
    assert!(chrome_focused(&ui, ".strip-previous .strip-page"));
    key("Right")?;
    key("Tab")?;
    assert!(chrome_focused(&ui, ".strip-keep"));
    println!("PASS Enter on a Later tab focuses the current page tab and keeps arrow and Tab navigation.");
    click_chrome(&ui, CURRENT_TAB)?;
    click_chrome(&ui, ".strip-keep")?;
    wait("sibling kept again", || {
        ui.snapshot()
            .is_ok_and(|s| s.current_visit().is_some_and(|v| v.later_at.is_some()))
    })?;
    ui.pages.go(Go::Visit(other))?;
    wait("back on the page with two steps", || {
        visible(&ui, &format!(".strip-current[data-page='{other}']"))
    })?;
    ui.window.resize(740, 800);
    wait("narrowing drops names", || {
        visible(&ui, ".strip-later.icon-only")
    })?;
    ui.window.resize(390, 800);
    wait("more Later count appears", || {
        visible(&ui, "[data-key=more-later]")
    })?;
    let count_fits = chrome(
        &ui,
        r#"(() => {
        const track = document.getElementById('strip-track');
        const count = track.querySelector('[data-key=more-later]');
        const r = count.getBoundingClientRect();
        return r.right <= track.getBoundingClientRect().right
            && document.elementFromPoint(r.right - 1, r.top + r.height / 2) === count;
    })()"#,
    )? == true;
    assert!(
        count_fits,
        "at 390 px the Later count is entirely visible with Previous and Next"
    );
    click_chrome(&ui, "[data-key=more-later]")?;
    wait("Later count opens the column", || {
        chrome_focused(&ui, "#tree-column [aria-current=page]")
    })?;
    key("Escape")?;
    key("ctrl+Tab")?;
    wait("Ctrl+Tab opens newest descendant", || {
        ui.snapshot().is_ok_and(|s| {
            s.current_visit()
                .is_some_and(|v| v.url.path() == "/queued-9")
        })
    })?;
    assert!(!visible(
        &ui,
        &format!(
            ".strip-later[data-page='{}']",
            ui.snapshot()?.current.unwrap()
        )
    ));
    println!("PASS Later loses names, ends in a column count, and Ctrl+Tab opens the first page in the complete group.");
    Ok(())
}
