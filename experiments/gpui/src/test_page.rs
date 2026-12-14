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

#[test]
#[ignore = "requires cef/build and bubblewrap"]
fn cancel_after_cef_commits_keeps_input_on_the_source() -> anyhow::Result<()> {
    use canopy_gpui_probe::page::{Event, Page};
    use std::{process::Command, time::Instant};

    let source = serve(
        br#"<body style="height:100vh"><script>
            document.onclick = () => document.title = 'source clicked';
            requestAnimationFrame(() => document.title = 'source ready');
        </script>"#,
    )?;
    let target = serve(b"<title>destination</title>")?;
    let profile = tempfile::tempdir()?;
    let mut command = Command::new("cef/helper");
    command
        .arg("--canopy")
        .env("CANOPY_WEB_DIR", profile.path())
        .env("PROBE_DIR", std::env::current_dir()?.join("target/cef"));
    let (mut page, frames) = Page::spawn(command)?;
    let events = page.events.clone();
    let wait = |expected: &str| {
        let start = Instant::now();
        loop {
            if let Ok(Event::Title { document, title }) = events.try_recv()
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
    };
    page.send(format!("load 1 {source}"));
    let a = wait("source ready");
    page.send(format!("open 2 0 {target}"));
    let b = wait("destination");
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
    assert_eq!(wait("source clicked"), a);
    Ok(())
}
