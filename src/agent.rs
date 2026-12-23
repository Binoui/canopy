//! The commands a program sends the running Canopy with `canopy session …`. One enum is the
//! command line's meaning and the socket's wire, so a command is one variant, one `parse`
//! arm, one `answer` arm and one `render` arm, all in this file.

mod switch;
pub use switch::Switch;

use std::{collections::HashSet, ffi::OsString, fmt::Write};

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;

use crate::{
    address,
    browser::{Browser, Capture, CaptureKind, Place, Planted, Stow, TreeId, VisitId},
    forest::{Dot, ForestProjection, TreeSummary},
    session::{self, Closed, Seen},
};

/// The longest page text an answer carries, in characters.
pub const TEXT_LIMIT: usize = 200_000;

/// What changes are refused with until the owner allows them.
pub(crate) const WRITES_OFF: &str = "Changing trees from the command line is off. \
     Turn it on in Canopy: Settings → Let agents change trees.";

/// What one `canopy session …` line asks of the running Canopy.
///
/// Reads and changes are separate types, so a change cannot be answered through the path
/// reads take, and every change passes the switch `answer_change` checks.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Ask {
    Look(Look),
    Change(Change),
}

/// Reads. Open to any program running as the user.
///
/// Wire: `{"query": <the command word>, …fields}`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case", deny_unknown_fields)]
pub enum Look {
    /// `canopy session [--text]`: what the window shows, and with `text` the shown page's
    /// visible text.
    Session {
        #[serde(default)]
        text: bool,
    },
    /// `canopy session search WORDS...`: past pages whose saved text, title, address or
    /// incoming link holds the words.
    Search { terms: String },
    /// `canopy session read PAGE [--capture ID]`: a page's text. Live when the window holds
    /// the page, else the text saved when it was read. With `capture`, exactly that saved
    /// text.
    Read {
        page: VisitId,
        #[serde(default)]
        capture: Option<i64>,
    },
    /// `canopy session tree PAGE`: every page of the tree `page` is in, wherever that tree
    /// is kept.
    Tree { page: VisitId },
}

/// Changes. Refused unless the owner turned on Settings → Let agents change trees. No
/// variant sets that switch, so no command line and no socket message can turn it on.
/// None of them raises the window, moves focus or changes the page on screen.
///
/// Wire: `{"query": <the command word>, …fields}`, as reads.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case", deny_unknown_fields)]
pub enum Change {
    /// `canopy session open URL... [--under PAGE]`: puts pages in the forest without showing
    /// them. Each address is a new tree at the end of the tabs, or with `under` a page that
    /// waits under that page as a middle-clicked link does.
    Open {
        urls: Vec<Url>,
        #[serde(default)]
        under: Option<VisitId>,
    },
    /// `canopy session name TREE NAME...`: names a tree. An empty name goes back to naming
    /// it after its pages.
    Name { tree: TreeId, name: String },
    /// `canopy session close TREE`: moves a tree to History.
    Close { tree: TreeId },
    /// `canopy session save TREE`: saves a tree for later.
    Save { tree: TreeId },
}

#[cfg(any(target_os = "linux", test))]
impl Change {
    /// The `query` of each variant above. `decode` reads a message that carries one of them
    /// as a change, so a mistake in it is named in that command's terms.
    const QUERIES: &'static [&'static str] = &["open", "name", "close", "save"];
}

/// A parsed command line.
#[derive(Debug, PartialEq)]
pub struct Call {
    pub ask: Ask,
    /// Print the answer as JSON instead of text.
    pub json: bool,
}

/// Reads the command line left once the options every `canopy` line takes (`--data-dir`,
/// `--help`) are out. `None` when it is not a `session` line, so it is a launch.
pub fn parse(words: &[OsString]) -> Option<Result<Call>> {
    let (word, rest) = words.split_first()?;
    (word.to_str() == Some("session")).then(|| Args::new(rest)?.call())
}

/// The words after `session`. Each reader takes what it needs and `call` refuses whatever
/// is left, so a flag of another command fails instead of being ignored.
struct Args<'a> {
    /// The command so far, for sentences: `canopy session`, then `canopy session tree`.
    line: String,
    rest: Vec<&'a str>,
}

impl<'a> Args<'a> {
    fn new(words: &'a [OsString]) -> Result<Self> {
        let rest = words
            .iter()
            .map(|word| {
                word.to_str().with_context(|| {
                    format!("Cannot read {}. It is not text.", word.to_string_lossy())
                })
            })
            .collect::<Result<_>>()?;
        Ok(Self {
            line: "canopy session".into(),
            rest,
        })
    }

    /// The match below is the only list of command words.
    fn call(mut self) -> Result<Call> {
        let json = self.flag("--json");
        let ask = match self.command() {
            None => Ask::Look(Look::Session {
                text: self.flag("--text"),
            }),
            Some("search") => Ask::Look(Look::Search {
                terms: self.words()?,
            }),
            Some("read") => {
                let capture = self.option(
                    "--capture",
                    "a saved text's id, as canopy session search prints it.",
                )?;
                Ask::Look(Look::Read {
                    page: self.page()?,
                    capture,
                })
            }
            Some("tree") => Ask::Look(Look::Tree { page: self.page()? }),
            Some("open") => {
                let under = self.option(
                    "--under",
                    "a page id, as canopy session --json prints them.",
                )?;
                Ask::Change(Change::Open {
                    urls: self.addresses()?,
                    under,
                })
            }
            Some("name") => Ask::Change(Change::Name {
                tree: self.tree()?,
                name: self.name()?,
            }),
            Some("close") => Ask::Change(Change::Close { tree: self.tree()? }),
            Some("save") => Ask::Change(Change::Save { tree: self.tree()? }),
            Some(other) => bail!("canopy session has no command {other}. Use --help."),
        };
        if let Some(extra) = self.rest.first() {
            bail!("{} does not take {extra}. Use --help.", self.line);
        }
        Ok(Call { ask, json })
    }

    /// The command word, when the line has one: the first word, unless it is a flag.
    fn command(&mut self) -> Option<&'a str> {
        let word = self.word()?;
        let _ = write!(self.line, " {word}");
        Some(word)
    }

    fn flag(&mut self, name: &str) -> bool {
        let before = self.rest.len();
        self.rest.retain(|word| *word != name);
        self.rest.len() < before
    }

    /// The next word that is not a flag.
    fn word(&mut self) -> Option<&'a str> {
        let at = self.rest.iter().position(|word| !word.starts_with("--"))?;
        Some(self.rest.remove(at))
    }

    /// Every word left that is not a flag, joined with spaces. At least one.
    fn words(&mut self) -> Result<String> {
        let mut words = Vec::new();
        while let Some(word) = self.word() {
            words.push(word);
        }
        if words.is_empty() {
            bail!("{} expects the words to look for.", self.line);
        }
        Ok(words.join(" "))
    }

    /// The value that follows the option `name`, wherever the option stands. `expects` ends
    /// the sentence that refuses a missing or unreadable value.
    fn option<T: std::str::FromStr>(&mut self, name: &str, expects: &str) -> Result<Option<T>> {
        let Some(at) = self.rest.iter().position(|word| *word == name) else {
            return Ok(None);
        };
        self.rest.remove(at);
        let value = (at < self.rest.len()).then(|| self.rest.remove(at));
        value
            .and_then(|value| value.parse().ok())
            .map(Some)
            .with_context(|| format!("{name} expects {expects}"))
    }

    /// Every word left that is not a flag, read as a launch reads an address. At least one.
    fn addresses(&mut self) -> Result<Vec<Url>> {
        let mut urls = Vec::new();
        while let Some(word) = self.word() {
            urls.push(address::from_command_line(word)?);
        }
        if urls.is_empty() {
            bail!("{} expects an address.", self.line);
        }
        Ok(urls)
    }

    fn page(&mut self) -> Result<VisitId> {
        let word = self
            .word()
            .with_context(|| format!("{} expects a page id.", self.line))?;
        word.parse().map_err(|_| {
            anyhow!("{word} is not a page id. Page ids are the ids canopy session --json prints.")
        })
    }

    /// The next word, which must be a tree's id. It comes first because a name may follow it.
    fn tree(&mut self) -> Result<TreeId> {
        if self.rest.is_empty() {
            bail!("{} expects a tree id.", self.line);
        }
        let word = self.rest.remove(0);
        word.parse().map_err(|_| {
            anyhow!(
                "{word} is not a tree id. A tree's id is the id of its first page, as canopy \
                 session --json prints it."
            )
        })
    }

    /// Every word left, joined with spaces. A word that starts with `--` is part of the name,
    /// except `--json` and the options `main.rs` takes out of every line before this runs
    /// (`-h`, `--help`, `--data-dir`, `--secret-store`, `--device-name`).
    fn name(&mut self) -> Result<String> {
        if self.rest.is_empty() {
            bail!(
                "{} expects a name. Pass \"\" to go back to the automatic name.",
                self.line
            );
        }
        Ok(std::mem::take(&mut self.rest).join(" "))
    }
}

