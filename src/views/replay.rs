//! WebView callback sequences replayed against a real `Browser` on a temporary database.
//!
//! Each case names the log it comes from: the spike's on WebView 113
//! (`.cache/android-spike/logs/`) or the timing probe's on WebView 134
//! (`.cache/android-build/arena/probe-logs/`). Addresses, order and times are the log's
//! unless a comment says otherwise.

use std::{collections::BTreeMap, path::PathBuf};

use rusqlite::Connection;

use super::*;

const BONSAI_MOBILE: &str = "https://en.m.wikipedia.org/wiki/Bonsai";
const BONSAI: &str = "https://en.wikipedia.org/wiki/Bonsai";
const CUTTING: &str = "https://en.wikipedia.org/wiki/Cutting_(plant)";
const FIXTURE: &str = "https://canopy-spike.invalid/";
const SCRIPT: &str = "https://canopy-spike.invalid/script";
const SPA: &str = "https://canopy-spike.invalid/spa";
const REDIRECT: &str = "https://httpbingo.org/redirect-to?url=https%3A%2F%2Fexample.org%2F";
const EXAMPLE: &str = "https://example.org/";
const YOUTUBE: &str = "https://m.youtube.com/";
const SHORT: &str = "https://m.youtube.com/shorts/MGbjt4EfIQg";
const NEXT_SHORT: &str = "https://m.youtube.com/shorts/LybBDedFUbc";
const INSIDE_WINDOW: &str = "https://m.youtube.com/shorts/inside-window";
const AFTER_TAP: &str = "https://m.youtube.com/shorts/after-tap";
const SLOW: &str = "https://httpbingo.org/delay/3";
const NO_HOST: &str = "https://canopy-no-such-host.invalid/";
const NOT_FOUND: &str = "https://httpbingo.org/status/404";

fn url(text: &str) -> Url {
    Url::parse(text).unwrap()
}

fn unknown() -> VisitId {
    ulid::Ulid::new().to_string().parse().unwrap()
}

type Page = (String, Option<String>, String, bool);
type Event = (String, Option<String>, String);
type Tree = (String, String, String);

#[derive(Debug, PartialEq)]
struct Rows {
    pages: Vec<Page>,
    events: Vec<Event>,
    trees: Vec<Tree>,
    current: Option<String>,
}

fn rows(pages: &[Page], events: &[Event], trees: &[Tree], current: Option<&str>) -> Rows {
    Rows {
        pages: pages.to_vec(),
        events: events.to_vec(),
        trees: trees.to_vec(),
        current: current.map(Into::into),
    }
}

struct Phone {
    views: Views,
    db: PathBuf,
    _dir: tempfile::TempDir,
    lists: BTreeMap<ViewKey, (Vec<Url>, usize)>,
    pending: Vec<(ViewKey, u64, Operation)>,
    shown: Option<ViewKey>,
    frame: Option<Frame>,
    clock: u64,
    /// Each new view reports its navigations through AndroidX's navigation listener.
    listener: bool,
}

impl Phone {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("forest.sqlite3");
        let mut phone = Self {
            views: Views::new(Browser::open(&db).unwrap()).with_tabs(dir.path()),
            db,
            _dir: dir,
            lists: BTreeMap::new(),
            pending: Vec::new(),
            shown: None,
            frame: None,
            clock: 1_000,
            listener: false,
        };
        phone.send(Input::Resume);
        phone
    }

    fn restart(self) -> Self {
        let Self {
            views,
            db,
            _dir,
            listener,
            ..
        } = self;
        drop(views);
        let mut phone = Self {
            views: Views::new(Browser::open(&db).unwrap()).with_tabs(_dir.path()),
            db,
            _dir,
            lists: BTreeMap::new(),
            pending: Vec::new(),
            shown: None,
            frame: None,
            clock: 1_000,
            listener,
        };
        phone.send(Input::Resume);
        phone
    }

    fn send(&mut self, input: Input) -> Update {
        let update = self.views.send(input).unwrap();
        for effect in &update.engine {
            match effect {
                EngineEffect::Mount(view) => {
                    self.lists.insert(*view, (Vec::new(), 0));
                    if self.listener {
                        self.observe(*view, Observation::Listening);
                    }
                }
                EngineEffect::Retire(view) => {
                    self.lists.remove(view);
                    if self.shown == Some(*view) {
                        self.shown = None;
                    }
                }
                EngineEffect::Show(view) => self.shown = Some(*view),
                EngineEffect::Issue {
                    view,
                    id,
                    operation,
                } => self.pending.push((*view, *id, operation.clone())),
                EngineEffect::ScrollTo { .. } => {}
                EngineEffect::ForgetPages(_) => {}
                EngineEffect::Stop(_) => {}
                EngineEffect::Configure { .. } => {}
                EngineEffect::Capture { .. } => {}
            }
        }
        if let Some(frame) = &update.frame {
            self.frame = Some(frame.clone());
        }
        update
    }

    fn ack(&mut self) -> Vec<(ViewKey, Operation)> {
        let mut issued = Vec::new();
        for (view, issue, operation) in std::mem::take(&mut self.pending) {
            let accepted = match &operation {
                Operation::LoadUrl(_) => true,
                Operation::Traverse { expected, .. } => {
                    self.history(view).as_ref() == Some(expected)
                }
                Operation::Reload { expected } => self
                    .history(view)
                    .is_some_and(|history| history.current() == expected),
            };
            self.send(Input::Issued {
                view,
                issue,
                accepted,
            });
            issued.push((view, operation));
        }
        issued
    }

    fn type_address(&mut self, text: &str, scope: AddressScope) -> ViewKey {
        self.send(Input::Address {
            text: text.into(),
            scope,
        });
        let issued = self.ack();
        assert_eq!(issued.len(), 1, "one load per address");
        issued[0].0
    }

    fn observe(&mut self, view: ViewKey, observation: Observation) -> Update {
        self.clock += 1;
        let at_ms = self.clock;
        self.send(Input::Observe {
            view,
            at_ms,
            observation,
        })
    }

    fn at(&mut self, ms: u64) -> &mut Self {
        self.clock = ms - 1;
        self
    }

    fn press(&mut self, view: ViewKey) -> Update {
        self.observe(view, Observation::Press)
    }

    fn request(&mut self, view: ViewKey, to: &str, redirect: bool) -> Update {
        let url = url(to);
        self.observe(view, Observation::Requested { url, redirect })
    }

    fn start(&mut self, view: ViewKey, at: &str) -> Update {
        self.observe(view, Observation::Started { url: url(at) })
    }

    fn history_push(&mut self, view: ViewKey, at: &str) -> Update {
        let (entries, index) = self.lists.get_mut(&view).expect("a mounted view");
        if !entries.is_empty() {
            entries.truncate(*index + 1);
        }
        entries.push(url(at));
        *index = entries.len() - 1;
        self.history_changed(view)
    }

    fn history_replace(&mut self, view: ViewKey, at: &str) -> Update {
        let (entries, index) = self.lists.get_mut(&view).expect("a mounted view");
        entries[*index] = url(at);
        self.history_changed(view)
    }

    fn history_go_to(&mut self, view: ViewKey, index: usize) -> Update {
        self.lists.get_mut(&view).expect("a mounted view").1 = index;
        self.history_changed(view)
    }

    fn history_changed(&mut self, view: ViewKey) -> Update {
        let history = self.history(view).expect("a list with an entry");
        let url = history.entries()[history.index()].clone();
        self.observe(view, Observation::HistoryChanged { url, history })
    }

    fn history(&self, view: ViewKey) -> Option<EngineHistory> {
        let (entries, index) = self.lists.get(&view)?;
        EngineHistory::new(entries.clone(), *index)
    }

    fn title(&mut self, view: ViewKey, at: &str, title: &str) -> Update {
        let title = title.into();
        self.observe(
            view,
            Observation::Title {
                url: url(at),
                title,
            },
        )
    }

    fn finish(&mut self, view: ViewKey, at: &str) -> Update {
        self.observe(view, Observation::Finished { url: url(at) })
    }

    fn fail(&mut self, view: ViewKey, at: &str) -> Update {
        self.fail_with(view, at, FailureReason::Unknown)
    }

    fn fail_with(&mut self, view: ViewKey, at: &str, reason: FailureReason) -> Update {
        self.observe(
            view,
            Observation::Failed {
                url: url(at),
                reason,
            },
        )
    }

    /// A new document commits: every successful load in the logs reports `onPageStarted`
    /// and `doUpdateVisitedHistory` in the same millisecond.
    fn load(&mut self, view: ViewKey, at: &str) {
        self.start(view, at);
        self.history_push(view, at);
    }

    /// A tap on a link, in the order `s3a-real-link.log` recorded.
    fn tap(&mut self, view: ViewKey, to: &str) {
        self.press(view);
        self.request(view, to, false);
        self.load(view, to);
    }

    fn back(&mut self) -> Update {
        let view = self.shown.expect("a shown view");
        let history = self.history(view);
        self.send(Input::Back { view, history })
    }

    fn later(&mut self, page: &str, link: &str, text: &str) -> VisitId {
        self.later_undo(page, link, text).0
    }

    fn later_undo(&mut self, page: &str, link: &str, text: &str) -> (VisitId, UndoToken) {
        let update = self.send(Input::OfferLink {
            from: self.here(page),
            url: url(link),
            text: text.into(),
        });
        let [ChromeEffect::LinkSheet(offer)] = &update.chrome[..] else {
            panic!("a sheet: {:?}", update.chrome);
        };
        let offer = offer.id;
        let update = self.send(Input::ChooseLink {
            offer,
            choice: LinkChoice::Later,
        });
        let [ChromeEffect::Undoable(undo)] = &update.chrome[..] else {
            panic!("undoable: {:?}", update.chrome);
        };
        assert_eq!(undo.message, "Saved for later");
        (self.id(link), undo.token)
    }

    fn here(&self, page: &str) -> DocumentKey {
        let document = self.showing().document.expect("a page on screen");
        assert_eq!(document.page, self.id(page));
        document
    }

    fn showing(&self) -> &Showing {
        let frame = self.frame.as_ref().expect("a frame");
        frame
            .showing
            .as_ref()
            .expect("a page, not the start screen")
    }

    fn connection(&self) -> Connection {
        Connection::open(&self.db).unwrap()
    }

    fn id(&self, page: &str) -> VisitId {
        let ids = self.ids(page);
        assert_eq!(ids.len(), 1, "one page at {page}");
        ids[0]
    }

    fn ids(&self, page: &str) -> Vec<VisitId> {
        let connection = self.connection();
        let mut statement = connection
            .prepare("SELECT id FROM visits WHERE url=?1 ORDER BY created_at, rowid")
            .unwrap();
        let rows = statement.query_map([page], |row| row.get::<_, String>(0));
        rows.unwrap()
            .map(|id| id.unwrap().parse().unwrap())
            .collect()
    }

    fn tab_ids(&mut self) -> Vec<VisitId> {
        let groups = self.views.open_tabs("").unwrap();
        let frame = self.frame.as_ref().unwrap();
        assert_eq!(frame.open_trees, groups.len());
        let ids: Vec<_> = groups
            .into_iter()
            .flat_map(|group| group.rows)
            .map(|row| row.page.id)
            .collect();
        assert_eq!(frame.open_tabs, ids.len());
        ids
    }

    fn rows(&self) -> Rows {
        Rows {
            pages: self.pages(),
            events: self.events(),
            trees: self.trees(),
            current: self.current(),
        }
    }

    fn pages(&self) -> Vec<Page> {
        let connection = self.connection();
        let mut statement = connection
            .prepare(
                "SELECT v.url, p.url, v.title, v.opened_at IS NOT NULL FROM visits v
                 LEFT JOIN visits p ON p.id=v.parent_id ORDER BY v.created_at, v.rowid",
            )
            .unwrap();
        let rows = statement.query_map([], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
        });
        rows.unwrap().map(Result::unwrap).collect()
    }

    fn events(&self) -> Vec<Event> {
        let connection = self.connection();
        let mut statement = connection
            .prepare(
                "SELECT v.url, f.url, e.kind FROM visit_events e JOIN visits v ON v.id=e.visit_id
                 LEFT JOIN visits f ON f.id=e.from_visit_id WHERE e.device IS NULL ORDER BY e.id",
            )
            .unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    }

    fn event_pages(&self) -> Vec<VisitId> {
        let connection = self.connection();
        let mut statement = connection
            .prepare("SELECT visit_id FROM visit_events WHERE device IS NULL ORDER BY id")
            .unwrap();
        let rows = statement.query_map([], |row| row.get::<_, String>(0));
        rows.unwrap()
            .map(|id| id.unwrap().parse().unwrap())
            .collect()
    }

    fn trees(&self) -> Vec<Tree> {
        let connection = self.connection();
        let mut statement = connection
            .prepare(
                "SELECT r.url, l.url, t.place FROM tree_state t JOIN visits r ON r.id=t.root_id
                 JOIN visits l ON l.id=t.last_visit_id ORDER BY r.created_at, r.rowid",
            )
            .unwrap();
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)));
        rows.unwrap().map(Result::unwrap).collect()
    }

    fn current(&self) -> Option<String> {
        self.connection()
            .query_row(
                "SELECT v.url FROM session s LEFT JOIN visits v ON v.id=s.current_id",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }
}

