//! A password manager reached through a helper program.
//!
//! Canopy runs the helper once per question, with the question as its only argument, a
//! JSON request on its input and a JSON answer on its output:
//!
//! - `get` with `url` and `origin` answers `{"logins": [{"username": "…", "password": "…"}]}`,
//!   the accounts the manager holds for that page.
//! - `store` with `url`, `origin`, `username` and `password` keeps that login and answers `{}`.
//! - `unlock` asks the user to unlock the manager, in the manager's own way, and answers
//!   `{"state": "…"}`, or `{"cancelled": true}`.
//!
//! Any answer may instead be `{"locked": true}` or `{"error": "…"}`. Every request also
//! carries `state`: the text the last `unlock` answered, or null. Canopy keeps it in memory
//! only, so a helper can hold an unlocked session without writing it anywhere.
//!
//! The helper decides which accounts match a page. Canopy asks only for pages loaded over
//! HTTPS, or from this computer.

use std::{
    cell::{Cell, RefCell},
    collections::{HashSet, VecDeque},
    ffi::OsStr,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use anyhow::{anyhow, bail, Context, Result};
use gio::prelude::*;
use serde_json::{json, Value};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    address::WebOrigin,
    logins::{Done, Login, LoginId, LoginProvider, Reply, SavedLogin},
    secret::Secret,
};

/// Helpers are programs named `canopy-login-<name>`.
const PREFIX: &str = "canopy-login-";
/// The file in the data folder that names the chosen helper.
const SETTING: &str = "login-helper";
/// How many lookups keep their passwords at hand for a fill that follows.
const RECENT: usize = 4;
/// The most accounts one page is offered.
const MOST: usize = 20;

/// The password provider recorded in the data folder.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConfiguredProvider {
    Vault,
    Off,
    Helper(String),
}

/// An executable `canopy-login-<name>` helper discovered next to Canopy or on PATH.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstalledHelper {
    pub name: String,
    pub display_name: String,
    pub program: PathBuf,
}

/// The provider recorded in the data folder.
pub fn configured(data_dir: &Path) -> ConfiguredProvider {
    let Ok(raw) = std::fs::read_to_string(data_dir.join(SETTING)) else {
        return ConfiguredProvider::Vault;
    };
    match raw.trim() {
        "" => ConfiguredProvider::Vault,
        "off" => ConfiguredProvider::Off,
        name => ConfiguredProvider::Helper(name.to_owned()),
    }
}

/// Records the password provider in the data folder.
pub fn configure(data_dir: &Path, provider: &ConfiguredProvider) -> Result<()> {
    let path = data_dir.join(SETTING);
    match provider {
        ConfiguredProvider::Vault => {
            if path.exists() {
                std::fs::remove_file(path)?;
            }
        }
        ConfiguredProvider::Off => std::fs::write(path, "off\n")?,
        ConfiguredProvider::Helper(name) => std::fs::write(path, format!("{name}\n"))?,
    }
    Ok(())
}

pub struct LoginHelper {
    inner: Rc<Inner>,
}

struct Inner {
    program: PathBuf,
    name: String,
    /// What the last `unlock` answered, handed back with every request.
    state: RefCell<Option<Zeroizing<String>>>,
    /// The accounts of the last few lookups, newest last.
    found: RefCell<VecDeque<Vec<Found>>>,
    next_id: Cell<i64>,
}

struct Found {
    login: SavedLogin,
    password: Secret,
}

impl LoginHelper {
    /// Finds the helper called `name`: a path, or the `<name>` of a `canopy-login-<name>`
    /// program next to Canopy or on the PATH.
    pub fn find(name: &str) -> Result<Self> {
        let command = Self::command(name);
        let program = if name.contains('/') {
            command
        } else {
            Self::search_dirs()
                .into_iter()
                .map(|directory| directory.join(&command))
                .find(|candidate| is_executable(candidate))
                .with_context(|| {
                    format!("The login helper {name} was not found. Canopy looks for a program called {} next to itself and on your PATH.", command.display())
                })?
        };
        if !is_executable(&program) {
            bail!("The login helper {} was not found.", program.display());
        }
        Ok(Self {
            inner: Rc::new(Inner {
                name: Self::display_name(&program),
                program,
                state: RefCell::new(None),
                found: RefCell::default(),
                next_id: Cell::new(1),
            }),
        })
    }

    /// Discovers installed `canopy-login-<name>` helpers next to Canopy and on PATH.
    pub fn discover() -> Vec<InstalledHelper> {
        Self::discover_in(Self::search_dirs())
    }

