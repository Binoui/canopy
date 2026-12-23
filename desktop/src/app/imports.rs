use super::*;
use canopy::{
    browser::Browser,
    cookies::{Batch, Cookie, Inbox},
    import::{self, BrowserKind, DiscoveredProfile, Section},
};
use rustix::fs::inotify;
use std::{
    fs,
    io::Read,
    time::{Duration, Instant},
};

pub(super) fn run(
    target: &Profile,
    store: platform::Store,
    browser: BrowserKind,
    source: Option<PathBuf>,
) -> Result<()> {
    let path = match source {
        Some(path) => path,
        None => {
            import::discover_profiles()
                .into_iter()
                .find(|p| p.browser == browser)
                .with_context(|| {
                    format!("No {} profile found. Pass a profile path.", browser.label())
                })?
                .path
        }
    };
    println!("{}", import_profile(target, store, browser, &path)?);
    Ok(())
}

pub(super) fn notify(target: &Profile) -> Result<()> {
    let inbox = Inbox::new(target.directory());
    inbox.prepare()?;
    tempfile::NamedTempFile::new_in(inbox.directory())?
        .persist(inbox.directory().join("refresh"))?;
    Ok(())
}

fn import_profile(
    target: &Profile,
    store: platform::Store,
    browser: BrowserKind,
    path: &Path,
) -> Result<String> {
    let (source, name, pages, bookmarks, secrets) = if browser == BrowserKind::Firefox {
        let p = import::firefox_profile(path)?;
        (p.source, p.name, p.pages, p.bookmarks, None)
    } else {
        let p = import::chromium_profile(browser, path)?;
        (
            p.source,
            p.name,
            p.pages,
            p.bookmarks,
            Some((p.logins, p.cookies)),
        )
    };
    let added = Browser::open(&target.database())?.import_pages(&source, &pages, &bookmarks)?;
    let count_of = |count, noun| format!("{count} {noun}{}", if count == 1 { "" } else { "s" });
    let mut report = vec![format!(
        "Imported {} and {} from {} ({}).",
        count_of(pages.len(), "history page"),
        count_of(added, "new bookmark"),
        browser.label(),
        name
    )];
    let mut failed = false;
    let mut posted = false;
    if let Some((logins, cookies)) = secrets {
        let dir = target.directory();
        let passwords = save(logins, |items| {
            let vault = store
                .open(dir)
                .1
                .context("Could not open the Canopy vault.")?;
            Ok(vault.upsert_imported(&source, items)?)
        });
        let queued = save(cookies, |items| Inbox::new(dir).post(items));
        posted = matches!(queued, Ok((1.., _)));
        for (action, section, result) in [
            ("Imported", "password", passwords),
            ("Queued", "cookie", queued),
        ] {
            match result {
                Ok((count, skipped)) => {
                    report.push(format!("{action} {}{skipped}.", count_of(count, section)));
                }
                Err(error) => {
                    failed = true;
                    report.push(format!("Could not import {section}s. {error}"));
                }
            }
        }
    }
    if !posted && let Err(error) = notify(target) {
        failed = true;
        report.push(format!("Restart Canopy to refresh this profile. {error}"));
    }
    let summary = report.join(" ");
    ensure!(!failed, "{summary}");
    Ok(summary)
}

fn save<T>(
    section: Section<T>,
    write: impl FnOnce(&[T]) -> Result<usize>,
) -> Result<(usize, String)> {
    let read = section?;
    let count = if read.items.is_empty() {
        0
    } else {
        write(&read.items)?
    };
    let mut skipped = String::new();
    for (reason, count) in read.skipped {
        skipped.push_str(&format!(", skipped {count} {}", reason.label()));
    }
    Ok((count, skipped))
}

pub(super) enum Status {
    Idle,
    Running,
    Finished(Result<String>),
}

pub(super) struct Imports {
    store: platform::Store,
    pub status: Status,
    pub ready: bool,
    pub delivery_error: Option<String>,
    watcher: Option<gpui::Task<()>>,
    pending: Option<(u32, async_channel::Sender<bool>)>,
}

impl Imports {
    pub fn new(store: platform::Store) -> Self {
        Self {
            store,
            status: Status::Idle,
            ready: false,
            delivery_error: None,
            watcher: None,
            pending: None,
        }
    }

    pub fn acknowledge(&mut self, request: u32, success: bool) {
        if let Some((id, tx)) = &self.pending
            && *id == request
        {
            let _ = tx.try_send(success);
        }
    }
}

