mod common;

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    rc::Rc,
    sync::{Arc, Mutex},
    thread,
    time::Duration,
};

use anyhow::Result;
use canopy::{
    chrome::{ChromeHost, ChromeIntent},
    pages::Fetched,
    ui::Ui,
};
use common::*;
use gtk::prelude::*;
use url::Url;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Normal,
    Drop,
    Garbage,
    Three,
    Four,
    Long,
    Timeline,
    Arrival,
    Logos,
    Gap,
    Trim,
    Empty,
    Slow,
}

#[derive(Clone, Copy, Default)]
enum Conversation {
    #[default]
    Inert,
    Marks,
    Never,
    Restarts,
    Strays,
    Stalls,
}

#[derive(Default)]
struct Seen {
    mode: Mode,
    slow: bool,
    requests: Vec<(String, String, String)>,
    logos: Vec<(String, HashMap<String, String>)>,
    stray: String,
    conversation: Conversation,
    read: HashSet<(usize, String)>,
    marked: Vec<String>,
    allow_mark: bool,
}

struct Fixture {
    origin: String,
    seen: Arc<Mutex<Seen>>,
}

impl Fixture {
    fn serve() -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let origin = format!("http://{}", listener.local_addr()?);
        let seen = Arc::new(Mutex::new(Seen::default()));
        let state = seen.clone();
        let server_origin = origin.clone();
        let icon = gtk::gdk_pixbuf::Pixbuf::new(gtk::gdk_pixbuf::Colorspace::Rgb, true, 8, 16, 16)
            .unwrap();
        icon.fill(0x2c_75_c4_ff);
        let png: Arc<[u8]> = icon.save_to_bufferv("png", &[])?.into();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let seen = state.clone();
                let origin = server_origin.clone();
                let png = png.clone();
                thread::spawn(move || {
                    let mut stream = stream;
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() {
                        return;
                    }
                    let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                    let mut headers = HashMap::new();
                    loop {
                        line.clear();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((key, value)) = line.split_once(':') {
                            headers.insert(key.to_ascii_lowercase(), value.trim().to_owned());
                        }
                    }
                    drop(reader);
                    if path.starts_with("/faviconV2?") {
                        let url = Url::parse(&format!("{origin}{path}")).unwrap();
                        let site = url
                            .query_pairs()
                            .find(|(key, _)| key == "url")
                            .unwrap()
                            .1
                            .into_owned();
                        let status = if site == "http://with-logo.test" {
                            "200 OK"
                        } else {
                            "404 Not Found"
                        };
                        seen.lock().unwrap().logos.push((site, headers));
                        let _ = write!(stream, "HTTP/1.1 {status}\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", png.len());
                        let _ = stream.write_all(&png);
                        return;
                    }
                    let cookie = headers.remove("cookie").unwrap_or_default();
                    let agent = headers.remove("user-agent").unwrap_or_default();
                    let signed_in = cookie.contains("SID=fixture");
                    seen.lock()
                        .unwrap()
                        .requests
                        .push((path.clone(), cookie, agent));
                    if path == "/stall" {
                        thread::sleep(std::time::Duration::from_secs(35));
                        return;
                    }
                    let (mode, slow) = {
                        let seen = seen.lock().unwrap();
                        (seen.mode, seen.slow)
                    };
                    let (status, headers, body) = if path.ends_with("/feed/atom") {
                        if mode == Mode::Drop {
                            return;
                        }
                        if mode == Mode::Slow || slow {
                            thread::sleep(Duration::from_millis(1500));
                        }
                        let n: usize = path.split('/').nth(3).and_then(|s| s.parse().ok()).unwrap();
                        let account = account_at(mode, n);
                        if let Some(account) = account.filter(|_| signed_in) {
                            if mode == Mode::Garbage {
                                ("200 OK", "", "not an Atom feed".to_owned())
                            } else {
                                (
                                    "200 OK",
                                    "",
                                    atom(&origin, n, account, mode, &seen.lock().unwrap().read),
                                )
                            }
                        } else if signed_in {
                            (
                                "302 Found",
                                "Location: /mail/u/0/feed/atom\r\n",
                                String::new(),
                            )
                        } else {
                            ("401 Unauthorized", "", String::new())
                        }
                    } else if let Some(mark) = path.strip_prefix("/mark/") {
                        seen.lock().unwrap().marked.push(path.clone());
                        for _ in 0..500 {
                            if seen.lock().unwrap().allow_mark {
                                break;
                            }
                            thread::sleep(Duration::from_millis(10));
                        }
                        let (n, id) = mark.split_once('/').unwrap();
                        let id = id.split('?').next().unwrap();
                        seen.lock()
                            .unwrap()
                            .read
                            .insert((n.parse().unwrap(), id.to_owned()));
                        ("200 OK", "", String::new())
                    } else if path == "/errand" {
                        ("200 OK", "Cache-Control: no-store\r\n", "<title>Hidden errand</title><script>alert('hidden'); window.open('/popup'); fetch('/errand-ran?v=' + document.visibilityState);</script>".to_owned())
                    } else if path == "/stray" {
                        (
                            "302 Found",
                            &*format!(
                                "Location: {}/stray-document\r\n",
                                seen.lock().unwrap().stray
                            )
                            .leak(),
                            String::new(),
                        )
                    } else if path == "/stray-document" {
                        (
                            "200 OK",
                            "",
                            "<script>fetch('/signin-ran')</script>".to_owned(),
                        )
                    } else if path == "/redirect" {
                        ("302 Found", "Location: /target\r\n", String::new())
                    } else if path == "/signin" {
                        (
                            "200 OK",
                            "Set-Cookie: SID=fixture; Path=/; HttpOnly\r\n",
                            "<title>Signed in fixture</title>".to_owned(),
                        )
                    } else if path == "/signout" {
                        (
                            "200 OK",
                            "Set-Cookie: SID=; Path=/; Max-Age=0; HttpOnly\r\n",
                            "<title>Signed out fixture</title>".to_owned(),
                        )
                    } else if let Some(address) = path
                        .strip_prefix("/mail/u/")
                        .filter(|rest| rest.contains('@'))
                    {
                        let n = (0..10)
                            .find(|&n| account_at(mode, n) == Some(address))
                            .unwrap_or(0);
                        (
                            "302 Found",
                            &*format!("Location: /mail/u/{n}/\r\n").leak(),
                            String::new(),
                        )
                    } else if path.starts_with("/mail/u/") {
                        let conversation = seen.lock().unwrap().conversation;
                        let url = Url::parse(&format!("{origin}{path}")).unwrap();
                        let id = url
                            .query_pairs()
                            .find(|(k, _)| k == "message_id")
                            .map(|(_, v)| v.into_owned());
                        let n = url.path().split('/').nth(3).unwrap_or("0");
                        match (conversation, id) {
                            (Conversation::Stalls, Some(_)) => {
                                thread::sleep(Duration::from_secs(5));
                                return;
                            }
                            (Conversation::Strays, Some(_)) => (
                                "302 Found",
                                &*format!(
                                    "Location: {}/stray-document\r\n",
                                    seen.lock().unwrap().stray
                                )
                                .leak(),
                                String::new(),
                            ),
                            (Conversation::Restarts, Some(_))
                                if !url.query_pairs().any(|(k, _)| k == "again") =>
                            {
                                ("200 OK", "Cache-Control: no-store\r\n", "<title>Restarting</title><img src=\"/stall\"><script>location.replace(location.href + '&again=1')</script>".to_owned())
                            }
                            (
                                Conversation::Marks | Conversation::Never | Conversation::Restarts,
                                Some(id),
                            ) => {
                                let script = if !matches!(conversation, Conversation::Never) {
                                    format!("setTimeout(() => fetch('/mark/{n}/{id}?v=' + document.visibilityState), 700);")
                                } else {
                                    String::new()
                                };
                                ("200 OK", "Cache-Control: no-store\r\n", format!("<title>Hidden conversation</title>{CONVERSATION_TEXT}<script>alert('hidden'); window.open('/popup'); {script}</script>"))
                            }
                            _ => (
                                "200 OK",
                                "",
                                "<title>Conversation fixture</title>".to_owned(),
                            ),
                        }
                    } else {
                        if path == "/slow" {
                            thread::sleep(Duration::from_millis(1500));
                        }
                        ("200 OK", "", format!("<title>Fetch fixture {path}</title>"))
                    };
                    let _ = write!(stream, "HTTP/1.1 {status}\r\n{headers}Content-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
                });
            }
        });
        Ok(Self { origin, seen })
    }

    fn set(&self, mode: Mode) {
        self.seen.lock().unwrap().mode = mode;
    }

    fn set_slow(&self, slow: bool) {
        self.seen.lock().unwrap().slow = slow;
    }

    fn feed_hits(&self) -> usize {
        self.seen
            .lock()
            .unwrap()
            .requests
            .iter()
            .filter(|r| r.0.ends_with("/feed/atom"))
            .count()
    }

    fn url(&self, path: &str) -> Url {
        Url::parse(&format!("{}{path}", self.origin)).unwrap()
    }
}

fn fetch(ui: &Ui, url: &Url) -> Result<Fetched> {
    let result = Rc::new(RefCell::new(None));
    let received = result.clone();
    ui.pages.fetch(url, None, move |answer| {
        *received.borrow_mut() = Some(answer);
    });
    assert!(
        result.borrow().is_none(),
        "fetch always answers after returning"
    );
    wait("fetch answer", || result.borrow().is_some())?;
    let answer = result.borrow_mut().take().unwrap();
    answer
}