    fn search_dirs() -> Vec<PathBuf> {
        let beside = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.to_owned()));
        let path = std::env::var_os("PATH").unwrap_or_default();
        beside
            .into_iter()
            .chain(std::env::split_paths(&path))
            .collect()
    }

    fn discover_in(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<InstalledHelper> {
        let mut seen = HashSet::new();
        let mut helpers = Vec::new();
        for dir in dirs {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let file_name = entry.file_name();
                let Some(file_name) = file_name.to_str() else {
                    continue;
                };
                let Some(name) = file_name.strip_prefix(PREFIX) else {
                    continue;
                };
                if !is_valid_helper_name(name) {
                    continue;
                }
                let program = entry.path();
                if !is_executable(&program) {
                    continue;
                }
                if !seen.insert(name.to_owned()) {
                    continue;
                }
                helpers.push(InstalledHelper {
                    name: name.to_owned(),
                    display_name: Self::display_name(&program),
                    program,
                });
            }
        }
        helpers.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        });
        helpers
    }

    pub(crate) fn configured_display_name(name: &str) -> String {
        Self::display_name(&Self::command(name))
    }

    fn command(name: &str) -> PathBuf {
        if name.contains('/') {
            name.into()
        } else {
            format!("{PREFIX}{name}").into()
        }
    }

    fn display_name(command: &Path) -> String {
        let stem = command
            .file_stem()
            .map(|stem| stem.to_string_lossy())
            .unwrap_or_default();
        let short = stem.strip_prefix(PREFIX).unwrap_or(&stem);
        let mut letters = short.chars();
        letters
            .next()
            .map(|first| first.to_uppercase().chain(letters).collect())
            .unwrap_or_else(|| "the login helper".to_owned())
    }
}

impl Inner {
    /// Runs the helper with one question and hands its answer to `done`, on this thread,
    /// once it exits or `patience` runs out.
    fn ask(
        self: &Rc<Self>,
        verb: &str,
        mut request: Value,
        patience: Duration,
        done: impl FnOnce(Result<Value>) + 'static,
    ) {
        use gio::SubprocessFlags as Flags;
        request["state"] = match self.state.borrow().as_ref() {
            Some(state) => json!(state.as_str()),
            None => Value::Null,
        };
        let input = Zeroizing::new(request.to_string());
        forget(&mut request);
        let process = match gio::Subprocess::newv(
            &[self.program.as_os_str(), OsStr::new(verb)],
            Flags::STDIN_PIPE | Flags::STDOUT_PIPE,
        ) {
            Ok(process) => process,
            Err(error) => {
                return done(Err(anyhow!(
                    "Could not start {}'s login helper. {}",
                    self.name,
                    error.message()
                )))
            }
        };
        let done = Rc::new(RefCell::new(Some(done)));
        let cancel = gio::Cancellable::new();
        let timer = {
            let (done, cancel, process, name) = (
                done.clone(),
                cancel.clone(),
                process.clone(),
                self.name.clone(),
            );
            glib::timeout_add_local_once(patience, move || {
                if let Some(done) = done.borrow_mut().take() {
                    cancel.cancel();
                    process.force_exit();
                    done(Err(anyhow!("{name} took too long to answer.")));
                }
            })
        };
        let name = self.name.clone();
        process.communicate_utf8_async(Some(input.to_string()), Some(&cancel), move |result| {
            let Some(done) = done.borrow_mut().take() else {
                return;
            };
            timer.remove();
            done(match result {
                Ok((Some(output), _)) => answer(&name, &output),
                Ok(_) => Err(anyhow!("{name}'s login helper gave no answer.")),
                Err(error) => Err(anyhow!(
                    "{name}'s login helper stopped. {}",
                    error.message()
                )),
            });
        });
    }
}

impl LoginProvider for LoginHelper {
    fn name(&self) -> String {
        self.inner.name.clone()
    }

    fn for_page(&self, page: &Url, done: Done<Vec<SavedLogin>>) {
        let Some(origin) = WebOrigin::of(page).filter(|_| asked_about(page)) else {
            return done(Ok(Reply::Ready(Vec::new())));
        };
        let inner = self.inner.clone();
        let request = json!({ "url": page.as_str(), "origin": origin.as_str() });
        self.inner
            .ask("get", request, Duration::from_secs(30), move |answer| {
                done(answer.map(|mut answer| {
                    if answer["locked"] == true {
                        return Reply::Locked;
                    }
                    let found = found(&answer, &origin, &inner.next_id);
                    forget(&mut answer);
                    let logins = found.iter().map(|found| found.login.clone()).collect();
                    let mut recent = inner.found.borrow_mut();
                    recent.push_back(found);
                    while recent.len() > RECENT {
                        recent.pop_front();
                    }
                    Reply::Ready(logins)
                }));
            });
    }

