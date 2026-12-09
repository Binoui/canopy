//! Signing in on the live page: noticing its sign-in fields, filling the login the user
//! picked, and hearing the login the user sends.

use std::rc::{Rc, Weak};

use anyhow::{anyhow, Result};
use serde_json::Value;
use url::Url;
use zeroize::Zeroizing;

use super::{LivePage, NativeState, WORLD};
use crate::{
    address::WebOrigin,
    logins::{Login, FIELDS_SCRIPT},
    pages::{
        engine::{EngineView, Frames, MessageHandler, ScriptTime, UserScript, ViewConfig},
        LoginEvent, PageEvent, Pages,
    },
    secret::Secret,
};

/// Script message the helper posts when sign-in fields appear or go away.
pub(super) const CHANGED: &str = "canopyLoginFields";
/// Script message carrying the user name and password the user sends to the page.
pub(super) const SENT: &str = "canopyLoginSent";

/// Adds the helper to the page's isolated world. Only the top frame gets it: a login is
/// never offered to, or filled into, an embedded frame.
pub(super) fn configure(config: &mut ViewConfig) {
    config.scripts.push(UserScript {
        source: FIELDS_SCRIPT,
        world: WORLD,
        frames: Frames::Top,
        time: ScriptTime::DocumentStart,
    });
    for name in [CHANGED, SENT] {
        config
            .message_handlers
            .push(MessageHandler { name, world: WORLD });
    }
}

/// Asks `view` what sign-in fields it currently shows for `page`, delivering a `LoginEvent`
/// only if the document's origin matches `page`'s origin.
pub(super) fn look(
    view: &dyn EngineView,
    page: Url,
    done: impl FnOnce(Option<LoginEvent>) + 'static,
) {
    view.evaluate(
        "JSON.stringify(globalThis.__canopyLogins?.state() ?? null)",
        WORLD,
        None,
        Some(Box::new(move |result| {
            let value = result
                .ok()
                .and_then(|value| serde_json::from_str::<Value>(value.as_str()).ok());
            done(value.and_then(|value| fields(&value, &page)));
        })),
    );
}

/// Types a saved login into `view`'s sign-in fields. `current_url` must still be on `origin`,
/// and the helper checks `location.origin` again synchronously as it fills.
pub(super) fn fill(
    view: &dyn EngineView,
    current_url: Option<&Url>,
    origin: &WebOrigin,
    username: &str,
    password: &Secret,
    done: impl FnOnce(Result<()>) + 'static,
) {
    let on_origin = current_url.and_then(WebOrigin::of).as_ref() == Some(origin);
    if !on_origin {
        return done(Err(moved()));
    }
    let quoted = |text: &str| {
        Zeroizing::new(serde_json::to_string(text).expect("a string serializes as JSON"))
    };
    let script = Zeroizing::new(format!(
        "JSON.stringify(globalThis.__canopyLogins?.fill({},{},{}) ?? null)",
        *quoted(origin.as_str()),
        *quoted(username),
        *quoted(password.expose()),
    ));
    view.evaluate(
        &script,
        WORLD,
        None,
        Some(Box::new(move |result| {
            let value = result
                .ok()
                .and_then(|value| serde_json::from_str::<Value>(value.as_str()).ok());
            done(match value.as_ref().and_then(Value::as_str) {
                Some("filled" | "username") => Ok(()),
                Some("origin") => Err(moved()),
                _ => Err(anyhow!("This page has no sign-in fields to fill.")),
            });
        })),
    );
}

/// Hears the helper's messages. Messages to other names are not the helper's.
pub(super) fn message(weak: &Weak<NativeState>, name: &str, body: Option<Zeroizing<String>>) {
    match name {
        CHANGED => {
            if let Some(state) = Pages::enter_native(weak) {
                state.look_for_login_fields();
            }
        }
        SENT => {
            if let (Some(state), Some(value)) = (Pages::enter_native(weak), body) {
                state.login_sent(&value);
            }
        }
        _ => {}
    }
}

impl NativeState {
    /// Asks the document on screen what sign-in fields it shows, and reports the answer if
    /// that document is still the one on screen.
    pub(super) fn look_for_login_fields(self: &Rc<Self>) {
        let Some(ticket) = self.ticket() else { return };
        let weak = Rc::downgrade(self);
        look(&*self.native, ticket.page_url.clone(), move |event| {
            let Some(state) = Pages::enter_native(&weak) else {
                return;
            };
            if !state.valid(&ticket) {
                return;
            }
            if let Some(event) = event {
                state.emit(PageEvent::Login(event));
            }
        });
    }