impl Shell {
    pub(super) fn import_browser(
        &mut self,
        profile: DiscoveredProfile,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if matches!(self.imports.status, Status::Running) {
            return Ok(());
        }
        let target = Profile::in_directory(self.dir.clone())?;
        let store = self.imports.store;
        self.imports.status = Status::Running;
        let worker = cx.background_spawn(async move {
            import_profile(&target, store, profile.browser, &profile.path)
        });
        cx.spawn(async move |this, cx| {
            let result = worker.await;
            let _ = this.update(cx, |shell, cx| {
                if !matches!(shell.mode, Mode::Settings(_)) {
                    shell.notice(match &result {
                        Ok(message) => message.clone(),
                        Err(error) => error.to_string(),
                    });
                }
                shell.imports.status = Status::Finished(result);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn refresh_imports(&mut self) -> Result<()> {
        self.replication.engine.poke();
        if let Some(vault) = &self.replication.logins {
            self.logins.refresh(vault);
            self.refresh_vault();
            self.close_login_picker();
        }
        self.refresh_bookmarks()?;
        self.update_results()
    }

    fn send_cookies(
        &mut self,
        generation: u64,
        cookies: &[Cookie],
        flush: bool,
    ) -> Result<async_channel::Receiver<bool>> {
        ensure!(self.page.generation == generation, "Chromium restarted.");
        let run = self.page.run().context("Chromium stopped.")?;
        self.next_request += 1;
        let request = self.next_request;
        let (tx, rx) = async_channel::bounded(1);
        run.page.import_cookies(request, cookies, flush)?;
        self.imports.pending = Some((request, tx));
        Ok(rx)
    }

    pub(super) fn watch_imports(&mut self, cx: &mut Context<Self>) {
        let dir = self.dir.clone();
        let generation = self.page.generation;
        self.imports.ready = false;
        self.imports.pending = None;
        self.imports.watcher = Some(cx.spawn(async move |this, cx| {
            let watch = watch(&Inbox::new(&dir));
            loop {
                let scan = Inbox::new(&dir);
                let (refresh, batches) = cx
                    .background_spawn(async move {
                        let refresh = fs::remove_file(scan.directory().join("refresh")).is_ok();
                        (refresh, scan.collect())
                    })
                    .await;
                let result = async {
                    if refresh || batches.as_ref().is_ok_and(|b| !b.is_empty()) {
                        this.update(cx, |shell, cx| {
                            cx.notify();
                            shell.refresh_imports()
                        })??;
                    }
                    deliver(batches?, Duration::from_secs(30), |cookies, flush| {
                        this.update(cx, |shell, _| {
                            shell.send_cookies(generation, cookies, flush)
                        })?
                    })
                    .await
                }
                .await;
                let error = result.as_ref().err().or_else(|| watch.as_ref().err());
                let _ = this.update(cx, |shell, cx| {
                    if shell.page.generation != generation || shell.shutting_down {
                        return;
                    }
                    shell.imports.pending = None;
                    if !shell.imports.ready {
                        shell.imports.ready = true;
                        for load in [
                            shell.loading.as_ref(),
                            shell.panes.other.loading.as_ref(),
                            shell
                                .panes
                                .reference
                                .as_ref()
                                .and_then(|r| r.page.loading.as_ref()),
                        ]
                        .into_iter()
                        .flatten()
                        {
                            if let Some(command) = load.command() {
                                shell.page.send(command);
                            }
                        }
                    }
                    shell.imports.delivery_error = error.map(|e| {
                        format!("Could not finish the import. {e} Restart Canopy to retry.")
                    });
                    if let Some(message) = &shell.imports.delivery_error {
                        shell.notice(message.clone());
                    }
                    cx.notify();
                });
                let Ok(fd) = &watch else { return };
                if fd
                    .read_with(|mut f| f.read(&mut [0u8; 8192]))
                    .await
                    .is_err()
                {
                    return;
                }
            }
        }));
    }
}

fn watch(inbox: &Inbox) -> Result<async_io::Async<fs::File>> {
    inbox.prepare()?;
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    inotify::add_watch(&fd, inbox.directory(), inotify::WatchFlags::MOVED_TO)?;
    Ok(async_io::Async::new(fd.into())?)
}

async fn deliver(
    batches: Vec<Batch>,
    timeout: Duration,
    mut send: impl FnMut(&[Cookie], bool) -> Result<async_channel::Receiver<bool>>,
) -> Result<()> {
    let deadline = Instant::now() + timeout;
    for batch in batches {
        ensure!(!batch.cookies.is_empty(), "Empty cookie batch.");
        let mut chunks = batch.cookies.chunks(32);
        while let Some(cookies) = chunks.next() {
            let response = send(cookies, chunks.len() == 0)?;
            let success = futures_lite::future::or(
                async {
                    async_io::Timer::at(deadline).await;
                    bail!("Chromium did not confirm the cookies.")
                },
                async { response.recv().await.context("Chromium stopped.") },
            )
            .await?;
            ensure!(success, "Chromium rejected the cookies.");
        }
        batch.accept()?;
    }
    Ok(())
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use canopy::cookies::{CookieDomain, SameSite};
    use canopy::secret::Secret;

    #[test]
    fn cli_notifies_the_open_profile_and_reports_partial_imports() -> Result<()> {
        let home = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let db = home.path().join("gpui.sqlite3");
        let open = Browser::open(&db)?;
        let target = Profile::in_directory(home.path().to_owned())?;
        let inbox = Inbox::new(target.directory());
        let changes = watch(&inbox)?;
        fs::write(
            source.path().join("Bookmarks"),
            r#"{"roots":{"other":{"type":"folder","children":[{"type":"url","name":"Example","url":"https://example.test/"}]}}}"#,
        )?;
        let import = || {
            run(
                &target,
                platform::Store::File,
                BrowserKind::Brave,
                Some(source.path().to_owned()),
            )
        };
        import()?;
        assert!(changes.get_ref().read(&mut [0u8; 1024])? > 0);
        assert_eq!(open.bookmarks()?.len(), 1);
        assert!(!home.path().join("forest.sqlite3").exists());
        assert!(!home.path().join("logins.sqlite3").exists());

        rusqlite::Connection::open(source.path().join("Login Data"))?;
        rusqlite::Connection::open(source.path().join("Cookies"))?.execute_batch(
            "CREATE TABLE meta(key, value);
             INSERT INTO meta VALUES('version', '23');
             CREATE TABLE cookies(host_key, name, path, expires_utc, is_secure, is_httponly, samesite, encrypted_value, value);
             INSERT INTO cookies VALUES('.example.test', 'sid', '/', 0, 1, 1, 2, X'', 'private'),
                                       ('example.test', 'old', '/', 1, 1, 1, 2, X'', 'expired');"
        )?;
        let failure = import().unwrap_err().to_string();
        assert!(failure.contains("Could not import passwords"), "{failure}");
        assert!(failure.contains("1 expired"), "{failure}");
        assert!(!failure.contains("private"));
        assert_eq!(open.bookmarks()?.len(), 1);
        let batches = inbox.collect()?;
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0].cookies.len(), 1);
        assert_eq!(batches[0].cookies[0].expires, None);
        Ok(())
    }

    #[test]
    fn passwords_reach_the_selected_profiles_open_vault() -> Result<()> {
        let home = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let target = Profile::in_directory(home.path().join("Work"))?;
        platform::prepare_profile(target.directory())?;
        let store = platform::Store::File;
        let vault = store.open(target.directory()).1.unwrap();
        rusqlite::Connection::open(source.path().join("Login Data"))?.execute_batch(
            "CREATE TABLE logins(origin_url, signon_realm, username_value, password_value, date_last_used, date_created, blacklisted_by_user, scheme);
             INSERT INTO logins VALUES('https://example.test/', 'https://example.test/', 'tester',
                 X'763130d83cbd9267853b3564df110db46898505a0048172c7e8b89a65e3b452587f8b5', 1, 1, 0, 0);"
        )?;
        for _ in 0..2 {
            import_profile(&target, store, BrowserKind::Chromium, source.path())?;
        }
        let entries = vault.entries("tester")?;
        assert_eq!(entries.len(), 1);
        assert!(!vault.secret(entries[0].id)?.expose().is_empty());
        assert!(!home.path().join("logins.sqlite3").exists());
        Ok(())
    }

    #[test]
    fn missing_reply_or_rejected_flush_keeps_batches_for_restart() -> Result<()> {
        let home = tempfile::tempdir()?;
        let inbox = Inbox::new(home.path());
        let cookie = |i: usize| Cookie {
            domain: CookieDomain::Host("example.test".into()),
            path: "/".into(),
            name: i.to_string(),
            value: Secret::new("private".into()),
            expires: None,
            secure: true,
            http_only: true,
            same_site: SameSite::Lax,
        };
        inbox.post(&(0..80).map(cookie).collect::<Vec<_>>())?;
        inbox.post(&[cookie(80)])?;
        let (_sender, reply) = async_channel::bounded(1);
        let stalled = futures_lite::future::block_on(deliver(
            inbox.collect()?,
            Duration::from_millis(10),
            |_, _| Ok(reply.clone()),
        ));
        assert!(stalled.unwrap_err().to_string().contains("did not confirm"));
        assert_eq!(inbox.collect()?.len(), 2);
        let attempt = |allow_flush| {
            let mut names = Vec::new();
            let result = futures_lite::future::block_on(deliver(
                inbox.collect().unwrap(),
                Duration::from_secs(30),
                |chunk, flush| {
                    names.extend(chunk.iter().map(|cookie| cookie.name.clone()));
                    let (tx, rx) = async_channel::bounded(1);
                    tx.try_send(!flush || allow_flush)?;
                    Ok(rx)
                },
            ));
            (result, names)
        };
        let (failed, first) = attempt(false);
        assert!(failed.is_err());
        assert_eq!(first.len(), 80);
        assert_eq!(inbox.collect()?.len(), 2);
        let (retried, all) = attempt(true);
        retried?;
        assert_eq!(all, (0..81).map(|i| i.to_string()).collect::<Vec<_>>());
        assert!(inbox.collect()?.is_empty());
        Ok(())
    }
}