fn page(at: &str, parent: Option<&str>, title: &str, opened: bool) -> Page {
    (at.into(), parent.map(Into::into), title.into(), opened)
}

fn event(at: &str, from: Option<&str>, kind: &str) -> Event {
    (at.into(), from.map(Into::into), kind.into())
}

fn tree(root: &str, last: &str, place: &str) -> Tree {
    (root.into(), last.into(), place.into())
}

fn issue_of(update: &Update) -> (ViewKey, Operation) {
    let issues: Vec<_> = update
        .engine
        .iter()
        .filter_map(|effect| match effect {
            EngineEffect::Issue {
                view, operation, ..
            } => Some((*view, operation.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(issues.len(), 1, "one issue in {:?}", update.engine);
    issues[0].clone()
}

#[test]
fn a_typed_address_plants_a_tree() {
    let mut phone = Phone::new();
    assert_eq!(phone.frame.as_ref().unwrap().showing, None);
    let update = phone.send(Input::Address {
        text: "example.org".into(),
        scope: AddressScope::ThisTree,
    });
    let (view, operation) = issue_of(&update);
    assert_eq!(operation, Operation::LoadUrl(url(EXAMPLE)));
    assert_eq!(update.engine[0], EngineEffect::Mount(view));
    assert_eq!(update.engine[2], EngineEffect::Show(view));
    assert_eq!(phone.showing().status, Status::Loading(url(EXAMPLE)));
    phone.ack();

    // s3b-typed.log: no shouldOverrideUrlLoading for loadUrl.
    phone.at(52_262).start(view, EXAMPLE);
    phone.at(52_262).history_push(view, EXAMPLE);
    phone.at(52_262).title(view, EXAMPLE, "Example Domain");
    phone.at(52_315).finish(view, EXAMPLE);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(EXAMPLE, None, "Example Domain", true)],
            &[event(EXAMPLE, None, "new")],
            &[tree(EXAMPLE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
    let showing = phone.showing();
    assert_eq!(showing.status, Status::Ready);
    assert_eq!(showing.page.as_ref().unwrap().name, "Example Domain");
    assert_eq!(showing.tree.as_ref().unwrap().site, "example.org");
}

#[test]
fn a_link_tap_makes_one_child_of_the_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(BONSAI_MOBILE, AddressScope::NewTree);
    // t0-wiki.log: the mobile address redirects before the load starts.
    phone.at(10_487).request(view, BONSAI, true);
    phone.at(10_715).start(view, BONSAI);
    phone.at(10_718).history_push(view, BONSAI);
    phone.at(10_760).title(view, BONSAI, "Bonsai - Wikipedia");
    phone.at(11_538).finish(view, BONSAI);

    // s3a-real-link.log: a tap on "cutting".
    phone.at(32_500).press(view);
    phone.at(32_595).request(view, CUTTING, false);
    phone.at(32_628).start(view, CUTTING);
    phone.at(32_628).history_push(view, CUTTING);
    phone
        .at(32_642)
        .title(view, CUTTING, "Cutting (plant) - Wikipedia");
    phone.at(32_706).finish(view, CUTTING);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(BONSAI, None, "Bonsai - Wikipedia", true),
                page(CUTTING, Some(BONSAI), "Cutting (plant) - Wikipedia", true),
            ],
            &[
                event(BONSAI, None, "new"),
                event(CUTTING, Some(BONSAI), "new"),
            ],
            &[tree(BONSAI, CUTTING, "tab")],
            Some(CUTTING),
        )
    );
}

#[test]
fn an_http_redirect_makes_one_child_at_the_final_address() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);

    // s3a-redirect-script.log: the tapped address answers with a redirect.
    phone.at(12_100).press(view);
    phone.at(12_239).request(view, REDIRECT, false);
    phone.at(12_434).request(view, EXAMPLE, true);
    phone.at(12_469).start(view, EXAMPLE);
    phone.at(12_469).history_push(view, EXAMPLE);
    phone.at(12_469).title(view, EXAMPLE, "Example Domain");
    phone.at(12_469).finish(view, EXAMPLE);

    assert_eq!(phone.tab_ids(), [phone.id(EXAMPLE)]);
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(EXAMPLE, Some(FIXTURE), "Example Domain", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(EXAMPLE, Some(FIXTURE), "new"),
            ],
            &[tree(FIXTURE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
}

#[test]
fn a_script_navigation_is_a_child_like_a_link() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);

    // s3a-redirect-script.log: `location.href` ran 1.5 s after the tap, with the same
    // gesture flag as a link. Nothing reads that flag.
    phone.at(14_570).press(view);
    phone.at(16_072).request(view, SCRIPT, false);
    phone.at(16_075).start(view, SCRIPT);
    phone.at(16_075).history_push(view, SCRIPT);
    phone.at(16_075).title(view, SCRIPT, "Canopy probe /script");

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(SCRIPT, Some(FIXTURE), "Canopy probe /script", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(SCRIPT, Some(FIXTURE), "new"),
            ],
            &[tree(FIXTURE, SCRIPT, "tab")],
            Some(SCRIPT),
        )
    );
}

#[test]
fn a_youtube_route_after_a_press_is_a_child_and_a_spent_press_moves_the_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    // s3c-youtube-init.log, with its second history callback for the same entry.
    phone.at(35_094).start(view, YOUTUBE);
    phone.at(35_094).history_push(view, YOUTUBE);
    phone.at(35_097).title(view, YOUTUBE, "YouTube");
    phone.at(35_431).finish(view, YOUTUBE);
    phone.at(35_747).history_replace(view, YOUTUBE);
    phone.at(35_747).finish(view, YOUTUBE);

    // s3c-youtube-shorts.log. The spike did not log the tap; it came before the route.
    phone.at(43_000).press(view);
    phone.at(43_272).history_push(view, SHORT);
    phone
        .at(43_510)
        .title(view, SHORT, "The Double 👥 - YouTube");
    // Not in a log: a second route inside the press window. The first route spent it.
    phone.at(44_000).history_push(view, INSIDE_WINDOW);
    phone.at(44_100).title(view, INSIDE_WINDOW, "YouTube");

    let after_one_route = rows(
        &[
            page(YOUTUBE, None, "YouTube", true),
            page(SHORT, Some(YOUTUBE), "The Double 👥 - YouTube", true),
        ],
        &[
            event(YOUTUBE, None, "new"),
            event(SHORT, Some(YOUTUBE), "new"),
        ],
        &[tree(YOUTUBE, SHORT, "tab")],
        Some(SHORT),
    );
    assert_eq!(phone.rows(), after_one_route);

    // s3c-youtube-next-short.log: a swipe, which is no press.
    phone.at(56_148).history_push(view, NEXT_SHORT);
    phone.at(56_186).title(view, NEXT_SHORT, "YouTube");
    phone.at(56_266).title(
        view,
        NEXT_SHORT,
        "Ranking Funniest Me Or GTA6 Moments - YouTube",
    );
    assert_eq!(phone.rows(), after_one_route);
    // Not in a log: a fresh tap, then a route. The page under it is still the short.
    phone.at(57_000).press(view);
    phone.at(57_300).history_push(view, AFTER_TAP);
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(YOUTUBE, None, "YouTube", true),
                page(SHORT, Some(YOUTUBE), "The Double 👥 - YouTube", true),
                page(AFTER_TAP, Some(SHORT), "", true),
            ],
            &[
                event(YOUTUBE, None, "new"),
                event(SHORT, Some(YOUTUBE), "new"),
                event(AFTER_TAP, Some(SHORT), "new"),
            ],
            &[tree(YOUTUBE, AFTER_TAP, "tab")],
            Some(AFTER_TAP),
        )
    );
}