    fn password(&self, login: &SavedLogin) -> Result<Secret> {
        self.inner
            .found
            .borrow()
            .iter()
            .flatten()
            .find(|found| {
                found.login.id == login.id
                    && found.login.origin == login.origin
                    && found.login.username == login.username
            })
            .map(|found| Secret::new(found.password.expose().to_owned()))
            .context("That login is no longer at hand. Reload the page and try again.")
    }

    fn save(&self, login: Login, done: Done<()>) {
        let request = json!({
            "url": format!("{}/", login.origin.as_str()),
            "origin": login.origin.as_str(),
            "username": login.username,
            "password": login.password.expose(),
        });
        self.inner
            .ask("store", request, Duration::from_secs(60), move |answer| {
                done(answer.map(|answer| {
                    if answer["locked"] == true {
                        Reply::Locked
                    } else {
                        Reply::Ready(())
                    }
                }));
            });
    }

    fn unlock(&self, done: Box<dyn FnOnce(Result<bool>)>) {
        let inner = self.inner.clone();
        // The user may take a while over a master password.
        self.inner.ask(
            "unlock",
            json!({}),
            Duration::from_secs(300),
            move |answer| {
                done(answer.map(|mut answer| {
                    if answer["cancelled"] == true || answer["locked"] == true {
                        return false;
                    }
                    if let Some(state) = answer["state"].as_str() {
                        *inner.state.borrow_mut() = Some(Zeroizing::new(state.to_owned()));
                    }
                    forget(&mut answer);
                    true
                }));
            },
        );
    }
}

/// Whether the helper is asked about `page` at all: a manager matches accounts by site
/// name, so a page that anyone on the network could have rewritten is not offered one.
fn asked_about(page: &Url) -> bool {
    let local = match page.host() {
        Some(url::Host::Domain(name)) => name == "localhost",
        Some(url::Host::Ipv4(address)) => address.is_loopback(),
        Some(url::Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    };
    page.scheme() == "https" || local
}

/// The helper's answer as JSON, or the error it reports.
fn answer(name: &str, output: &str) -> Result<Value> {
    let answer: Value = serde_json::from_str(output.trim())
        .ok()
        .filter(Value::is_object)
        .with_context(|| format!("{name}'s login helper gave an answer Canopy cannot read."))?;
    if let Some(error) = answer["error"].as_str() {
        let shown: String = error.chars().take(300).collect();
        bail!("{name}: {shown}");
    }
    Ok(answer)
}

/// The accounts in a `get` answer, each given a number of its own.
fn found(answer: &Value, origin: &WebOrigin, next_id: &Cell<i64>) -> Vec<Found> {
    let Some(logins) = answer["logins"].as_array() else {
        return Vec::new();
    };
    logins
        .iter()
        .filter_map(|login| {
            let password = login["password"].as_str().filter(|p| !p.is_empty())?;
            let id = next_id.get();
            next_id.set(id + 1);
            Some(Found {
                login: SavedLogin {
                    id: LoginId::new(id),
                    origin: origin.clone(),
                    username: login["username"].as_str().unwrap_or_default().to_owned(),
                },
                password: Secret::new(password.to_owned()),
            })
        })
        .take(MOST)
        .collect()
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|meta| meta.is_file() && (meta.permissions().mode() & 0o111) != 0)
}

fn is_valid_helper_name(name: &str) -> bool {
    if name.is_empty() || name.contains('/') || matches!(name, "vault" | "off") {
        return false;
    }
    if name.ends_with('~')
        || name.ends_with(".bak")
        || name.ends_with(".orig")
        || name.ends_with(".rpmnew")
        || name.contains(".dpkg-")
    {
        return false;
    }
    true
}

