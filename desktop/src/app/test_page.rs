use std::{
    io::{self, BufRead, BufReader, Write},
    net::TcpListener,
    thread,
    time::Duration,
};

pub fn serve(html: &'static [u8]) -> io::Result<String> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let site = format!("http://{}", listener.local_addr()?);
    thread::spawn(move || {
        // Chromium may open and abandon a speculative connection before sending the GET.
        for mut client in listener.incoming().flatten() {
            client
                .set_read_timeout(Some(Duration::from_secs(1)))
                .unwrap();
            let mut lines = BufReader::new(&client).lines();
            if !matches!(lines.next(), Some(Ok(line)) if line.starts_with("GET / ")) {
                continue;
            }
            if lines.any(|line| line.is_ok_and(|s| s.is_empty())) {
                write!(client, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", html.len()).unwrap();
                client.write_all(html).unwrap();
                break;
            }
        }
    });
    Ok(site)
}

use canopy_desktop::page::{Event, Frames, Page};
use std::{process::Command, time::Instant};

fn helper(profile: &std::path::Path) -> io::Result<(Page, Frames)> {
    let mut command = Command::new("cef/helper");
    command.arg("--canopy").env("CANOPY_WEB_DIR", profile);
    Page::spawn(command)
}

fn wait(page: &Page, expected: &str) -> u32 {
    let start = Instant::now();
    loop {
        if let Ok(Event::Title { document, title }) = page.events.try_recv()
            && title == expected
        {
            return document;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "missing {expected}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn cancel_after_cef_commits_keeps_input_on_the_source() -> anyhow::Result<()> {
    let source = serve(
        br#"<body style="height:100vh"><script>
            document.onclick = () => document.title = 'source clicked';
            requestAnimationFrame(() => document.title = 'source ready');
        </script>"#,
    )?;
    let target = serve(b"<title>destination</title>")?;
    let profile = tempfile::tempdir()?;
    let (mut page, frames) = helper(profile.path())?;
    page.send(format!("load 1 {source}"));
    let a = wait(&page, "source ready");
    page.send(format!("open 2 0 {target}"));
    let b = wait(&page, "destination");
    assert_ne!(a, b);
    page.send("stop".into());
    let start = Instant::now();
    while !frames.try_recv().is_ok_and(|f| f.document == Some(a)) {
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "missing source frame"
        );
        thread::sleep(Duration::from_millis(10));
    }
    page.send("click 100 130".into());
    assert_eq!(wait(&page, "source clicked"), a);
    Ok(())
}

fn expect_viewports(page: &mut Page, frames: &Frames, pending: Vec<(u32, (u32, u32))>) {
    for (doc, (w, h)) in &pending {
        page.send(format!("viewport {doc} {w} {h}"));
    }
    expect_frames(frames, pending);
}

fn expect_frames(frames: &Frames, mut pending: Vec<(u32, (u32, u32))>) {
    let start = Instant::now();
    while !pending.is_empty() {
        if let Ok(frame) = frames.try_recv() {
            pending.retain(|pair| (Some(pair.0), pair.1) != (frame.document, frame.size));
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "missing frames {pending:?}"
        );
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn display_scale_changes_pixels_but_preserves_logical_input() -> anyhow::Result<()> {
    let site = serve(
        br#"<title>ready</title><script>
        document.onclick = e => document.title = [devicePixelRatio,innerWidth,e.clientX,e.clientY].join(" ");
        </script>"#,
    )?;
    let profile = tempfile::tempdir()?;
    let (mut page, frames) = helper(profile.path())?;
    page.send(format!("load 1 {site}"));
    let doc = wait(&page, "ready");
    for (scale, dpr, size) in [
        (1., 1., (2048, 320)),
        (1.5, 1.5, (3072, 480)),
        (2., 2., (4096, 640)),
        (4., 3.75, (7680, 1200)),
        (1., 1., (2048, 320)),
    ] {
        page.send(format!("viewport {doc} 2048 320 60 {scale}"));
        expect_frames(&frames, vec![(doc, size)]);
        page.send("click 1570 130".into());
        assert_eq!(wait(&page, &format!("{dpr} 2048 1570 130")), doc);
    }
    let peer = serve(
        br#"<title>peer</title><script>
        document.onclick = () => document.title = "peer DPR " + devicePixelRatio;
        </script>"#,
    )?;
    page.send(format!("open 2 0 {peer}"));
    let other = wait(&page, "peer");
    page.send(format!("present {other} 0"));
    page.send(format!("viewport {other} 640 400 60 2"));
    expect_frames(&frames, vec![(other, (1280, 800))]);
    page.send(format!("show {other} {doc}"));
    page.send("click 300 150".into());
    assert_eq!(wait(&page, "peer DPR 2"), other);
    page.send(format!("show {doc} {other}"));
    page.send("click 900 130".into());
    assert_eq!(wait(&page, "1 2048 900 130"), doc);
    Ok(())
}

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn presenting_a_companion_keeps_keyboard_and_click_focus_on_the_selected_page() -> anyhow::Result<()>
{
    let first = serve(b"<title>first</title>")?;
    let second = serve(
        br#"<body style="height:100vh"><script>
    document.onclick=()=>document.title="second click";
    document.onkeydown=()=>document.title="second key";
    document.title="second";
    </script>"#,
    )?;
    let third = serve(
        br#"<body style="height:100vh"><script>
    document.onclick=()=>document.title="third click";
    document.title="third";
    </script>"#,
    )?;
    let profile = tempfile::tempdir()?;
    let (mut page, frames) = helper(profile.path())?;
    page.send(format!("load 1 {first}"));
    let a = wait(&page, "first");
    page.send(format!("open 2 0 {second}"));
    let b = wait(&page, "second");
    page.send(format!("show {b} {a}"));
    page.send(format!("open 3 0 {third}"));
    let c = wait(&page, "third");
    page.send(format!("present {c} {a}"));
    expect_viewports(&mut page, &frames, vec![(c, (450, 310)), (b, (550, 410))]);
    page.send("click 100 130".into());
    assert_eq!(wait(&page, "second click"), b);
    page.send("key enter".into());
    assert_eq!(wait(&page, "second key"), b);
    page.send(format!("show {c} {b}"));
    page.send("click 100 130".into());
    assert_eq!(wait(&page, "third click"), c);
    Ok(())
}

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn reference_input_only_reaches_the_focused_document() -> anyhow::Result<()> {
    let source = serve(
        br#"<script>
    let keys=0; document.onkeydown=()=>document.title="main " + ++keys;
    document.title="main";
    </script>"#,
    )?;
    let other = serve(b"<title>companion</title>")?;
    let reference = serve(
        br#"<script>
    let keys=0; document.onkeydown=()=>document.title="reference " + ++keys;
    document.title="reference";
    </script>"#,
    )?;
    let profile = tempfile::tempdir()?;
    let (mut page, frames) = helper(profile.path())?;
    page.send(format!("load 1 {source}"));
    let a = wait(&page, "main");
    page.send(format!("open 2 0 {other}"));
    let b = wait(&page, "companion");
    page.send(format!("present {b} 0"));
    page.send(format!("open 3 0 {reference}"));
    let c = wait(&page, "reference");
    page.send(format!("reference {c}"));
    expect_viewports(
        &mut page,
        &frames,
        vec![(a, (530, 400)), (b, (470, 400)), (c, (320, 220))],
    );
    page.send(format!("refinput {c} key enter"));
    page.send(format!("refocus {c}"));
    page.send("key enter".into());
    page.send(format!("refinput {a} key enter"));
    page.send(format!("refinput {c} key enter"));
    assert_eq!(wait(&page, "reference 1"), c);
    page.send(format!("show {b} {a}"));
    page.send(format!("refinput {c} key enter"));
    assert_eq!(wait(&page, "reference 2"), c);
    page.send("reference 0".into());
    page.send(format!("refocus {c}"));
    page.send(format!("refinput {c} key enter"));
    page.send(format!("show {a} {b}"));
    page.send("key enter".into());
    assert_eq!(wait(&page, "main 1"), a);
    page.send(format!("reference {c}"));
    page.send(format!("refocus {c}"));
    page.send(format!("refinput {c} key enter"));
    assert_eq!(wait(&page, "reference 3"), c);
    Ok(())
}