#[test]
fn a_late_press_and_a_replaced_entry_are_not_routes() {
    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.load(view, YOUTUBE);
    phone.at(10_000).press(view);
    phone.at(14_001).history_push(view, SHORT);
    phone.at(20_000).press(view);
    phone.at(20_100).history_replace(view, NEXT_SHORT);
    assert_eq!(
        phone.rows(),
        rows(
            &[page(YOUTUBE, None, "", true)],
            &[event(YOUTUBE, None, "new")],
            &[tree(YOUTUBE, YOUTUBE, "tab")],
            Some(YOUTUBE),
        )
    );
}

#[test]
fn youtube_search_replacing_a_new_fragment_is_a_child() {
    const VIDEO: &str = "https://m.youtube.com/watch?v=L70F8UuiD6s&pp=ugUEEgJlbg%3D%3D";
    const RESULTS: &str = "https://m.youtube.com/results?sp=mAEA&search_query=japanese+maple";
    const SEARCHING: &str =
        "https://m.youtube.com/results?sp=mAEA&search_query=japanese+maple#searching";
    const NEW_RESULTS: &str =
        "https://m.youtube.com/results?sp=mAEA&search_query=japanese+maple+soil";
    const TITLE: &str = "japanese maple soil - YouTube";

    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.load(view, YOUTUBE);
    phone.press(view);
    phone.history_push(view, VIDEO);
    phone.history_push(view, RESULTS);

    // app-review/yt-search-driver-2.log.
    phone.at(1_159_876).press(view);
    phone.at(1_159_893).history_push(view, SEARCHING);
    phone.at(1_159_893).finish(view, SEARCHING);
    phone.at(1_163_149).press(view);
    phone.at(1_163_175).history_replace(view, NEW_RESULTS);
    phone.at(1_163_193).title(view, NEW_RESULTS, TITLE);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(YOUTUBE, None, "", true),
                page(VIDEO, Some(YOUTUBE), "", true),
                page(NEW_RESULTS, Some(VIDEO), TITLE, true),
            ],
            &[
                event(YOUTUBE, None, "new"),
                event(VIDEO, Some(YOUTUBE), "new"),
                event(NEW_RESULTS, Some(VIDEO), "new"),
            ],
            &[tree(YOUTUBE, NEW_RESULTS, "tab")],
            Some(NEW_RESULTS),
        )
    );
}

#[test]
fn a_replaced_fragment_uses_only_a_recent_press() {
    for (replacement_at, visits) in [(14_000, 2), (14_001, 1)] {
        let mut phone = Phone::new();
        let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
        phone.load(view, YOUTUBE);
        phone.at(10_000).press(view);
        phone
            .at(10_010)
            .history_push(view, "https://m.youtube.com/#searching");
        phone.at(replacement_at).history_replace(view, SHORT);
        assert_eq!(phone.rows().pages.len(), visits);
    }
}

#[test]
fn a_fragment_spends_the_press_and_moves_the_page_only() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.at(19_000).press(view);
    phone
        .at(19_050)
        .request(view, "https://canopy-spike.invalid/#part", false);
    phone
        .at(19_060)
        .history_push(view, "https://canopy-spike.invalid/#part");
    // s3c-fixture.log's route, here without a press of its own.
    phone.at(19_521).history_push(view, SPA);
    phone.at(19_521).title(view, SPA, "SPA detail");

    assert_eq!(phone.tab_ids(), [phone.id(FIXTURE)]);
    assert_eq!(
        phone.rows(),
        rows(
            &[page(FIXTURE, None, "", true)],
            &[event(FIXTURE, None, "new")],
            &[tree(FIXTURE, FIXTURE, "tab")],
            Some(FIXTURE),
        )
    );
}

#[test]
fn a_pushstate_route_after_a_tap_is_a_child() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.title(view, FIXTURE, "Canopy probes");
    // s3c-fixture.log.
    phone.at(19_400).press(view);
    phone.at(19_521).history_push(view, SPA);
    phone.at(19_521).title(view, SPA, "SPA detail");

    assert_eq!(phone.tab_ids(), [phone.id(SPA)]);
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "Canopy probes", true),
                page(SPA, Some(FIXTURE), "SPA detail", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(SPA, Some(FIXTURE), "new")
            ],
            &[tree(FIXTURE, SPA, "tab")],
            Some(SPA),
        )
    );
}

#[test]
fn a_slow_page_commits_when_it_starts() {
    let mut phone = Phone::new();
    // t1-slow.log: loadUrl at 18.278, onPageStarted 3.77 s later.
    phone.at(18_278);
    let view = phone.type_address(SLOW, AddressScope::NewTree);
    assert_eq!(phone.showing().status, Status::Loading(url(SLOW)));
    assert!(phone.showing().page.is_none());
    assert!(phone.pages().is_empty());
    phone.at(22_045).start(view, SLOW);
    phone.at(22_045).history_push(view, SLOW);
    phone.at(22_045).title(view, SLOW, "httpbingo.org/delay/3");
    phone.at(22_045).finish(view, SLOW);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(SLOW, None, "httpbingo.org/delay/3", true)],
            &[event(SLOW, None, "new")],
            &[tree(SLOW, SLOW, "tab")],
            Some(SLOW),
        )
    );
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_dns_failure_makes_no_node_and_keeps_the_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.title(view, EXAMPLE, "Example Domain");
    assert_eq!(phone.type_address(NO_HOST, AddressScope::ThisTree), view);

    // t2-dns.log.
    phone.at(28_582).start(view, NO_HOST);
    phone.at(28_582).fail(view, NO_HOST);
    phone.at(28_582).finish(view, NO_HOST);
    phone.at(28_593).history_push(view, NO_HOST);
    phone
        .at(28_593)
        .title(view, NO_HOST, "Webpage not available");

    assert_eq!(
        phone.rows(),
        rows(
            &[page(EXAMPLE, None, "Example Domain", true)],
            &[event(EXAMPLE, None, "new")],
            &[tree(EXAMPLE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
    assert_eq!(phone.showing().status, failed(NO_HOST));

    // Back leaves the error page for the page under it, through its own entry.
    let (_, operation) = issue_of(&phone.back());
    let expected = phone.history(view).unwrap();
    assert_eq!(operation, Operation::Traverse { expected, index: 0 });
    phone.ack();
    phone.start(view, EXAMPLE);
    phone.history_go_to(view, 0);
    assert_eq!(
        phone.rows(),
        rows(
            &[page(EXAMPLE, None, "Example Domain", true)],
            &[
                event(EXAMPLE, None, "new"),
                event(EXAMPLE, Some(EXAMPLE), "reload"),
            ],
            &[tree(EXAMPLE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_failed_tap_on_a_link_of_the_same_site_makes_no_node() {
    let broken = "https://example.org/broken";
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    // t2-dns.log's order, for a tapped link on the page's own site: the error page's
    // history change comes while the tap is fresh, and must not count as a route.
    phone.at(28_500).press(view);
    phone.at(28_550).request(view, broken, false);
    phone.at(28_582).start(view, broken);
    phone.at(28_582).fail(view, broken);
    phone.at(28_582).finish(view, broken);
    phone.at(28_593).history_push(view, broken);
    phone
        .at(28_593)
        .title(view, broken, "Webpage not available");

    assert_eq!(
        phone.rows(),
        rows(
            &[page(EXAMPLE, None, "", true)],
            &[event(EXAMPLE, None, "new")],
            &[tree(EXAMPLE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
    assert_eq!(phone.showing().status, failed(broken));
}

#[test]
fn an_http_404_commits() {
    let mut phone = Phone::new();
    let view = phone.type_address(NOT_FOUND, AddressScope::NewTree);
    // t4-404.log: onReceivedHttpError comes first and the host does not forward it.
    phone.at(35_980).start(view, NOT_FOUND);
    phone.at(35_980).finish(view, NOT_FOUND);
    phone.at(35_981).history_push(view, NOT_FOUND);
    phone
        .at(35_981)
        .title(view, NOT_FOUND, "Webpage not available");

    assert_eq!(
        phone.rows(),
        rows(
            &[page(NOT_FOUND, None, "Webpage not available", true)],
            &[event(NOT_FOUND, None, "new")],
            &[tree(NOT_FOUND, NOT_FOUND, "tab")],
            Some(NOT_FOUND),
        )
    );
}

#[test]
fn back_walks_the_history_slots_then_leaves_the_tree() {
    let (a, b, c) = (
        "https://example.org/a",
        "https://example.org/b",
        "https://example.org/c",
    );
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    phone.tap(view, b);
    phone.tap(view, c);

    // t3-back.log: a traversal reports a start and a history change, like a load.
    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 1, .. }));
    phone.ack();
    phone.start(view, b);
    phone.history_go_to(view, 1);
    phone.back();
    phone.ack();
    phone.start(view, a);
    phone.history_go_to(view, 0);
    let update = phone.back();
    assert_eq!(update.chrome, [ChromeEffect::AtTreeStart]);
    assert!(update.engine.is_empty());

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(b, Some(a), "", true),
                page(c, Some(b), "", true),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(c, Some(b), "new"),
                event(b, Some(c), "return"),
                event(a, Some(b), "return"),
            ],
            &[tree(a, a, "tab")],
            Some(a),
        )
    );
}

#[test]
fn back_from_a_cold_page_climbs_parents_to_the_tree_boundary() {
    let (a, b, c) = (
        "https://example.org/a",
        "https://example.org/b",
        "https://example.org/c",
    );
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    phone.tap(view, b);
    phone.tap(view, c);

    let mut phone = phone.restart();
    let view = phone.ack()[0].0;
    phone.load(view, c);
    // The old list is gone: Back loads the parent, twice, then leaves the tree.
    let (_, operation) = issue_of(&phone.back());
    assert_eq!(operation, Operation::LoadUrl(url(b)));
    phone.ack();
    phone.load(view, b);
    let (_, operation) = issue_of(&phone.back());
    assert_eq!(operation, Operation::LoadUrl(url(a)));
    phone.ack();
    phone.load(view, a);
    assert_eq!(phone.back().chrome, [ChromeEffect::AtTreeStart]);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(b, Some(a), "", true),
                page(c, Some(b), "", true),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(c, Some(b), "new"),
                event(c, Some(c), "reload"),
                event(b, Some(c), "return"),
                event(a, Some(b), "return"),
            ],
            &[tree(a, a, "tab")],
            Some(a),
        )
    );
}

#[test]
fn repeated_urls_in_the_history_list_keep_their_own_pages() {
    let (root, x, y) = (
        "https://example.org/",
        "https://example.org/x",
        "https://example.org/y",
    );
    let mut phone = Phone::new();
    let view = phone.type_address(root, AddressScope::NewTree);
    phone.load(view, root);
    phone.type_address(x, AddressScope::ThisTree);
    phone.load(view, x);
    phone.tap(view, y);
    // A typed address never merges into an ancestor, so this is a second page at x.
    phone.type_address(x, AddressScope::ThisTree);
    phone.load(view, x);
    let xs = phone.ids(x);
    assert_eq!(xs.len(), 2);

    phone.back();
    phone.ack();
    phone.start(view, y);
    phone.history_go_to(view, 2);
    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 1, .. }));
    phone.ack();
    phone.start(view, x);
    phone.history_go_to(view, 1);

    assert_eq!(phone.event_pages().last(), Some(&xs[0]));
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(root, None, "", true),
                page(x, Some(root), "", true),
                page(y, Some(x), "", true),
                page(x, Some(y), "", true),
            ],
            &[
                event(root, None, "new"),
                event(x, Some(root), "new"),
                event(y, Some(x), "new"),
                event(x, Some(y), "new"),
                event(y, Some(x), "return"),
                event(x, Some(y), "return"),
            ],
            &[tree(root, x, "tab")],
            Some(x),
        )
    );
}

