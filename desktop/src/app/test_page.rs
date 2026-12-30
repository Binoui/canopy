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
    page.send(format!("edit {b} down 0 0 enter"));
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
    page.send(format!("refinput {c} edit {c} down 0 0 enter"));
    page.send(format!("refocus {c}"));
    page.send(format!("edit {a} down 0 0 enter"));
    page.send(format!("refinput {a} edit {a} down 0 0 enter"));
    page.send(format!("refinput {c} edit {c} down 0 0 enter"));
    assert_eq!(wait(&page, "reference 1"), c);
    page.send(format!("show {b} {a}"));
    page.send(format!("refinput {c} edit {c} down 0 0 enter"));
    assert_eq!(wait(&page, "reference 2"), c);
    page.send("reference 0".into());
    page.send(format!("refocus {c}"));
    page.send(format!("refinput {c} edit {c} down 0 0 enter"));
    page.send(format!("show {a} {b}"));
    page.send(format!("edit {a} down 0 0 enter"));
    assert_eq!(wait(&page, "main 1"), a);
    page.send(format!("reference {c}"));
    page.send(format!("refocus {c}"));
    page.send(format!("refinput {c} edit {c} down 0 0 enter"));
    assert_eq!(wait(&page, "reference 3"), c);
    Ok(())
}

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn composition_and_cut_are_bound_to_the_current_selection() -> anyhow::Result<()> {
    let source = serve(
        br#"<input autofocus id="field"><script>
        field.onfocus = field.oninput = document.onselectionchange = () => {
            document.title = [field.value || 'empty', field.selectionStart, field.selectionEnd].join(' ');
        };
        </script>"#,
    )?;
    let profile = tempfile::tempdir()?;
    let (mut page, _frames) = helper(profile.path())?;
    page.send(format!("load 1 {source}"));
    let doc = wait(&page, "empty 0 0");
    let edit = |page: &mut Page, operation: &str| page.send(format!("edit {doc} {operation}"));
    edit(&mut page, r#"mark 2 2 "ka""#);
    let start = Instant::now();
    let mut marked = false;
    let mut located = false;
    while !marked || !located {
        match page.events.try_recv() {
            Ok(Event::Composition { document, bounds }) if document == doc && bounds.len() == 2 => {
                assert!(bounds[0][3] > 0 && bounds[1][0] > bounds[0][0]);
                located = true;
            }
            Ok(Event::Title { document, title }) if document == doc && title == "ka 2 2" => {
                marked = true
            }
            _ => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "missing preedit text or bounds: {marked} {located}"
        );
        thread::sleep(Duration::from_millis(10));
    }
    edit(&mut page, r#"mark 1 1 "かな""#);
    wait(&page, "かな 1 1");
    edit(&mut page, "blur");
    wait(&page, "empty 0 0");
    edit(&mut page, r#"mark 2 2 "ka""#);
    wait(&page, "ka 2 2");
    edit(&mut page, r#"text 0 "仮名""#);
    wait(&page, "仮名 2 2");
    edit(&mut page, r#"text 0 "🙂!""#);
    wait(&page, "仮名🙂! 5 5");
    edit(&mut page, "select");
    wait(&page, "仮名🙂! 0 5");
    edit(&mut page, "copy 77");
    let start = Instant::now();
    let revision = loop {
        if let Ok(Event::Clipboard {
            document,
            request,
            revision,
            text,
        }) = page.events.try_recv()
        {
            assert_eq!(document, doc);
            assert_eq!(request, 77);
            assert_eq!(text, "仮名🙂!");
            break revision;
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "missing clipboard response"
        );
        thread::sleep(Duration::from_millis(10));
    };
    edit(&mut page, "down 0 0 right");
    edit(&mut page, "up 0 0 right");
    edit(&mut page, "down 2 0 left");
    edit(&mut page, "up 2 0 left");
    wait(&page, "仮名🙂! 4 5");
    edit(&mut page, &format!("cut {revision}"));
    edit(&mut page, "down 0 0 end");
    edit(&mut page, "up 0 0 end");
    wait(&page, "仮名🙂! 5 5");
    Ok(())
}

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn passkey_replies_only_reach_the_live_request() -> anyhow::Result<()> {
    use canopy_desktop::page::PasskeyOperation;

    const SITE: &[u8] = br#"<style>button { width:200px; height:180px }</style>
        <button id="start">Sign in</button><button id="stop">Abort</button>
        <script>
        let cancel, turn = 0;
        window.setTimeout = window.clearTimeout = () => { throw Error('page timer'); };
        document.getElementById('stop').onclick = () => cancel.abort();
        document.getElementById('start').onclick = async () => {
            cancel = new AbortController();
            const attempt = ++turn;
            try {
                await navigator.credentials.get({signal:cancel.signal, publicKey:{
                    challenge:crypto.getRandomValues(new Uint8Array(32)), rpId:'localhost',
                    timeout:attempt === 3 ? 1000 : 60000}});
                document.title = 'Unexpected success';
            } catch (error) { document.title = error.name + ' ' + attempt; }
        };
        requestAnimationFrame(() => document.title = 'Ready');
        </script>"#;
    let site = serve(SITE)?.replace("127.0.0.1", "localhost");
    let profile = tempfile::tempdir()?;
    let (mut page, frames) = helper(profile.path())?;
    page.send(format!("load 1 {site}"));
    let doc = wait(&page, "Ready");
    expect_viewports(&mut page, &frames, vec![(doc, (700, 500))]);
    let begin = |page: &mut Page| {
        page.send("click 100 130".into());
        let start = Instant::now();
        loop {
            if let Ok(Event::Passkey {
                document,
                id,
                operation,
                origin,
                ..
            }) = page.events.try_recv()
            {
                assert_eq!(operation, PasskeyOperation::Get);
                assert_eq!(origin, site);
                assert_eq!(document, doc);
                return id;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "missing passkey request"
            );
            thread::sleep(Duration::from_millis(10));
        }
    };
    let first = begin(&mut page);
    page.send("click 350 130".into());
    assert_eq!(wait(&page, "AbortError 1"), doc);
    let second = begin(&mut page);
    assert_ne!(first, second);
    page.send(format!("passkey-reply {doc} {first} security"));
    page.send(format!("passkey-reply {} {second} security", doc + 1));
    page.send(format!("passkey-reply {doc} {first} approve"));
    page.send(format!("passkey-reply {doc} {second} approve"));
    let start = Instant::now();
    loop {
        if let Ok(Event::PasskeyApproved { document, id }) = page.events.try_recv() {
            assert_eq!((document, id), (doc, second));
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(8), "missing approval");
        thread::sleep(Duration::from_millis(10));
    }
    page.send(format!("passkey-reply {doc} {second} cancel"));
    assert_eq!(wait(&page, "NotAllowedError 2"), doc);
    let expired = begin(&mut page);
    assert_eq!(wait(&page, "NotAllowedError 3"), doc);
    let last = begin(&mut page);
    page.send(format!("passkey-reply {doc} {expired} approve"));
    page.send(format!("passkey-reply {doc} {last} security"));
    assert_eq!(wait(&page, "SecurityError 4"), doc);

    let private_site = serve(SITE)?.replace("127.0.0.1", "localhost");
    let mut command = Command::new("cef/helper");
    command.arg("--private");
    let (mut private, frames) = Page::spawn(command)?;
    private.send(format!("load 1 {private_site}"));
    let doc = wait(&private, "Ready");
    expect_viewports(&mut private, &frames, vec![(doc, (700, 500))]);
    private.send("click 100 130".into());
    let start = Instant::now();
    loop {
        match private.events.try_recv() {
            Ok(Event::Passkey { .. }) => panic!("private page reached the host"),
            Ok(Event::Title { document, title })
                if document == doc && title == "NotAllowedError 1" =>
            {
                break;
            }
            _ => {}
        }
        assert!(
            start.elapsed() < Duration::from_secs(8),
            "private page did not settle"
        );
        thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