/// What `answer` needs from the window. `Ui` implements it, and the tests implement it over
/// a store in a temp folder.
pub trait Host {
    /// The store and the window's state at this moment.
    fn look<T>(&self, read: impl FnOnce(&Browser, &Seen) -> Result<T>) -> Result<T>;
    /// The visible text of the page on screen, cut at `TEXT_LIMIT`.
    fn shown_text(&self, done: Box<dyn FnOnce(Result<String>)>);
    /// The visible text of `page`, cut at `TEXT_LIMIT`, when the window holds the page:
    /// shown, hidden in memory, or loaded in the background. `None` when it does not.
    /// Nothing is loaded or shown to answer.
    fn page_text(&self, page: VisitId, done: Box<dyn FnOnce(Option<Result<String>>)>);
    /// Settings → Let agents change trees.
    fn writes_on(&self) -> bool;
    /// Puts `urls` in the forest as `Browser::plant` does, and lets the window load the new
    /// waiting pages in the background. Nothing is shown, selected or focused.
    fn plant(&self, under: Option<VisitId>, urls: &[Url]) -> Result<Vec<Planted>>;
    /// Names `tree`. An empty name goes back to naming it after its pages.
    fn rename(&self, tree: TreeId, name: &str) -> Result<()>;
    /// Puts `tree` away as `Browser::stow_tree` does, and lets the window release the pages
    /// it held for that tree. Nothing lands, and a tree the screen touches is refused.
    fn stow(&self, tree: TreeId, to: Stow) -> Result<()>;
}

/// Answers `ask`, now or once a page has given its text. `done` runs exactly once.
pub fn answer(ask: Ask, host: &impl Host, done: impl FnOnce(Result<Value>) + 'static) {
    match ask {
        Ask::Look(look) => answer_look(look, host, done),
        Ask::Change(change) => done(answer_change(change, host)),
    }
}

fn answer_look(look: Look, host: &impl Host, done: impl FnOnce(Result<Value>) + 'static) {
    match look {
        Look::Session { text } => {
            let session = host.look(|_, seen| Ok(session::describe(seen)));
            let mut session = match session {
                Ok(session) if text && !session["shown"].is_null() => session,
                other => return done(other),
            };
            host.shown_text(Box::new(move |text| {
                match text {
                    Ok(text) => session["text"] = text.into(),
                    Err(error) => session["text_error"] = format!("{error:#}").into(),
                }
                done(Ok(session));
            }));
        }
        Look::Search { terms } => {
            done(host.look(|browser, seen| search_answer(browser, seen.forest, &terms)))
        }
        Look::Read { page, capture } => {
            let known = host.look(|browser, seen| Known::of(browser, seen.forest, page, capture));
            match known {
                Ok(known) if capture.is_none() => {
                    host.page_text(page, Box::new(move |live| done(known.read(live))))
                }
                Ok(known) => done(known.read(None)),
                Err(error) => done(Err(error)),
            }
        }
        Look::Tree { page } => done(host.look(|_, seen| tree_answer(seen, page))),
    }
}

/// Every change passes here, and the switch is checked before anything else.
fn answer_change(change: Change, host: &impl Host) -> Result<Value> {
    if !host.writes_on() {
        bail!(WRITES_OFF);
    }
    match change {
        Change::Open { urls, under } => {
            let planted = host.plant(under, &urls)?;
            host.look(|_, seen| planted_answer(seen.forest, &planted))
        }
        Change::Name { tree, name } => {
            host.look(|_, seen| a_tree(seen.forest, tree).map(drop))?;
            host.rename(tree, &name)?;
            host.look(|_, seen| a_tree(seen.forest, tree).map(summary))
        }
        Change::Close { tree } => put_away(host, tree, Stow::History),
        Change::Save { tree } => put_away(host, tree, Stow::Saved),
    }
}

fn put_away(host: &impl Host, tree: TreeId, to: Stow) -> Result<Value> {
    host.look(|_, seen| a_tree(seen.forest, tree).map(drop))?;
    host.stow(tree, to)?;
    host.look(|_, seen| a_tree(seen.forest, tree).map(summary))
}

/// What the store knows of a page before the page itself is asked for its text.
struct Known {
    /// `{"id","title","url","tree"}`.
    page: Value,
    dot: Option<Dot>,
    saved: Option<Capture>,
}

impl Known {
    /// `saved` is the saved text `capture` names, which must be this page's. Without
    /// `capture` it is the page's newest saved page text, else its newest saved selection.
    fn of(
        browser: &Browser,
        forest: &ForestProjection,
        page: VisitId,
        capture: Option<i64>,
    ) -> Result<Self> {
        let visit = forest.visit(page).with_context(|| no_page(page))?;
        let saved = match capture {
            Some(id) => {
                let saved = browser.capture(id)?;
                if saved.visit != page {
                    bail!(
                        "Saved text {id} belongs to page {}, not to {page}.",
                        saved.visit
                    );
                }
                Some(saved)
            }
            None => browser
                .saved_text_id(page)?
                .map(|id| browser.capture(id))
                .transpose()?,
        };
        Ok(Self {
            page: json!({
                "id": page.to_string(),
                "title": visit.label(),
                "url": visit.url.as_str(),
                "tree": tree_of(forest, page)?.id.root().to_string(),
            }),
            dot: forest.dot(page),
            saved,
        })
    }

    /// Live text wins, since it is the page as it is now. Saved text answers when the window
    /// does not hold the page or the page gave nothing. With neither, one sentence says why.
    fn read(self, live: Option<Result<String>>) -> Result<Value> {
        let (from, capture, text) = match (live, self.saved) {
            (Some(Ok(text)), _) if !text.trim().is_empty() => ("live", None, text),
            (_, Some(saved)) => {
                let from = match saved.kind {
                    CaptureKind::Page => "saved",
                    CaptureKind::Selection => "selection",
                };
                (from, Some(saved.id), saved.text)
            }
            (Some(Err(error)), None) => return Err(error),
            (Some(Ok(_)), None) => bail!("This page is loaded and shows no text."),
            (None, None) => match self.dot {
                Some(Dot::Queued { .. }) => bail!(
                    "This page is waiting and has not loaded yet. Read it again once canopy \
                     session tree marks it loaded."
                ),
                Some(Dot::Kept { .. }) => bail!(
                    "This page is kept for later and is not loaded now. It loads when the \
                     user opens it."
                ),
                None => bail!(
                    "Canopy kept no text for this page, and the page is not loaded now. It \
                     keeps text only for pages read while Settings → Remember pages is on."
                ),
            },
        };
        let mut answer = self.page;
        answer["from"] = from.into();
        answer["capture"] = capture.into();
        answer["text"] = text.into();
        Ok(answer)
    }
}

fn no_page(page: VisitId) -> anyhow::Error {
    anyhow!("Canopy has no page {page}.")
}

/// Where a tree is kept: a tab of this window, saved for later, in History, or open on
/// another device.
fn place_name(place: Place) -> &'static str {
    match place {
        Place::Tab { .. } => "open",
        Place::Shelf { .. } => "saved",
        Place::History { .. } => "history",
        Place::Elsewhere { .. } => "elsewhere",
    }
}

fn tree_of(forest: &ForestProjection, page: VisitId) -> Result<&TreeSummary> {
    forest
        .tree_of(page)
        .and_then(|tree| forest.tree(tree))
        .with_context(|| no_page(page))
}

/// One entry per page, in the store's order: best text match first, then the newest page
/// whose title, address or incoming link matches.
fn search_answer(browser: &Browser, forest: &ForestProjection, terms: &str) -> Result<Value> {
    let mut listed = HashSet::new();
    let mut pages = Vec::new();
    for hit in browser.search(terms)? {
        let (Some(visit), Ok(tree)) = (forest.visit(hit.visit), tree_of(forest, hit.visit)) else {
            continue;
        };
        if !listed.insert(hit.visit) {
            continue;
        }
        pages.push(json!({
            "id": hit.visit.to_string(),
            "title": hit.title,
            "url": visit.url.as_str(),
            "tree": tree.id.root().to_string(),
            "place": place_name(tree.place),
            "excerpt": hit.excerpt,
            "saved_text": hit.capture_id.is_some() || browser.saved_text_id(hit.visit)?.is_some(),
            "capture": hit.capture_id,
        }));
    }
    Ok(json!({ "terms": terms, "pages": pages }))
}