#[test]
fn a_stale_start_after_a_new_load_writes_nothing() {
    let (a, b) = ("https://example.org/a", "https://example.org/b");
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    let waiting = phone.later(a, "https://example.org/waiting", "waiting");

    // Next right after typing an address: the engine started b before it took Next's load,
    // and reports b's start once more after it.
    phone.type_address(b, AddressScope::ThisTree);
    phone.send(Input::Next { expected: waiting });
    phone.start(view, b);
    phone.ack();
    phone.start(view, b);
    phone.load(view, "https://example.org/waiting");

    // A tap starts a load the driver never asked for, while the next typed address waits
    // for the host. The engine reported the tap's start before it took the address.
    let (tapped, typed) = ("https://example.org/tapped", "https://example.org/typed");
    phone.press(view);
    phone.request(view, tapped, false);
    phone.send(Input::Address {
        text: typed.into(),
        scope: AddressScope::ThisTree,
    });
    phone.start(view, tapped);
    phone.ack();
    phone.load(view, typed);

    let waiting = "https://example.org/waiting";
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(waiting, Some(a), "waiting", true),
                page(typed, Some(waiting), "", true),
            ],
            &[
                event(a, None, "new"),
                event(waiting, Some(a), "return"),
                event(typed, Some(waiting), "new"),
            ],
            &[tree(a, typed, "tab")],
            Some(typed),
        )
    );
}

#[test]
fn a_duplicate_start_or_commit_writes_nothing() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.start(view, EXAMPLE);
    phone.history_push(view, EXAMPLE);
    // s3c-youtube-init.log's second history callback for the same entry.
    phone.history_replace(view, EXAMPLE);
    phone.history_replace(view, EXAMPLE);
    phone.finish(view, EXAMPLE);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(EXAMPLE, None, "", true)],
            &[event(EXAMPLE, None, "new")],
            &[tree(EXAMPLE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
}

#[test]
fn a_late_title_from_the_previous_document_is_dropped() {
    let (a, b) = ("https://example.org/a", "https://example.org/b");
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    phone.title(view, a, "Page A");
    phone.press(view);
    phone.request(view, b, false);
    phone.start(view, b);
    phone.title(view, a, "A, while b loads");
    phone.history_push(view, b);
    phone.title(view, b, "Page B");
    phone.title(view, a, "A, after b committed");

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "Page A", true),
                page(b, Some(a), "Page B", true),
            ],
            &[event(a, None, "new"), event(b, Some(a), "new")],
            &[tree(a, b, "tab")],
            Some(b),
        )
    );
}

#[test]
fn later_queues_under_the_page_that_offered_the_link() {
    let (a, b, c) = (
        "https://example.org/a",
        "https://example.org/b",
        "https://example.org/c",
    );
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);

    // s3d-longpress.log: hit type 7, then the link's text from requestFocusNodeHref.
    let update = phone.send(Input::OfferLink {
        from: phone.here(a),
        url: url("https://example.org/one"),
        text: "one".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &update.chrome[..] else {
        panic!("a sheet: {:?}", update.chrome);
    };
    // The page changes its address before the person picks Later.
    phone.history_replace(view, "https://example.org/a#section");
    let update = phone.send(Input::ChooseLink {
        offer: offer.id,
        choice: LinkChoice::Later,
    });
    let one = phone.id("https://example.org/one");
    assert!(
        matches!(&update.chrome[..], [ChromeEffect::Undoable(undo)] if undo.message == "Saved for later")
    );
    assert_eq!(phone.showing().next.as_ref().unwrap().page.id, one);

    let offer = phone.send(Input::OfferLink {
        from: phone.here(a),
        url: url("https://example.org/two"),
        text: "two".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &offer.chrome[..] else {
        panic!("a sheet");
    };
    let offer = offer.id;
    phone.tap(view, b);
    let update = phone.send(Input::ChooseLink {
        offer,
        choice: LinkChoice::Later,
    });
    assert_eq!(update.chrome, [ChromeEffect::LaterRefused]);
    assert!(phone.ids("https://example.org/two").is_empty());

    let offer = phone.send(Input::OfferLink {
        from: phone.here(b),
        url: url("https://example.org/three"),
        text: "three".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &offer.chrome[..] else {
        panic!("a sheet");
    };
    let offer = offer.id;
    phone.press(view);
    phone.request(view, c, false);
    phone.start(view, c);
    let update = phone.send(Input::ChooseLink {
        offer,
        choice: LinkChoice::Later,
    });
    assert_eq!(update.chrome, [ChromeEffect::LaterRefused]);
    let stale = phone.send(Input::ChooseLink {
        offer,
        choice: LinkChoice::Later,
    });
    assert!(stale.chrome.is_empty());
    phone.history_push(view, c);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page("https://example.org/one", Some(a), "one", false),
                page(b, Some(a), "", true),
                page(c, Some(b), "", true),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(c, Some(b), "new"),
            ],
            &[tree(a, c, "tab")],
            Some(c),
        )
    );
    let source: String = phone
        .connection()
        .query_row(
            "SELECT source_page_url FROM origins WHERE visit_id=?1",
            [one.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(source, "https://example.org/a#section");
}

#[test]
fn next_opens_a_waiting_page_under_this_page_before_a_newer_one() {
    let (a, b) = ("https://example.org/a", "https://example.org/b");
    let (under, elsewhere) = ("https://example.org/under", "https://example.org/elsewhere");
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    phone.tap(view, b);
    let under_id = phone.later(b, under, "under");
    phone.back();
    phone.ack();
    phone.start(view, a);
    phone.history_go_to(view, 0);
    let (elsewhere_id, elsewhere_undo) = phone.later_undo(a, elsewhere, "elsewhere");
    phone.send(Input::OpenPage(phone.id(b)));
    phone.ack();
    phone.load(view, b);

    let next = phone.showing().next.clone().unwrap();
    assert_eq!((next.page.id, next.waiting), (under_id, 2));
    let stale = phone.send(Input::Next {
        expected: elsewhere_id,
    });
    assert!(stale.engine.is_empty());
    phone.send(Input::Undo(elsewhere_undo));
    assert_eq!(phone.showing().next.as_ref().unwrap().waiting, 1);

    let (opened_in, operation) = issue_of(&phone.send(Input::Next { expected: under_id }));
    assert_eq!(
        (opened_in, operation),
        (view, Operation::LoadUrl(url(under)))
    );
    phone.ack();
    phone.load(view, under);
    assert!(phone.showing().next.is_none());
    let dismissed: Option<i64> = phone
        .connection()
        .query_row(
            "SELECT dismissed_at FROM visits WHERE id=?1",
            [elsewhere_id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(dismissed.is_some());
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(b, Some(a), "", true),
                page(under, Some(b), "under", true),
                page(elsewhere, Some(a), "elsewhere", false),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(a, Some(b), "return"),
                event(b, Some(a), "return"),
                event(under, Some(b), "return"),
            ],
            &[tree(a, under, "tab")],
            Some(under),
        )
    );
    let stale_undo = phone.send(Input::Undo(elsewhere_undo));
    assert!(stale_undo.engine.is_empty());
    assert!(stale_undo.chrome.is_empty());
}

#[test]
fn a_hidden_root_gets_its_tree_state() {
    let (a, b) = ("https://example.org/a", "https://other.example/b");
    let mut phone = Phone::new();
    let first = phone.type_address(a, AddressScope::NewTree);
    phone.load(first, a);
    let second = phone.type_address(b, AddressScope::NewTree);
    assert_ne!(first, second);
    let tree_a = TreeId(phone.id(a));
    let update = phone.send(Input::OpenTree {
        tree: tree_a,
        page: None,
    });
    assert_eq!(update.engine, [EngineEffect::Show(first)]);
    // The second view commits its root while hidden.
    phone.load(second, b);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(a, None, "", true), page(b, None, "", true)],
            &[event(a, None, "new")],
            &[tree(a, a, "tab"), tree(b, b, "tab")],
            Some(a),
        )
    );
    assert_eq!(phone.showing().view, first);
}