fn main() -> Result<()> {
    let _runtime = private_runtime()?;
    let directory = tempfile::tempdir()?;
    std::fs::write(
        directory.path().join("mail-settings"),
        br#"{"version":1,"gmail":"on","gmailSeen":false}"#,
    )?;
    start(directory.path())?;
    let fixture = Fixture::serve()?;
    std::env::set_var("CANOPY_GMAIL_ORIGIN", &fixture.origin);
    let ui = Ui::new(directory.path())?;
    ui.mail.set_gap(Duration::ZERO);
    ui.window.show_all();
    ready(&ui)?;
    wait("first check with no cookie", || ui.mail.mail().read_at > 0)?;
    assert!(
        ui.mail.mail().accounts.is_empty(),
        "no account without a cookie"
    );
    assert!(
        !visible(&ui, "#mail-pin"),
        "no button without a Gmail account"
    );
    ui.open(&[fixture.url("/signin")])?;
    wait("sign-in page loaded", || {
        ui.snapshot()
            .ok()
            .is_some_and(|s| s.visits.iter().any(|v| v.title == "Signed in fixture"))
    })?;
    let answer = fetch(&ui, &fixture.url("/echo"))?;
    assert_eq!(answer.status, 200);
    {
        let seen = fixture.seen.lock().unwrap();
        let page = seen.requests.iter().find(|r| r.0 == "/signin").unwrap();
        let request = seen.requests.iter().find(|r| r.0 == "/echo").unwrap();
        assert!(
            request.1.contains("SID=fixture"),
            "fetch carries the page-set HttpOnly session cookie"
        );
        assert!(!page.2.is_empty(), "page supplied a User-Agent");
        assert_eq!(request.2, page.2, "fetch and page send the same User-Agent");
    }
    let redirect = fetch(&ui, &fixture.url("/redirect"))?;
    assert_eq!(redirect.status, 302);
    assert_eq!(redirect.location.as_deref(), Some("/target"));
    assert!(
        !fixture
            .seen
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|r| r.0 == "/target"),
        "fetch does not follow redirects"
    );
    let cancel = gio::Cancellable::new();
    let answers = Rc::new(RefCell::new(Vec::new()));
    let received = answers.clone();
    ui.pages
        .fetch(&fixture.url("/stall"), Some(&cancel), move |answer| {
            received.borrow_mut().push(answer.is_err())
        });
    wait("stalled fetch reached server", || {
        fixture
            .seen
            .lock()
            .unwrap()
            .requests
            .iter()
            .any(|r| r.0 == "/stall")
    })?;
    gio::prelude::CancellableExt::cancel(&cancel);
    wait("cancelled fetch answers", || !answers.borrow().is_empty())?;
    pump(100);
    assert_eq!(
        *answers.borrow(),
        [true],
        "cancellation answers exactly once"
    );
    errands(&ui, &fixture, directory.path())?;
    mark_scenario(&ui, &fixture, directory.path())?;
    scenario(&ui, &fixture, directory.path())?;
    fixture.set(Mode::Garbage);
    let fresh = tempfile::tempdir()?;
    let fresh_ui = Ui::new(fresh.path())?;
    fresh_ui.window.show_all();
    ready(&fresh_ui)?;
    fresh_ui.open(&[fixture.url("/signin")])?;
    wait("first-ever feed failure", || {
        fresh_ui.mail.mail().trouble.is_some()
    })?;
    assert!(
        fresh_ui.mail.mail().accounts.is_empty(),
        "failed first check discovers no account"
    );
    assert!(
        !visible(&fresh_ui, "#mail-pin"),
        "first-check failure stays hidden"
    );
    fresh_ui.mail.set_gap(Duration::ZERO);
    fresh_ui.mail.set_mark_pace(
        Duration::from_millis(1100),
        Duration::from_millis(800),
        Duration::from_millis(100),
        Duration::from_millis(1500),
    );
    freshness(&fresh_ui, &fixture)?;
    sender_groups(&fresh_ui, &fixture)?;
    fixture.seen.lock().unwrap().conversation = Conversation::Stalls;
    click_chrome(&fresh_ui, &mark_button("111"))?;
    wait("shutdown mark starts", || {
        fresh_ui.pages.errand_pages() == 1
    })?;
    let events = visit_events(fresh.path())?;
    fresh_ui.window.close();
    wait("shutdown cancels hidden mark", || {
        fresh_ui.pages.errand_pages() == 0
    })?;
    pump(1300);
    assert_eq!(visit_events(fresh.path())?, events);
    println!("PASS mail mark stop: window close cancels its hidden page without a visit.");
    drop(fresh_ui);
    fixture.seen.lock().unwrap().conversation = Conversation::Inert;
    let reopened = Ui::new(fresh.path())?;
    reopened.window.show_all();
    ready(&reopened)?;
    reopened.open(&[fixture.url("/signin")])?;
    wait("account found after restart", || {
        visible(&reopened, "#mail-pin")
    })?;
    click_chrome(&reopened, "#mail-pin")?;
    assert!(visible(&reopened, ".mail-group-toggle[aria-pressed=true]"));
    assert!(visible(&reopened, ".mail-group-head[aria-expanded=false]"));
    assert!(!visible(&reopened, ".mail-kid"));
    reopened.window.close();
    println!("PASS mail sender grouping persists when the same profile is reopened.");
    sender_logos()?;
    mail_settings_scenario()?;
    synthetic_source_scenario()?;
    mail_helper_scenario()?;
    reference_mail_helpers_scenario()?;
    println!("PASS mail first failure: a profile with no successfully read account keeps the button hidden.");
    println!("PASS mail fetch: HttpOnly cookies and page User-Agent match, redirects remain unfollowed, cancellation answers once.");
    Ok(())
}

fn mark_button(id: &str) -> String {
    format!(".mail-mark[data-id=\"{id}\"]")
}

fn reset_marks(ui: &Ui, fixture: &Fixture, behavior: Conversation) -> Result<()> {
    {
        let mut seen = fixture.seen.lock().unwrap();
        seen.mode = Mode::Normal;
        seen.conversation = behavior;
        seen.read.clear();
        seen.marked.clear();
        seen.allow_mark = true;
    }
    recheck(ui)?;
    if chrome(ui, "canopy.state().popover")?.is_null() {
        click_chrome(ui, "#mail-pin")?;
    }
    wait("two unread rows restored", || {
        visible(ui, ".mail-row[data-id=\"111\"]") && visible(ui, ".mail-row[data-id=\"222\"]")
    })?;
    Ok(())
}

fn mark_shot(name: &str) -> Result<()> {
    if let Some(directory) = std::env::var_os("CANOPY_MAIL_MARK_SHOTS") {
        pump(200);
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory)?;
        anyhow::ensure!(
            std::process::Command::new("import")
                .args(["-window", "root"])
                .arg(directory.join(format!("{name}.png")))
                .status()?
                .success(),
            "mark screenshot"
        );
    }
    Ok(())
}

fn mark_scenario(ui: &Ui, fixture: &Fixture, data: &std::path::Path) -> Result<()> {
    ui.mail.set_mark_pace(
        Duration::from_millis(1100),
        Duration::from_millis(800),
        Duration::from_millis(100),
        Duration::from_millis(1500),
    );
    ui.pages.set_errand_load_limit(Duration::from_millis(1200));
    ui.open(&[fixture.url("/kept")])?;
    wait("second user page loaded", || {
        ui.snapshot()
            .is_ok_and(|s| s.visits.iter().any(|v| v.title == "Fetch fixture /kept"))
    })?;
    reset_marks(ui, fixture, Conversation::Marks)?;
    chrome(
        ui,
        "intent('theme', {mode:'dark'}), document.querySelector('#popover').focus(), true",
    )?;
    move_to(700, 700)?;
    mark_shot("rest-dark")?;
    let (x, y) = chrome_point(ui, ".mail-row")?;
    move_to(x, y)?;
    mark_shot("hover-dark")?;
    move_to(700, 700)?;
    chrome(ui, "document.querySelector('.mail-row').focus(), true")?;
    key("Tab")?;
    assert_eq!(
        chrome(ui, "document.activeElement.classList.contains('mail-mark')")?,
        true
    );
    mark_shot("focus-dark")?;
    chrome(ui, "intent('theme', {mode:'light'}), true")?;
    mark_shot("focus-light")?;
    chrome(ui, "intent('theme', {mode:'dark'}), true")?;

    let before = ui.snapshot()?;
    let events = visit_events(data)?;
    let live = ui.pages.live_visits();
    click_chrome(ui, ".mail-tab[data-key=\"gmail:ana@example.test\"]")?;
    chrome(ui, "document.querySelector('.mail-mark').focus(), true")?;
    fixture.seen.lock().unwrap().allow_mark = false;
    key("Return")?;
    wait("mark hides row and every count together", || {
        !visible(ui, ".mail-row[data-id=\"111\"]")
            && text(ui, "#mail-pin .count") == "2"
            && text(ui, ".mail-inbox .menu-detail") == "1 more in the inbox"
            && text(ui, ".mail-tab[data-key=all] .count") == "2"
            && text(ui, ".mail-tab[data-key=\"gmail:ana@example.test\"] .count") == "2"
    })?;
    assert!(
        fixture.seen.lock().unwrap().marked.is_empty(),
        "counts move before the remote write"
    );
    assert_eq!(chrome(ui, "document.activeElement.dataset.id")?, "222");
    chrome(ui, "document.querySelector('.mail-mark[data-id=\"222\"]').dispatchEvent(new MouseEvent('click', {bubbles:true, detail:2})), window.ipc.postMessage(JSON.stringify({t:'intent',kind:'mark-mail-read',source:'gmail',account:'ana@example.test',id:'111'})), true")?;
    pump(80);
    assert!(
        visible(ui, ".mail-row[data-id=\"222\"]"),
        "a double click never marks the row that slid under it"
    );
    assert_eq!(
        chrome(ui, "document.activeElement.classList.contains('mail-mark')")?,
        true
    );
    assert!(!chrome(ui, "canopy.state().popover")?.is_null());
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "ana"
    );
    wait("hidden page requests mark after its delay", || {
        !fixture.seen.lock().unwrap().marked.is_empty()
    })?;
    assert_eq!(
        fixture.seen.lock().unwrap().marked,
        ["/mark/0/111?v=hidden"]
    );
    assert!(live.len() >= 2);
    ui.pages.inject_memory_sample(Some(u64::MAX));
    assert_eq!(
        ui.pages.live_visits(),
        live,
        "budget pressure during a mark keeps user pages"
    );
    ui.pages.inject_memory_sample(Some(0));
    fixture.seen.lock().unwrap().allow_mark = true;
    wait("fixture acknowledges mark", || {
        fixture
            .seen
            .lock()
            .unwrap()
            .read
            .contains(&(0, "111".into()))
    })?;
    pump(600);
    recheck(ui)?;
    assert!(!visible(ui, ".mail-row[data-id=\"111\"]"));
    assert!(!visible(ui, ".mail-unmarked"));
    assert!(!visible(ui, "#error-toast"));
    assert_eq!(ui.snapshot()?.visits.len(), before.visits.len());
    assert_eq!(
        ui.snapshot()?
            .visits
            .iter()
            .filter(|v| v.parent.is_none())
            .count(),
        before.visits.iter().filter(|v| v.parent.is_none()).count()
    );
    assert_eq!(ui.snapshot()?.current, before.current);
    assert_eq!(visit_events(data)?, events);
    assert_eq!(ui.pages.live_visits(), live);
    assert!(!mentions(data, &[CONVERSATION_TEXT, SENDER, SNIPPET])?);

    key("Return")?;
    wait("Enter on the next mark triages the next row", || {
        !visible(ui, ".mail-row")
    })?;
    wait("second mark reaches fixture", || {
        fixture
            .seen
            .lock()
            .unwrap()
            .read
            .contains(&(0, "222".into()))
    })?;
    pump(600);
    recheck(ui)?;
    assert_eq!(chrome(ui, "document.activeElement.id")?, "popover");
    assert_eq!(text(ui, "#mail-pin .count"), "1");

    reset_marks(ui, fixture, Conversation::Marks)?;
    chrome(ui, "document.querySelector('.mail-mark').click(), document.querySelectorAll('.mail-mark')[1].click(), true")?;
    wait("burst hides both rows", || !visible(ui, ".mail-row"))?;
    assert_eq!(text(ui, "#mail-pin .count"), "1");
    wait("serial burst marks both messages", || {
        assert!(ui.pages.errand_pages() <= 1);
        fixture.seen.lock().unwrap().read.len() == 2
    })?;
    assert_eq!(
        fixture.seen.lock().unwrap().marked,
        ["/mark/0/111?v=hidden", "/mark/0/222?v=hidden"]
    );
    pump(600);
    recheck(ui)?;

    reset_marks(ui, fixture, Conversation::Restarts)?;
    click_chrome(ui, &mark_button("111"))?;
    wait(
        "a page that restarts its own load still marks the mail",
        || {
            fixture
                .seen
                .lock()
                .unwrap()
                .read
                .contains(&(0, "111".into()))
        },
    )?;
    pump(600);
    recheck(ui)?;
    assert!(!visible(ui, ".mail-unmarked"));
    assert!(!visible(ui, ".mail-row[data-id=\"111\"]"));

    reset_marks(ui, fixture, Conversation::Never)?;
    click_chrome(ui, &mark_button("111"))?;
    wait("unconfirmed unread mail returns with failure words", || {
        text(ui, ".mail-unmarked") == "Not marked read: Gmail still shows it as unread."
    })?;
    assert_eq!(text(ui, "#mail-pin .count"), "3");
    assert!(visible(ui, &mark_button("111")));
    assert!(chrome(ui, "document.querySelector('.mail-row').getAttribute('aria-label').includes('Gmail still shows it as unread')")? == true);
    mark_shot("failure-dark")?;

    fixture.seen.lock().unwrap().conversation = Conversation::Strays;
    let hits = fixture.feed_hits();
    click_chrome(ui, &mark_button("111"))?;
    wait("strayed mail returns with sign-in words", || {
        text(ui, ".mail-unmarked") == "Not marked read: Gmail asked to sign in again."
    })?;
    wait("straying pulls a check forward", || {
        fixture.feed_hits() > hits
    })?;
    fixture.seen.lock().unwrap().conversation = Conversation::Stalls;
    chrome(
        ui,
        "document.querySelector('.mail-mark[data-id=\"111\"]').focus(), true",
    )?;
    key("Return")?;
    wait("stalled mail returns with no-answer words", || {
        text(ui, ".mail-unmarked") == "Not marked read: Gmail did not answer."
    })?;

    reset_marks(ui, fixture, Conversation::Marks)?;
    click_chrome(ui, &mark_button("111"))?;
    wait("write lands before feed failure", || {
        fixture
            .seen
            .lock()
            .unwrap()
            .read
            .contains(&(0, "111".into()))
    })?;
    fixture.set(Mode::Drop);
    pump(600);
    ui.mail.check_soon();
    wait("feed failure reports stale data", || {
        text(ui, ".mail-notice").starts_with("Could not reach Gmail")
    })?;
    assert!(!visible(ui, ".mail-row[data-id=\"111\"]"));
    pump(1700);
    ui.mail.check_soon();
    wait("failed checks eventually restore unconfirmed mail", || {
        text(ui, ".mail-unmarked") == "Not marked read: Canopy could not check with Gmail."
    })?;
    fixture.set(Mode::Normal);
    recheck(ui)?;
    assert!(!visible(ui, ".mail-row[data-id=\"111\"]"));

    reset_marks(ui, fixture, Conversation::Marks)?;
    click_chrome(ui, &mark_button("111"))?;
    wait("mark executes before transient failure", || {
        fixture
            .seen
            .lock()
            .unwrap()
            .read
            .contains(&(0, "111".into()))
    })?;
    fixture.set(Mode::Drop);
    pump(600);
    ui.mail.check_soon();
    wait("transient feed failure", || {
        text(ui, ".mail-notice").starts_with("Could not reach Gmail")
    })?;
    assert!(!visible(ui, ".mail-row[data-id=\"111\"]"));
    fixture.set(Mode::Normal);
    recheck(ui)?;
    assert!(!visible(ui, ".mail-row[data-id=\"111\"]"));
    assert!(!visible(ui, ".mail-unmarked"));

    reset_marks(ui, fixture, Conversation::Never)?;
    fixture.seen.lock().unwrap().read.insert((0, "222".into()));
    click_chrome(ui, &mark_button("222"))?;
    recheck(ui)?;
    assert!(!visible(ui, ".mail-row[data-id=\"222\"]"));
    assert!(!visible(ui, ".mail-unmarked"));

    fixture.set(Mode::Four);
    fixture.seen.lock().unwrap().read.clear();
    recheck(ui)?;
    chrome(
        ui,
        "document.querySelector('.mail-mark[data-id=\"111\"]').focus(), true",
    )?;
    fixture
        .seen
        .lock()
        .unwrap()
        .read
        .extend(["111", "222", "333"].map(|id| (0, id.to_owned())));
    recheck(ui)?;
    assert_eq!(
        chrome(ui, "document.activeElement.dataset.id")?,
        "444",
        "focus skips every removed later neighbour"
    );
    fixture.seen.lock().unwrap().read.clear();
    recheck(ui)?;
    fixture
        .seen
        .lock()
        .unwrap()
        .read
        .extend(["333", "444"].map(|id| (0, id.to_owned())));
    recheck(ui)?;
    assert_eq!(
        chrome(ui, "document.activeElement.dataset.id")?,
        "222",
        "focus searches all earlier survivors"
    );

    reset_marks(ui, fixture, Conversation::Stalls)?;
    click_chrome(ui, &mark_button("111"))?;
    ui.open(&[fixture.url("/signout")])?;
    wait("real sign-out removes account during mark", || {
        ui.mail.mail().accounts.is_empty()
    })?;
    assert!(!visible(ui, "#mail-pin"));
    wait("sign-out cancels hidden page", || {
        ui.pages.errand_pages() == 0
    })?;
    ui.open(&[fixture.url("/signin")])?;
    fixture.seen.lock().unwrap().conversation = Conversation::Inert;
    fixture.seen.lock().unwrap().read.clear();
    recheck(ui)?;
    if chrome(ui, "canopy.state().popover")?.is_null() {
        click_chrome(ui, "#mail-pin")?;
    }
    click_chrome(ui, ".mail-tab[data-key=all]")?;
    click_chrome(ui, "#mail-pin")?;
    println!("PASS mail marks: immediate rows and counts, keyboard triage, serial hidden writes, visible failures, bounded failed-feed rollback, confirmation, external reads and actual sign-out.");
    Ok(())
}

