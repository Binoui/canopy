mod canopy;
pub use canopy::Layout as CanopyLayout;
mod history;
mod index;

use super::{
    days::{Calendar, LocalCalendar},
    tree_card::{self, Act},
    ChromeFrame,
};
use crate::browser::TreeId;
use anyhow::{bail, Context, Result};
use index::Index;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Room {
    width: f64,
    height: f64,
}
impl Room {
    fn parse(m: &Value) -> Result<Self> {
        let dimension = |key| {
            m[key]
                .as_f64()
                .filter(|v| v.is_finite() && *v >= 1.)
                .context("Missing map room")
        };
        Ok(Self {
            width: dimension("width")?,
            height: dimension("height")?,
        })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    Canopy,
    History,
}
impl View {
    pub fn name(self) -> &'static str {
        match self {
            Self::Canopy => "canopy",
            Self::History => "history",
        }
    }
}
#[derive(Debug)]
pub(super) enum Input {
    Open {
        view: View,
        room: Room,
        tree: Option<TreeId>,
    },
    Room(Room),
    Close,
    Show(View),
    Find(String),
    Canopy(canopy::Input),
    History(history::Input),
    Escape,
    Toggle(View),
    Act {
        tree: Option<TreeId>,
        act: Act,
    },
    ContinueHere(TreeId),
    ElsewherePage(crate::browser::VisitId),
    Undo(crate::browser::DeleteId),
}
impl Input {
    pub fn parse(m: &Value) -> Result<Self> {
        let view = || match m["view"].as_str() {
            Some("canopy") => Ok(View::Canopy),
            Some("history") => Ok(View::History),
            _ => bail!("Unknown forest view"),
        };
        Ok(match m["do"].as_str() {
            Some("act") => Self::Act {
                tree: m["tree"]
                    .as_str()
                    .map(|s| s.parse().map(TreeId))
                    .transpose()?,
                act: Act::parse(m["act"].as_str().unwrap_or_default())
                    .context("Unknown tree action")?,
            },
            Some("continue") => Self::ContinueHere(TreeId(
                m["tree"]
                    .as_str()
                    .context("Missing tree for Continue here")?
                    .parse()?,
            )),
            Some("elsewhere-page") => Self::ElsewherePage(
                m["id"]
                    .as_str()
                    .context("Missing page for elsewhere open")?
                    .parse()?,
            ),
            Some("undo") => Self::Undo(
                m["id"]
                    .as_str()
                    .context("Missing delete identity")?
                    .parse()?,
            ),
            Some("open") => Self::Open {
                view: view()?,
                room: Room::parse(m)?,
                tree: m["tree"]
                    .as_str()
                    .map(|s| s.parse().map(TreeId))
                    .transpose()?,
            },
            Some("room") => Self::Room(Room::parse(m)?),
            Some("close") => Self::Close,
            Some("show") => Self::Show(view()?),
            Some("toggle") => Self::Toggle(view()?),
            Some("escape") => Self::Escape,
            Some("find") => Self::Find(
                m["query"]
                    .as_str()
                    .context("Missing find query")?
                    .to_owned(),
            ),
            _ => {
                if let Some(i) = canopy::Input::parse(m)? {
                    Self::Canopy(i)
                } else if let Some(i) = history::Input::parse(m)? {
                    Self::History(i)
                } else {
                    bail!("Unknown forest input")
                }
            }
        })
    }
}
pub(super) enum Reply {
    Unchanged,
    Show(Value),
    Close,
    Act(super::ChromeIntent),
    Go(super::ChromeIntent),
    Return,
}
pub(super) struct ForestPane {
    calendar: Box<dyn Calendar>,
    state: State,
    pending_focus: Option<TreeId>,
}
enum State {
    Closed,
    Open(Open),
}
struct Open {
    shown: Shown,
    room: Room,
    sent: Option<Value>,
    undo: Option<(crate::browser::DeleteId, String)>,
}
enum Shown {
    Canopy(Box<canopy::State>),
    History(Box<history::State>),
}
impl Shown {
    fn new(view: View, page_windows: bool) -> Self {
        match view {
            View::Canopy if page_windows => Self::Canopy(Box::new(canopy::State::page_overview())),
            View::Canopy => Self::Canopy(Box::default()),
            View::History => Self::History(Box::default()),
        }
    }
    fn query(&self) -> &str {
        match self {
            Self::Canopy(t) => t.query(),
            Self::History(h) => h.query(),
        }
    }
    fn view(&self) -> View {
        match self {
            Self::Canopy(_) => View::Canopy,
            Self::History(_) => View::History,
        }
    }
}
impl Default for ForestPane {
    fn default() -> Self {
        Self {
            calendar: Box::new(LocalCalendar),
            state: State::Closed,
            pending_focus: None,
        }
    }
}
impl ForestPane {
    pub fn queue_archive_focus(&mut self, tree: TreeId) {
        self.pending_focus = Some(tree);
    }