#[test]
fn the_live_cap_retires_the_least_recently_shown_view() {
    let (a, b, c) = (
        "https://a.example/",
        "https://b.example/",
        "https://c.example/",
    );
    let mut phone = Phone::new();
    let first = phone.type_address(a, AddressScope::NewTree);
    phone.load(first, a);
    let second = phone.type_address(b, AddressScope::NewTree);
    phone.load(second, b);
    let update = phone.send(Input::Address {
        text: c.into(),
        scope: AddressScope::NewTree,
    });
    let (third, _) = issue_of(&update);
    // The retirement comes first, so the host never holds three web views.
    assert_eq!(
        update.engine[..2],
        [EngineEffect::Retire(first), EngineEffect::Mount(third)]
    );
    assert_eq!(update.engine[3], EngineEffect::Show(third));
    phone.ack();
    phone.load(third, c);

    let update = phone.send(Input::OpenTree {
        tree: TreeId(phone.id(a)),
        page: None,
    });
    let (fourth, operation) = issue_of(&update);
    assert_eq!(operation, Operation::LoadUrl(url(a)));
    assert_eq!(
        update.engine[..2],
        [EngineEffect::Retire(second), EngineEffect::Mount(fourth)]
    );
    assert_eq!(update.engine[3], EngineEffect::Show(fourth));
    phone.ack();
    phone.load(fourth, a);
    assert_eq!(
        phone.send(Input::LiveLimit(1)).engine,
        [EngineEffect::Retire(third)]
    );
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(b, None, "", true),
                page(c, None, "", true),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(c, Some(b), "new"),
                event(a, Some(c), "return"),
            ],
            &[tree(a, a, "tab"), tree(b, b, "tab"), tree(c, c, "tab")],
            Some(a),
        )
    );
}

#[test]
fn renderer_loss_reopens_the_shown_page_in_a_fresh_view() {
    let (a, b) = ("https://a.example/", "https://b.example/");
    let mut phone = Phone::new();
    let first = phone.type_address(a, AddressScope::NewTree);
    phone.load(first, a);
    let second = phone.type_address(b, AddressScope::NewTree);
    phone.load(second, b);

    let update = phone.send(Input::ViewLost(second));
    let (fresh, operation) = issue_of(&update);
    assert_eq!(operation, Operation::LoadUrl(url(b)));
    assert_eq!(update.engine[0], EngineEffect::Retire(second));
    assert_eq!(update.engine[1], EngineEffect::Mount(fresh));
    assert_eq!(update.engine[3], EngineEffect::Show(fresh));
    phone.ack();
    phone.load(fresh, b);
    assert_eq!(
        phone.send(Input::ViewLost(first)).engine,
        [EngineEffect::Retire(first)]
    );
    let history = EngineHistory::new(vec![url(a)], 0).unwrap();
    for observation in [
        Observation::Started { url: url(a) },
        Observation::HistoryChanged {
            url: url(a),
            history,
        },
    ] {
        let late = phone.send(Input::Observe {
            view: second,
            at_ms: 99_000,
            observation,
        });
        assert_eq!(late, Update::default());
    }

    assert_eq!(
        phone.rows(),
        rows(
            &[page(a, None, "", true), page(b, None, "", true)],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(b, Some(b), "reload"),
            ],
            &[tree(a, a, "tab"), tree(b, b, "tab")],
            Some(b),
        )
    );
}

#[test]
fn resume_after_a_restart_shows_the_same_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(view, BONSAI);
    phone.tap(view, CUTTING);
    phone.send(Input::Observe {
        view,
        at_ms: 50_000,
        observation: Observation::Scrolled {
            url: url(CUTTING),
            y: 640,
        },
    });

    let mut phone = phone.restart();
    let issued = phone.ack();
    assert_eq!(issued.len(), 1);
    let (view, operation) = issued[0].clone();
    assert_eq!(operation, Operation::LoadUrl(url(CUTTING)));
    assert_eq!(phone.shown, Some(view));
    // s3i-restore.log: a restored page reports a start and a history change.
    phone.start(view, CUTTING);
    phone.history_push(view, CUTTING);
    let update = phone.finish(view, CUTTING);
    assert_eq!(
        update.engine.first(),
        Some(&EngineEffect::ScrollTo { view, y: 640 })
    );
    assert!(update.engine.iter().any(|effect| matches!(
        effect,
        EngineEffect::Capture {
            ticket,
            kind: CaptureKind::Page,
        } if ticket.expected_url == url(CUTTING)
    )));

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(BONSAI, None, "", true),
                page(CUTTING, Some(BONSAI), "", true)
            ],
            &[
                event(BONSAI, None, "new"),
                event(CUTTING, Some(BONSAI), "new"),
                event(CUTTING, Some(CUTTING), "reload"),
            ],
            &[tree(BONSAI, CUTTING, "tab")],
            Some(CUTTING),
        )
    );
}

#[test]
fn a_page_moving_through_its_own_history_follows_the_entry_pages() {
    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.load(view, YOUTUBE);
    phone.at(43_000).press(view);
    phone.at(43_272).history_push(view, SHORT);

    // System Back across the route entry: no start comes for the same document.
    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.history_go_to(view, 0);
    assert_eq!(phone.current().as_deref(), Some(YOUTUBE));
    // The page's own forward button, then its back button.
    phone.history_go_to(view, 1);
    assert_eq!(phone.current().as_deref(), Some(SHORT));
    phone.history_go_to(view, 0);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(YOUTUBE, None, "", true),
                page(SHORT, Some(YOUTUBE), "", true)
            ],
            &[
                event(YOUTUBE, None, "new"),
                event(SHORT, Some(YOUTUBE), "new"),
                event(YOUTUBE, Some(SHORT), "return"),
                event(SHORT, Some(YOUTUBE), "return"),
                event(YOUTUBE, Some(SHORT), "return"),
            ],
            &[tree(YOUTUBE, YOUTUBE, "tab")],
            Some(YOUTUBE),
        )
    );
}

#[test]
fn a_form_post_is_never_merged_into_its_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    // A reload the page starts by itself returns to the page.
    phone.start(view, FIXTURE);
    phone.history_replace(view, FIXTURE);
    phone.observe(view, Observation::FormPost);
    phone.start(view, FIXTURE);
    phone.history_push(view, FIXTURE);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(FIXTURE, Some(FIXTURE), "", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(FIXTURE, Some(FIXTURE), "reload"),
                event(FIXTURE, Some(FIXTURE), "new"),
            ],
            &[tree(FIXTURE, FIXTURE, "tab")],
            Some(FIXTURE),
        )
    );
}

#[test]
fn a_popup_from_a_tap_opens_in_place_as_a_child() {
    let popup = "https://canopy-spike.invalid/popup";
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    // s3e-popup.log: the scratch view learned the target of `window.open('/popup')`.
    let from = phone.here(FIXTURE);
    let (opened_in, operation) = issue_of(&phone.send(Input::PageAsked {
        from,
        url: url(popup),
    }));
    assert_eq!(
        (opened_in, operation),
        (view, Operation::LoadUrl(url(popup)))
    );
    phone.ack();
    phone.load(view, popup);
    let stale = phone.send(Input::PageAsked {
        from,
        url: url("https://canopy-spike.invalid/blank"),
    });
    assert!(stale.engine.is_empty());

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(popup, Some(FIXTURE), "", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(popup, Some(FIXTURE), "new"),
            ],
            &[tree(FIXTURE, popup, "tab")],
            Some(popup),
        )
    );
}

#[test]
fn a_long_press_can_open_the_link_here_or_in_a_new_tree() {
    let (a, b, c) = (
        "https://example.org/a",
        "https://example.org/b",
        "https://other.example/c",
    );
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    for (link, choice) in [(b, LinkChoice::Open), (c, LinkChoice::NewTree)] {
        let shown = phone.shown.unwrap();
        let page = if choice == LinkChoice::Open { a } else { b };
        let update = phone.send(Input::OfferLink {
            from: phone.here(page),
            url: url(link),
            text: "link".into(),
        });
        let [ChromeEffect::LinkSheet(offer)] = &update.chrome[..] else {
            panic!("a sheet");
        };
        let offer = offer.id;
        let (opened_in, _) = issue_of(&phone.send(Input::ChooseLink { offer, choice }));
        assert_eq!(opened_in == shown, choice == LinkChoice::Open);
        phone.ack();
        phone.load(opened_in, link);
    }

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(b, Some(a), "", true),
                page(c, None, "", true),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(c, Some(b), "new"),
            ],
            &[tree(a, b, "tab"), tree(c, c, "tab")],
            Some(c),
        )
    );
}

#[test]
fn bad_input_and_gone_pages_are_errors_and_nothing_changes() {
    let mut phone = Phone::new();
    let typed = phone.views.send(Input::Address {
        text: "mailto:someone@example.org".into(),
        scope: AddressScope::NewTree,
    });
    assert!(matches!(typed, Err(Error::Input(_))));
    let opened = phone.views.send(Input::OpenPage(unknown()));
    assert!(matches!(opened, Err(Error::Gone(_))));
    assert_eq!(phone.rows(), rows(&[], &[], &[], None));
}