fn visit_events(data: &std::path::Path) -> Result<i64> {
    let db = rusqlite::Connection::open_with_flags(
        data.join("forest.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )?;
    Ok(db.query_row("SELECT count(*) FROM visit_events", [], |r| r.get(0))?)
}

fn errands(ui: &Ui, fixture: &Fixture, data: &std::path::Path) -> Result<()> {
    use canopy::pages::ErrandEnd;
    let other = Fixture::serve()?;
    fixture.seen.lock().unwrap().stray = other.origin.clone();
    let before = ui.snapshot()?;
    let events = visit_events(data)?;
    let live = ui.pages.live_visits();
    let results = Rc::new(RefCell::new(vec![]));
    let output = results.clone();
    let first = ui.pages.run_errand(
        &fixture.url("/errand"),
        Duration::from_millis(300),
        move |end| output.borrow_mut().push(end),
    );
    let output = results.clone();
    let second = ui.pages.run_errand(
        &fixture.url("/stray"),
        Duration::from_millis(300),
        move |end| output.borrow_mut().push(end),
    );
    wait("errands complete serially", || {
        assert!(ui.pages.errand_pages() <= 1);
        results.borrow().len() == 2
    })?;
    assert_eq!(*results.borrow(), [ErrandEnd::Done, ErrandEnd::Strayed]);
    assert!(fixture
        .seen
        .lock()
        .unwrap()
        .requests
        .iter()
        .any(|r| r.0 == "/errand-ran?v=hidden"));
    assert!(!fixture
        .seen
        .lock()
        .unwrap()
        .requests
        .iter()
        .any(|r| r.0 == "/popup"));
    assert!(!other
        .seen
        .lock()
        .unwrap()
        .requests
        .iter()
        .any(|r| r.0 == "/signin-ran"));
    assert_eq!(ui.snapshot()?.visits.len(), before.visits.len());
    assert_eq!(ui.snapshot()?.current, before.current);
    assert_eq!(visit_events(data)?, events);
    assert_eq!(ui.pages.live_visits(), live);
    drop((first, second));
    println!("PASS errands: hidden scripts run, dialogs and popups stay contained, foreign main documents never run, visits and events stay unchanged.");
    Ok(())
}

const CONVERSATION_TEXT: &str = "Unique hidden conversation body 742919";

const SENDER: &str = "Unique mail sender 928374";
const SNIPPET: &str = "Unique mail snippet 837461";

fn account_at(mode: Mode, n: usize) -> Option<&'static str> {
    if mode == Mode::Long {
        return [
            "a.very.long.account.label@personal.example.test",
            "a.very.long.account.label@work.example.test",
            "another.very.long.account.label@example.test",
        ]
        .get(n)
        .copied();
    }
    match n {
        0 => Some("ana@example.test"),
        1 if mode != Mode::Gap => Some("bo@example.test"),
        2 if matches!(mode, Mode::Three | Mode::Gap) => Some("cy@example.test"),
        _ => None,
    }
}

fn today_at_noon(minute: i32) -> glib::DateTime {
    let now = glib::DateTime::now_local().unwrap();
    glib::DateTime::from_local(now.year(), now.month(), now.day_of_month(), 12, minute, 0.).unwrap()
}

fn freshness(ui: &Ui, fixture: &Fixture) -> Result<()> {
    fixture.set(Mode::Timeline);
    ui.set_mail_now(today_at_noon(35).to_unix() * 1000);
    recheck(ui)?;
    click_chrome(ui, "#mail-pin")?;
    assert!(!visible(ui, ".mail-new"));
    fixture.set(Mode::Arrival);
    ui.set_mail_now(today_at_noon(41).to_unix() * 1000);
    recheck(ui)?;
    assert!(visible(ui, ".mail-row[data-id='666']"));
    assert!(
        !visible(ui, ".mail-new"),
        "a check while open keeps the same look"
    );
    key("Escape")?;
    click_chrome(ui, "#mail-pin")?;
    wait("new arrival gets the green mark on the next look", || {
        visible(ui, ".mail-item.fresh [data-id='666'] .mail-new")
    })?;
    assert_eq!(
        chrome(ui, "document.querySelectorAll('.mail-new').length")?,
        1
    );
    println!("PASS mail freshness: a message that arrives during a look gets its green mark on the next look.");
    Ok(())
}

fn sender_groups(ui: &Ui, fixture: &Fixture) -> Result<()> {
    click_chrome(ui, ".mail-group-toggle")?;
    wait("sender grouping switches on", || {
        visible(ui, ".mail-group-toggle[aria-pressed=true]")
    })?;
    assert!(!visible(ui, ".mail-day"));
    assert_eq!(text(ui, ".mail-group-head .mail-from"), "example.test");
    assert_eq!(text(ui, ".mail-group-head .mail-snippet"), "and 2 more");
    assert!(visible(ui, ".mail-group-head .mail-new"));
    assert!(
        visible(ui, ".mail-row[data-id='555']"),
        "single mail stays a row"
    );
    assert!(!visible(ui, ".mail-kid"));

    click_chrome(ui, ".mail-group-head")?;
    assert!(visible(ui, ".mail-group-head[aria-expanded=true]"));
    assert_eq!(
        text(ui, ".mail-group-head .mail-subject"),
        "1 new, 3 unread"
    );
    assert_eq!(text(ui, ".mail-kid .mail-from"), "Jordan");
    let (_, top, _, height) = rect(ui, "#popover")?;
    wait("the chrome view covers the expanded sender popup", || {
        f64::from(ui.chrome.native().allocated_height()) >= top + height
    })?;
    recheck(ui)?;
    assert!(chrome_focused(ui, ".mail-group-head[aria-expanded=true]"));

    key("Return")?;
    assert!(visible(ui, ".mail-group-head[aria-expanded=false]"));
    assert!(!visible(ui, ".mail-kid"));
    key("Return")?;
    assert!(visible(ui, ".mail-kid .mail-row[data-id='222']"));
    chrome(
        ui,
        r#"document.querySelector(".mail-kid .mail-row[data-id='222']").focus(), true"#,
    )?;
    recheck(ui)?;
    assert!(chrome_focused(ui, ".mail-kid .mail-row[data-id='222']"));
    {
        let mut seen = fixture.seen.lock().unwrap();
        seen.conversation = Conversation::Marks;
        seen.allow_mark = true;
    }
    key("Tab")?;
    assert!(chrome_focused(ui, ".mail-kid .mail-mark[data-id='222']"));
    key("Return")?;
    wait("Mark read removes the child and updates the group", || {
        !visible(ui, ".mail-kid .mail-row[data-id='222']")
            && text(ui, ".mail-group-head .mail-subject") == "1 new, 2 unread"
    })?;
    wait("fixture receives Mark read from a child", || {
        fixture
            .seen
            .lock()
            .unwrap()
            .read
            .contains(&(0, "222".into()))
    })?;
    wait("child mark releases its hidden page", || {
        ui.pages.errand_pages() == 0
    })?;
    recheck(ui)?;
    println!("PASS mail sender grouping: folded preview, branch toggling, refresh focus and Mark read from a child.");
    Ok(())
}

fn sender_logos() -> Result<()> {
    let data = tempfile::tempdir()?;
    let fixture = Fixture::serve()?;
    fixture.set(Mode::Logos);
    std::env::set_var("CANOPY_GMAIL_ORIGIN", &fixture.origin);

    let start = || -> Result<Rc<Ui>> {
        let ui = Ui::new(data.path())?;
        ui.window.show_all();
        ready(&ui)?;
        ui.mail.set_gap(Duration::ZERO);
        ui.open(&[fixture.url("/signin")])?;
        wait("logo fixture signed in", || visible(&ui, "#mail-pin"))?;
        Ok(ui)
    };
    let open_and_check = |ui: &Ui| -> Result<()> {
        click_chrome(ui, "#mail-pin")?;
        wait("site logo loads in the open popup", || {
            visible(ui, ".mail-row[data-id='111'] .mail-tile.has-icon img")
        })?;
        assert!(visible(
            ui,
            ".mail-row[data-id='222'] .mail-tile:not(.has-icon) b"
        ));
        assert!(visible(ui, ".mail-row[data-id='555'] .mail-tile.round b"));
        assert!(!visible(ui, ".mail-row[data-id='555'] .mail-tile img"));
        Ok(())
    };

    let ui = start()?;
    assert!(
        fixture.seen.lock().unwrap().logos.is_empty(),
        "checking mail alone requests no logos"
    );
    open_and_check(&ui)?;
    wait("the second 404 is cached on disk", || {
        data.path()
            .join("sender-logos/no-logo.test/missing")
            .is_file()
    })?;
    key("Escape")?;
    open_and_check(&ui)?;
    ui.window.close();
    drop(ui);

    let ui = start()?;
    open_and_check(&ui)?;
    pump(300);
    ui.window.close();

    let seen = fixture.seen.lock().unwrap();
    let hits = seen
        .logos
        .iter()
        .map(|(site, _)| site.as_str())
        .collect::<Vec<_>>();
    let mut sorted = hits.clone();
    sorted.sort_unstable();
    assert_eq!(
        sorted,
        [
            "http://no-logo.test",
            "http://with-logo.test",
            "http://www.no-logo.test"
        ]
    );
    assert!(
        hits.iter().position(|site| *site == "http://no-logo.test")
            < hits
                .iter()
                .position(|site| *site == "http://www.no-logo.test")
    );
    let page_agent = &seen.requests.iter().find(|r| r.0 == "/signin").unwrap().2;
    assert!(!page_agent.is_empty());
    for (site, headers) in &seen.logos {
        assert!(
            !headers.contains_key("cookie"),
            "{site} received a Cookie header"
        );
        assert!(
            !headers.contains_key("referer"),
            "{site} received a Referer header"
        );
        assert_eq!(headers.get("user-agent"), Some(page_agent));
    }
    println!("PASS mail logos: trimmed sites load on demand, misses and round tiles show letters, and a second open and restart reuse the cache without sending cookies or a referrer.");
    Ok(())
}

fn mail_settings_scenario() -> Result<()> {
    let fixture = Fixture::serve()?;
    std::env::set_var("CANOPY_GMAIL_ORIGIN", &fixture.origin);

    let fresh = tempfile::tempdir()?;
    let ui = Ui::new(fresh.path())?;
    ui.mail.set_gap(Duration::ZERO);
    ui.window.show_all();
    ready(&ui)?;
    pump(3500);
    assert_eq!(
        fixture.feed_hits(),
        0,
        "fresh profile in Auto sends zero startup requests"
    );
    assert!(!visible(&ui, "#mail-pin"));
    assert_eq!(
        chrome(&ui, "canopy.state().mailSettings")?,
        serde_json::json!({ "gmail": "auto", "gmailSeen": false, "summary": "Auto", "helpers": [] })
    );

    ui.open(&[fixture.url("/signin")])?;
    wait(
        "first Gmail visit activates Auto and shows mail pin",
        || visible(&ui, "#mail-pin"),
    )?;
    assert_eq!(
        chrome(&ui, "canopy.state().mailSettings")?,
        serde_json::json!({ "gmail": "auto", "gmailSeen": true, "summary": "Auto", "helpers": [] })
    );
    let stored: serde_json::Value =
        serde_json::from_slice(&std::fs::read(fresh.path().join("mail-settings"))?)?;
    assert_eq!(
        stored,
        serde_json::json!({ "version": 1, "gmail": "auto", "gmailSeen": true, "helpers": [] })
    );
    ui.window.close();
    drop(ui);

    fixture.seen.lock().unwrap().requests.clear();
    let restarted = Ui::new(fresh.path())?;
    restarted.mail.set_gap(Duration::ZERO);
    restarted.window.show_all();
    ready(&restarted)?;
    wait("persisted gmailSeen polls on restart", || {
        fixture.feed_hits() > 0 && restarted.mail.mail().read_at > 0
    })?;
    restarted.open(&[fixture.url("/signin")])?;
    wait("restarted profile signs in and shows mail pin", || {
        visible(&restarted, "#mail-pin")
    })?;

    click_chrome(&restarted, "#settings-button")?;
    wait("settings popover shows Mail row", || {
        visible(&restarted, "#menu-mail")
    })?;
    assert_eq!(text(&restarted, "#menu-mail .menu-detail"), "Auto");
    click_chrome(&restarted, "#menu-mail")?;
    wait("mail settings sub-popover opens", || {
        chrome(&restarted, "canopy.state().popover").unwrap() == "mail-settings"
    })?;
    assert!(visible(&restarted, "#mail-gmail-auto[aria-pressed=true]"));

    click_chrome(&restarted, "#mail-gmail-off")?;
    wait("Off hides mail pin immediately", || {
        !visible(&restarted, "#mail-pin")
            && restarted.mail.mail().accounts.is_empty()
            && chrome(&restarted, "canopy.state().mailSettings.gmail").unwrap() == "off"
    })?;
    let hits_off = fixture.feed_hits();
    key("Escape")?;
    wait("Escape returns to Settings with focus on Mail row", || {
        chrome(&restarted, "canopy.state().popover").unwrap() == "settings"
            && chrome(&restarted, "document.activeElement.id").unwrap() == "menu-mail"
    })?;
    assert_eq!(text(&restarted, "#menu-mail .menu-detail"), "Off");
    key("Escape")?;
    wait("second Escape closes Settings", || {
        chrome(&restarted, "canopy.state().popover")
            .unwrap()
            .is_null()
    })?;

    restarted.open(&[fixture.url("/mail/u/0/")])?;
    wait("Gmail page loads while Off", || {
        restarted
            .snapshot()
            .ok()
            .is_some_and(|s| s.visits.iter().any(|v| v.url.path() == "/mail/u/0/"))
    })?;
    pump(2500);
    assert_eq!(
        fixture.feed_hits(),
        hits_off,
        "Off blocks notice_page feed fetches"
    );
    assert!(!visible(&restarted, "#mail-pin"));

    click_chrome(&restarted, "#settings-button")?;
    wait("settings reopens", || visible(&restarted, "#menu-mail"))?;
    chrome(
        &restarted,
        "document.querySelector('#menu-mail').focus(), true",
    )?;
    key("Return")?;
    wait("Enter opens Mail settings", || {
        chrome(&restarted, "canopy.state().popover").unwrap() == "mail-settings"
    })?;
    key("Down")?;
    assert_eq!(
        chrome(
            &restarted,
            "document.querySelector('#popover').contains(document.activeElement)"
        )?,
        true
    );
    key("Up")?;
    assert_eq!(
        chrome(
            &restarted,
            "document.querySelector('#popover').contains(document.activeElement)"
        )?,
        true
    );
    click_chrome(&restarted, "#mail-gmail-on")?;
    wait("Always check Gmail resumes polling live", || {
        fixture.feed_hits() > hits_off && visible(&restarted, "#mail-pin")
    })?;
    assert_eq!(
        chrome(&restarted, "canopy.state().mailSettings")?,
        serde_json::json!({ "gmail": "on", "gmailSeen": true, "summary": "Gmail", "helpers": [] })
    );
    key("Escape")?;
    wait("Escape after On returns focus to #menu-mail", || {
        chrome(&restarted, "canopy.state().popover").unwrap() == "settings"
            && chrome(&restarted, "document.activeElement.id").unwrap() == "menu-mail"
    })?;
    assert_eq!(text(&restarted, "#menu-mail .menu-detail"), "Gmail");
    restarted.window.close();
    drop(restarted);

    let legacy = tempfile::tempdir()?;
    std::fs::write(
        legacy.path().join("mail-popup"),
        br#"{"version":1,"openedAt":160000,"newAfter":100000}"#,
    )?;
    fixture.seen.lock().unwrap().requests.clear();
    let legacy_ui = Ui::new(legacy.path())?;
    legacy_ui.mail.set_gap(Duration::ZERO);
    legacy_ui.window.show_all();
    ready(&legacy_ui)?;
    wait("legacy mail-popup migrates with startup polling", || {
        fixture.feed_hits() > 0
    })?;
    assert_eq!(
        chrome(&legacy_ui, "canopy.state().mailSettings")?,
        serde_json::json!({ "gmail": "auto", "gmailSeen": true, "summary": "Auto", "helpers": [] })
    );
    legacy_ui.window.close();
    println!("PASS mail settings: fresh Auto stays quiet, first visit persists, legacy migrates, Off/On toggle live, and keyboard nav returns focus.");
    Ok(())
}

fn atom(
    origin: &str,
    n: usize,
    address: &str,
    mode: Mode,
    read: &HashSet<(usize, String)>,
) -> String {
    let ids: &[&str] = if mode == Mode::Arrival && n == 1 {
        &["666", "555"]
    } else if matches!(mode, Mode::Logos | Mode::Timeline) && n == 1 {
        &["555"]
    } else if n != 0 || mode == Mode::Empty {
        &[]
    } else if mode == Mode::Four {
        &["111", "222", "333", "444"]
    } else if mode == Mode::Trim {
        &["222"]
    } else {
        &["111", "222"]
    };
    let count = if n == 0 {
        (if mode == Mode::Four { 5usize } else { 3usize })
            .saturating_sub(read.iter().filter(|(account, _)| *account == n).count())
    } else {
        ids.len()
    };
    let rows = ids
        .iter()
        .filter(|id| !read.contains(&(n, id.to_string())))
        .map(|id| {
            let issued = if matches!(mode, Mode::Timeline | Mode::Arrival) {
                let minute = match *id {
                    "666" => 40,
                    "111" => 30,
                    "555" => 20,
                    _ => 10,
                };
                today_at_noon(minute).to_utc().unwrap().format("%Y-%m-%dT%H:%M:%SZ").unwrap().to_string()
            } else {
                "2026-11-17T09:12:33Z".into()
            };
            let (from, address) = match (mode, *id) {
                (Mode::Arrival, "666") => ("Jordan", "reviews@code.example.test"),
                (Mode::Arrival, "555") => ("Camille", "camille@gmail.com"),
                (Mode::Arrival, _) => ("Maya", "REVIEWS@CODE.EXAMPLE.TEST"),
                (Mode::Logos, "111") => ("Logo sender", "news@updates.with-logo.test"),
                (Mode::Logos, "222") => ("No logo", "hello@no-logo.test"),
                (Mode::Logos, "555") => ("Camille", "camille@gmail.com"),
                _ => (SENDER, ""),
            };
            format!("<entry><id>tag:gmail.google.com,2004:{id}</id><title>Tom &amp; Jerry&#39;s lunch</title><summary>{SNIPPET}</summary><author><name>{from}</name><email>{address}</email></author><issued>{issued}</issued><link href=\"{origin}/mail/u/{n}?message_id={id}\"/></entry>")
        }).collect::<String>();
    format!("<feed xmlns=\"http://purl.org/atom/ns#\"><title>Inbox for {address}</title><fullcount>{count}</fullcount>{rows}</feed>")
}

fn mail(ui: &Ui) -> serde_json::Value {
    chrome(ui, "canopy.state().mail").unwrap()
}

fn recheck(ui: &Ui) -> Result<()> {
    let previous = ui.mail.mail().read_at;
    ui.mail.check_soon();
    wait("complete good mail check", || {
        ui.mail.mail().read_at != previous && ui.mail.mail().trouble.is_none()
    })?;
    wait("mail frame catches up", || {
        let frame = mail(ui);
        let data = ui.mail.mail();
        let accounts = frame["accounts"].as_array().unwrap();
        let drawn: HashSet<_> = frame["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["account"].as_str().unwrap(),
                    row["id"].as_str().unwrap(),
                )
            })
            .collect();
        let expected: HashSet<_> = data
            .accounts
            .iter()
            .flat_map(|account| {
                account
                    .messages
                    .iter()
                    .map(|row| (account.address.as_str(), row.id.as_str()))
            })
            .collect();
        accounts.len() == data.accounts.len()
            && accounts
                .iter()
                .zip(&data.accounts)
                .all(|(drawn, account)| drawn["account"] == account.address)
            && drawn == expected
    })
}