    pub fn open_archive(&mut self, tree: TreeId, frame: &ChromeFrame) -> Reply {
        self.pending_focus = None;
        match &mut self.state {
            State::Open(open) => {
                match &mut open.shown {
                    Shown::Canopy(canopy) => canopy.focus_tree(tree),
                    Shown::History(_) => {
                        let mut canopy = Box::<canopy::State>::default();
                        canopy.focus_tree(tree);
                        open.shown = Shown::Canopy(canopy);
                    }
                }
                self.present(frame)
            }
            State::Closed => {
                self.pending_focus = Some(tree);
                Reply::Unchanged
            }
        }
    }

    pub fn input(&mut self, input: Input, frame: &ChromeFrame) -> Reply {
        if let Input::Act { tree, act } = input {
            let selected = match &self.state {
                State::Open(Open {
                    shown: Shown::History(c),
                    ..
                }) => c.selected(&Index::build(&frame.forest, &*self.calendar), &frame.forest),
                _ => None,
            };
            return tree
                .or(selected)
                .and_then(|id| frame.forest.tree(id))
                .and_then(|tree| tree_card::intent(tree, act))
                .map_or(Reply::Unchanged, |intent| {
                    if act == Act::Open {
                        Reply::Go(intent)
                    } else {
                        Reply::Act(intent)
                    }
                });
        }
        if let Input::ContinueHere(tree) = input {
            if frame.forest.tree(tree).is_some() {
                return Reply::Go(super::ChromeIntent::PlaceTree {
                    tree,
                    to: crate::browser::Move::Continue,
                });
            }
            return Reply::Unchanged;
        }
        if let Input::ElsewherePage(id) = input {
            if frame.forest.visit(id).is_some() {
                return Reply::Go(super::ChromeIntent::Restore(id));
            }
            return Reply::Unchanged;
        }
        if let Input::Undo(id) = input {
            return Reply::Act(super::ChromeIntent::UndoDelete(id));
        }
        match input {
            Input::Close => {
                self.state = State::Closed;
                self.pending_focus = None;
                return Reply::Act(super::ChromeIntent::ForgetDeleted);
            }
            Input::Open { view, room, tree } if matches!(self.state, State::Closed) => {
                let focus = tree.or_else(|| self.pending_focus.take());
                let mut shown = Shown::new(view, frame.page_windows);
                if let (Shown::Canopy(canopy), Some(tree)) = (&mut shown, focus) {
                    canopy.focus_tree(tree);
                }
                self.state = State::Open(Open {
                    shown,
                    room,
                    sent: None,
                    undo: None,
                })
            }
            Input::Open { .. } => {}
            _ => {
                if let State::Open(open) = &mut self.state {
                    match input {
                        Input::Show(view) => {
                            if open.shown.view() != view {
                                open.shown = Shown::new(view, frame.page_windows);
                            }
                        }
                        Input::Room(room) => open.room = room,
                        Input::Toggle(view) => {
                            if view == open.shown.view() {
                                return Reply::Close;
                            }
                            open.shown = Shown::new(view, frame.page_windows);
                        }
                        Input::Find(query) => match &mut open.shown {
                            Shown::Canopy(t) => {
                                t.find(query);
                            }
                            Shown::History(h) => {
                                let index = Index::build(&frame.forest, &*self.calendar);
                                let reply = h.input(
                                    history::Input::Find(query),
                                    &index,
                                    &frame.forest,
                                    &*self.calendar,
                                );
                                if !matches!(reply, Reply::Unchanged) {
                                    return reply;
                                }
                            }
                        },
                        Input::Escape => {
                            if !match &mut open.shown {
                                Shown::Canopy(t) => t.escape(),
                                Shown::History(h) => h.escape(),
                            } {
                                return Reply::Close;
                            }
                        }
                        Input::Canopy(i) => {
                            if let Shown::Canopy(t) = &mut open.shown {
                                let reply = t.input(i, frame, &*self.calendar);
                                if !matches!(reply, Reply::Unchanged) {
                                    return reply;
                                }
                            }
                        }
                        Input::History(i) => {
                            if let Shown::History(h) = &mut open.shown {
                                let index = Index::build(&frame.forest, &*self.calendar);
                                let reply = h.input(i, &index, &frame.forest, &*self.calendar);
                                if !matches!(reply, Reply::Unchanged) {
                                    return reply;
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        self.present(frame)
    }
    pub fn shows_canopy(&self) -> bool {
        matches!(&self.state, State::Open(open) if matches!(open.shown, Shown::Canopy(_)))
    }
    pub fn is_open(&self) -> bool {
        matches!(self.state, State::Open(_))
    }
    pub fn deleted(&mut self, id: Option<crate::browser::DeleteId>, text: String) {
        if let State::Open(open) = &mut self.state {
            open.undo = id.map(|id| (id, text));
        }
    }
    pub fn present(&mut self, frame: &ChromeFrame) -> Reply {
        let State::Open(open) = &mut self.state else {
            return Reply::Unchanged;
        };
        let index = matches!(open.shown, Shown::History(_))
            .then(|| Index::build(&frame.forest, &*self.calendar));
        let count = index.as_ref().map_or_else(
            || format!("{} open trees", frame.forest.tabs().len()),
            |index| {
                format!(
                    "{} tabs · {} saved for later · {} in history",
                    frame.forest.tabs().len(),
                    frame.forest.shelf().len(),
                    index.history.len()
                )
            },
        );
        let elsewhere = elsewhere_groups(frame);
        let value = json!({ "view": open.shown.view().name(), "query": open.shown.query(),
            "undo":open.undo.as_ref().map(|(id,text)|json!({"id":id.to_string(),"text":text,"label":"Undo"})),
            "count": count,
            "elsewhere": elsewhere,
            "canopy": match &open.shown {Shown::Canopy(t)=>Some(t.value(frame,open.room,&*self.calendar)),_=>None},
            "history": match &mut open.shown { Shown::History(c) => Some(c.value(&frame.forest, index.as_ref().unwrap(), &*self.calendar)), _ => None } });
        if open.sent.as_ref() == Some(&value) {
            return Reply::Unchanged;
        }
        open.sent = Some(value.clone());
        Reply::Show(value)
    }
}

fn elsewhere_groups(frame: &ChromeFrame) -> Vec<Value> {
    use std::collections::BTreeMap;
    let mut by_device: BTreeMap<crate::browser::DeviceId, Vec<&crate::forest::TreeSummary>> =
        BTreeMap::new();
    for tree in frame.forest.trees() {
        if let Some(device) = tree.place.open_elsewhere() {
            by_device.entry(device).or_default().push(tree);
        }
    }
    if by_device.is_empty() {
        return Vec::new();
    }
    let mut groups: Vec<_> = by_device
        .into_iter()
        .map(|(device, trees)| {
            let info = frame.sync_devices.get(&device);
            let name = info
                .map_or("Another device", |d| d.name.as_str())
                .to_owned();
            let last_seen = info.and_then(|d| d.last_seen_ms);
            (device, name, last_seen, trees)
        })
        .collect();
    groups.sort_by(|a, b| {
        b.2.unwrap_or(0)
            .cmp(&a.2.unwrap_or(0))
            .then_with(|| a.1.cmp(&b.1))
            .then_with(|| a.0.cmp(&b.0))
    });
    groups
        .into_iter()
        .map(|(device, name, last_seen, trees)| {
            let tree_values: Vec<Value> = trees
                .into_iter()
                .map(|tree| {
                    let mut waiting_pages = Vec::new();
                    let mut stack = vec![tree.id.root()];
                    while let Some(id) = stack.pop() {
                        if frame.forest.is_waiting(id) {
                            if let Some(visit) = frame.forest.visit(id) {
                                waiting_pages.push(json!({
                                    "id": id.to_string(),
                                    "title": visit.label(),
                                }));
                            }
                        }
                        stack.extend(frame.forest.children(id).iter().rev());
                    }
                    json!({
                        "id": tree.id.root().to_string(),
                        "title": tree.title,
                        "pages": super::view::plural(tree.page_count, "page"),
                        "waiting": tree.dot_count,
                        "waitingPages": waiting_pages,
                        "saved": matches!(tree.place, crate::browser::Place::Shelf { .. }),
                        "menu": tree_card::menu(tree),
                    })
                })
                .collect();
            json!({
                "device": device.to_string(),
                "name": name,
                "heading": format!("On {name}"),
                "lastSeen": last_seen.map(super::view::ago),
                "trees": tree_values,
            })
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{Browser, Snapshot, Spot, TreeState, VisitId};
    use crate::forest::ForestProjection;
    pub(super) fn fixture(count: usize, pages: usize) -> ChromeFrame {
        let dir = tempfile::tempdir().unwrap();
        let mut b = Browser::open(&dir.path().join("db")).unwrap();
        let id = b
            .add_roots(&[url::Url::parse("https://one.example/root").unwrap()])
            .unwrap()[0];
        let template = b.visit(id).unwrap();
        let mut visits = vec![];
        let mut states = vec![];
        let id =
            |n: usize| -> VisitId { ulid::Ulid::from(n as u128 + 1).to_string().parse().unwrap() };
        for t in 0..count {
            let root = id(t * pages);
            for p in 0..pages {
                let mut v = template.clone();
                v.id = id(t * pages + p);
                v.parent = (p > 0).then(|| id(t * pages + p - 1));
                v.created_at = (t * pages + p) as i64;
                v.title = format!("Page {t} {p}");
                v.url = url::Url::parse(&format!("https://site{}.example/{t}/{p}", p % 4)).unwrap();
                visits.push(v);
            }
            states.push(TreeState {
                root: TreeId(root),
                last_visit: id(t * pages + pages - 1),

                last_event_at: Some(t as i64 * 86_400_000),
                note: None,
                name: Some(format!("Tree {t}")),
                spot: if t == 0 {
                    crate::browser::Spot::Tab {
                        pinned: false,
                        position: 0,
                    }
                } else {
                    crate::browser::Spot::History {
                        settled_at: t as i64 * 86_400_000,
                    }
                },
            });
        }
        if states.len() > 1 {
            states[1..].reverse();
        }
        ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            forest: ForestProjection::from_snapshot(
                Snapshot {
                    visits,
                    current: Some(id(pages - 1)),
                },
                states,
            )
            .unwrap(),
            pending: None,
            page_area: Default::default(),
            mail: Default::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            loaded: Default::default(),
            live: Default::default(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: crate::browser::ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            files: vec![],
            sync_devices: Default::default(),
        }
    }
    pub(super) fn value(reply: Reply) -> Value {
        match reply {
            Reply::Show(v) => v,
            _ => panic!("Expected a paint"),
        }
    }
    pub(super) fn rows(v: &Value) -> Vec<&Value> {
        v["history"]["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["kind"] == "row")
            .collect()
    }
    pub(super) fn change(frame: &mut ChromeFrame, mutate: impl FnOnce(&mut Vec<TreeState>)) {
        let mut visits = vec![];
        let mut states = vec![];
        for tree in frame.forest.trees() {
            let mut stack = vec![tree.id.root()];
            while let Some(id) = stack.pop() {
                visits.push(frame.forest.visit(id).unwrap().clone());
                stack.extend(frame.forest.children(id));
            }
            states.push(TreeState {
                root: tree.id,
                last_visit: tree.last_visit,
                last_event_at: tree.last_event_at,
                note: None,
                name: Some(tree.title.clone()),
                spot: match tree.place {
                    crate::browser::Place::Tab { pinned } => Spot::Tab {
                        pinned,
                        position: 0,
                    },
                    crate::browser::Place::Elsewhere { device } => Spot::Elsewhere { device },
                    crate::browser::Place::Shelf { saved_at, open_on } => Spot::Shelf {
                        saved_at,
                        position: 0,
                        key: crate::browser::ShelfKey(String::from("V")),
                        open_on,
                    },
                    crate::browser::Place::History { settled_at } => Spot::History { settled_at },
                },
            });
        }
        mutate(&mut states);
        states.sort_by_key(|s| s.spot.order());
        frame.forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: frame.forest.current(),
            },
            states,
        )
        .unwrap();
    }
    #[test]
    fn input_rejects_unknown_actions_and_malformed_ids() {
        for m in [
            json!({"do":"wat"}),
            json!({"do":"show","view":"wat"}),
            json!({"do":"select","tree":"bad"}),
            json!({"do":"step","by":0}),
        ] {
            assert!(Input::parse(&m).is_err());
        }
    }
    #[test]
    fn canopy_shortcuts_switch_between_views_and_otherwise_close() {
        let f = fixture(3, 1);
        let mut p = ForestPane::default();
        p.input(
            Input::Open {
                view: View::Canopy,
                room: Room {
                    width: 1196.,
                    height: 600.,
                },
                tree: None,
            },
            &f,
        );
        let v = value(p.input(Input::Toggle(View::History), &f));
        assert_eq!(v["view"], "history");
        assert!(matches!(
            p.input(Input::Toggle(View::History), &f),
            Reply::Close
        ));
        assert_eq!(
            value(p.input(Input::Toggle(View::Canopy), &f))["view"],
            "canopy"
        );
        p.input(Input::Show(View::Canopy), &f);
        assert!(matches!(
            p.input(Input::Toggle(View::Canopy), &f),
            Reply::Close
        ));
    }

    #[test]
    fn elsewhere_trees_group_by_device_and_continue_here_moves_tree() {
        let mut f = fixture(2, 2);
        let other = crate::browser::DeviceId(ulid::Ulid::new());
        f.sync_devices.insert(
            other,
            crate::browser::ledger::SyncDeviceInfo {
                id: other,
                name: "Padman".into(),
                kind: crate::browser::ledger::DeviceKind::Desktop,
                last_seen_ms: Some(1_700_000_000_000),
                retired: false,
            },
        );
        let moved = f.forest.trees()[1].id;
        change(&mut f, |states| {
            let s = states.iter_mut().find(|s| s.root == moved).unwrap();
            s.spot = Spot::Elsewhere { device: other };
        });
        let mut p = ForestPane::default();
        let v = value(p.input(
            Input::Open {
                view: View::Canopy,
                room: Room {
                    width: 1196.,
                    height: 600.,
                },
                tree: None,
            },
            &f,
        ));
        let groups = v["elsewhere"].as_array().unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0]["heading"], "On Padman");
        assert_eq!(groups[0]["trees"][0]["id"], moved.root().to_string());

        let reply = p.input(Input::ContinueHere(moved), &f);
        assert!(matches!(
            reply,
            Reply::Go(super::super::ChromeIntent::PlaceTree {
                tree,
                to: crate::browser::Move::Continue,
            }) if tree == moved
        ));
    }

    #[test]
    fn open_archive_focuses_requested_tree_from_closed_or_history() {
        let mut f = fixture(2, 2);
        let second = f.forest.trees()[1].id;
        change(&mut f, |states| {
            let s = states.iter_mut().find(|s| s.root == second).unwrap();
            s.spot = Spot::Tab {
                pinned: false,
                position: 1,
            };
        });
        let mut p = ForestPane::default();
        p.queue_archive_focus(second);
        let opened = value(p.input(
            Input::Open {
                view: View::Canopy,
                room: Room {
                    width: 1196.,
                    height: 600.,
                },
                tree: None,
            },
            &f,
        ));
        assert_eq!(opened["view"], "canopy");
        assert_eq!(opened["canopy"]["focusedTree"], second.root().to_string());
        assert_eq!(
            opened["canopy"]["items"][0]["id"],
            second.root().to_string()
        );

        let first = f.forest.tabs()[0].id;
        p.input(Input::Show(View::History), &f);
        let switched = value(p.open_archive(first, &f));
        assert_eq!(switched["view"], "canopy");
        assert_eq!(switched["canopy"]["focusedTree"], first.root().to_string());
        assert_eq!(
            switched["canopy"]["items"][0]["id"],
            first.root().to_string()
        );
    }
}