    /// The helper heard the user send a login. It counts for the committed document's
    /// origin only: a load that has started but not committed leaves that document in place.
    fn login_sent(&self, message: &str) {
        let origin = self
            .navigation
            .borrow()
            .current
            .as_ref()
            .and_then(|document| WebOrigin::of(&document.page_url));
        if let Some(login) = origin.and_then(|origin| sent(message, origin)) {
            self.emit(PageEvent::Login(LoginEvent::Sent(login)));
        }
    }
}

impl LivePage {
    /// Types a saved login into the page's sign-in fields. The page must still be on the
    /// origin the login was saved for, which the helper checks again as it fills.
    pub(in crate::pages) fn fill_login(
        &self,
        origin: &WebOrigin,
        username: &str,
        password: &Secret,
        done: impl FnOnce(Result<()>) + 'static,
    ) {
        let ticket = self.state.ticket();
        fill(
            &*self.state.native,
            ticket.as_ref().map(|ticket| &ticket.page_url),
            origin,
            username,
            password,
            done,
        );
    }
}

fn moved() -> anyhow::Error {
    anyhow!("The page changed before the login could be filled.")
}

/// The helper's answer about a document, when that document is of the page's own origin.
fn fields(value: &Value, page: &Url) -> Option<LoginEvent> {
    let document = Url::parse(value["url"].as_str()?).ok()?;
    (document.origin() == page.origin()).then(|| LoginEvent::Fields {
        page: page.clone(),
        username: value["username"] == true,
        password: value["password"] == true,
        asks_password: value["asks"] == true,
    })
}

/// The login in the helper's message, when it was sent from a document of `origin`.
pub(super) fn sent(message: &str, origin: WebOrigin) -> Option<Login> {
    const LIMIT: usize = 4096;
    let mut value: Value = serde_json::from_str(message).ok()?;
    let login = (|| {
        let password = value["password"].as_str()?;
        let username = value["username"].as_str()?;
        let fits = !password.is_empty() && password.len() <= LIMIT && username.len() <= LIMIT;
        (fits && value["origin"].as_str() == Some(origin.as_str())).then(|| Login {
            username: username.to_owned(),
            password: Secret::new(password.to_owned()),
            last_used: now_ms(),
            origin,
        })
    })();
    if let Some(Value::String(password)) = value.get_mut("password") {
        zeroize::Zeroize::zeroize(password);
    }
    login
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn fields_count_only_for_the_pages_own_origin() {
        let page = Url::parse("https://example.test/account").unwrap();
        let answer =
            |url: &str| json!({ "url": url, "username": false, "password": true, "asks": true });
        let Some(LoginEvent::Fields {
            page: reported,
            username: false,
            password: true,
            asks_password: true,
        }) = fields(&answer("https://example.test/sign-in"), &page)
        else {
            panic!("a document of the page's origin reports its fields");
        };
        assert_eq!(reported, page);
        assert!(fields(&answer("https://other.test/"), &page).is_none());
        assert!(fields(&answer("http://example.test/"), &page).is_none());
        assert!(fields(&Value::Null, &page).is_none());
    }

    #[test]
    fn a_sent_login_counts_only_for_the_committed_origin() {
        let origin = || WebOrigin::of(&Url::parse("https://example.test/").unwrap()).unwrap();
        let message = |origin: &str, username: &str, password: &str| {
            json!({ "origin": origin, "username": username, "password": password }).to_string()
        };
        let login = sent(&message("https://example.test", "alice", "fake"), origin()).unwrap();
        assert_eq!(login.origin, origin());
        assert_eq!(login.username, "alice");
        assert!(login.password.expose() == "fake");
        assert!(login.last_used > 0);
        assert!(sent(&message("https://other.test", "alice", "fake"), origin()).is_none());
        assert!(sent(&message("https://example.test", "alice", ""), origin()).is_none());
        let long = "x".repeat(4097);
        assert!(sent(&message("https://example.test", "alice", &long), origin()).is_none());
        assert!(sent("not json", origin()).is_none());
    }
}