fn scenario(ui: &Ui, fixture: &Fixture, data: &std::path::Path) -> Result<()> {
    wait("page sign-in shows three unread", || {
        mail(ui)["pin"]["count"] == "3"
    })?;
    assert_eq!(
        mail(ui)["accounts"].as_array().unwrap().len(),
        2,
        "the first signed-out unknown slot ends the walk"
    );
    click_chrome(ui, "#mail-pin")?;
    wait("mail list opens", || {
        chrome(ui, "canopy.state().popover").unwrap() == "mail"
    })?;
    assert_eq!(
        text(ui, ".mail-row .mail-subject"),
        "Tom & Jerry's lunch",
        "XML entities are decoded"
    );
    assert_eq!(text(ui, ".mail-inbox .menu-detail"), "1 more in the inbox");
    assert_eq!(
        chrome(ui, "document.querySelector('.mail-row').dataset.account")?,
        "ana@example.test",
        "actions carry an address"
    );
    assert!(visible(ui, ".mail-tabs[role=tablist]"));
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "All"
    );
    click_chrome(ui, ".mail-tab[data-key=\"gmail:bo@example.test\"]")?;
    assert_eq!(text(ui, ".mail-inbox .grow"), "bo@example.test");
    assert!(
        !visible(ui, ".mail-row"),
        "the empty account hides other accounts' messages"
    );
    assert_eq!(text(ui, ".mail-empty"), "No unread mail");
    assert_eq!(text(ui, ".mail-inbox .menu-detail"), "Open inbox");
    assert_eq!(text(ui, "#mail-pin .count"), "3");
    click_chrome(ui, "#mail-pin")?;
    click_chrome(ui, "#mail-pin")?;
    recheck(ui)?;
    assert_eq!(text(ui, ".mail-inbox .grow"), "bo@example.test");
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "bo"
    );
    click_chrome(ui, ".mail-tab[data-key=\"gmail:ana@example.test\"]")?;
    recheck(ui)?;
    assert_eq!(
        chrome(ui, "document.activeElement.getAttribute('aria-selected')")?,
        "true"
    );
    assert_eq!(
        chrome(ui, "document.activeElement.dataset.key")?,
        "gmail:ana@example.test"
    );
    mail_tabs_shot(ui, "account")?;
    key("Home")?;
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "All"
    );
    assert!(visible(ui, ".mail-row"));
    mail_tabs_shot(ui, "all")?;
    key("End")?;
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "bo"
    );
    key("Right")?;
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "All"
    );
    key("Left")?;
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "bo"
    );
    key("Home")?;
    fixture.set(Mode::Long);
    recheck(ui)?;
    for theme in ["light", "dark"] {
        chrome(ui, &format!("intent('theme', {{mode:'{theme}'}}), true"))?;
        pump(100);
        assert_eq!(chrome(ui, "(() => { const p = document.querySelector('#popover'); const tabs = [...p.querySelectorAll('.mail-tab')]; return tabs.length === 4 && p.offsetWidth >= 360 && p.offsetWidth <= 440 && p.scrollWidth <= p.clientWidth && tabs.every(t => t.getBoundingClientRect().top === tabs[0].getBoundingClientRect().top && t.scrollWidth <= t.clientWidth); })()")?, true, "three long account tabs fit on one line without scrolling");
    }
    mail_tabs_shot(ui, "long-accounts")?;
    fixture.set(Mode::Timeline);
    recheck(ui)?;
    assert_eq!(
        chrome(ui, "Array.from(document.querySelector('#popover').children).filter(el => el.matches('.mail-day, .mail-item')).map(el => el.querySelector('.mail-row')?.dataset.id ?? el.textContent)")?,
        serde_json::json!(["Today", "111", "555", "222"])
    );
    assert_eq!(
        chrome(
            ui,
            "document.querySelectorAll('.mail-preview .mail-account-dot').length"
        )?,
        3
    );
    println!("PASS mail timeline: the All tab interleaves two accounts under one day heading.");
    fixture.set(Mode::Normal);
    recheck(ui)?;
    println!("PASS mail tabs: account filtering, total badge, session selection, refresh focus and keyboard navigation.");
    let trees = ui
        .snapshot()?
        .visits
        .iter()
        .filter(|v| v.parent.is_none())
        .count();
    click_chrome(ui, ".mail-row")?;
    wait("conversation opens as a new tree", || {
        ui.snapshot().ok().is_some_and(|s| {
            s.visits.iter().filter(|v| v.parent.is_none()).count() == trees + 1
                && s.current
                    .and_then(|id| s.visits.iter().find(|v| v.id == id))
                    .is_some_and(|v| {
                        v.title == "Conversation fixture" && v.url.query() == Some("message_id=111")
                    })
        })
    })?;
    assert!(
        chrome(ui, "canopy.state().popover")?.is_null(),
        "row closes the list"
    );
    println!("PASS mail list: decoded text, inbox footer and address-keyed row opens a new tree.");

    for (mode, notice) in [
        (Mode::Drop, "Could not reach Gmail"),
        (Mode::Garbage, "Gmail's feed changed"),
    ] {
        fixture.set(mode);
        click_chrome(ui, "#mail-pin")?;
        wait("failed check keeps rows and explains stale data", || {
            mail(ui)["notice"]
                .as_str()
                .is_some_and(|s| s.starts_with(notice))
        })?;
        assert_eq!(mail(ui)["pin"]["stale"], true);
        assert_eq!(
            chrome(ui, "document.querySelectorAll('.mail-row').length")?,
            2
        );
        click_chrome(ui, "#mail-pin")?;
    }
    fixture.set(Mode::Normal);
    recheck(ui)?;
    wait("good check clears stale notice", || {
        mail(ui)["notice"].is_null()
    })?;
    println!("PASS mail failures: network and changed feeds preserve the last list, and a good check clears the notice.");

    ui.dispatch(ChromeIntent::OpenPath {
        first: fixture.url("/slow"),
        second: fixture.url("/continued"),
    });
    assert!(
        ui.pages.has_pending_continuation(),
        "path has a pending continuation"
    );
    click_chrome(ui, "#mail-pin")?;
    assert!(
        ui.pages.has_pending_continuation(),
        "opening the list preserves the pending continuation"
    );
    wait("pending path reaches its second page", || {
        ui.snapshot()
            .ok()
            .is_some_and(|s| s.visits.iter().any(|v| v.url.path() == "/continued"))
    })?;
    println!("PASS mail continuation: opening the list preserves pending navigation.");

    chrome(
        ui,
        "document.querySelector('.mail-row[data-id=\"222\"]').focus(), true",
    )?;
    fixture.set(Mode::Trim);
    recheck(ui)?;
    wait("focus follows the same message after rows shift", || {
        chrome(ui, "document.activeElement.dataset.id").unwrap() == "222"
    })?;
    fixture.set(Mode::Empty);
    recheck(ui)?;
    wait("removed focused row falls back to popover", || {
        chrome(ui, "document.activeElement.id").unwrap() == "popover"
    })?;
    chrome(
        ui,
        "document.querySelectorAll('.mail-inbox')[1].focus(), true",
    )?;
    fixture.set(Mode::Three);
    recheck(ui)?;
    wait("new account above previous maximum appears", || {
        mail(ui)["accounts"].as_array().unwrap().len() == 3
    })?;
    assert_eq!(
        chrome(ui, "document.activeElement.dataset.account")?,
        "bo@example.test",
        "inbox footer focus follows the address"
    );
    click_chrome(ui, ".mail-tab[data-key=\"gmail:bo@example.test\"]")?;
    chrome(ui, "document.querySelector('.mail-inbox').focus(), true")?;
    fixture.set(Mode::Gap);
    recheck(ui)?;
    wait("gap walk keeps the account above the hole", || {
        mail(ui)["accounts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["account"].as_str().unwrap())
            .collect::<Vec<_>>()
            == ["ana@example.test", "cy@example.test"]
    })?;
    assert_eq!(
        chrome(ui, "document.activeElement.id")?,
        "popover",
        "removed inbox footer falls back to popover"
    );
    assert_eq!(
        text(ui, ".mail-tab[aria-selected=true] .mail-tab-label"),
        "All"
    );
    assert!(visible(
        ui,
        ".mail-inbox[data-account=\"ana@example.test\"]"
    ));
    assert!(visible(ui, ".mail-inbox[data-account=\"cy@example.test\"]"));
    let before = ui.snapshot()?.visits.len();
    chrome(ui, "window.ipc.postMessage(JSON.stringify({t:'intent',kind:'open-inbox',source:'gmail',account:'bo@example.test'})), true")?;
    pump(200);
    assert_eq!(
        ui.snapshot()?.visits.len(),
        before,
        "departed address cannot open a reused account slot"
    );
    click_chrome(ui, ".mail-inbox[data-account=\"cy@example.test\"]")?;
    wait("inbox action uses the retained account's slot", || {
        ui.snapshot().ok().is_some_and(|s| {
            s.current
                .and_then(|id| s.visits.iter().find(|v| v.id == id))
                .is_some_and(|v| v.url.path() == "/mail/u/2/")
        })
    })?;
    println!("PASS mail discovery and focus: new accounts and gaps work, focus follows identities, inbox actions resolve addresses.");

    fixture.set_slow(true);
    let hits = fixture.feed_hits();
    ui.mail.check_soon();
    wait("a slow check is in flight", || fixture.feed_hits() > hits)?;
    ui.open(&[fixture.url("/signout")])?;
    wait(
        "a sign-out during a check gets its own check, which hides mail",
        || {
            ui.mail.mail().accounts.is_empty()
                && toast_text(ui).as_deref() == Some("Signed out of Gmail as ana@example.test.")
        },
    )?;
    fixture.set_slow(false);
    assert!(!visible(ui, "#mail-pin"), "last sign-out hides the pin");
    assert!(
        !mentions(data, &[SENDER, SNIPPET])?,
        "no feed text anywhere under the data folder"
    );
    println!("PASS mail sign-out: pin hides, toast names addresses, no feed text is stored under the data folder.");

    fixture.set(Mode::Garbage);
    ui.open(&[fixture.url("/signin")])?;
    ui.mail.check_soon();
    wait("failed check without accounts", || {
        ui.mail.mail().trouble.is_some()
    })?;
    assert!(
        !visible(ui, "#mail-pin"),
        "failure without accounts stays hidden"
    );
    fixture.set(Mode::Slow);
    let hits = fixture.feed_hits();
    ui.mail.check_soon();
    wait("watch has an in-flight request", || {
        fixture.feed_hits() > hits
    })?;
    let mail_before = ui.mail.mail();
    ui.window.close();
    ui.mail.check_soon();
    pump(1800);
    assert_eq!(
        ui.mail.mail(),
        mail_before,
        "destroyed window ignores late answers"
    );
    assert_eq!(
        fixture.feed_hits(),
        hits + 1,
        "destroyed window stops the walk and future checks"
    );
    println!(
        "PASS mail stop: window destruction cancels an in-flight walk and ignores late answers."
    );
    Ok(())
}