/// The pages `open` asked for, in the order of its addresses. `new` is false for an address
/// that was already under that page.
fn planted_answer(forest: &ForestProjection, planted: &[Planted]) -> Result<Value> {
    let pages = planted
        .iter()
        .map(|page| {
            let visit = forest.visit(page.id).with_context(|| no_page(page.id))?;
            Ok(json!({
                "id": page.id.to_string(),
                "tree": tree_of(forest, page.id)?.id.root().to_string(),
                "url": visit.url.as_str(),
                "new": page.new,
            }))
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({ "pages": pages }))
}

/// The tree whose id is `tree`. The id of a page that is not a tree's first page is refused
/// with the id to pass instead.
fn a_tree(forest: &ForestProjection, tree: TreeId) -> Result<&TreeSummary> {
    if let Some(summary) = forest.tree(tree) {
        return Ok(summary);
    }
    match forest.tree_of(tree.root()) {
        Some(owner) => bail!(
            "{} is a page of the tree {}, so pass that tree id.",
            tree.root(),
            owner.root()
        ),
        None => bail!("Canopy has no tree {}.", tree.root()),
    }
}

/// What a tree is: `{"id","name","place","page_count","waiting"}`.
fn summary(tree: &TreeSummary) -> Value {
    json!({
        "id": tree.id.root().to_string(),
        "name": tree.title,
        "place": place_name(tree.place),
        "page_count": tree.page_count,
        "waiting": tree.dot_count,
    })
}

/// The tree `page` is in, with its pages as `session` lists them plus those of closed
/// branches.
fn tree_answer(seen: &Seen, page: VisitId) -> Result<Value> {
    let tree = tree_of(seen.forest, page)?;
    let mut answer = summary(tree);
    answer["pages"] = session::pages(seen, tree, Closed::Shown).into();
    Ok(answer)
}

/// The text form of `answer`, printed by the command line.
pub fn render(ask: &Ask, answer: &Value) -> String {
    match ask {
        Ask::Look(Look::Session { .. }) => session::render(answer),
        Ask::Look(Look::Search { .. }) => render_search(answer),
        Ask::Look(Look::Read { .. }) => render_read(answer),
        Ask::Look(Look::Tree { .. }) => render_tree(answer),
        Ask::Change(Change::Open { .. }) => list(&answer["pages"])
            .iter()
            .map(|page| format!("{}\n", page["id"].as_str().unwrap_or("")))
            .collect(),
        Ask::Change(Change::Name { .. } | Change::Close { .. } | Change::Save { .. }) => {
            tree_line(answer, answer["page_count"].as_u64().unwrap_or(0))
        }
    }
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Each page on a line that starts with its id, then its excerpt on a line of its own.
fn render_search(answer: &Value) -> String {
    let mut out = String::new();
    for page in list(&answer["pages"]) {
        let mut marks = vec![page["place"].as_str().unwrap_or("").to_owned()];
        if page["saved_text"] == true {
            marks.push("saved text".into());
        }
        if let Some(capture) = page["capture"].as_i64() {
            marks.push(format!("capture {capture}"));
        }
        let _ = writeln!(
            out,
            "{}  {}  [{}]",
            page["id"].as_str().unwrap_or(""),
            session::line(page),
            marks.join(", ")
        );
        let excerpt: Vec<&str> = page["excerpt"]
            .as_str()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if !excerpt.is_empty() {
            let _ = writeln!(out, "    {}", excerpt.join(" "));
        }
    }
    if out.is_empty() {
        let _ = writeln!(
            out,
            "No page matches {}.",
            answer["terms"].as_str().unwrap_or("")
        );
    }
    out
}

/// The page on one line, where its text comes from on the next, then the text.
fn render_read(answer: &Value) -> String {
    let from = match (answer["from"].as_str(), answer["capture"].as_i64()) {
        (Some("saved"), Some(capture)) => format!("Saved text {capture}."),
        (Some("selection"), Some(capture)) => format!("Saved selection {capture}."),
        _ => "Live text.".into(),
    };
    format!(
        "{}  {}\n{from}\n\n{}\n",
        answer["id"].as_str().unwrap_or(""),
        session::line(answer),
        answer["text"].as_str().unwrap_or("")
    )
}

/// A tree on one line that starts with its id: its name, its size and where it is kept.
fn tree_line(tree: &Value, pages: u64) -> String {
    let mut about = vec![format!("{pages} page{}", if pages == 1 { "" } else { "s" })];
    if let Some(waiting) = tree["waiting"].as_u64().filter(|&n| n > 0) {
        about.push(format!("{waiting} waiting"));
    }
    format!(
        "{}  {} ({}) — {}\n",
        tree["id"].as_str().unwrap_or(""),
        tree["name"].as_str().unwrap_or(""),
        about.join(", "),
        tree["place"].as_str().unwrap_or("")
    )
}

/// The tree on one line, then each page on a line that starts with its id, indented under
/// the page it was opened from.
fn render_tree(answer: &Value) -> String {
    let pages = list(&answer["pages"]);
    let mut out = tree_line(answer, pages.len() as u64);
    for page in pages {
        let depth = page["depth"].as_u64().unwrap_or(0) as usize;
        let _ = writeln!(
            out,
            "{}  {}{}{}",
            page["id"].as_str().unwrap_or(""),
            "  ".repeat(depth),
            session::line(page),
            session::marks(page)
        );
    }
    out
}

#[cfg(any(target_os = "linux", test))]
/// The socket's side of the wire. A message with a `query` is a command, refused when this
/// Canopy does not know it. Anything else is a launch request (`None`).
pub(crate) fn decode(value: Value) -> Option<Result<Ask>> {
    let query = value.get("query")?.to_string();
    let ask = match value["query"].as_str() {
        Some(word) if Change::QUERIES.contains(&word) => {
            Change::deserialize(value).map(Ask::Change)
        }
        _ => Look::deserialize(value).map(Ask::Look),
    };
    Some(ask.map_err(|error| {
        anyhow!(
            "This Canopy does not understand the command {query} ({error}). \
             If it is older than the canopy command, restart it."
        )
    }))
}

#[cfg(test)]
mod tests {
    use std::{
        cell::{Cell, RefCell},
        collections::{HashMap, HashSet},
        rc::Rc,
    };

    use serde_json::json;
    use url::Url;

    use super::*;
    use crate::browser::{
        CaptureKind, CapturePayload, Held, Move, Navigation, NavigationTarget, Slot, SourceContext,
        Visibility,
    };

    fn call(line: &[&str]) -> Result<Call> {
        let words: Vec<OsString> = line.iter().map(OsString::from).collect();
        parse(&words).expect("a session line")
    }

    fn refusal(line: &[&str]) -> String {
        call(line).unwrap_err().to_string()
    }

    fn look(look: Look, json: bool) -> Call {
        Call {
            ask: Ask::Look(look),
            json,
        }
    }

    #[test]
    fn session_takes_its_two_flags_in_any_order() {
        assert_eq!(
            call(&["session"]).unwrap(),
            look(Look::Session { text: false }, false)
        );
        assert_eq!(
            call(&["session", "--text", "--json"]).unwrap(),
            look(Look::Session { text: true }, true)
        );
        assert_eq!(
            call(&["session", "--json"]).unwrap(),
            look(Look::Session { text: false }, true)
        );
    }

    const PAGE: &str = "01JEXK3V7Q8N4M2P6R9T0W1Y2Z";

    fn page() -> VisitId {
        PAGE.parse().unwrap()
    }

    #[test]
    fn each_command_reads_its_words_and_json_from_anywhere_after_session() {
        assert_eq!(
            call(&["session", "search", "select", "cancellation"]).unwrap(),
            look(
                Look::Search {
                    terms: "select cancellation".into()
                },
                false
            )
        );
        assert_eq!(
            call(&["session", "--json", "search", "select!"]).unwrap(),
            look(
                Look::Search {
                    terms: "select!".into()
                },
                true
            )
        );
        let read = |capture| Look::Read {
            page: page(),
            capture,
        };
        assert_eq!(
            call(&["session", "read", PAGE]).unwrap(),
            look(read(None), false)
        );
        for line in [
            &["session", "read", PAGE, "--capture", "12", "--json"][..],
            &["session", "read", "--capture", "12", PAGE, "--json"],
            &["session", "--json", "read", "--capture", "12", PAGE],
        ] {
            assert_eq!(call(line).unwrap(), look(read(Some(12)), true), "{line:?}");
        }
        assert_eq!(
            call(&["session", "tree", PAGE]).unwrap(),
            look(Look::Tree { page: page() }, false)
        );
        assert_eq!(
            call(&["session", "tree", "--json", PAGE]).unwrap(),
            look(Look::Tree { page: page() }, true)
        );
    }

    fn tree() -> TreeId {
        PAGE.parse().unwrap()
    }

    fn change(change: Change, json: bool) -> Call {
        Call {
            ask: Ask::Change(change),
            json,
        }
    }

    fn opened(addresses: &[&str], under: Option<VisitId>) -> Change {
        Change::Open {
            urls: addresses
                .iter()
                .map(|address| Url::parse(address).unwrap())
                .collect(),
            under,
        }
    }

    #[test]
    fn open_reads_addresses_as_a_launch_does_and_under_from_anywhere() {
        assert_eq!(
            call(&["session", "open", "example.org", "https://docs.rs/tokio"]).unwrap(),
            change(
                opened(&["https://example.org/", "https://docs.rs/tokio"], None),
                false
            )
        );
        for line in [
            &[
                "session",
                "open",
                "--under",
                PAGE,
                "example.org/a",
                "--json",
            ][..],
            &[
                "session",
                "open",
                "example.org/a",
                "--under",
                PAGE,
                "--json",
            ],
            &[
                "session",
                "--json",
                "open",
                "--under",
                PAGE,
                "example.org/a",
            ],
        ] {
            assert_eq!(
                call(line).unwrap(),
                change(opened(&["https://example.org/a"], Some(page())), true),
                "{line:?}"
            );
        }
    }

    #[test]
    fn open_missing_an_address_or_given_a_bad_one_says_what_it_expects() {
        for line in [
            &["session", "open"][..],
            &["session", "open", "--json"],
            &["session", "open", "--under", PAGE],
        ] {
            assert_eq!(
                refusal(line),
                "canopy session open expects an address.",
                "{line:?}"
            );
        }
        assert_eq!(
            refusal(&["session", "open", "rust", "async"]),
            "Cannot open rust. It is not a web address."
        );
        assert!(refusal(&["session", "open", "file:///etc/passwd"])
            .starts_with("Cannot open file:///etc/passwd."));
        for line in [
            &["session", "open", "example.org", "--under"][..],
            &["session", "open", "--under", "example.org", "example.org"],
        ] {
            assert_eq!(
                refusal(line),
                "--under expects a page id, as canopy session --json prints them.",
                "{line:?}"
            );
        }
        assert_eq!(
            refusal(&["session", "open", "example.org", "--text"]),
            "canopy session open does not take --text. Use --help."
        );
        assert_eq!(
            refusal(&["session", "tree", PAGE, "--under", PAGE]),
            "canopy session tree does not take --under. Use --help."
        );
    }

    #[test]
    fn name_takes_a_tree_id_then_every_word_left_as_the_name() {
        let named = |name: &str| Change::Name {
            tree: tree(),
            name: name.into(),
        };
        assert_eq!(
            call(&["session", "name", PAGE, "Graceful", "shutdown"]).unwrap(),
            change(named("Graceful shutdown"), false)
        );
        assert_eq!(
            call(&[
                "session",
                "name",
                PAGE,
                "Graceful shutdown in Tokio",
                "--json"
            ])
            .unwrap(),
            change(named("Graceful shutdown in Tokio"), true)
        );
        assert_eq!(
            call(&["session", "--json", "name", PAGE, ""]).unwrap(),
            change(named(""), true)
        );
        for (line, name) in [
            (
                &["session", "name", PAGE, "--draft", "notes"][..],
                "--draft notes",
            ),
            (&["session", "name", PAGE, "--text"], "--text"),
            (
                &["session", "name", PAGE, "--under the hood"],
                "--under the hood",
            ),
            (
                &["session", "name", PAGE, "Rust", "--", "async"],
                "Rust -- async",
            ),
        ] {
            assert_eq!(call(line).unwrap(), change(named(name), false), "{line:?}");
        }
    }

    #[test]
    fn name_missing_its_tree_or_its_name_says_what_it_expects() {
        assert_eq!(
            refusal(&["session", "name"]),
            "canopy session name expects a tree id."
        );
        assert!(refusal(&["session", "name", "example.org", "Docs"])
            .starts_with("example.org is not a tree id."));
        assert!(refusal(&["session", "name", "Docs", PAGE]).starts_with("Docs is not a tree id."));
        for line in [
            &["session", "name", PAGE][..],
            &["session", "name", PAGE, "--json"],
        ] {
            assert_eq!(
                refusal(line),
                "canopy session name expects a name. Pass \"\" to go back to the automatic name.",
                "{line:?}"
            );
        }
    }

    #[test]
    fn close_and_save_take_one_tree_id_and_nothing_else() {
        let put_away = |word: &str| match word {
            "close" => Change::Close { tree: tree() },
            _ => Change::Save { tree: tree() },
        };
        for word in ["close", "save"] {
            assert_eq!(
                call(&["session", word, PAGE]).unwrap(),
                change(put_away(word), false)
            );
            for line in [
                &["session", word, PAGE, "--json"][..],
                &["session", word, "--json", PAGE],
                &["session", "--json", word, PAGE],
            ] {
                assert_eq!(
                    call(line).unwrap(),
                    change(put_away(word), true),
                    "{line:?}"
                );
            }
            assert_eq!(
                refusal(&["session", word]),
                format!("canopy session {word} expects a tree id.")
            );
            assert!(refusal(&["session", word, "example.org"])
                .starts_with("example.org is not a tree id."));
            assert_eq!(
                refusal(&["session", word, PAGE, PAGE]),
                format!("canopy session {word} does not take {PAGE}. Use --help.")
            );
            assert_eq!(
                refusal(&["session", word, PAGE, "--text"]),
                format!("canopy session {word} does not take --text. Use --help.")
            );
        }
    }

    #[test]
    fn a_line_that_does_not_start_with_session_is_a_launch() {
        for line in [
            &[][..],
            &["example.org"],
            &["example.org", "session"],
            &["search", "words"],
        ] {
            let words: Vec<OsString> = line.iter().map(OsString::from).collect();
            assert!(parse(&words).is_none(), "{line:?}");
        }
    }

    #[test]
    fn words_a_command_does_not_take_are_refused_by_name() {
        assert!(refusal(&["session", "--import-chrome"]).contains("--import-chrome"));
        assert!(refusal(&["session", "cookies"]).contains("no command cookies"));
        assert_eq!(
            refusal(&["session", "search", "words", "--text"]),
            "canopy session search does not take --text. Use --help."
        );
        assert_eq!(
            refusal(&["session", "--text", "tree", PAGE]),
            "canopy session tree does not take --text. Use --help."
        );
        assert!(refusal(&["session", "tree", PAGE, PAGE]).contains("does not take"));
        assert_eq!(
            refusal(&["session", "tree", PAGE, "--capture", "12"]),
            "canopy session tree does not take --capture. Use --help."
        );
    }

    #[test]
    fn a_command_missing_its_words_or_given_a_bad_id_says_what_it_expects() {
        assert_eq!(
            refusal(&["session", "search"]),
            "canopy session search expects the words to look for."
        );
        assert_eq!(
            refusal(&["session", "tree"]),
            "canopy session tree expects a page id."
        );
        assert!(refusal(&["session", "tree", "example.org"])
            .starts_with("example.org is not a page id."));
        assert_eq!(
            refusal(&["session", "read"]),
            "canopy session read expects a page id."
        );
        for line in [
            &["session", "read", PAGE, "--capture"][..],
            &["session", "read", PAGE, "--capture", "newest"],
        ] {
            assert!(
                refusal(line).starts_with("--capture expects a saved text's id"),
                "{line:?}"
            );
        }
    }

    fn encode(ask: &Ask) -> Value {
        serde_json::to_value(ask).unwrap()
    }

    #[test]
    fn the_wire_keeps_the_bytes_canopy_session_always_sent() {
        let ask = Ask::Look(Look::Session { text: true });
        assert_eq!(
            serde_json::to_string(&ask).unwrap(),
            r#"{"query":"session","text":true}"#
        );
        let sent: Value = serde_json::from_str(r#"{"query":"session","text":true}"#).unwrap();
        assert_eq!(decode(sent).unwrap().unwrap(), ask);
        assert_eq!(
            decode(json!({ "query": "session" })).unwrap().unwrap(),
            Ask::Look(Look::Session { text: false })
        );
    }

    #[test]
    fn every_command_survives_the_wire() {
        for ask in [
            Ask::Look(Look::Session { text: false }),
            Ask::Look(Look::Session { text: true }),
            Ask::Look(Look::Search {
                terms: "select cancellation".into(),
            }),
            Ask::Look(Look::Read {
                page: page(),
                capture: None,
            }),
            Ask::Look(Look::Read {
                page: page(),
                capture: Some(12),
            }),
            Ask::Look(Look::Tree { page: page() }),
            Ask::Change(Change::Name {
                tree: tree(),
                name: "Graceful shutdown".into(),
            }),
            Ask::Change(Change::Name {
                tree: tree(),
                name: String::new(),
            }),
            Ask::Change(opened(
                &["https://example.org/a", "http://b.example/"],
                None,
            )),
            Ask::Change(opened(&["https://example.org/a"], Some(page()))),
            Ask::Change(Change::Close { tree: tree() }),
            Ask::Change(Change::Save { tree: tree() }),
        ] {
            assert_eq!(decode(encode(&ask)).unwrap().unwrap(), ask);
        }
        assert_eq!(
            encode(&Ask::Change(Change::Close { tree: tree() })),
            json!({ "query": "close", "tree": PAGE })
        );
        assert_eq!(
            encode(&Ask::Change(Change::Save { tree: tree() })),
            json!({ "query": "save", "tree": PAGE })
        );
        assert_eq!(
            decode(json!({ "query": "open", "urls": ["https://example.org/a"] }))
                .unwrap()
                .unwrap(),
            Ask::Change(opened(&["https://example.org/a"], None))
        );
        assert_eq!(
            encode(&Ask::Change(opened(
                &["https://example.org/a"],
                Some(page())
            ))),
            json!({ "query": "open", "urls": ["https://example.org/a"], "under": PAGE })
        );
        assert_eq!(
            encode(&Ask::Change(Change::Name {
                tree: tree(),
                name: "Docs".into()
            })),
            json!({ "query": "name", "tree": PAGE, "name": "Docs" })
        );
        assert_eq!(
            decode(json!({ "query": "read", "page": PAGE }))
                .unwrap()
                .unwrap(),
            Ask::Look(Look::Read {
                page: page(),
                capture: None
            })
        );
        assert_eq!(
            encode(&Ask::Look(Look::Tree { page: page() })),
            json!({ "query": "tree", "page": PAGE })
        );
    }

    #[test]
    fn a_command_this_canopy_does_not_know_is_refused_with_a_sentence() {
        for (message, names) in [
            (json!({ "query": "cookies" }), "cookies"),
            (json!({ "query": "session", "load": true }), "load"),
            (json!({ "query": "session", "text": "yes" }), "session"),
            (json!({ "query": 7 }), "7"),
            (json!({ "query": "session", "urls": [] }), "urls"),
            (
                json!({ "query": "tree", "page": "example.org" }),
                "a page id",
            ),
            (json!({ "query": "tree" }), "page"),
            (
                json!({ "query": "read", "page": PAGE, "load": true }),
                "load",
            ),
            (
                json!({ "query": "read", "page": PAGE, "capture": "newest" }),
                "read",
            ),
            (json!({ "query": "search", "terms": ["a"] }), "search"),
            (
                json!({ "query": "name", "tree": "example.org", "name": "Docs" }),
                "a tree id",
            ),
            (json!({ "query": "name", "tree": PAGE }), "name"),
            (
                json!({ "query": "name", "tree": PAGE, "name": "Docs", "force": true }),
                "force",
            ),
            (json!({ "query": "open" }), "urls"),
            (json!({ "query": "open", "urls": ["example"] }), "open"),
            (
                json!({ "query": "open", "urls": [], "under": "example.org" }),
                "a page id",
            ),
            (
                json!({ "query": "open", "urls": [], "activation": "token" }),
                "activation",
            ),
            (json!({ "query": "close" }), "tree"),
            (
                json!({ "query": "save", "tree": "example.org" }),
                "a tree id",
            ),
            (
                json!({ "query": "close", "tree": PAGE, "force": true }),
                "force",
            ),
            (
                json!({ "query": "save", "tree": PAGE, "name": "Docs" }),
                "name",
            ),
            (
                json!({ "query": "agent-writes", "on": true }),
                "agent-writes",
            ),
            (
                json!({ "query": "session", "agent_writes": true }),
                "agent_writes",
            ),
        ] {
            let error = decode(message.clone())
                .expect("a message with a query is never a launch")
                .unwrap_err()
                .to_string();
            assert!(error.contains(names), "{message}: {error}");
            assert!(error.ends_with("restart it."), "{error}");
        }
    }

    #[test]
    fn a_message_without_a_query_is_left_to_the_launch() {
        assert!(decode(json!({ "urls": [] })).is_none());
        assert!(decode(json!(["session"])).is_none());
    }

    fn url(path: &str) -> Url {
        Url::parse(&format!("https://example.org/{path}")).unwrap()
    }

    /// The window as the policy sees it: a real store in a temp folder, and the text each
    /// loaded page would give.
    struct FakeHost {
        browser: RefCell<Browser>,
        navigation: Navigation,
        live: HashMap<VisitId, std::result::Result<String, String>>,
        /// Settings → Let agents change trees.
        writes: Cell<bool>,
        /// The pages a pending load or a switch between pages holds.
        held: RefCell<Vec<(Held, VisitId)>>,
        _folder: tempfile::TempDir,
    }

    impl FakeHost {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            Self {
                browser: RefCell::new(
                    Browser::open(&folder.path().join("forest.sqlite3")).unwrap(),
                ),
                navigation: Navigation::default(),
                live: HashMap::new(),
                writes: Cell::new(false),
                held: RefCell::new(Vec::new()),
                _folder: folder,
            }
        }

        /// Opens `path` and shows it, as the window does when a load commits.
        fn show(&mut self, path: &str, target: NavigationTarget) -> VisitId {
            let browser = self.browser.get_mut();
            let url = browser
                .navigate(&mut self.navigation, url(path), target)
                .unwrap();
            let ticket = self.navigation.pending_ticket().unwrap();
            self.navigation.started(ticket);
            assert!(browser
                .commit_load(&mut self.navigation, ticket, url, Visibility::Selected)
                .unwrap());
            browser.snapshot().unwrap().current.unwrap()
        }

        /// A link of `parent` opened in the background and not read yet.
        fn wait(&mut self, parent: VisitId, path: &str) -> VisitId {
            let source = SourceContext {
                page_url: self.browser.get_mut().visit(parent).unwrap().url,
                citation_url: None,
                link_text: String::new(),
                excerpt: String::new(),
            };
            self.browser
                .get_mut()
                .queue_link(parent, url(path), source)
                .unwrap()
        }

        /// Keeps `text` for the shown page, as Remember pages does. Gives the saved text's id.
        fn remember(&mut self, text: &str, kind: CaptureKind) -> i64 {
            let document = self.navigation.current.clone().unwrap();
            let payload = CapturePayload {
                document_url: document.page_url.clone(),
                citation_url: None,
                title: String::new(),
                text: text.into(),
                kind,
            };
            self.browser
                .get_mut()
                .capture_for_document(&self.navigation, &document, payload)
                .unwrap()
                .expect("saved")
        }

        fn ask(&self, look: Look) -> Result<Value> {
            self.answer(Ask::Look(look))
        }

        fn change(&self, change: Change) -> Result<Value> {
            self.answer(Ask::Change(change))
        }

        fn answer(&self, ask: Ask) -> Result<Value> {
            let answered = Rc::new(RefCell::new(None));
            let slot = answered.clone();
            answer(ask, self, move |answer| {
                assert!(slot.replace(Some(answer)).is_none(), "answered twice");
            });
            let answer = answered.borrow_mut().take();
            answer.expect("answered")
        }

        /// Every row a change could touch.
        fn stored(&self) -> (crate::browser::Snapshot, Vec<crate::browser::TreeState>) {
            let browser = self.browser.borrow();
            (browser.snapshot().unwrap(), browser.tree_states().unwrap())
        }
    }

    impl Host for FakeHost {
        fn look<T>(&self, read: impl FnOnce(&Browser, &Seen) -> Result<T>) -> Result<T> {
            let browser = self.browser.borrow();
            let forest =
                ForestProjection::from_snapshot(browser.snapshot()?, browser.tree_states()?)?;
            read(
                &browser,
                &Seen {
                    forest: &forest,
                    live: &HashSet::new(),
                    loaded: &self.live.keys().copied().collect(),
                    pending: None,
                    loading: false,
                },
            )
        }

        fn shown_text(&self, done: Box<dyn FnOnce(Result<String>)>) {
            let shown = self.browser.borrow().snapshot().unwrap().current;
            done(match shown.and_then(|id| self.live.get(&id)) {
                Some(text) => text.clone().map_err(|error| anyhow!(error)),
                None => Err(anyhow!("No page is shown.")),
            })
        }

        fn page_text(&self, page: VisitId, done: Box<dyn FnOnce(Option<Result<String>>)>) {
            done(
                self.live
                    .get(&page)
                    .map(|text| text.clone().map_err(|error| anyhow!(error))),
            )
        }

        fn writes_on(&self) -> bool {
            self.writes.get()
        }

        fn plant(&self, under: Option<VisitId>, urls: &[Url]) -> Result<Vec<Planted>> {
            self.browser.borrow_mut().plant(under, urls)
        }

        fn rename(&self, tree: TreeId, name: &str) -> Result<()> {
            self.browser.borrow_mut().rename_tree(tree, name)
        }

        fn stow(&self, tree: TreeId, to: Stow) -> Result<()> {
            let held = self.held.borrow();
            self.browser.borrow_mut().stow_tree(tree, to, &held)?;
            Ok(())
        }
    }

    #[test]
    fn session_answers_what_the_window_shows_and_adds_the_text_only_when_asked() {
        let mut host = FakeHost::new();
        let shown = host.show("article", NavigationTarget::Root);
        host.live.insert(shown, Ok("The article's words.".into()));
        let plain = host.ask(Look::Session { text: false }).unwrap();
        assert_eq!(plain["shown"]["id"], shown.to_string());
        assert_eq!(plain["tabs"][0]["pages"][0]["marks"], json!(["shown"]));
        assert!(plain.get("text").is_none());
        let mut with_text = host.ask(Look::Session { text: true }).unwrap();
        assert_eq!(with_text["text"], "The article's words.");
        with_text.as_object_mut().unwrap().remove("text");
        assert_eq!(with_text, plain);
    }

    #[test]
    fn session_reports_a_page_that_gave_no_text_and_asks_none_when_nothing_is_shown() {
        let mut host = FakeHost::new();
        let nothing = host.ask(Look::Session { text: true }).unwrap();
        assert!(nothing["shown"].is_null());
        assert!(nothing.get("text_error").is_none());
        let shown = host.show("slow", NavigationTarget::Root);
        host.live.insert(shown, Err("It did not answer.".into()));
        let session = host.ask(Look::Session { text: true }).unwrap();
        assert_eq!(session["text_error"], "It did not answer.");
        assert!(session.get("text").is_none());
    }

    /// A window with one tree in each place.
    ///
    /// - History: `old`, whose saved text mentions a kestrel.
    /// - Saved for later: `kept`.
    /// - Open: `root` → (`closed` → `under`, both in a closed branch; `child`, shown →
    ///   (`waiting`, loaded in the background; `dismissed`)).
    struct Window {
        host: FakeHost,
        old: VisitId,
        kept: VisitId,
        root: VisitId,
        closed: VisitId,
        under: VisitId,
        child: VisitId,
        waiting: VisitId,
        dismissed: VisitId,
        kestrel: i64,
    }

    fn window() -> Window {
        let mut host = FakeHost::new();
        let old = host.show("old", NavigationTarget::Root);
        let kestrel = host.remember("The crimson kestrel nests here.", CaptureKind::Page);
        let kept = host.show("kept", NavigationTarget::Root);
        let root = host.show("root", NavigationTarget::Root);
        let closed = host.show("closed", NavigationTarget::ChildOf(root));
        let under = host.show("under", NavigationTarget::ChildOf(closed));
        let child = host.show("child", NavigationTarget::ChildOf(root));
        let waiting = host.wait(child, "waiting");
        let dismissed = host.wait(child, "dismissed");
        let browser = host.browser.get_mut();
        browser.dismiss(dismissed).unwrap();
        browser.put_away_branches(&[closed]).unwrap();
        browser.place_tree(TreeId(old), Move::History).unwrap();
        browser
            .place_tree(TreeId(kept), Move::Shelf(Slot::First))
            .unwrap();
        host.live
            .insert(waiting, Ok("Words of the waiting page.".into()));
        Window {
            host,
            old,
            kept,
            root,
            closed,
            under,
            child,
            waiting,
            dismissed,
            kestrel,
        }
    }

    fn ids(pages: &Value) -> Vec<String> {
        list(pages)
            .iter()
            .map(|page| page["id"].as_str().unwrap().to_owned())
            .collect()
    }

    #[test]
    fn search_finds_pages_in_every_place_and_says_where_each_is() {
        let window = window();
        let found = window
            .host
            .ask(Look::Search {
                terms: "kestrel".into(),
            })
            .unwrap();
        assert_eq!(found["terms"], "kestrel");
        assert_eq!(
            found["pages"],
            json!([{
                "id": window.old.to_string(),
                "title": "example.org",
                "url": "https://example.org/old",
                "tree": window.old.to_string(),
                "place": "history",
                "excerpt": "The crimson kestrel nests here.",
                "saved_text": true,
                "capture": window.kestrel,
            }])
        );
        // Part of a word matches an address and never a saved text, which matches whole words.
        let by_address = |path: &str| {
            let found = window
                .host
                .ask(Look::Search {
                    terms: format!("xample.org/{path}"),
                })
                .unwrap();
            let page = found["pages"][0].clone();
            assert_eq!(list(&found["pages"]).len(), 1, "{found}");
            page
        };
        let old = by_address("old");
        assert_eq!(
            old["saved_text"], true,
            "its text is kept, though no text matched"
        );
        assert!(old["capture"].is_null());
        let kept = by_address("kept");
        assert_eq!(kept["id"], window.kept.to_string());
        assert_eq!(
            (&kept["place"], &kept["saved_text"]),
            (&json!("saved"), &json!(false))
        );
        let waiting = by_address("waiting");
        assert_eq!(waiting["tree"], window.root.to_string());
        assert_eq!(waiting["place"], "open");
    }

    #[test]
    fn search_lists_a_page_once_however_many_of_its_saved_texts_match() {
        let mut host = FakeHost::new();
        let article = host.show("article", NavigationTarget::Root);
        host.remember("The velvet orbit, first draft.", CaptureKind::Page);
        host.remember("The velvet orbit, second draft.", CaptureKind::Page);
        let found = host
            .ask(Look::Search {
                terms: "velvet orbit".into(),
            })
            .unwrap();
        assert_eq!(ids(&found["pages"]), [article.to_string()]);
        let none = host
            .ask(Look::Search {
                terms: "no such words".into(),
            })
            .unwrap();
        assert_eq!(none["pages"], json!([]));
        assert_eq!(
            render(
                &Ask::Look(Look::Search {
                    terms: "no such words".into()
                }),
                &none
            ),
            "No page matches no such words.\n"
        );
    }

    #[test]
    fn tree_lists_the_whole_tree_from_any_of_its_pages_with_closed_branches_marked() {
        let window = window();
        let tree = window
            .host
            .ask(Look::Tree {
                page: window.waiting,
            })
            .unwrap();
        assert_eq!(tree["id"], window.root.to_string());
        assert_eq!(tree["place"], "open");
        assert_eq!(tree["waiting"], 1);
        let pages: Vec<(String, u64, Value)> = list(&tree["pages"])
            .iter()
            .map(|page| {
                (
                    page["id"].as_str().unwrap().to_owned(),
                    page["depth"].as_u64().unwrap(),
                    page["marks"].clone(),
                )
            })
            .collect();
        assert_eq!(
            pages,
            [
                (window.root.to_string(), 0, json!([])),
                (window.closed.to_string(), 1, json!(["closed"])),
                (window.under.to_string(), 2, json!(["closed"])),
                (window.child.to_string(), 1, json!(["shown"])),
                (window.waiting.to_string(), 2, json!(["waiting", "loaded"])),
            ],
            "the dismissed page {} is left out",
            window.dismissed
        );
        let session = window.host.ask(Look::Session { text: false }).unwrap();
        assert_eq!(
            ids(&session["tabs"][0]["pages"]),
            [window.root, window.child, window.waiting].map(|id| id.to_string()),
            "session still leaves closed branches out"
        );
    }

    #[test]
    fn tree_reaches_trees_in_history_and_saved_for_later() {
        let window = window();
        for (page, place) in [(window.old, "history"), (window.kept, "saved")] {
            let tree = window.host.ask(Look::Tree { page }).unwrap();
            assert_eq!(tree["place"], place);
            assert_eq!(ids(&tree["pages"]), [page.to_string()]);
        }
        let error = window.host.ask(Look::Tree { page: page() }).unwrap_err();
        assert_eq!(error.to_string(), format!("Canopy has no page {PAGE}."));
    }

    #[test]
    fn the_text_forms_start_each_line_with_the_id_the_next_command_needs() {
        let window = window();
        let ask = Ask::Look(Look::Tree { page: window.root });
        let text = render(
            &ask,
            &window.host.ask(Look::Tree { page: window.root }).unwrap(),
        );
        let (root, child, waiting) = (window.root, window.child, window.waiting);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6, "{text}");
        assert_eq!(
            lines[0],
            format!("{root}  example.org (5 pages, 1 waiting) — open")
        );
        assert_eq!(
            lines[1],
            format!("{root}  example.org — https://example.org/root")
        );
        assert_eq!(
            lines[4],
            format!("{child}    example.org — https://example.org/child  [shown]")
        );
        assert_eq!(
            lines[5],
            format!("{waiting}      example.org — https://example.org/waiting  [waiting, loaded]")
        );
        let ask = Ask::Look(Look::Search {
            terms: "kestrel".into(),
        });
        let found = window
            .host
            .ask(Look::Search {
                terms: "kestrel".into(),
            })
            .unwrap();
        assert_eq!(
            render(&ask, &found),
            format!(
                "{}  example.org — https://example.org/old  [history, saved text, capture {}]\n    The crimson kestrel nests here.\n",
                window.old, window.kestrel
            )
        );
    }

    fn read(host: &FakeHost, page: VisitId) -> Result<Value> {
        host.ask(Look::Read {
            page,
            capture: None,
        })
    }

    #[test]
    fn read_gives_the_live_text_of_a_page_the_window_holds_before_any_saved_text() {
        let mut window = window();
        let waiting = read(&window.host, window.waiting).unwrap();
        assert_eq!(
            waiting,
            json!({
                "id": window.waiting.to_string(),
                "title": "example.org",
                "url": "https://example.org/waiting",
                "tree": window.root.to_string(),
                "from": "live",
                "capture": null,
                "text": "Words of the waiting page.",
            })
        );
        window
            .host
            .live
            .insert(window.child, Ok("The child as it is now.".into()));
        let saved = window
            .host
            .remember("The child when it was read.", CaptureKind::Page);
        let child = read(&window.host, window.child).unwrap();
        assert_eq!(
            (&child["from"], &child["text"]),
            (&json!("live"), &json!("The child as it is now."))
        );
        let exact = window
            .host
            .ask(Look::Read {
                page: window.child,
                capture: Some(saved),
            })
            .unwrap();
        assert_eq!(exact["from"], "saved");
        assert_eq!(exact["capture"], saved);
        assert_eq!(exact["text"], "The child when it was read.");
    }

    #[test]
    fn read_gives_the_newest_saved_page_text_of_a_page_that_is_not_loaded() {
        let mut host = FakeHost::new();
        let article = host.show("article", NavigationTarget::Root);
        host.remember("First draft.", CaptureKind::Page);
        let newest = host.remember("Second draft.", CaptureKind::Page);
        host.remember("A selection made later.", CaptureKind::Selection);
        let answer = read(&host, article).unwrap();
        assert_eq!(answer["from"], "saved");
        assert_eq!(answer["capture"], newest);
        assert_eq!(answer["text"], "Second draft.");
        assert_eq!(
            render(
                &Ask::Look(Look::Read {
                    page: article,
                    capture: None
                }),
                &answer
            ),
            format!(
                "{article}  example.org — https://example.org/article\nSaved text {newest}.\n\nSecond draft.\n"
            )
        );
    }

    #[test]
    fn read_falls_back_to_a_saved_selection_and_says_that_it_is_one() {
        let mut host = FakeHost::new();
        let article = host.show("article", NavigationTarget::Root);
        let selection = host.remember("Only this part was kept.", CaptureKind::Selection);
        let answer = read(&host, article).unwrap();
        assert_eq!(answer["from"], "selection");
        assert_eq!(answer["capture"], selection);
        assert_eq!(answer["text"], "Only this part was kept.");
    }

    #[test]
    fn read_uses_saved_text_when_the_loaded_page_gives_nothing() {
        let mut host = FakeHost::new();
        let article = host.show("article", NavigationTarget::Root);
        host.remember("Kept earlier.", CaptureKind::Page);
        for live in [Err("It did not answer.".to_owned()), Ok("  \n".to_owned())] {
            host.live.insert(article, live);
            let answer = read(&host, article).unwrap();
            assert_eq!(
                (&answer["from"], &answer["text"]),
                (&json!("saved"), &json!("Kept earlier."))
            );
        }
    }

    #[test]
    fn read_of_a_page_with_no_text_says_why_in_one_sentence() {
        let mut window = window();
        window.host.live.clear();
        let refusal = |host: &FakeHost, page| read(host, page).unwrap_err().to_string();
        assert!(refusal(&window.host, window.waiting)
            .starts_with("This page is waiting and has not loaded yet."),);
        assert!(refusal(&window.host, window.root)
            .starts_with("Canopy kept no text for this page, and the page is not loaded now."));
        assert_eq!(
            refusal(&window.host, page()),
            format!("Canopy has no page {PAGE}.")
        );
        window.host.live.insert(window.root, Ok(String::new()));
        assert_eq!(
            refusal(&window.host, window.root),
            "This page is loaded and shows no text."
        );
        window
            .host
            .live
            .insert(window.root, Err("It did not answer.".into()));
        assert_eq!(refusal(&window.host, window.root), "It did not answer.");
    }

    #[test]
    fn read_refuses_a_saved_text_that_belongs_to_another_page() {
        let window = window();
        let error = window
            .host
            .ask(Look::Read {
                page: window.root,
                capture: Some(window.kestrel),
            })
            .unwrap_err()
            .to_string();
        assert_eq!(
            error,
            format!(
                "Saved text {} belongs to page {}, not to {}.",
                window.kestrel, window.old, window.root
            )
        );
        assert!(window
            .host
            .ask(Look::Read {
                page: window.old,
                capture: Some(window.kestrel + 1000),
            })
            .is_err());
    }

    #[test]
    fn no_read_changes_the_store() {
        let window = window();
        let stored = |host: &FakeHost| {
            (
                host.stored(),
                host.browser.borrow().captures(window.old).unwrap(),
            )
        };
        let before = stored(&window.host);
        for look in [
            Look::Session { text: true },
            Look::Search {
                terms: "kestrel".into(),
            },
            Look::Tree { page: window.old },
            Look::Read {
                page: window.old,
                capture: None,
            },
            Look::Read {
                page: window.waiting,
                capture: None,
            },
            Look::Read {
                page: window.root,
                capture: None,
            },
        ] {
            let _ = window.host.ask(look);
        }
        assert!(before == stored(&window.host));
    }

    fn named(tree: VisitId, name: &str) -> Change {
        Change::Name {
            tree: TreeId(tree),
            name: name.into(),
        }
    }

    #[test]
    fn with_the_switch_off_every_change_is_refused_and_nothing_is_stored() {
        let window = window();
        let before = window.host.stored();
        for change in [
            named(window.root, "Research"),
            named(window.old, ""),
            named(window.child, "Not a tree"),
            opened(&["https://example.org/tree"], None),
            opened(&["https://example.org/source"], Some(window.child)),
            opened(&["https://example.org/source"], Some(window.waiting)),
            opened(&[], None),
            Change::Close {
                tree: TreeId(window.kept),
            },
            Change::Save {
                tree: TreeId(window.old),
            },
            Change::Close {
                tree: TreeId(window.root),
            },
            Change::Save {
                tree: TreeId(window.child),
            },
        ] {
            let error = window.host.change(change).unwrap_err().to_string();
            assert_eq!(
                error,
                "Changing trees from the command line is off. Turn it on in Canopy: \
                 Settings → Let agents change trees."
            );
        }
        let after = window.host.stored();
        assert_eq!(
            (after.0.visits.len(), after.1.len()),
            (before.0.visits.len(), before.1.len())
        );
        assert!(before == after);
        assert!(!window.host.writes_on());
    }

    #[test]
    fn name_names_a_tree_wherever_it_is_kept_and_an_empty_name_goes_back() {
        let window = window();
        window.host.writes.set(true);
        let shown = window.host.stored().0.current;
        let answer = window
            .host
            .change(named(window.root, "  Graceful   shutdown "))
            .unwrap();
        assert_eq!(
            answer,
            json!({
                "id": window.root.to_string(),
                "name": "Graceful shutdown",
                "place": "open",
                "page_count": 6,
                "waiting": 1,
            })
        );
        assert_eq!(
            render(
                &Ask::Change(named(window.root, "Graceful shutdown")),
                &answer
            ),
            format!(
                "{}  Graceful shutdown (6 pages, 1 waiting) — open\n",
                window.root
            )
        );
        let old = window.host.change(named(window.old, "Kestrels")).unwrap();
        assert_eq!(
            (&old["name"], &old["place"], &old["page_count"]),
            (&json!("Kestrels"), &json!("history"), &json!(1))
        );
        assert_eq!(
            render(&Ask::Change(named(window.old, "Kestrels")), &old),
            format!("{}  Kestrels (1 page) — history\n", window.old)
        );
        let back = window.host.change(named(window.root, "")).unwrap();
        assert_eq!(back["name"], "example.org");
        assert_eq!(
            window.host.stored().0.current,
            shown,
            "the page on screen is the same"
        );
    }

    #[test]
    fn name_refuses_a_page_id_with_the_tree_id_to_pass() {
        let window = window();
        window.host.writes.set(true);
        let before = window.host.stored();
        assert_eq!(
            window
                .host
                .change(named(window.waiting, "Docs"))
                .unwrap_err()
                .to_string(),
            format!(
                "{} is a page of the tree {}, so pass that tree id.",
                window.waiting, window.root
            )
        );
        assert_eq!(
            window
                .host
                .change(named(page(), "Docs"))
                .unwrap_err()
                .to_string(),
            format!("Canopy has no tree {PAGE}.")
        );
        assert!(before == window.host.stored());
    }

    #[test]
    fn open_makes_each_address_a_tree_at_the_end_of_the_tabs_that_waits_unshown() {
        let window = window();
        window.host.writes.set(true);
        let before = window.host.stored();
        let ask = opened(
            &["https://tokio.rs/topics/shutdown", "https://docs.rs/tokio"],
            None,
        );
        let answer = window.host.change(ask.clone()).unwrap();
        let roots = ids(&answer["pages"]);
        assert_eq!(
            answer,
            json!({ "pages": [
                { "id": roots[0], "tree": roots[0], "url": "https://tokio.rs/topics/shutdown", "new": true },
                { "id": roots[1], "tree": roots[1], "url": "https://docs.rs/tokio", "new": true },
            ] })
        );
        assert_eq!(
            render(&Ask::Change(ask), &answer),
            format!("{}\n{}\n", roots[0], roots[1])
        );
        let after = window.host.stored();
        assert_eq!(after.0.current, before.0.current);
        assert_eq!(after.0.visits.len(), before.0.visits.len() + 2);
        let session = window.host.ask(Look::Session { text: false }).unwrap();
        assert_eq!(session["shown"]["id"], window.child.to_string());
        assert!(session["pending"].is_null());
        let tabs = list(&session["tabs"]);
        assert_eq!(
            ids(&session["tabs"]),
            [window.root.to_string(), roots[0].clone(), roots[1].clone()]
        );
        for tab in &tabs[1..] {
            assert_eq!((&tab["shown"], &tab["waiting"]), (&json!(false), &json!(1)));
            assert_eq!(tab["pages"][0]["marks"], json!(["waiting"]));
        }
        let first = roots[0].parse().unwrap();
        assert_eq!(
            read(&window.host, first).unwrap_err().to_string(),
            "This page is kept for later and is not loaded now. It loads when the user opens it."
        );
        assert_eq!(tabs[1]["name"], "tokio.rs");
    }

    #[test]
    fn open_under_a_page_makes_waiting_pages_and_opening_again_adds_nothing() {
        let window = window();
        window.host.writes.set(true);
        let shown = window.host.stored().0.current;
        let ask = opened(
            &["https://example.org/a", "https://example.org/b"],
            Some(window.child),
        );
        let answer = window.host.change(ask.clone()).unwrap();
        let pages = ids(&answer["pages"]);
        assert_eq!(
            answer,
            json!({ "pages": [
                { "id": pages[0], "tree": window.root.to_string(), "url": "https://example.org/a", "new": true },
                { "id": pages[1], "tree": window.root.to_string(), "url": "https://example.org/b", "new": true },
            ] })
        );
        let tree = window.host.ask(Look::Tree { page: window.root }).unwrap();
        assert_eq!(tree["waiting"], 3);
        for page in list(&tree["pages"])
            .iter()
            .filter(|page| pages.contains(&page["id"].as_str().unwrap().to_owned()))
        {
            assert_eq!(page["parent"], window.child.to_string());
            assert_eq!(page["marks"], json!(["waiting"]));
        }
        let stored = window.host.stored();
        let again = window.host.change(ask.clone()).unwrap();
        assert_eq!(ids(&again["pages"]), pages);
        assert_eq!(
            list(&again["pages"])
                .iter()
                .map(|page| &page["new"])
                .collect::<Vec<_>>(),
            [&json!(false), &json!(false)]
        );
        assert_eq!(
            render(&Ask::Change(ask), &again),
            format!("{}\n{}\n", pages[0], pages[1])
        );
        assert!(stored == window.host.stored());
        assert_eq!(stored.0.current, shown);
    }

    #[test]
    fn open_passes_on_the_sentence_that_refuses_a_page_or_an_address() {
        let window = window();
        window.host.writes.set(true);
        let before = window.host.stored();
        let refusal = |under: VisitId| {
            window
                .host
                .change(opened(&["https://example.org/source"], Some(under)))
                .unwrap_err()
                .to_string()
        };
        assert_eq!(
            refusal(window.waiting),
            format!(
                "Page {} is still waiting to be read, so open pages under its parent {}.",
                window.waiting, window.child
            )
        );
        assert!(refusal(window.under).contains("is in a closed branch"));
        assert!(refusal(window.dismissed).contains("was dismissed"));
        assert!(refusal(window.old).contains("is in a tree in History"));
        assert_eq!(refusal(page()), format!("Canopy has no page {PAGE}."));
        for under in [None, Some(window.child)] {
            assert_eq!(
                window
                    .host
                    .change(opened(
                        &["https://example.org/valid", "file:///etc/passwd"],
                        under
                    ))
                    .unwrap_err()
                    .to_string(),
                "Only HTTP and HTTPS addresses are supported."
            );
        }
        assert!(before == window.host.stored());
        let saved = window
            .host
            .change(opened(&["https://example.org/source"], Some(window.kept)))
            .unwrap();
        assert_eq!(saved["pages"][0]["tree"], window.kept.to_string());
    }

    fn close(tree: VisitId) -> Change {
        Change::Close { tree: TreeId(tree) }
    }

    fn save(tree: VisitId) -> Change {
        Change::Save { tree: TreeId(tree) }
    }

    /// A window with four open trees. The last one, with its child, is on screen.
    struct Tabs {
        host: FakeHost,
        first: VisitId,
        second: VisitId,
        third: VisitId,
        shown: VisitId,
        child: VisitId,
    }

    fn tabs() -> Tabs {
        let mut host = FakeHost::new();
        let first = host.show("first", NavigationTarget::Root);
        host.wait(first, "first-source");
        let second = host.show("second", NavigationTarget::Root);
        let third = host.show("third", NavigationTarget::Root);
        let shown = host.show("shown", NavigationTarget::Root);
        let child = host.show("child", NavigationTarget::ChildOf(shown));
        host.writes.set(true);
        Tabs {
            host,
            first,
            second,
            third,
            shown,
            child,
        }
    }

    #[test]
    fn close_moves_a_background_tree_to_history_and_a_second_close_moves_nothing() {
        let tabs = tabs();
        let answer = tabs.host.change(close(tabs.first)).unwrap();
        assert_eq!(
            answer,
            json!({
                "id": tabs.first.to_string(),
                "name": "example.org",
                "place": "history",
                "page_count": 2,
                "waiting": 1,
            })
        );
        assert_eq!(
            render(&Ask::Change(close(tabs.first)), &answer),
            format!(
                "{}  example.org (2 pages, 1 waiting) — history\n",
                tabs.first
            )
        );
        let session = tabs.host.ask(Look::Session { text: false }).unwrap();
        assert_eq!(
            ids(&session["tabs"]),
            [tabs.second, tabs.third, tabs.shown].map(|id| id.to_string())
        );
        assert_eq!(session["shown"]["id"], tabs.child.to_string());
        let stored = tabs.host.stored();
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert_eq!(tabs.host.change(close(tabs.first)).unwrap(), answer);
        assert!(stored == tabs.host.stored());
        let listed = tabs.host.ask(Look::Tree { page: tabs.first }).unwrap();
        assert_eq!(listed["place"], "history");
    }

    #[test]
    fn save_puts_a_tree_first_in_saved_for_later_and_a_second_save_moves_nothing() {
        let tabs = tabs();
        let saved = |host: &FakeHost| {
            let session = host.ask(Look::Session { text: false }).unwrap();
            ids(&session["saved"])
        };
        let answer = tabs.host.change(save(tabs.second)).unwrap();
        assert_eq!(
            (&answer["id"], &answer["place"], &answer["page_count"]),
            (&json!(tabs.second.to_string()), &json!("saved"), &json!(1))
        );
        assert_eq!(
            render(&Ask::Change(save(tabs.second)), &answer),
            format!("{}  example.org (1 page) — saved\n", tabs.second)
        );
        tabs.host.change(save(tabs.first)).unwrap();
        assert_eq!(
            saved(&tabs.host),
            [tabs.first, tabs.second].map(|id| id.to_string()),
            "the newest save comes first, as the tree card's does"
        );
        let stored = tabs.host.stored();
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert_eq!(tabs.host.change(save(tabs.second)).unwrap(), answer);
        assert!(stored == tabs.host.stored());
        assert_eq!(tabs.host.stored().0.current, Some(tabs.child));
    }

    #[test]
    fn close_and_save_move_a_tree_between_history_and_saved_for_later() {
        let tabs = tabs();
        tabs.host.change(close(tabs.first)).unwrap();
        assert_eq!(
            tabs.host.change(save(tabs.first)).unwrap()["place"],
            "saved"
        );
        assert_eq!(
            tabs.host.change(close(tabs.first)).unwrap()["place"],
            "history"
        );
        assert_eq!(tabs.host.stored().0.current, Some(tabs.child));
    }

    #[test]
    fn close_and_save_refuse_a_tree_the_screen_touches_and_change_nothing() {
        let tabs = tabs();
        *tabs.host.held.borrow_mut() =
            vec![(Held::Loading, tabs.second), (Held::Switching, tabs.third)];
        let before = tabs.host.stored();
        for put_away in [close, save] {
            let refusal = |tree| tabs.host.change(put_away(tree)).unwrap_err().to_string();
            assert_eq!(
                refusal(tabs.shown),
                format!(
                    "The Canopy window rests on the tree {} now, and a command never changes \
                     where it rests.",
                    tabs.shown
                )
            );
            assert_eq!(
                refusal(tabs.second),
                format!(
                    "Canopy is opening a page of the tree {} now, and a command never changes \
                     where the screen is heading.",
                    tabs.second
                )
            );
            assert_eq!(
                refusal(tabs.third),
                format!(
                    "Canopy is switching to or from a page of the tree {}, so try again in a \
                     moment.",
                    tabs.third
                )
            );
            assert_eq!(
                refusal(tabs.child),
                format!(
                    "{} is a page of the tree {}, so pass that tree id.",
                    tabs.child, tabs.shown
                )
            );
            assert_eq!(refusal(page()), format!("Canopy has no tree {PAGE}."));
        }
        assert!(before == tabs.host.stored());
        tabs.host.held.borrow_mut().clear();
        assert_eq!(
            tabs.host.change(close(tabs.second)).unwrap()["place"],
            "history"
        );
    }
}