#[test]
fn review_late_native_redirect_cannot_complete_a_typed_load() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);

    phone.request(view, REDIRECT, false);
    phone.type_address(SLOW, AddressScope::ThisTree);
    phone.request(view, EXAMPLE, true);
    phone.load(view, EXAMPLE);
    assert_eq!(
        phone.rows(),
        rows(
            &[page(FIXTURE, None, "", true)],
            &[event(FIXTURE, None, "new")],
            &[tree(FIXTURE, FIXTURE, "tab")],
            Some(FIXTURE),
        ),
        "the old navigation's redirect must not complete the typed load",
    );

    phone.load(view, SLOW);
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(SLOW, Some(FIXTURE), "", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(SLOW, Some(FIXTURE), "new"),
            ],
            &[tree(FIXTURE, SLOW, "tab")],
            Some(SLOW),
        )
    );
}

#[test]
fn review_late_start_after_the_successor_commits_is_inert() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(SLOW, AddressScope::ThisTree);
    phone.type_address(SCRIPT, AddressScope::ThisTree);
    phone.load(view, SCRIPT);
    let committed = phone.rows();

    phone.load(view, SLOW);

    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn review_an_issued_traversal_waits_for_the_expected_position() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.type_address(EXAMPLE, AddressScope::ThisTree);
    phone.load(view, EXAMPLE);
    let pages = phone.ids(EXAMPLE);
    let committed = phone.rows();

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.start(view, EXAMPLE);
    phone.history_changed(view);
    assert_eq!(phone.rows(), committed, "the current index is still 1");

    phone.history_go_to(view, 0);
    assert_eq!(phone.event_pages(), [pages[0], pages[1], pages[0]]);
}

#[test]
fn review_page_initiated_back_restores_the_original_position() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    for address in [SCRIPT, SPA, SCRIPT] {
        phone.type_address(address, AddressScope::ThisTree);
        phone.load(view, address);
    }
    let scripts = phone.ids(SCRIPT);
    let mut expected = phone.rows();
    expected.events.push(event(SCRIPT, Some(SCRIPT), "return"));

    phone.start(view, SCRIPT);
    phone.history_go_to(view, 1);

    assert_eq!(phone.event_pages().last(), Some(&scripts[0]));
    assert_eq!(phone.rows(), expected);
}

#[test]
fn review_back_through_a_fragment_leaves_the_store_untouched() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let original = phone.rows();
    phone.press(view);
    phone.history_push(view, "https://canopy-spike.invalid/#section");

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.history_go_to(view, 0);

    assert_eq!(phone.rows(), original);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn review_typed_fragment_finishes_without_a_cross_document_start() {
    let anchor = "https://canopy-spike.invalid/#section";
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let original = phone.rows();

    phone.type_address(anchor, AddressScope::ThisTree);
    phone.history_push(view, anchor);

    assert_eq!(phone.rows(), original);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn review_a_link_tap_cannot_also_authorize_its_destination_routes() {
    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.load(view, YOUTUBE);
    phone.tap(view, SHORT);
    let committed = phone.rows();

    phone.history_push(view, INSIDE_WINDOW);
    phone.history_push(view, NEXT_SHORT);

    assert_eq!(phone.rows(), committed);
}

#[test]
fn review_location_replace_creates_one_child_and_drops_the_old_slot() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);

    phone.request(view, SCRIPT, false);
    phone.start(view, SCRIPT);
    phone.history_replace(view, SCRIPT);
    phone.history_changed(view);
    phone.finish(view, SCRIPT);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(SCRIPT, Some(FIXTURE), "", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(SCRIPT, Some(FIXTURE), "new"),
            ],
            &[tree(FIXTURE, SCRIPT, "tab")],
            Some(SCRIPT),
        )
    );
    assert_eq!(issue_of(&phone.back()).1, Operation::LoadUrl(url(FIXTURE)));
}

#[test]
fn review_same_slot_reload_records_one_reload_of_the_same_visit() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let mut expected = phone.rows();
    expected
        .events
        .push(event(FIXTURE, Some(FIXTURE), "reload"));

    phone.start(view, FIXTURE);
    phone.history_changed(view);
    phone.history_changed(view);
    phone.finish(view, FIXTURE);

    assert_eq!(phone.rows(), expected);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn review_title_before_history_survives_the_commit() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.start(view, EXAMPLE);
    phone.title(view, EXAMPLE, "Example Domain");
    phone.history_push(view, EXAMPLE);
    phone.finish(view, EXAMPLE);

    assert_eq!(
        phone.rows(),
        rows(
            &[page(EXAMPLE, None, "Example Domain", true)],
            &[event(EXAMPLE, None, "new")],
            &[tree(EXAMPLE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
}

#[test]
fn review_failed_reload_cannot_overwrite_the_good_title() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.title(view, EXAMPLE, "Example Domain");
    let committed = phone.rows();

    phone.start(view, EXAMPLE);
    phone.fail(view, EXAMPLE);
    phone.finish(view, EXAMPLE);
    phone.history_changed(view);
    phone.title(view, EXAMPLE, "Webpage not available");

    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, failed(EXAMPLE));
}

#[test]
fn review_traversal_error_keeps_the_selection_and_can_be_retried() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.tap(view, SCRIPT);
    let mut expected = phone.rows();

    phone.back();
    phone.ack();
    phone.start(view, FIXTURE);
    phone.fail(view, FIXTURE);
    phone.finish(view, FIXTURE);
    phone.history_go_to(view, 0);
    phone.title(view, FIXTURE, "Webpage not available");
    assert_eq!(phone.rows(), expected);
    assert_eq!(phone.showing().status, failed(FIXTURE));

    phone.start(view, FIXTURE);
    phone.history_changed(view);
    phone.title(view, FIXTURE, "Recovered");
    phone.finish(view, FIXTURE);
    expected.pages[0].2 = "Recovered".into();
    expected.events.push(event(FIXTURE, Some(SCRIPT), "return"));
    expected.trees[0] = tree(FIXTURE, FIXTURE, "tab");
    expected.current = Some(FIXTURE.into());
    assert_eq!(phone.rows(), expected);
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn review_error_history_cannot_be_bound_to_a_good_visit_during_the_next_load() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);

    phone.type_address(NO_HOST, AddressScope::ThisTree);
    phone.start(view, NO_HOST);
    phone.fail(view, NO_HOST);
    phone.finish(view, NO_HOST);
    phone.type_address(SCRIPT, AddressScope::ThisTree);
    phone.history_push(view, NO_HOST);
    phone.load(view, SCRIPT);
    let committed = phone.rows();

    let (_, operation) = issue_of(&phone.back());
    assert_eq!(phone.rows(), committed);
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
}

#[test]
fn review_a_hidden_redirected_root_gets_a_state_row_and_an_event() {
    let mut phone = Phone::new();
    let first = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(first, FIXTURE);
    let second = phone.type_address(REDIRECT, AddressScope::NewTree);
    phone.send(Input::OpenTree {
        tree: TreeId(phone.id(FIXTURE)),
        page: None,
    });
    phone.request(second, EXAMPLE, true);
    phone.load(second, EXAMPLE);

    let pages = [page(FIXTURE, None, "", true), page(EXAMPLE, None, "", true)];
    let trees = [tree(FIXTURE, FIXTURE, "tab"), tree(EXAMPLE, EXAMPLE, "tab")];
    assert_eq!(
        phone.rows(),
        rows(
            &pages,
            &[event(FIXTURE, None, "new")],
            &trees,
            Some(FIXTURE)
        ),
        "a hidden commit records no arrival",
    );

    phone.send(Input::OpenTree {
        tree: TreeId(phone.id(EXAMPLE)),
        page: None,
    });
    assert_eq!(phone.showing().view, second);
    assert_eq!(
        phone.rows(),
        rows(
            &pages,
            &[
                event(FIXTURE, None, "new"),
                event(EXAMPLE, Some(FIXTURE), "return"),
            ],
            &trees,
            Some(EXAMPLE),
        ),
        "showing the page records its arrival",
    );
}

#[test]
fn review_later_refuses_an_offer_after_leaving_and_returning_to_the_same_visit() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let update = phone.send(Input::OfferLink {
        from: phone.here(FIXTURE),
        url: url(SPA),
        text: "Later".into(),
    });
    let [ChromeEffect::LinkSheet(offer)] = &update.chrome[..] else {
        panic!("expected a link sheet");
    };
    phone.tap(view, SCRIPT);
    phone.back();
    phone.ack();
    phone.start(view, FIXTURE);
    phone.history_go_to(view, 0);
    let committed = phone.rows();

    phone.send(Input::ChooseLink {
        offer: offer.id,
        choice: LinkChoice::Later,
    });

    assert_eq!(phone.rows(), committed);
}

#[test]
fn review_detach_resume_keeps_rows_and_ignores_every_old_callback() {
    let mut phone = Phone::new();
    let old = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(old, FIXTURE);
    phone.tap(old, SCRIPT);
    phone.send(Input::DetachHost);
    let mut expected = phone.rows();

    phone.send(Input::Resume);
    let (fresh, operation) = phone.ack().pop().unwrap();
    assert_ne!(old, fresh);
    assert_eq!(operation, Operation::LoadUrl(url(SCRIPT)));
    for observation in [
        Observation::Requested {
            url: url(REDIRECT),
            redirect: true,
        },
        Observation::Started { url: url(SCRIPT) },
        Observation::Title {
            url: url(SCRIPT),
            title: "Obsolete title".into(),
        },
        Observation::Finished { url: url(SCRIPT) },
        Observation::Failed {
            url: url(SCRIPT),
            reason: FailureReason::Unknown,
        },
        Observation::HistoryChanged {
            url: url(SCRIPT),
            history: EngineHistory::new(vec![url(FIXTURE), url(SCRIPT)], 1).unwrap(),
        },
    ] {
        assert_eq!(phone.observe(old, observation), Update::default());
    }
    assert_eq!(phone.send(Input::ViewLost(old)), Update::default());
    assert_eq!(phone.rows(), expected);

    phone.load(fresh, SCRIPT);
    expected.events.push(event(SCRIPT, Some(SCRIPT), "reload"));
    assert_eq!(phone.rows(), expected);
}