fn mentions(path: &std::path::Path, needles: &[&str]) -> Result<bool> {
    for entry in std::fs::read_dir(path)? {
        let path = entry?.path();
        if path.is_dir() {
            if mentions(&path, needles)? {
                return Ok(true);
            }
        } else if let Ok(bytes) = std::fs::read(&path) {
            if needles.iter().any(|needle| {
                bytes
                    .windows(needle.len())
                    .any(|part| part == needle.as_bytes())
            }) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn synthetic_source_scenario() -> Result<()> {
    use canopy::mail::{
        Account, LogoPolicy, MailSource, Message, MessageId, SignedOut, SourceId, SourceSnapshot,
    };

    type ChangedCallback = Box<dyn Fn(Vec<SignedOut>)>;

    struct SyntheticSource {
        id: SourceId,
        snapshot: SourceSnapshot,
        changed: RefCell<Option<ChangedCallback>>,
    }

    impl MailSource for SyntheticSource {
        fn id(&self) -> &SourceId {
            &self.id
        }

        fn label(&self) -> &str {
            &self.snapshot.label
        }

        fn snapshot(&self) -> SourceSnapshot {
            self.snapshot.clone()
        }

        fn connect_changed(&self, callback: Box<dyn Fn(Vec<SignedOut>)>) {
            *self.changed.borrow_mut() = Some(callback);
        }

        fn check_soon(&self) {}
        fn mark_read(&self, _address: &str, _id: &str) {}
        fn stop(&self) {}
    }

    let data = tempfile::tempdir()?;
    std::fs::write(
        data.path().join("mail-settings"),
        br#"{"version":1,"gmail":"on","gmailSeen":true}"#,
    )?;
    let fixture = Fixture::serve()?;
    fixture.set(Mode::Logos);
    std::env::set_var("CANOPY_GMAIL_ORIGIN", &fixture.origin);

    let ui = Ui::new(data.path())?;
    ui.mail.set_gap(Duration::ZERO);
    ui.window.show_all();
    ready(&ui)?;
    ui.open(&[fixture.url("/signin")])?;
    wait("gmail accounts ready for multi-source check", || {
        visible(&ui, "#mail-pin") && ui.mail.mail().accounts.len() == 2
    })?;

    let imap_id = SourceId::new("imap");
    let synthetic = Rc::new(SyntheticSource {
        id: imap_id.clone(),
        snapshot: SourceSnapshot {
            source: imap_id.clone(),
            label: "IMAP".to_owned(),
            accounts: vec![Account {
                source: imap_id,
                source_label: "IMAP".to_owned(),
                address: "ana@example.test".to_owned(),
                unread: 1,
                messages: vec![Message {
                    id: MessageId::new("imap-1"),
                    from: "Pat Sender".to_owned(),
                    from_address: Some("pat@private-corp.test".to_owned()),
                    subject: "Read-only mail".to_owned(),
                    snippet: "No web link".to_owned(),
                    issued: Some(today_at_noon(45).to_unix() * 1000),
                    link: None,
                    can_mark_read: false,
                    unmarked: None,
                    unmarked_detail: None,
                }],
                inbox: None,
                logo_policy: LogoPolicy::MonogramOnly,
                can_mark_read: false,
            }],
            read_at: today_at_noon(45).to_unix() * 1000,
            trouble: None,
            trouble_detail: None,
            locked: false,
        },
        changed: RefCell::default(),
    });
    ui.mail.add_source(synthetic);
    wait("synthetic source merges into chrome frame", || {
        mail(&ui)["accounts"].as_array().map(Vec::len) == Some(3)
    })?;
    assert!(
        mail(&ui)["pin"]["name"]
            .as_str()
            .unwrap()
            .contains("3 mail accounts"),
        "multi-source pin uses neutral wording"
    );

    click_chrome(&ui, "#mail-pin")?;
    wait("synthetic row renders in merged mail popover", || {
        visible(&ui, ".mail-row[data-source='imap'][data-id='imap-1']")
    })?;
    pump(400);

    assert!(visible(&ui, ".mail-tab[data-key='gmail:ana@example.test']"));
    assert!(visible(&ui, ".mail-tab[data-key='imap:ana@example.test']"));
    assert_eq!(
        text(
            &ui,
            ".mail-tab[data-key='gmail:ana@example.test'] .mail-tab-label"
        ),
        "ana@example.test (Gmail)"
    );
    assert_eq!(
        text(
            &ui,
            ".mail-tab[data-key='imap:ana@example.test'] .mail-tab-label"
        ),
        "ana@example.test (IMAP)"
    );
    assert_eq!(
        chrome(
            &ui,
            "document.querySelector(\".mail-row[data-source='imap'][data-id='imap-1']\").tagName"
        )?,
        "DIV",
        "no-link row renders as a non-clickable element"
    );
    assert!(visible(
        &ui,
        ".mail-row[data-source='imap'][data-id='imap-1'] .mail-tile:not(.has-icon) b"
    ));
    assert!(!visible(
        &ui,
        ".mail-row[data-source='imap'][data-id='imap-1'] .mail-tile img"
    ));
    assert!(!visible(&ui, ".mail-mark[data-source='imap']"));
    assert!(
        !fixture
            .seen
            .lock()
            .unwrap()
            .logos
            .iter()
            .any(|(site, _)| site.contains("private-corp.test")),
        "MonogramOnly source never queries faviconV2"
    );

    let visits_before = ui.snapshot()?.visits.len();
    click_chrome(&ui, ".mail-row[data-source='imap'][data-id='imap-1']")?;
    pump(200);
    assert_eq!(
        ui.snapshot()?.visits.len(),
        visits_before,
        "clicking a no-link row dispatches no navigation"
    );
    assert_eq!(chrome(&ui, "canopy.state().popover")?, "mail");

    click_chrome(&ui, ".mail-tab[data-key='imap:ana@example.test']")?;
    wait(
        "synthetic tab isolates its account and omits inbox footer",
        || {
            visible(&ui, ".mail-row[data-source='imap'][data-id='imap-1']")
                && !visible(&ui, ".mail-row[data-source='gmail']")
                && !visible(&ui, ".mail-inbox")
        },
    )?;

    ui.window.close();
    println!("PASS mail synthetic source: merged tabs, monogram tile, zero faviconV2 leak, hidden mark-read, inert no-link click, and omitted inbox footer.");
    Ok(())
}

const DEMO_MAIL_HELPER: &str = r#"#!/usr/bin/env python3
import json, os, sys, time

verb = sys.argv[1]
req = json.load(sys.stdin)
cfg_path = os.path.join(os.path.dirname(os.path.abspath(__file__)), "demo-config.json")
with open(cfg_path, "r", encoding="utf-8") as f:
    cfg = json.load(f)

mode = cfg.get("mode", "normal")
state = req.get("state")

if verb == "unlock":
    if cfg.get("unlock") == "cancel":
        print(json.dumps({"cancelled": True}))
    else:
        print(json.dumps({"state": "tok-1"}))
    sys.exit(0)

if mode == "slow":
    time.sleep(5)
    print(json.dumps({"accounts": []}))
    sys.exit(0)

if mode == "oversized":
    sys.stdout.write(" " * (600 * 1024))
    sys.stdout.flush()
    sys.exit(0)

if mode == "invalid_utf8":
    sys.stdout.buffer.write(b"\xff\xfe\xfa")
    sys.stdout.buffer.flush()
    sys.exit(0)

if cfg.get("require_unlock") and state != "tok-1":
    print(json.dumps({"locked": True, "provider": "Demo"}))
    sys.exit(0)

if verb == "mark_read":
    mid = req.get("id")
    if mid == "m2":
        print(json.dumps({"error": "offline"}))
    else:
        read = set(cfg.get("read", []))
        read.add(mid)
        cfg["read"] = sorted(read)
        with open(cfg_path, "w", encoding="utf-8") as f:
            json.dump(cfg, f)
        print(json.dumps({}))
    sys.exit(0)

now_ms = int(cfg.get("now_ms", 1794906753000))
if mode == "readonly":
    print(json.dumps({
        "provider": "Demo",
        "capabilities": {"markRead": False},
        "accounts": [{
            "address": "demo@fastmail.test",
            "unread": 1,
            "inbox": None,
            "messages": [{
                "id": "ro-1",
                "from": "Read Only",
                "fromAddress": "ro@helper-only.test",
                "subject": "No mark or link",
                "snippet": "Read only body",
                "issued": now_ms,
                "link": None,
            }],
        }],
    }))
    sys.exit(0)

if mode == "malicious":
    print(json.dumps({
        "provider": "Demo",
        "capabilities": {"markRead": False},
        "accounts": [{
            "address": "demo@fastmail.test",
            "unread": 1,
            "inbox": "file:///etc/passwd",
            "messages": [{
                "id": "bad-1",
                "from": "Mallory",
                "fromAddress": "mallory@helper-only.test",
                "subject": "Bad URL",
                "snippet": "Should not navigate",
                "issued": now_ms,
                "link": "javascript:alert(1)",
            }],
        }],
    }))
    sys.exit(0)

read = set(cfg.get("read", []))
messages = []
for mid, subj, offset in [("m1", "First helper mail", 2000), ("m2", "Second helper mail", 1000)]:
    if mid not in read:
        messages.append({
            "id": mid,
            "from": "Demo Sender",
            "fromAddress": "boss@helper-only.test",
            "subject": subj,
            "snippet": "Helper preview",
            "issued": now_ms + offset,
            "link": f"https://demo.example/mail/{mid}",
        })

print(json.dumps({
    "provider": "Demo",
    "capabilities": {"markRead": True},
    "accounts": [{
        "address": "demo@fastmail.test",
        "unread": len(messages),
        "inbox": "https://demo.example/inbox",
        "messages": messages,
    }],
}))
"#;

fn mail_helper_scenario() -> Result<()> {
    use std::os::unix::fs::PermissionsExt;

    let bin_dir = tempfile::tempdir()?;
    let helper_path = bin_dir.path().join("canopy-mail-demo");
    let cfg_path = bin_dir.path().join("demo-config.json");
    std::fs::write(&helper_path, DEMO_MAIL_HELPER)?;
    std::fs::set_permissions(&helper_path, std::fs::Permissions::from_mode(0o700))?;

    let now_ms = today_at_noon(50).to_unix() * 1000;
    let write_cfg = |value: serde_json::Value| -> Result<()> {
        std::fs::write(&cfg_path, value.to_string())?;
        Ok(())
    };
    write_cfg(serde_json::json!({
        "mode": "normal",
        "require_unlock": true,
        "unlock": "cancel",
        "read": [],
        "now_ms": now_ms,
    }))?;

    let prev_path = std::env::var_os("PATH");
    let mut new_path = std::ffi::OsString::from(bin_dir.path().as_os_str());
    if let Some(prev) = &prev_path {
        new_path.push(":");
        new_path.push(prev);
    }
    std::env::set_var("PATH", &new_path);

    let result = (|| -> Result<()> {
        let data = tempfile::tempdir()?;
        std::fs::write(
            data.path().join("mail-settings"),
            br#"{"version":1,"gmail":"on","gmailSeen":true}"#,
        )?;
        let fixture = Fixture::serve()?;
        fixture.set(Mode::Logos);
        std::env::set_var("CANOPY_GMAIL_ORIGIN", &fixture.origin);

        let ui = Ui::new(data.path())?;
        ui.mail.set_gap(Duration::ZERO);
        ui.window.show_all();
        ready(&ui)?;
        ui.open(&[fixture.url("/signin")])?;
        wait("gmail fixture ready before helper enable", || {
            visible(&ui, "#mail-pin") && ui.mail.mail().accounts.len() == 2
        })?;

        click_chrome(&ui, "#settings-button")?;
        wait("settings menu opens", || visible(&ui, "#menu-mail"))?;
        click_chrome(&ui, "#menu-mail")?;
        wait("discovered demo helper appears in Settings -> Mail", || {
            visible(&ui, "#mail-helper-demo")
        })?;
        assert_eq!(
            chrome(
                &ui,
                "document.querySelector('#mail-helper-demo').getAttribute('aria-pressed')"
            )?,
            "false"
        );
        click_chrome(&ui, "#mail-helper-demo")?;
        wait("demo helper toggles on and reports locked", || {
            mail(&ui)["locked"].as_array().is_some_and(|l| {
                l.iter()
                    .any(|s| s["source"] == "helper:demo" && s["label"] == "Demo")
            })
        })?;
        key("Escape")?;
        wait("mail settings returns to settings menu", || {
            visible(&ui, "#menu-mail")
        })?;
        key("Escape")?;
        wait("settings popover closes", || {
            chrome(&ui, "canopy.state().popover").is_ok_and(|p| p.is_null())
        })?;

        click_chrome(&ui, "#mail-pin")?;
        wait("Unlock Demo button renders in mail popup", || {
            visible(&ui, ".mail-unlock[data-source='helper:demo']")
        })?;
        assert_eq!(
            text(&ui, ".mail-unlock[data-source='helper:demo']"),
            "Unlock Demo"
        );
        click_chrome(&ui, ".mail-unlock[data-source='helper:demo']")?;
        pump(350);
        assert!(
            visible(&ui, ".mail-unlock[data-source='helper:demo']"),
            "cancelled unlock keeps helper locked"
        );
        assert!(
            !visible(&ui, ".mail-notice"),
            "cancelled unlock shows no error notice"
        );

        write_cfg(serde_json::json!({
            "mode": "normal",
            "require_unlock": true,
            "unlock": "ok",
            "read": [],
            "now_ms": now_ms,
        }))?;
        click_chrome(&ui, ".mail-unlock[data-source='helper:demo']")?;
        wait(
            "unlocked helper loads unread rows into merged timeline",
            || {
                visible(&ui, ".mail-row[data-source='helper:demo'][data-id='m1']")
                    && visible(&ui, ".mail-row[data-source='helper:demo'][data-id='m2']")
                    && !visible(&ui, ".mail-unlock[data-source='helper:demo']")
            },
        )?;
        assert!(
            !mentions(data.path(), &["tok-1"])?,
            "unlock state must never be written to data_dir"
        );
        assert!(
            !fixture
                .seen
                .lock()
                .unwrap()
                .logos
                .iter()
                .any(|(site, _)| site.contains("helper-only.test")),
            "helper sender domains must never hit faviconV2"
        );

        click_chrome(&ui, ".mail-mark[data-source='helper:demo'][data-id='m1']")?;
        wait("helper mark_read removes m1", || {
            !visible(&ui, ".mail-row[data-source='helper:demo'][data-id='m1']")
                && visible(&ui, ".mail-row[data-source='helper:demo'][data-id='m2']")
        })?;
        // Wait past X11's double-click window since m2 shifts into m1's coordinates.
        pump(500);
        click_chrome(&ui, ".mail-mark[data-source='helper:demo'][data-id='m2']")?;
        wait(
            "failed helper mark_read rolls back m2 with error note",
            || {
                visible(&ui, ".mail-row[data-source='helper:demo'][data-id='m2']")
                    && visible(
                        &ui,
                        ".mail-row[data-source='helper:demo'][data-id='m2'] .mail-unmarked",
                    )
            },
        )?;
        assert!(text(
            &ui,
            ".mail-row[data-source='helper:demo'][data-id='m2'] .mail-unmarked"
        )
        .contains("offline"));

        write_cfg(serde_json::json!({
            "mode": "readonly",
            "require_unlock": true,
            "unlock": "ok",
            "read": [],
            "now_ms": now_ms,
        }))?;
        ui.mail.check_soon();
        wait(
            "read-only helper renders static row without mark button",
            || visible(&ui, ".mail-row[data-source='helper:demo'][data-id='ro-1']"),
        )?;
        assert_eq!(
            chrome(
                &ui,
                "document.querySelector(\".mail-row[data-source='helper:demo'][data-id='ro-1']\").tagName"
            )?,
            "DIV"
        );
        assert_eq!(
            chrome(
                &ui,
                "document.querySelector(\".mail-row[data-source='helper:demo'][data-id='ro-1']\").getAttribute('role')"
            )?,
            "listitem"
        );
        assert!(!visible(&ui, ".mail-mark[data-source='helper:demo']"));

        write_cfg(serde_json::json!({
            "mode": "malicious",
            "require_unlock": true,
            "unlock": "ok",
            "read": [],
            "now_ms": now_ms,
        }))?;
        ui.mail.check_soon();
        wait(
            "malicious javascript: link is dropped to static row",
            || visible(&ui, ".mail-row[data-source='helper:demo'][data-id='bad-1']"),
        )?;
        assert_eq!(
            chrome(
                &ui,
                "document.querySelector(\".mail-row[data-source='helper:demo'][data-id='bad-1']\").tagName"
            )?,
            "DIV"
        );

        write_cfg(serde_json::json!({
            "mode": "oversized",
            "require_unlock": true,
            "unlock": "ok",
            "read": [],
            "now_ms": now_ms,
        }))?;
        ui.mail.check_soon();
        wait("oversized helper output surfaces unreadable notice", || {
            visible(&ui, ".mail-notice") && text(&ui, ".mail-notice").contains("cannot read it")
        })?;

        write_cfg(serde_json::json!({
            "mode": "invalid_utf8",
            "require_unlock": true,
            "unlock": "ok",
            "read": [],
            "now_ms": now_ms,
        }))?;
        ui.mail.check_soon();
        wait(
            "invalid UTF-8 helper output surfaces unreadable notice",
            || visible(&ui, ".mail-notice") && text(&ui, ".mail-notice").contains("cannot read it"),
        )?;

        ui.mail.set_helper_timeouts(
            Duration::from_millis(350),
            Duration::from_millis(350),
            Duration::from_millis(350),
        );
        write_cfg(serde_json::json!({
            "mode": "slow",
            "require_unlock": true,
            "unlock": "ok",
            "read": [],
            "now_ms": now_ms,
        }))?;
        ui.mail.check_soon();
        wait("slow helper times out with clear notice", || {
            visible(&ui, ".mail-notice") && text(&ui, ".mail-notice").contains("took too long")
        })?;

        key("Escape")?;
        wait("mail popover closes before reopening settings", || {
            chrome(&ui, "canopy.state().popover").is_ok_and(|p| p.is_null())
        })?;
        click_chrome(&ui, "#settings-button")?;
        wait("settings menu reopens for live disable", || {
            visible(&ui, "#menu-mail")
        })?;
        click_chrome(&ui, "#menu-mail")?;
        wait("demo helper row ready to disable", || {
            visible(&ui, "#mail-helper-demo")
        })?;
        click_chrome(&ui, "#mail-helper-demo")?;
        wait("disabling helper removes its accounts immediately", || {
            !ui.mail
                .mail()
                .accounts
                .iter()
                .any(|a| a.source.as_str() == "helper:demo")
                && !ui
                    .mail
                    .mail()
                    .locked_sources
                    .iter()
                    .any(|s| s.source.as_str() == "helper:demo")
        })?;

        ui.window.close();
        println!("PASS mail helper: discovery, live toggle, cancelled and successful unlock with zero secret on disk, merged timeline with zero faviconV2 leak, mark_read success and error rollback, read-only degradation, malicious/oversized/UTF-8 safety, and timeout + live disable.");
        Ok(())
    })();

    match prev_path {
        Some(prev) => std::env::set_var("PATH", prev),
        None => std::env::remove_var("PATH"),
    }
    result
}

struct MockJmapServerState {
    seen_ids: HashSet<String>,
    marked_ids: Vec<String>,
}

struct MockImapServerState {
    seen_uids: HashSet<String>,
    marked_uids: Vec<String>,
    implicit_seen: usize,
}

fn spawn_mock_jmap(received_at: String) -> Result<(u16, Arc<Mutex<MockJmapServerState>>)> {
    use std::io::Read;

    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let state = Arc::new(Mutex::new(MockJmapServerState {
        seen_ids: HashSet::new(),
        marked_ids: Vec::new(),
    }));
    let shared = state.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state = shared.clone();
            let received_at = received_at.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(stream);
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).is_err() || req_line.is_empty() {
                    return;
                }
                let mut parts = req_line.split_whitespace();
                let method = parts.next().unwrap_or("");
                let path = parts.next().unwrap_or("");
                let mut auth = String::new();
                let mut content_len = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).is_err() || line.trim().is_empty() {
                        break;
                    }
                    if let Some((k, v)) = line.split_once(':') {
                        if k.eq_ignore_ascii_case("authorization") {
                            auth = v.trim().to_owned();
                        } else if k.eq_ignore_ascii_case("content-length") {
                            content_len = v.trim().parse().unwrap_or(0);
                        }
                    }
                }
                let mut body = vec![0u8; content_len];
                if content_len > 0 && reader.read_exact(&mut body).is_err() {
                    return;
                }
                let mut stream = reader.into_inner();
                let send = |stream: &mut std::net::TcpStream, status: &str, payload: &str| {
                    let _ = write!(
                        stream,
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                };
                if auth != "Bearer jmap-live-token" {
                    send(
                        &mut stream,
                        "401 Unauthorized",
                        r#"{"error":"unauthorized"}"#,
                    );
                    return;
                }
                if method == "GET" && path == "/jmap/session" {
                    let session = serde_json::json!({
                        "username": "jmap@fastmail.example",
                        "apiUrl": format!("http://127.0.0.1:{port}/jmap/api"),
                        "primaryAccounts": {"urn:ietf:params:jmap:mail": "acc-1"},
                        "accounts": {"acc-1": {"name": "jmap@fastmail.example"}},
                    });
                    send(&mut stream, "200 OK", &session.to_string());
                    return;
                }
                if method == "POST" && path == "/jmap/api" {
                    let req: serde_json::Value =
                        serde_json::from_slice(&body).unwrap_or_else(|_| serde_json::json!({}));
                    let mut responses = Vec::new();
                    let mut last_ids: Vec<String> = Vec::new();
                    for call in req["methodCalls"].as_array().into_iter().flatten() {
                        let name = call[0].as_str().unwrap_or("");
                        let args = &call[1];
                        let call_id = call[2].as_str().unwrap_or("c");
                        match name {
                            "Mailbox/get" => {
                                responses.push(serde_json::json!([
                                    "Mailbox/get",
                                    {
                                        "accountId": "acc-1",
                                        "list": [{"id": "mb-inbox", "name": "Inbox", "role": "inbox"}],
                                    },
                                    call_id,
                                ]));
                            }
                            "Email/query" => {
                                let guard = state.lock().unwrap();
                                last_ids = if guard.seen_ids.contains("jmap-1") {
                                    Vec::new()
                                } else {
                                    vec!["jmap-1".to_owned()]
                                };
                                responses.push(serde_json::json!([
                                    "Email/query",
                                    {
                                        "accountId": "acc-1",
                                        "ids": last_ids,
                                        "total": last_ids.len(),
                                    },
                                    call_id,
                                ]));
                            }
                            "Email/get" => {
                                let items = if last_ids.iter().any(|id| id == "jmap-1") {
                                    vec![serde_json::json!({
                                        "id": "jmap-1",
                                        "threadId": "thr-j1",
                                        "from": [{"name": "JMAP Sender", "email": "sender@jmap-only.test"}],
                                        "subject": "JMAP hello",
                                        "preview": "Fresh via JMAP",
                                        "receivedAt": received_at,
                                    })]
                                } else {
                                    Vec::new()
                                };
                                responses.push(serde_json::json!([
                                    "Email/get",
                                    {"accountId": "acc-1", "list": items},
                                    call_id,
                                ]));
                            }
                            "Email/set" => {
                                let mut updated = serde_json::Map::new();
                                let mut guard = state.lock().unwrap();
                                if let Some(map) = args["update"].as_object() {
                                    for (id, patch) in map {
                                        if patch["keywords/$seen"] == true {
                                            guard.seen_ids.insert(id.clone());
                                            guard.marked_ids.push(id.clone());
                                            updated.insert(id.clone(), serde_json::Value::Null);
                                        }
                                    }
                                }
                                responses.push(serde_json::json!([
                                    "Email/set",
                                    {"accountId": "acc-1", "updated": updated, "notUpdated": {}},
                                    call_id,
                                ]));
                            }
                            _ => {}
                        }
                    }
                    let reply = serde_json::json!({"methodResponses": responses});
                    send(&mut stream, "200 OK", &reply.to_string());
                    return;
                }
                send(&mut stream, "404 Not Found", r#"{"error":"not found"}"#);
            });
        }
    });
    Ok((port, state))
}