/// Wipes the passwords and session text a request or an answer carried.
fn forget(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(forget),
        Value::Object(fields) => fields.values_mut().for_each(forget),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_answer_is_an_object_or_the_helpers_error() {
        assert_eq!(
            answer("Test", " {\"locked\": true}\n").unwrap()["locked"],
            true
        );
        let error = answer("Test", r#"{"error": "not signed in"}"#).unwrap_err();
        assert_eq!(error.to_string(), "Test: not signed in");
        for unreadable in ["", "nope", "[]", "3"] {
            assert!(answer("Test", unreadable).is_err(), "{unreadable}");
        }
    }

    #[test]
    fn found_accounts_belong_to_the_page_and_keep_their_passwords() {
        let origin = WebOrigin::of(&Url::parse("https://example.test/").unwrap()).unwrap();
        let next = Cell::new(7);
        let answer = json!({ "logins": [
            { "username": "alice", "password": "fake-a" },
            { "username": "empty", "password": "" },
            { "password": "fake-b" },
            "junk",
        ] });
        let found = found(&answer, &origin, &next);
        let seen: Vec<_> = found
            .iter()
            .map(|f| (f.login.username.as_str(), f.password.expose()))
            .collect();
        assert_eq!(seen, [("alice", "fake-a"), ("", "fake-b")]);
        assert!(found.iter().all(|f| f.login.origin == origin));
        assert_ne!(found[0].login.id, found[1].login.id);
        assert_eq!(next.get(), 9);
        assert!(super::found(&json!({}), &origin, &next).is_empty());
    }

    #[test]
    fn only_secure_or_local_pages_are_asked_about() {
        let asked = |page: &str| asked_about(&Url::parse(page).unwrap());
        assert!(asked("https://example.test/login"));
        assert!(asked("http://localhost:8080/"));
        assert!(asked("http://127.0.0.1:8080/"));
        assert!(asked("http://[::1]/"));
        assert!(!asked("http://example.test/login"));
        assert!(!asked("http://localhost.example.test/"));
    }

    #[test]
    fn the_chosen_provider_is_remembered_in_the_data_folder() {
        let directory = tempfile::tempdir().unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Vault);

        configure(directory.path(), &ConfiguredProvider::Helper("pass".into())).unwrap();
        assert_eq!(
            configured(directory.path()),
            ConfiguredProvider::Helper("pass".into())
        );

        configure(directory.path(), &ConfiguredProvider::Off).unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Off);
        assert_eq!(
            std::fs::read_to_string(directory.path().join(SETTING)).unwrap(),
            "off\n"
        );

        configure(directory.path(), &ConfiguredProvider::Vault).unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Vault);
        assert!(!directory.path().join(SETTING).exists());

        std::fs::write(directory.path().join(SETTING), "  \n").unwrap();
        assert_eq!(configured(directory.path()), ConfiguredProvider::Vault);
    }

    #[test]
    fn discover_filters_deduplicates_follows_symlinks_and_sorts() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first");
        let second = root.path().join("second");
        let target_dir = root.path().join("targets");
        std::fs::create_dir_all(&first).unwrap();
        std::fs::create_dir_all(&second).unwrap();
        std::fs::create_dir_all(&target_dir).unwrap();

        let make_file = |path: &Path, mode: u32| {
            std::fs::write(path, "#!/bin/sh\n").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };

        make_file(&first.join("canopy-login-zeta"), 0o755);
        make_file(&first.join("canopy-login-notexec"), 0o644);
        make_file(&first.join("canopy-login-vault"), 0o755);
        make_file(&first.join("canopy-login-off"), 0o755);
        make_file(&first.join("canopy-login-"), 0o755);
        make_file(&first.join("canopy-login-alpha~"), 0o755);
        make_file(&first.join("canopy-login-alpha.bak"), 0o755);
        make_file(&first.join("canopy-login-alpha.orig"), 0o755);
        make_file(&first.join("canopy-login-alpha.rpmnew"), 0o755);
        make_file(&first.join("canopy-login-alpha.dpkg-old"), 0o755);
        std::fs::create_dir(first.join("canopy-login-subdir")).unwrap();
        make_file(&first.join("other-tool"), 0o755);

        let linked_target = target_dir.join("real-helper");
        make_file(&linked_target, 0o755);
        std::os::unix::fs::symlink(&linked_target, first.join("canopy-login-alpha")).unwrap();
        std::os::unix::fs::symlink(
            target_dir.join("missing"),
            first.join("canopy-login-broken"),
        )
        .unwrap();

        make_file(&second.join("canopy-login-zeta"), 0o755);
        make_file(&second.join("canopy-login-mid.sh"), 0o755);

        let helpers = LoginHelper::discover_in([first.clone(), second.clone()]);
        let names: Vec<_> = helpers.iter().map(|h| h.name.as_str()).collect();
        assert_eq!(names, vec!["alpha", "mid.sh", "zeta"]);
        assert_eq!(helpers[0].display_name, "Alpha");
        assert_eq!(helpers[1].display_name, "Mid");
        assert_eq!(helpers[2].display_name, "Zeta");
        assert_eq!(helpers[2].program, first.join("canopy-login-zeta"));
    }

    #[test]
    fn find_requires_executable_bit() {
        let dir = tempfile::tempdir().unwrap();
        let non_exec = dir.path().join("canopy-login-plain");
        std::fs::write(&non_exec, "#!/bin/sh\n").unwrap();
        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(LoginHelper::find(non_exec.to_str().unwrap()).is_err());

        std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(LoginHelper::find(non_exec.to_str().unwrap()).is_ok());
    }

    #[test]
    fn a_secret_carried_in_json_is_wiped() {
        let mut value = json!({ "logins": [{ "password": "fake" }], "state": "session" });
        forget(&mut value);
        assert_eq!(
            value,
            json!({ "logins": [{ "password": "" }], "state": "" })
        );
    }
}