#[test]
fn review_renderer_loss_in_both_views_preserves_the_shown_tree_under_a_reduced_cap() {
    let mut phone = Phone::new();
    let hidden = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(hidden, EXAMPLE);
    let shown = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(shown, FIXTURE);
    let mut expected = phone.rows();

    let restored = phone.send(Input::ViewLost(shown));
    let (fresh, operation) = issue_of(&restored);
    assert_ne!(fresh, shown);
    assert_eq!(operation, Operation::LoadUrl(url(FIXTURE)));
    assert_eq!(
        phone.send(Input::LiveLimit(1)).engine,
        [EngineEffect::Retire(hidden)]
    );
    assert_eq!(phone.send(Input::ViewLost(hidden)), Update::default());
    assert_eq!(phone.rows(), expected);
    phone.ack();
    phone.load(fresh, FIXTURE);

    expected
        .events
        .push(event(FIXTURE, Some(FIXTURE), "reload"));
    assert_eq!(phone.rows(), expected);
    assert_eq!(phone.showing().view, fresh);
}

#[test]
fn review_redirect_cannot_commit_history_for_its_original_address() {
    let mut phone = Phone::new();
    let view = phone.type_address(REDIRECT, AddressScope::NewTree);
    phone.load(view, REDIRECT);
    let committed = phone.rows();

    phone.type_address(REDIRECT, AddressScope::ThisTree);
    phone.request(view, EXAMPLE, true);
    phone.start(view, EXAMPLE);
    phone.history_changed(view);
    assert_eq!(phone.rows(), committed);

    phone.history_push(view, EXAMPLE);
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(REDIRECT, None, "", true),
                page(EXAMPLE, Some(REDIRECT), "", true),
            ],
            &[
                event(REDIRECT, None, "new"),
                event(EXAMPLE, Some(REDIRECT), "new"),
            ],
            &[tree(REDIRECT, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
}

#[test]
fn review_replacing_a_view_never_exceeds_the_live_cap() {
    let mut phone = Phone::new();
    let first = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(first, FIXTURE);
    let second = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(second, EXAMPLE);
    let committed = phone.rows();

    let update = phone.send(Input::Address {
        text: SLOW.into(),
        scope: AddressScope::NewTree,
    });
    let mut live = 2;
    for effect in &update.engine {
        match effect {
            EngineEffect::Mount(_) => live += 1,
            EngineEffect::Retire(_) => live -= 1,
            _ => {}
        }
        assert!(live <= 2, "exceeded the live cap: {:?}", update.engine);
    }
    assert_eq!(phone.rows(), committed);
}

#[test]
fn a_replaced_entry_keeps_the_pages_after_it() {
    let (a, b, c) = (
        "https://example.org/a",
        "https://example.org/b",
        "https://example.org/c",
    );
    let mut phone = Phone::new();
    let view = phone.type_address(a, AddressScope::NewTree);
    phone.load(view, a);
    phone.tap(view, b);
    phone.tap(view, c);
    phone.back();
    phone.ack();
    phone.start(view, b);
    phone.history_go_to(view, 1);

    // b replaces its own entry, then the page goes forward by itself.
    phone.history_replace(view, "https://example.org/b#part");
    phone.start(view, c);
    phone.history_go_to(view, 2);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(a, None, "", true),
                page(b, Some(a), "", true),
                page(c, Some(b), "", true),
            ],
            &[
                event(a, None, "new"),
                event(b, Some(a), "new"),
                event(c, Some(b), "new"),
                event(b, Some(c), "return"),
                event(c, Some(b), "return"),
            ],
            &[tree(a, c, "tab")],
            Some(c),
        )
    );
}

#[test]
fn a_failed_new_tree_plants_its_root_when_the_page_retries() {
    let mut phone = Phone::new();
    let view = phone.type_address(NO_HOST, AddressScope::NewTree);
    phone.start(view, NO_HOST);
    phone.fail(view, NO_HOST);
    phone.finish(view, NO_HOST);
    phone.history_push(view, NO_HOST);
    phone.title(view, NO_HOST, "Webpage not available");
    assert_eq!(phone.rows(), rows(&[], &[], &[], None));
    assert_eq!(phone.showing().status, failed(NO_HOST));

    // The error page's reload button, once the host answers.
    phone.start(view, NO_HOST);
    phone.history_changed(view);
    phone.title(view, NO_HOST, "Back online");

    assert_eq!(
        phone.rows(),
        rows(
            &[page(NO_HOST, None, "Back online", true)],
            &[event(NO_HOST, None, "new")],
            &[tree(NO_HOST, NO_HOST, "tab")],
            Some(NO_HOST),
        )
    );
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn retry_reopens_the_failed_address_and_preserves_its_parent() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(NO_HOST, AddressScope::ThisTree);
    phone.start(view, NO_HOST);
    phone.fail(view, NO_HOST);
    phone.history_push(view, NO_HOST);

    phone.send(Input::Retry {
        view,
        url: url(NO_HOST),
    });
    assert_eq!(phone.ack(), vec![(view, Operation::LoadUrl(url(NO_HOST)))]);
    phone.start(view, NO_HOST);
    phone.history_changed(view);
    phone.title(view, NO_HOST, "Back online");
    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(NO_HOST, Some(FIXTURE), "Back online", true)
            ],
            &[
                event(FIXTURE, None, "new"),
                event(NO_HOST, Some(FIXTURE), "new")
            ],
            &[tree(FIXTURE, NO_HOST, "tab")],
            Some(NO_HOST),
        )
    );
}

#[test]
fn the_first_history_change_of_any_kind_spends_the_press() {
    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.load(view, YOUTUBE);
    let committed = phone.rows();

    // The tap changed the page's own entry; the route after it is the page's.
    phone.at(10_000).press(view);
    phone
        .at(10_100)
        .history_replace(view, "https://m.youtube.com/?tab=shorts");
    phone.at(10_200).history_push(view, SHORT);

    assert_eq!(phone.rows(), committed);
}

#[test]
fn back_taken_from_a_view_no_longer_shown_does_nothing() {
    let (a, a2, b) = (
        "https://example.org/a",
        "https://example.org/a2",
        "https://other.example/b",
    );
    let mut phone = Phone::new();
    let first = phone.type_address(a, AddressScope::NewTree);
    phone.load(first, a);
    phone.tap(first, a2);
    let history = phone.history(first);
    let second = phone.type_address(b, AddressScope::NewTree);
    phone.load(second, b);
    let committed = phone.rows();

    // Back was pressed on the first tree before the second one was shown.
    let update = phone.send(Input::Back {
        view: first,
        history,
    });

    assert_eq!(update, Update::default());
    assert_eq!(phone.rows(), committed);
}

#[test]
fn a_reload_of_a_document_canopy_did_not_record_writes_nothing() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(SLOW, AddressScope::ThisTree);
    phone.type_address(SCRIPT, AddressScope::ThisTree);
    phone.load(view, SCRIPT);
    phone.load(view, SLOW);
    let committed = phone.rows();

    phone.start(view, SLOW);
    phone.history_changed(view);

    assert_eq!(phone.rows(), committed);
}

#[test]
fn a_page_going_back_by_itself_during_a_load_keeps_the_entry_page() {
    let typed = "https://example.org/typed";
    let mut phone = Phone::new();
    let view = phone.type_address(YOUTUBE, AddressScope::NewTree);
    phone.load(view, YOUTUBE);
    phone.at(43_000).press(view);
    phone.at(43_272).history_push(view, SHORT);
    phone.type_address(typed, AddressScope::ThisTree);
    // The page goes back inside its document while the typed address loads.
    phone.history_go_to(view, 0);
    phone.load(view, typed);

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.start(view, YOUTUBE);
    phone.history_go_to(view, 0);

    assert_eq!(phone.event_pages().last(), Some(&phone.id(YOUTUBE)));
}

fn typed_child(root: &str, typed: &str) -> Rows {
    rows(
        &[
            page(root, None, "", true),
            page(typed, Some(root), "", true),
        ],
        &[event(root, None, "new"), event(typed, Some(root), "new")],
        &[tree(root, typed, "tab")],
        Some(typed),
    )
}

#[test]
fn a_redirect_before_the_host_takes_a_load_belongs_to_another() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let committed = phone.rows();

    phone.send(Input::Address {
        text: SLOW.into(),
        scope: AddressScope::ThisTree,
    });
    phone.request(view, EXAMPLE, true);
    phone.ack();
    phone.load(view, EXAMPLE);
    assert_eq!(phone.rows(), committed);

    phone.load(view, SLOW);
    assert_eq!(phone.rows(), typed_child(FIXTURE, SLOW));
}

#[test]
fn a_start_before_the_host_takes_a_load_belongs_to_another() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let committed = phone.rows();

    phone.send(Input::Address {
        text: SCRIPT.into(),
        scope: AddressScope::ThisTree,
    });
    phone.load(view, SCRIPT);
    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, Status::Loading(url(SCRIPT)));

    phone.ack();
    phone.load(view, SCRIPT);
    assert_eq!(phone.rows(), typed_child(FIXTURE, SCRIPT));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn a_tap_before_the_host_takes_a_typed_address_leaves_the_address() {
    let (tapped, typed) = ("https://example.org/tapped", "https://example.org/typed");
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);

    phone.send(Input::Address {
        text: typed.into(),
        scope: AddressScope::ThisTree,
    });
    phone.press(view);
    phone.request(view, tapped, false);
    phone.ack();
    phone.load(view, typed);

    assert_eq!(phone.rows(), typed_child(EXAMPLE, typed));
}

#[test]
fn a_start_a_replaced_navigation_could_own_is_no_form_post() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let committed = phone.rows();

    // A second tap replaced the first, then the page posted a form. The document that
    // starts at the first tap's address could be either.
    phone.press(view);
    phone.request(view, SCRIPT, false);
    phone.press(view);
    phone.request(view, SPA, false);
    phone.observe(view, Observation::FormPost);
    phone.load(view, SCRIPT);

    assert_eq!(phone.rows(), committed);
}