fn spawn_mock_imap(rfc2822_date: String) -> Result<(u16, Arc<Mutex<MockImapServerState>>)> {
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let port = listener.local_addr()?.port();
    let state = Arc::new(Mutex::new(MockImapServerState {
        seen_uids: HashSet::new(),
        marked_uids: Vec::new(),
        implicit_seen: 0,
    }));
    let shared = state.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let state = shared.clone();
            let rfc2822_date = rfc2822_date.clone();
            thread::spawn(move || {
                let mut writer = match stream.try_clone() {
                    Ok(s) => s,
                    Err(_) => return,
                };
                let mut reader = BufReader::new(stream);
                if writer.write_all(b"* OK Mock IMAP ready\r\n").is_err() {
                    return;
                }
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    let trimmed = line.trim().to_owned();
                    line.clear();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let mut parts = trimmed.splitn(3, ' ');
                    let tag = parts.next().unwrap_or("");
                    let cmd = parts.next().unwrap_or("").to_ascii_uppercase();
                    let rest = parts.next().unwrap_or("");
                    match cmd.as_str() {
                        "CAPABILITY" => {
                            let _ = write!(
                                writer,
                                "* CAPABILITY IMAP4rev1\r\n{tag} OK CAPABILITY completed\r\n"
                            );
                        }
                        "LOGIN" => {
                            let mut creds = rest.splitn(2, ' ');
                            let user = creds.next().unwrap_or("").trim_matches('"');
                            let pass = creds.next().unwrap_or("").trim_matches('"');
                            if user == "sam@imap.example" && pass == "imap-live-pass" {
                                let _ = write!(writer, "{tag} OK LOGIN completed\r\n");
                            } else {
                                let _ = write!(writer, "{tag} NO Invalid credentials\r\n");
                            }
                        }
                        "EXAMINE" => {
                            let _ = write!(
                                writer,
                                "* 1 EXISTS\r\n{tag} OK [READ-ONLY] EXAMINE completed\r\n"
                            );
                        }
                        "SELECT" => {
                            let _ = write!(
                                writer,
                                "* 1 EXISTS\r\n{tag} OK [READ-WRITE] SELECT completed\r\n"
                            );
                        }
                        "UID" => {
                            let mut sub = rest.splitn(2, ' ');
                            let subcmd = sub.next().unwrap_or("").to_ascii_uppercase();
                            let subrest = sub.next().unwrap_or("");
                            match subcmd.as_str() {
                                "SEARCH" => {
                                    let guard = state.lock().unwrap();
                                    let ids = if guard.seen_uids.contains("42") {
                                        ""
                                    } else {
                                        "42"
                                    };
                                    let _ = write!(
                                        writer,
                                        "* SEARCH {ids}\r\n{tag} OK UID SEARCH completed\r\n"
                                    );
                                }
                                "FETCH" => {
                                    let upper = subrest.to_ascii_uppercase();
                                    if upper.contains("BODY[") && !upper.contains("BODY.PEEK[") {
                                        state.lock().unwrap().implicit_seen += 1;
                                    }
                                    let headers = format!(
                                        "From: =?UTF-8?B?Q2xhcmEgS8O2aGxlcg==?= <clara@imap-only.test>\r\nSubject: =?UTF-8?Q?Caf=C3=A9_via_IMAP?=\r\nDate: {rfc2822_date}\r\nContent-Type: multipart/alternative; boundary=\"b\"\r\n\r\n"
                                    );
                                    let part_mime = "Content-Type: text/plain; charset=\"UTF-8\"\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n";
                                    let body = "Hello=20from=20IMAP";
                                    let _ = write!(
                                        writer,
                                        "* 1 FETCH (UID 42 BODY[HEADER.FIELDS (FROM SUBJECT DATE CONTENT-TYPE CONTENT-TRANSFER-ENCODING)] {{{}}}\r\n{headers} BODY[1.MIME] {{{}}}\r\n{part_mime} BODY[1]<0> {{{}}}\r\n{body})\r\n{tag} OK UID FETCH completed\r\n",
                                        headers.len(),
                                        part_mime.len(),
                                        body.len()
                                    );
                                }
                                "STORE" => {
                                    let uid = subrest.split_whitespace().next().unwrap_or("");
                                    let mut guard = state.lock().unwrap();
                                    guard.seen_uids.insert(uid.to_owned());
                                    guard.marked_uids.push(uid.to_owned());
                                    let _ = write!(writer, "{tag} OK UID STORE completed\r\n");
                                }
                                _ => {
                                    let _ = write!(writer, "{tag} BAD Unsupported UID\r\n");
                                }
                            }
                        }
                        "LOGOUT" => {
                            let _ =
                                write!(writer, "* BYE closing\r\n{tag} OK LOGOUT completed\r\n");
                            break;
                        }
                        _ => {
                            let _ = write!(writer, "{tag} BAD Unsupported\r\n");
                        }
                    }
                    let _ = writer.flush();
                }
            });
        }
    });
    Ok((port, state))
}

