//! The commands a program sends the running Canopy with `canopy session …`. One enum is the
//! command line's meaning and the socket's wire, so a command is one variant, one `parse`
//! arm, one `answer` arm and one `render` arm, all in this file.

use std::ffi::OsString;

use anyhow::{anyhow, bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    browser::Browser,
    session::{self, Seen},
};

/// The longest page text an answer carries, in characters.
pub(crate) const TEXT_LIMIT: usize = 200_000;

/// What one `canopy session …` line asks of the running Canopy.
///
/// Reads are a type of their own, so a command that changes trees is a second type that
/// cannot be answered through the path reads take.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Ask {
    Look(Look),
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
        Ok(Self { rest })
    }

    /// The match below is the only list of command words.
    fn call(mut self) -> Result<Call> {
        let json = self.flag("--json");
        let command = self.command();
        let look = match command {
            None => Look::Session {
                text: self.flag("--text"),
            },
            Some(other) => bail!("canopy session has no command {other}. Use --help."),
        };
        if let Some(extra) = self.rest.first() {
            let line = command.map_or("canopy session".into(), |c| format!("canopy session {c}"));
            bail!("{line} does not take {extra}. Use --help.");
        }
        Ok(Call {
            ask: Ask::Look(look),
            json,
        })
    }

    /// The command word, when the line has one: the first word, unless it is a flag.
    fn command(&mut self) -> Option<&'a str> {
        let first = *self.rest.first()?;
        (!first.starts_with('-')).then(|| self.rest.remove(0))
    }

    fn flag(&mut self, name: &str) -> bool {
        let before = self.rest.len();
        self.rest.retain(|word| *word != name);
        self.rest.len() < before
    }
}

/// What `answer` needs from the window. `Ui` implements it, and the tests implement it over
/// a store in a temp folder.
pub(crate) trait Host {
    /// The store and the window's state at this moment.
    fn look<T>(&self, read: impl FnOnce(&Browser, &Seen) -> Result<T>) -> Result<T>;
    /// The visible text of the page on screen, cut at `TEXT_LIMIT`.
    fn shown_text(&self, done: Box<dyn FnOnce(Result<String>)>);
}

/// Answers `ask`, now or once a page has given its text. `done` runs exactly once.
pub(crate) fn answer(ask: Ask, host: &impl Host, done: impl FnOnce(Result<Value>) + 'static) {
    match ask {
        Ask::Look(look) => answer_look(look, host, done),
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
    }
}

/// The text form of `answer`, printed by the command line.
pub fn render(ask: &Ask, answer: &Value) -> String {
    match ask {
        Ask::Look(Look::Session { .. }) => session::render(answer),
    }
}

/// The socket's side of the wire. A message with a `query` is a command, refused when this
/// Canopy does not know it. Anything else is a launch request (`None`).
pub(crate) fn decode(value: Value) -> Option<Result<Ask>> {
    let query = value.get("query")?.to_string();
    Some(Look::deserialize(value).map(Ask::Look).map_err(|error| {
        anyhow!(
            "This Canopy does not understand the command {query} ({error}). \
             If it is older than the canopy command, restart it."
        )
    }))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashMap, collections::HashSet, rc::Rc};

    use serde_json::json;
    use url::Url;

    use super::*;
    use crate::{
        browser::{Navigation, NavigationTarget, Visibility, VisitId},
        forest::ForestProjection,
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

    #[test]
    fn a_line_that_does_not_start_with_session_is_a_launch() {
        for line in [&[][..], &["example.org"], &["example.org", "session"]] {
            let words: Vec<OsString> = line.iter().map(OsString::from).collect();
            assert!(parse(&words).is_none(), "{line:?}");
        }
    }

    #[test]
    fn words_a_command_does_not_take_are_refused_by_name() {
        assert!(refusal(&["session", "--import-chrome"]).contains("--import-chrome"));
        assert!(refusal(&["session", "--text", "example.org"]).contains("example.org"));
        assert!(refusal(&["session", "cookies"]).contains("no command cookies"));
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
        ] {
            assert_eq!(decode(encode(&ask)).unwrap().unwrap(), ask);
        }
    }

    #[test]
    fn a_command_this_canopy_does_not_know_is_refused_with_a_sentence() {
        for (message, names) in [
            (json!({ "query": "cookies" }), "cookies"),
            (json!({ "query": "session", "load": true }), "load"),
            (json!({ "query": "session", "text": "yes" }), "session"),
            (json!({ "query": 7 }), "7"),
            (json!({ "query": "session", "urls": [] }), "urls"),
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
        browser: Browser,
        navigation: Navigation,
        live: HashMap<VisitId, std::result::Result<String, String>>,
        _folder: tempfile::TempDir,
    }

    impl FakeHost {
        fn new() -> Self {
            let folder = tempfile::tempdir().unwrap();
            Self {
                browser: Browser::open(&folder.path().join("forest.sqlite3")).unwrap(),
                navigation: Navigation::default(),
                live: HashMap::new(),
                _folder: folder,
            }
        }

        /// Opens `path` and shows it, as the window does when a load commits.
        fn show(&mut self, path: &str, target: NavigationTarget) -> VisitId {
            let url = self
                .browser
                .navigate(&mut self.navigation, url(path), target)
                .unwrap();
            let ticket = self.navigation.pending_ticket().unwrap();
            self.navigation.started(ticket);
            assert!(self
                .browser
                .commit_load(&mut self.navigation, ticket, url, Visibility::Selected)
                .unwrap());
            self.browser.snapshot().unwrap().current.unwrap()
        }

        fn ask(&self, look: Look) -> Result<Value> {
            let answered = Rc::new(RefCell::new(None));
            let slot = answered.clone();
            answer(Ask::Look(look), self, move |answer| {
                assert!(slot.replace(Some(answer)).is_none(), "answered twice");
            });
            let answer = answered.borrow_mut().take();
            answer.expect("answered")
        }
    }

    impl Host for FakeHost {
        fn look<T>(&self, read: impl FnOnce(&Browser, &Seen) -> Result<T>) -> Result<T> {
            let forest = ForestProjection::from_snapshot(
                self.browser.snapshot()?,
                self.browser.tree_states()?,
            )?;
            read(
                &self.browser,
                &Seen {
                    forest: &forest,
                    live: &HashSet::new(),
                    loaded: &HashSet::new(),
                    pending: None,
                    loading: false,
                },
            )
        }

        fn shown_text(&self, done: Box<dyn FnOnce(Result<String>)>) {
            let shown = self.browser.snapshot().unwrap().current;
            done(match shown.and_then(|id| self.live.get(&id)) {
                Some(text) => text.clone().map_err(|error| anyhow!(error)),
                None => Err(anyhow!("No page is shown.")),
            })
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
}