#[test]
fn a_replaced_load_casts_no_doubt_on_later_redirects() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(SLOW, AddressScope::ThisTree);
    phone.type_address(SCRIPT, AddressScope::ThisTree);
    phone.load(view, SCRIPT);

    phone.press(view);
    phone.request(view, REDIRECT, false);
    phone.request(view, EXAMPLE, true);
    phone.load(view, EXAMPLE);

    assert_eq!(
        phone.rows(),
        rows(
            &[
                page(FIXTURE, None, "", true),
                page(SCRIPT, Some(FIXTURE), "", true),
                page(EXAMPLE, Some(SCRIPT), "", true),
            ],
            &[
                event(FIXTURE, None, "new"),
                event(SCRIPT, Some(FIXTURE), "new"),
                event(EXAMPLE, Some(SCRIPT), "new"),
            ],
            &[tree(FIXTURE, EXAMPLE, "tab")],
            Some(EXAMPLE),
        )
    );
}

#[test]
fn later_works_on_the_page_once_a_tap_replaces_a_typed_address() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(SLOW, AddressScope::ThisTree);
    // The tap replaces the typed address before it starts, and the page stays on screen.
    phone.press(view);
    phone.request(view, SCRIPT, false);

    let waiting = phone.later(FIXTURE, SPA, "spa");

    assert_eq!(phone.id(SPA), waiting);
}

#[test]
fn a_tapped_page_committing_after_a_typed_address_leaves_the_address() {
    let (tapped, typed) = ("https://example.org/tapped", "https://example.org/typed");
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.press(view);
    phone.request(view, tapped, false);
    phone.start(view, tapped);
    // The person typed an address between the tapped page's start and its history notice.
    phone.type_address(typed, AddressScope::ThisTree);
    phone.history_push(view, tapped);
    phone.load(view, typed);

    assert_eq!(phone.rows(), typed_child(EXAMPLE, typed));
}

#[test]
fn a_reload_racing_a_typed_address_leaves_the_address() {
    let typed = "https://example.org/typed";
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.type_address(typed, AddressScope::ThisTree);
    // The page reloads itself before the typed address starts.
    phone.start(view, EXAMPLE);
    phone.history_changed(view);
    phone.load(view, typed);

    assert_eq!(phone.rows(), typed_child(EXAMPLE, typed));
}

#[test]
fn a_load_refused_before_it_starts_leaves_an_error_page() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    let committed = phone.rows();
    phone.type_address(NO_HOST, AddressScope::ThisTree);

    // Not in a log: the host refused a certificate, then the engine shows its error page.
    phone.fail(view, NO_HOST);
    assert_eq!(phone.showing().status, failed(NO_HOST));
    phone.start(view, NO_HOST);
    phone.history_push(view, NO_HOST);
    phone.title(view, NO_HOST, "Webpage not available");

    assert_eq!(phone.rows(), committed);
    assert_eq!(phone.showing().status, failed(NO_HOST));
}

#[test]
fn back_skips_the_entries_of_a_document_canopy_did_not_record() {
    let next = "https://httpbingo.org/next";
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(SLOW, AddressScope::ThisTree);
    phone.type_address(SCRIPT, AddressScope::ThisTree);
    phone.load(view, SCRIPT);
    // A late start: nothing is recorded for the slow page, which then moves within itself
    // and links on.
    phone.load(view, SLOW);
    phone.history_push(view, "https://httpbingo.org/delay/3#part");
    phone.tap(view, next);

    let (_, operation) = issue_of(&phone.back());

    assert!(matches!(operation, Operation::Traverse { index: 1, .. }));
}

#[test]
fn an_issued_traversal_without_a_start_waits_for_its_index() {
    let mut phone = Phone::new();
    let view = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(view, EXAMPLE);
    phone.type_address(EXAMPLE, AddressScope::ThisTree);
    phone.load(view, EXAMPLE);
    let pages = phone.ids(EXAMPLE);
    let committed = phone.rows();

    let (_, operation) = issue_of(&phone.back());
    assert!(matches!(operation, Operation::Traverse { index: 0, .. }));
    phone.ack();
    phone.history_changed(view);
    assert_eq!(phone.rows(), committed, "the current index is still 1");

    phone.history_go_to(view, 0);
    assert_eq!(phone.event_pages(), [pages[0], pages[1], pages[0]]);
}

#[test]
fn a_typed_address_the_page_routes_to_first_still_loads() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(SPA, AddressScope::ThisTree);
    // The page routes itself to the same address before the typed load starts.
    phone.history_push(view, SPA);
    phone.load(view, SPA);

    assert_eq!(phone.rows(), typed_child(FIXTURE, SPA));
    assert_eq!(phone.showing().status, Status::Ready);
}

#[test]
fn later_works_after_a_typed_fragment() {
    let anchor = "https://canopy-spike.invalid/#section";
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    phone.type_address(anchor, AddressScope::ThisTree);
    phone.history_push(view, anchor);

    let waiting = phone.later(FIXTURE, SPA, "spa");

    assert_eq!(phone.id(SPA), waiting);
}

#[test]
fn the_tree_list_follows_tab_order_and_marks_the_tree_on_screen() {
    let mut phone = Phone::new();
    assert!(phone.views.trees().unwrap().is_empty());
    let first = phone.type_address(BONSAI, AddressScope::NewTree);
    phone.load(first, BONSAI);
    let second = phone.type_address(EXAMPLE, AddressScope::NewTree);
    phone.load(second, EXAMPLE);
    phone.later(EXAMPLE, "https://example.org/one", "one");

    let trees = phone.views.trees().unwrap();
    let summary: Vec<_> = trees
        .iter()
        .map(|card| {
            (
                card.resting.url.as_str(),
                card.pages,
                card.waiting,
                card.here,
            )
        })
        .collect();
    assert_eq!(summary, [(BONSAI, 1, 0, false), (EXAMPLE, 2, 1, true)]);
    assert_eq!(trees[1].tree.id.root(), phone.id(EXAMPLE));
}

fn failed(at: &str) -> Status {
    Status::Failed(Failure {
        url: url(at),
        reason: FailureReason::Unknown,
    })
}

#[cfg(feature = "content-blocking")]
mod blocking;
mod discovery;
mod lifecycle;
mod listener;
mod memory;
mod pane;
mod phase2;
mod round2;
mod sync;
mod tabs;

#[test]
fn start_page_keeps_new_paths_in_the_tree_and_obeys_the_selected_pin() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let root = phone.id(FIXTURE);
    let tree = phone.showing().tree.as_ref().unwrap().id;
    phone.send(Input::PageAct {
        page: root,
        act: PageAct::Keep,
    });
    assert!(phone.showing().pinned);
    phone.tap(view, SCRIPT);
    assert_eq!(phone.views.start().unwrap().pins[0].id, root);
    let scope = AddressScope::Branch { tree, parent: None };
    let other = phone.type_address(BONSAI, scope);
    assert_ne!(other, view);
    phone.load(other, BONSAI);
    let second = phone.id(BONSAI);
    assert_eq!(phone.frame.as_ref().unwrap().open_trees, 1);
    let outline = phone.views.outline(Some(tree), "").unwrap();
    assert_eq!(outline.iter().filter(|p| p.parent.is_none()).count(), 2);
    assert!(outline
        .iter()
        .any(|p| p.page.id == second && p.parent.is_none()));
    let results = phone.views.outline(None, "script").unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].parent, Some(root));
    let child = phone.type_address(
        CUTTING,
        AddressScope::Branch {
            tree,
            parent: Some(root),
        },
    );
    phone.load(child, CUTTING);
    assert_eq!(
        phone.views.outline(None, "cutting").unwrap()[0].parent,
        Some(root)
    );
    phone.send(Input::CloseTab(second));
    let stale = phone.views.send(Input::Address {
        scope: AddressScope::Branch {
            tree,
            parent: Some(second),
        },
        text: EXAMPLE.into(),
    });
    assert!(matches!(stale, Err(Error::Gone(_))));
    assert_eq!(phone.views.trees().unwrap().len(), 1);
}

#[test]
fn close_branch_skips_pins_advances_to_unread_and_undo_returns_to_leaf() {
    let mut phone = Phone::new();
    let view = phone.type_address(FIXTURE, AddressScope::NewTree);
    phone.load(view, FIXTURE);
    let root = phone.id(FIXTURE);
    let waiting = phone.later(FIXTURE, EXAMPLE, "Next up");
    phone.send(Input::PageAct {
        page: root,
        act: PageAct::Keep,
    });
    phone.tap(view, SCRIPT);
    phone.tap(view, SPA);
    let here = phone.id(SPA);
    let tree = phone.showing().tree.as_ref().unwrap().id;
    assert!(phone.showing().can_close_branch);
    assert_eq!(phone.showing().next.as_ref().unwrap().page.id, waiting);
    assert_eq!(phone.showing().next.as_ref().unwrap().waiting, 1);
    assert!(phone
        .send(Input::CloseBranch { expected: root })
        .engine
        .is_empty());
    let update = phone.send(Input::CloseBranch { expected: here });
    let [ChromeEffect::Undoable(undo)] = &update.chrome[..] else {
        panic!("{update:?}")
    };
    let [(next_view, Operation::LoadUrl(next))] = &phone.ack()[..] else {
        panic!("no load")
    };
    assert_eq!(next.as_str(), EXAMPLE);
    phone.load(*next_view, EXAMPLE);
    assert!(phone.showing().next.is_none());
    assert_eq!(phone.views.outline(Some(tree), "").unwrap().len(), 2);
    assert_eq!(phone.showing().pages, 2);
    assert_eq!(phone.views.trees().unwrap()[0].pages, 2);
    phone.send(Input::Undo(undo.token));
    let [(reopened, Operation::LoadUrl(target))] = &phone.ack()[..] else {
        panic!("no undo")
    };
    assert_eq!(target.as_str(), SPA);
    phone.load(*reopened, SPA);
    assert_eq!(phone.showing().page.as_ref().unwrap().id, here);
    assert_eq!(phone.views.outline(Some(tree), "").unwrap().len(), 4);
}
