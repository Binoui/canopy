use std::time::SystemTime;

use canopy::{blocking::RefreshOutcome, views};

use super::MobileBrowser;

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Record)]
pub struct BlockingState {
    pub on: bool,
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, uniffi::Enum)]
pub enum BlocklistRefresh {
    Disabled,
    AlreadyRunning,
    NotDue,
    Updated { lists: u32 },
    Failed { message: String, has_filters: bool },
}

#[uniffi::export]
impl MobileBrowser {
    /// Checks whether a subresource request should be blocked. Never locks `Mutex<Views>` or
    /// performs disk/network I/O, so Chromium's IO thread can call it directly.
    pub fn blocks_subresource(
        &self,
        top_url: String,
        url: String,
        method: String,
        sec_fetch_dest: Option<String>,
        accept: Option<String>,
    ) -> bool {
        self.blocker.blocks_subresource(
            &top_url,
            &url,
            &method,
            sec_fetch_dest.as_deref(),
            accept.as_deref(),
        )
    }

    /// Refreshes due blocklists and publishes the compiled engine atomically. Call on a
    /// background IO thread; never locks `Mutex<Views>`.
    pub fn refresh_blocklists(&self) -> BlocklistRefresh {
        self.refresher.refresh_if_due(SystemTime::now()).into()
    }
}

impl From<views::BlockingState> for BlockingState {
    fn from(views::BlockingState { on, detail }: views::BlockingState) -> Self {
        Self { on, detail }
    }
}

impl From<RefreshOutcome> for BlocklistRefresh {
    fn from(outcome: RefreshOutcome) -> Self {
        match outcome {
            RefreshOutcome::Disabled => Self::Disabled,
            RefreshOutcome::AlreadyRunning => Self::AlreadyRunning,
            RefreshOutcome::NotDue => Self::NotDue,
            RefreshOutcome::Updated { lists } => Self::Updated {
                lists: u32::try_from(lists).unwrap_or(u32::MAX),
            },
            RefreshOutcome::Failed {
                message,
                has_filters,
            } => Self::Failed {
                message,
                has_filters,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        sync::Arc,
        thread,
    };

    use canopy::blocking::lists::OVERRIDE_FILE;

    use crate::{
        AddressScope, BlocklistRefresh, BrowserInput, EngineEffect, EngineHistory, MobileBrowser,
        Observation, Operation,
    };

    fn serve_fixture(count: usize, body: &'static str) -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            for _ in 0..count {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                while reader.read_line(&mut line).unwrap_or(0) > 0 {
                    if line == "\r\n" {
                        break;
                    }
                    line.clear();
                }
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = stream.write_all(response.as_bytes());
                let _ = stream.flush();
            }
        });
        (format!("http://{addr}/list.txt"), handle)
    }

    #[test]
    fn blocks_subresource_succeeds_while_views_mutex_is_held() {
        let dir = tempfile::tempdir().unwrap();
        let (url, handle) = serve_fixture(1, "[Adblock Plus 2.0]\n||ads.test^$script\n");
        fs::write(dir.path().join(OVERRIDE_FILE), format!("{url}\n")).unwrap();

        let browser = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        assert_eq!(
            browser.refresh_blocklists(),
            BlocklistRefresh::Updated { lists: 1 }
        );
        handle.join().unwrap();

        let _views_guard = browser.views.lock().unwrap();
        let browser_for_io = Arc::clone(&browser);
        let blocked = thread::spawn(move || {
            browser_for_io.blocks_subresource(
                "https://news.test/story".into(),
                "https://ads.test/banner.js".into(),
                "GET".into(),
                Some("script".into()),
                None,
            )
        })
        .join()
        .unwrap();
        assert!(blocked);
    }

    #[test]
    fn warm_open_loads_cached_engine_and_site_toggle_reloads_and_unblocks() {
        let dir = tempfile::tempdir().unwrap();
        let (url, handle) = serve_fixture(1, "[Adblock Plus 2.0]\n||tracker.test^$script\n");
        fs::write(dir.path().join(OVERRIDE_FILE), format!("{url}\n")).unwrap();

        let first = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        assert_eq!(
            first.refresh_blocklists(),
            BlocklistRefresh::Updated { lists: 1 }
        );
        handle.join().unwrap();
        drop(first);

        let warm = MobileBrowser::open(dir.path().to_string_lossy().into_owned()).unwrap();
        assert!(
            warm.blocks_subresource(
                "https://example.org/page".into(),
                "https://tracker.test/t.js".into(),
                "GET".into(),
                Some("script".into()),
                None,
            ),
            "warm open must load cached .dat synchronously before refresh"
        );

        warm.send(BrowserInput::Resume).unwrap();
        let opened = warm
            .send(BrowserInput::Address {
                text: "https://example.org/page".into(),
                scope: AddressScope::NewTree,
            })
            .unwrap();
        let (view, issue) = opened
            .engine
            .iter()
            .find_map(|effect| match effect {
                EngineEffect::Issue { view, id, .. } => Some((*view, *id)),
                _ => None,
            })
            .unwrap();
        warm.send(BrowserInput::Issued {
            view,
            issue,
            accepted: true,
        })
        .unwrap();
        warm.send(BrowserInput::Observe {
            view,
            at_ms: 10,
            observation: Observation::Started {
                url: "https://example.org/page".into(),
            },
        })
        .unwrap();
        let committed = warm
            .send(BrowserInput::Observe {
                view,
                at_ms: 20,
                observation: Observation::HistoryChanged {
                    url: "https://example.org/page".into(),
                    history: EngineHistory {
                        entries: vec!["https://example.org/page".into()],
                        index: 0,
                    },
                },
            })
            .unwrap();
        let doc = committed.frame.unwrap().showing.unwrap().document.unwrap();

        let unblocked = warm
            .send(BrowserInput::SetSiteBlocking {
                document: doc,
                on: false,
            })
            .unwrap();
        assert!(unblocked.engine.iter().any(|effect| matches!(
            effect,
            EngineEffect::Issue {
                operation: Operation::Reload { expected },
                ..
            } if expected == "https://example.org/page"
        )));
        assert!(!warm.blocks_subresource(
            "https://example.org/page".into(),
            "https://tracker.test/t.js".into(),
            "GET".into(),
            Some("script".into()),
            None,
        ));
    }
}