fn reference_mail_helpers_scenario() -> Result<()> {
    use std::os::unix::fs::{symlink, PermissionsExt};

    let now = today_at_noon(55);
    let iso_now = now
        .format_iso8601()
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "2026-11-15T12:55:00Z".to_owned());
    let rfc2822_now = now
        .format("%a, %d %b %Y %H:%M:%S %z")
        .map(|s| s.to_string())
        .unwrap_or_else(|_| "Sun, 15 Nov 2026 12:55:00 +0000".to_owned());

    let (jmap_port, jmap_state) = spawn_mock_jmap(iso_now)?;
    let (imap_port, imap_state) = spawn_mock_imap(rfc2822_now)?;

    let bin_dir = tempfile::tempdir()?;
    let cfg_dir = tempfile::tempdir()?;
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    symlink(
        manifest_dir.join("helpers/canopy-mail-jmap"),
        bin_dir.path().join("canopy-mail-jmap"),
    )?;
    symlink(
        manifest_dir.join("helpers/canopy-mail-imap"),
        bin_dir.path().join("canopy-mail-imap"),
    )?;
    let zenity_path = bin_dir.path().join("zenity");
    std::fs::write(
        &zenity_path,
        "#!/bin/sh\ncase \"$*\" in\n  *Fastmail*) printf 'jmap-live-token\\n' ;;\n  *) printf 'imap-live-pass\\n' ;;\nesac\n",
    )?;
    std::fs::set_permissions(&zenity_path, std::fs::Permissions::from_mode(0o700))?;

    let jmap_cfg = cfg_dir.path().join("mail-jmap.json");
    std::fs::write(
        &jmap_cfg,
        serde_json::json!({
            "session_url": format!("http://127.0.0.1:{jmap_port}/jmap/session"),
            "provider": "Fastmail",
            "inbox_url": "https://mail.jmap-only.test/inbox",
        })
        .to_string(),
    )?;
    let imap_cfg = cfg_dir.path().join("mail-imap.json");
    std::fs::write(
        &imap_cfg,
        serde_json::json!({
            "host": "127.0.0.1",
            "port": imap_port,
            "security": "plain",
            "username": "sam@imap.example",
            "provider": "Proton",
        })
        .to_string(),
    )?;

    let prev_path = std::env::var_os("PATH");
    let prev_jmap = std::env::var_os("CANOPY_MAIL_JMAP_CONFIG");
    let prev_imap = std::env::var_os("CANOPY_MAIL_IMAP_CONFIG");
    let prev_desktop = std::env::var_os("XDG_CURRENT_DESKTOP");

    let mut new_path = std::ffi::OsString::from(bin_dir.path().as_os_str());
    if let Some(prev) = &prev_path {
        new_path.push(":");
        new_path.push(prev);
    }
    std::env::set_var("PATH", &new_path);
    std::env::set_var("CANOPY_MAIL_JMAP_CONFIG", &jmap_cfg);
    std::env::set_var("CANOPY_MAIL_IMAP_CONFIG", &imap_cfg);
    std::env::set_var("XDG_CURRENT_DESKTOP", "GNOME");

    let result = (|| -> Result<()> {
        let data = tempfile::tempdir()?;
        std::fs::write(
            data.path().join("mail-settings"),
            br#"{"version":1,"gmail":"on","gmailSeen":true}"#,
        )?;
        let fixture = Fixture::serve()?;
        fixture.set(Mode::Logos);
        std::env::set_var("CANOPY_GMAIL_ORIGIN", &fixture.origin);

        let ui = Ui::new(data.path())?;
        ui.mail.set_gap(Duration::ZERO);
        ui.window.show_all();
        ready(&ui)?;
        ui.open(&[fixture.url("/signin")])?;
        wait("gmail fixture ready before reference helpers", || {
            visible(&ui, "#mail-pin") && ui.mail.mail().accounts.len() == 2
        })?;

        click_chrome(&ui, "#settings-button")?;
        wait("settings menu opens", || visible(&ui, "#menu-mail"))?;
        click_chrome(&ui, "#menu-mail")?;
        wait("reference jmap and imap helpers discovered", || {
            visible(&ui, "#mail-helper-jmap") && visible(&ui, "#mail-helper-imap")
        })?;
        click_chrome(&ui, "#mail-helper-jmap")?;
        pump(350);
        click_chrome(&ui, "#mail-helper-imap")?;
        wait("both reference helpers report locked", || {
            let locked = mail(&ui)["locked"].as_array().cloned().unwrap_or_default();
            locked
                .iter()
                .any(|s| s["source"] == "helper:jmap" && s["label"] == "Fastmail")
                && locked
                    .iter()
                    .any(|s| s["source"] == "helper:imap" && s["label"] == "Proton")
        })?;
        key("Escape")?;
        wait("mail settings returns to settings menu", || {
            visible(&ui, "#menu-mail")
        })?;
        key("Escape")?;
        wait("settings popover closes", || {
            chrome(&ui, "canopy.state().popover").is_ok_and(|p| p.is_null())
        })?;

        click_chrome(&ui, "#mail-pin")?;
        wait("unlock buttons render for Fastmail and Proton", || {
            visible(&ui, ".mail-unlock[data-source='helper:jmap']")
                && visible(&ui, ".mail-unlock[data-source='helper:imap']")
        })?;
        click_chrome(&ui, ".mail-unlock[data-source='helper:jmap']")?;
        wait("unlocked JMAP message appears", || {
            visible(
                &ui,
                ".mail-row[data-source='helper:jmap'][data-id='jmap-1']",
            )
        })?;
        click_chrome(&ui, ".mail-unlock[data-source='helper:imap']")?;
        wait("unlocked IMAP message appears", || {
            visible(&ui, ".mail-row[data-source='helper:imap'][data-id='42']")
        })?;
        assert!(
            text(
                &ui,
                ".mail-row[data-source='helper:imap'][data-id='42'] .mail-subject"
            )
            .contains("Café via IMAP"),
            "RFC 2047 UTF-8 subject decodes in live UI"
        );
        assert_eq!(
            ui.mail.mail().accounts.len(),
            4,
            "Gmail (2) + JMAP (1) + IMAP (1) merge into one mail state"
        );
        assert_eq!(
            imap_state.lock().unwrap().implicit_seen,
            0,
            "IMAP polling must use BODY.PEEK with zero implicit \\Seen writes"
        );
        assert!(
            !fixture.seen.lock().unwrap().logos.iter().any(|(site, _)| {
                site.contains("jmap-only.test") || site.contains("imap-only.test")
            }),
            "JMAP and IMAP sender domains must never contact faviconV2"
        );

        click_chrome(
            &ui,
            ".mail-mark[data-source='helper:jmap'][data-id='jmap-1']",
        )?;
        wait("JMAP mark_read removes row and updates mock server", || {
            !visible(
                &ui,
                ".mail-row[data-source='helper:jmap'][data-id='jmap-1']",
            ) && jmap_state
                .lock()
                .unwrap()
                .marked_ids
                .iter()
                .any(|id| id == "jmap-1")
        })?;
        pump(500);
        click_chrome(&ui, ".mail-mark[data-source='helper:imap'][data-id='42']")?;
        wait("IMAP mark_read removes row and updates mock server", || {
            !visible(&ui, ".mail-row[data-source='helper:imap'][data-id='42']")
                && imap_state
                    .lock()
                    .unwrap()
                    .marked_uids
                    .iter()
                    .any(|id| id == "42")
        })?;

        assert!(
            !mentions(data.path(), &["jmap-live-token", "imap-live-pass"])?,
            "helper secrets must never be written to data_dir"
        );
        assert!(
            !mentions(cfg_dir.path(), &["jmap-live-token", "imap-live-pass"])?,
            "helper secrets must never be written to config dir"
        );

        ui.window.close();
        println!("PASS mail reference helpers: real canopy-mail-jmap and canopy-mail-imap enable, unlock via zenity, merge with Gmail with zero faviconV2 leak and zero implicit \\Seen, mark_read cleanly, and write zero secrets to disk.");
        Ok(())
    })();

    let restore = |key: &str, prev: Option<std::ffi::OsString>| match prev {
        Some(v) => std::env::set_var(key, v),
        None => std::env::remove_var(key),
    };
    restore("PATH", prev_path);
    restore("CANOPY_MAIL_JMAP_CONFIG", prev_jmap);
    restore("CANOPY_MAIL_IMAP_CONFIG", prev_imap);
    restore("XDG_CURRENT_DESKTOP", prev_desktop);
    result
}

fn mail_tabs_shot(ui: &Ui, name: &str) -> Result<()> {
    if let Some(directory) = std::env::var_os("CANOPY_MAIL_TABS_SHOTS") {
        chrome(ui, "intent('theme', {mode:'dark'}), true")?;
        pump(450);
        let directory = std::path::PathBuf::from(directory);
        std::fs::create_dir_all(&directory)?;
        anyhow::ensure!(
            std::process::Command::new("import")
                .args(["-window", "root"])
                .arg(directory.join(format!("{name}-dark.png")))
                .status()?
                .success(),
            "mail tabs screenshot"
        );
    }
    Ok(())
}
