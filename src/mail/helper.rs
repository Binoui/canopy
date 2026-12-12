//! External `canopy-mail-<name>` JSON-over-stdio mail helper sources.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use anyhow::{bail, Context, Result};
use serde_json::Value;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

use super::{Account, LogoPolicy, Message, MessageId, SourceCapabilities, SourceId, Trouble};

pub const PREFIX: &str = "canopy-mail-";
pub const MAX_STDOUT_BYTES: usize = 512 * 1024;
pub const MAX_ACCOUNTS: usize = 10;
pub const MAX_MESSAGES_PER_ACCOUNT: usize = 50;
pub const MAX_SNIPPET_CHARS: usize = 190;
pub const MAX_ERROR_CHARS: usize = 300;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveredHelper {
    pub name: String,
    pub label: String,
    pub program: PathBuf,
}

#[derive(Debug, PartialEq)]
pub enum CheckResponse {
    Ok {
        provider: Option<String>,
        capabilities: SourceCapabilities,
        accounts: Vec<Account>,
    },
    Locked {
        provider: Option<String>,
    },
    Error(String),
}

#[derive(Debug, Eq, PartialEq)]
pub enum MarkReadResponse {
    Ok,
    Locked,
    Error(String),
}

#[derive(Debug)]
pub enum UnlockResponse {
    Unlocked(Zeroizing<String>),
    Cancelled,
    Locked,
    Error(String),
}

pub fn source_id(name: &str) -> SourceId {
    SourceId::new(format!("helper:{name}"))
}

pub fn is_valid_helper_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name != "."
        && name != ".."
        && !name.contains("..")
        && name
            .chars()
            .all(|c| !c.is_whitespace() && !c.is_control() && c != '/' && c != '\\')
}

pub fn is_valid_helper_spec(spec: &str) -> bool {
    if spec.starts_with('/') {
        if spec.chars().any(char::is_control) {
            return false;
        }
        let path = Path::new(spec);
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return false;
        }
        let Some(stem) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let short = stem.strip_prefix(PREFIX).unwrap_or(stem);
        return is_valid_helper_name(short);
    }
    is_valid_helper_name(spec)
}

pub fn display_label(name: &str) -> String {
    let mut chars = name.chars();
    chars
        .next()
        .map(|first| first.to_uppercase().chain(chars).collect())
        .unwrap_or_else(|| "Mail helper".to_owned())
}

pub fn label_for_spec(spec: &str) -> String {
    if spec.contains('/') {
        let stem = Path::new(spec)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let short = stem.strip_prefix(PREFIX).unwrap_or(stem);
        return display_label(short);
    }
    display_label(spec)
}

fn search_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(beside) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        dirs.push(beside);
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn discover_helpers() -> Vec<DiscoveredHelper> {
    discover_helpers_in(search_dirs())
}

pub fn discover_helpers_in(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<DiscoveredHelper> {
    let mut seen = HashSet::new();
    let mut found = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut names: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
        names.sort();
        for path in names {
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(suffix) = file_name.strip_prefix(PREFIX) else {
                continue;
            };
            if !is_valid_helper_name(suffix) || !is_executable_file(&path) {
                continue;
            }
            if seen.insert(suffix.to_owned()) {
                found.push(DiscoveredHelper {
                    name: suffix.to_owned(),
                    label: display_label(suffix),
                    program: path,
                });
            }
        }
    }
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

pub fn find_helper(name: &str) -> Result<DiscoveredHelper> {
    find_helper_in(name, search_dirs())
}

pub fn find_helper_in(
    name: &str,
    dirs: impl IntoIterator<Item = PathBuf>,
) -> Result<DiscoveredHelper> {
    if name.contains('/') {
        if name.starts_with('-') || name.chars().any(char::is_control) {
            bail!("The mail helper path {name:?} is not valid.");
        }
        let program = PathBuf::from(name);
        if !is_executable_file(&program) {
            bail!("The mail helper {} was not found.", program.display());
        }
        let resolved = fs::canonicalize(&program).unwrap_or(program);
        let stem = resolved
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let short = stem.strip_prefix(PREFIX).unwrap_or(stem);
        if !is_valid_helper_name(short) {
            bail!("The mail helper name {short:?} is not valid.");
        }
        let spec = resolved.to_str().unwrap_or(name).to_owned();
        return Ok(DiscoveredHelper {
            name: spec,
            label: display_label(short),
            program: resolved,
        });
    }
    if !is_valid_helper_name(name) {
        bail!("The mail helper name {name:?} is not valid.");
    }
    let command = format!("{PREFIX}{name}");
    let program = dirs
        .into_iter()
        .map(|dir| dir.join(&command))
        .find(|candidate| is_executable_file(candidate))
        .with_context(|| {
            format!(
                "The mail helper {name} was not found. Canopy looks for an executable called {command} next to itself and on your PATH."
            )
        })?;
    Ok(DiscoveredHelper {
        name: name.to_owned(),
        label: display_label(name),
        program,
    })
}

fn parse_http_url(raw: &str) -> Option<Url> {
    let url = Url::parse(raw.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some()).then_some(url)
}

fn truncate_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn parse_json_object(raw: &[u8]) -> Result<Value, Trouble> {
    if raw.len() > MAX_STDOUT_BYTES {
        return Err(Trouble::Unreadable);
    }
    let text = std::str::from_utf8(raw).map_err(|_| Trouble::Unreadable)?;
    serde_json::from_str::<Value>(text.trim())
        .ok()
        .filter(Value::is_object)
        .ok_or(Trouble::Unreadable)
}

fn provider_name(value: &Value) -> Option<String> {
    value
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

pub fn parse_check_output(
    source: &SourceId,
    default_label: &str,
    raw: &[u8],
) -> Result<CheckResponse, Trouble> {
    let value = parse_json_object(raw)?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Ok(CheckResponse::Error(truncate_chars(
            error.trim(),
            MAX_ERROR_CHARS,
        )));
    }
    let provider = provider_name(&value);
    if value.get("locked") == Some(&Value::Bool(true)) {
        return Ok(CheckResponse::Locked { provider });
    }
    let accounts_raw = value
        .get("accounts")
        .and_then(Value::as_array)
        .ok_or(Trouble::Unreadable)?;
    let capabilities = SourceCapabilities {
        can_mark_read: value
            .get("capabilities")
            .and_then(|c| c.get("markRead"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    };
    let source_label = provider.as_deref().unwrap_or(default_label);
    let mut accounts: Vec<Account> = Vec::with_capacity(accounts_raw.len().min(MAX_ACCOUNTS));
    for account_val in accounts_raw.iter().take(MAX_ACCOUNTS) {
        let Some(obj) = account_val.as_object() else {
            return Err(Trouble::Unreadable);
        };
        let address = obj
            .get("address")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(Trouble::Unreadable)?
            .to_owned();
        let inbox = obj
            .get("inbox")
            .and_then(Value::as_str)
            .and_then(parse_http_url);
        let mut messages = Vec::new();
        if let Some(messages_val) = obj.get("messages") {
            let messages_arr = messages_val.as_array().ok_or(Trouble::Unreadable)?;
            for msg_val in messages_arr.iter().take(MAX_MESSAGES_PER_ACCOUNT) {
                let Some(msg) = msg_val.as_object() else {
                    return Err(Trouble::Unreadable);
                };
                let id = msg
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .ok_or(Trouble::Unreadable)?
                    .to_owned();
                let from = msg
                    .get("from")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_owned();
                let from_address = msg
                    .get("fromAddress")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned);
                let subject = msg
                    .get("subject")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("(no subject)")
                    .to_owned();
                let snippet = msg
                    .get("snippet")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                let snippet = truncate_chars(&snippet, MAX_SNIPPET_CHARS);
                let issued = msg.get("issued").and_then(Value::as_i64);
                let link = msg
                    .get("link")
                    .and_then(Value::as_str)
                    .and_then(parse_http_url);
                messages.push(Message {
                    id: MessageId::new(id),
                    from,
                    from_address,
                    subject,
                    snippet,
                    issued,
                    link,
                    can_mark_read: capabilities.can_mark_read,
                    unmarked: None,
                    unmarked_detail: None,
                });
            }
        }
        let unread = obj
            .get("unread")
            .and_then(Value::as_u64)
            .map(|n| n.min(u64::from(u32::MAX)) as u32)
            .unwrap_or(messages.len() as u32);
        if accounts
            .iter()
            .any(|seen| seen.address.eq_ignore_ascii_case(&address))
        {
            continue;
        }
        accounts.push(Account {
            source: source.clone(),
            source_label: source_label.to_owned(),
            address,
            unread,
            messages,
            inbox,
            logo_policy: LogoPolicy::MonogramOnly,
            can_mark_read: capabilities.can_mark_read,
        });
    }
    Ok(CheckResponse::Ok {
        provider,
        capabilities,
        accounts,
    })
}

pub fn parse_mark_read_output(raw: &[u8]) -> Result<MarkReadResponse, Trouble> {
    let value = parse_json_object(raw)?;
    if let Some(error) = value.get("error").and_then(Value::as_str) {
        return Ok(MarkReadResponse::Error(truncate_chars(
            error.trim(),
            MAX_ERROR_CHARS,
        )));
    }
    if value.get("locked") == Some(&Value::Bool(true)) {
        return Ok(MarkReadResponse::Locked);
    }
    Ok(MarkReadResponse::Ok)
}

pub fn parse_unlock_output(raw: &[u8]) -> Result<UnlockResponse, Trouble> {
    let mut value = parse_json_object(raw)?;
    let response = if let Some(error) = value.get("error").and_then(Value::as_str) {
        Ok(UnlockResponse::Error(truncate_chars(
            error.trim(),
            MAX_ERROR_CHARS,
        )))
    } else if value.get("cancelled") == Some(&Value::Bool(true)) {
        Ok(UnlockResponse::Cancelled)
    } else if value.get("locked") == Some(&Value::Bool(true)) {
        Ok(UnlockResponse::Locked)
    } else if let Some(state) = value.get("state").and_then(Value::as_str) {
        Ok(UnlockResponse::Unlocked(Zeroizing::new(state.to_owned())))
    } else {
        Err(Trouble::Unreadable)
    };
    forget(&mut value);
    response
}

fn forget(value: &mut Value) {
    match value {
        Value::String(text) => text.zeroize(),
        Value::Array(items) => items.iter_mut().for_each(forget),
        Value::Object(fields) => fields.values_mut().for_each(forget),
        _ => {}
    }
}

#[cfg(feature = "desktop")]
mod desktop {
    use std::{
        cell::{Cell, RefCell},
        collections::{HashMap, HashSet},
        ffi::OsStr,
        path::PathBuf,
        rc::{Rc, Weak},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    use gio::prelude::*;
    use serde_json::{json, Value};
    use zeroize::Zeroizing;

    use super::{
        forget, parse_check_output, parse_mark_read_output, parse_unlock_output, source_id,
        CheckResponse, DiscoveredHelper, MarkReadResponse, UnlockResponse, MAX_STDOUT_BYTES,
    };
    use crate::mail::{MailSource, SignedOut, SourceId, SourceSnapshot, Trouble, Unmarked};

    const CHECK_TIMEOUT: Duration = Duration::from_secs(30);
    const MARK_READ_TIMEOUT: Duration = Duration::from_secs(30);
    const UNLOCK_TIMEOUT: Duration = Duration::from_secs(300);
    const EVERY: Duration = Duration::from_secs(180);
    const RETRY: Duration = Duration::from_secs(30);
    const RETRY_MAX: Duration = Duration::from_secs(900);
    const READ_CHUNK: usize = 16 * 1024;

    type ChangedCallback = Box<dyn Fn(Vec<SignedOut>)>;
    type MarkKey = (String, String);
    type FailedMark = (Unmarked, Option<String>);
    type RunResult = Result<Zeroizing<Vec<u8>>, RunError>;
    type RunComplete = Rc<dyn Fn(RunResult)>;

    enum RunError {
        Spawn(String),
        Timeout,
        Oversized,
        Io(String),
    }

    struct ActiveRun {
        id: u64,
        cancel: gio::Cancellable,
        process: gio::Subprocess,
    }

    pub(crate) struct HelperSource {
        me: Weak<Self>,
        helper_name: String,
        id: SourceId,
        label: RefCell<String>,
        program: PathBuf,
        state: RefCell<Option<Zeroizing<String>>>,
        snapshot: RefCell<SourceSnapshot>,
        in_flight_marks: RefCell<HashSet<MarkKey>>,
        failed_marks: RefCell<HashMap<MarkKey, FailedMark>>,
        checking: Cell<bool>,
        pending_check: Cell<bool>,
        unlocking: Cell<bool>,
        failures: Cell<u32>,
        timer: RefCell<Option<glib::SourceId>>,
        next_run_id: Cell<u64>,
        active_runs: RefCell<Vec<ActiveRun>>,
        check_timeout: Cell<Duration>,
        mark_read_timeout: Cell<Duration>,
        unlock_timeout: Cell<Duration>,
        stopped: Cell<bool>,
        changed: RefCell<Option<ChangedCallback>>,
    }

    impl HelperSource {
        pub(crate) fn new(helper: DiscoveredHelper) -> Rc<Self> {
            let id = source_id(&helper.name);
            let snapshot = SourceSnapshot::empty(id.clone(), helper.label.clone());
            let source = Rc::new_cyclic(|me| Self {
                me: me.clone(),
                helper_name: helper.name,
                id,
                label: RefCell::new(helper.label),
                program: helper.program,
                state: RefCell::new(None),
                snapshot: RefCell::new(snapshot),
                in_flight_marks: RefCell::default(),
                failed_marks: RefCell::default(),
                checking: Cell::new(false),
                pending_check: Cell::new(false),
                unlocking: Cell::new(false),
                failures: Cell::new(0),
                timer: RefCell::new(None),
                next_run_id: Cell::new(1),
                active_runs: RefCell::default(),
                check_timeout: Cell::new(CHECK_TIMEOUT),
                mark_read_timeout: Cell::new(MARK_READ_TIMEOUT),
                unlock_timeout: Cell::new(UNLOCK_TIMEOUT),
                stopped: Cell::new(false),
                changed: RefCell::default(),
            });
            source.schedule_check(Duration::ZERO);
            source
        }

        pub(crate) fn helper_name(&self) -> &str {
            &self.helper_name
        }

        #[cfg(feature = "gui-smoke")]
        pub(crate) fn set_timeouts(&self, check: Duration, mark_read: Duration, unlock: Duration) {
            self.check_timeout.set(check);
            self.mark_read_timeout.set(mark_read);
            self.unlock_timeout.set(unlock);
        }

        fn emit_changed(&self, signed_out: Vec<SignedOut>) {
            if self.stopped.get() {
                return;
            }
            if let Some(callback) = self.changed.borrow().as_ref() {
                callback(signed_out);
            }
        }

        fn cancel_timer(&self) {
            if let Some(timer) = self.timer.borrow_mut().take() {
                timer.remove();
            }
        }

        fn schedule_check(&self, delay: Duration) {
            if self.stopped.get() {
                return;
            }
            self.cancel_timer();
            let weak = self.me.clone();
            let timer = glib::timeout_add_local_once(delay, move || {
                if let Some(source) = weak.upgrade() {
                    *source.timer.borrow_mut() = None;
                    source.begin_check();
                }
            });
            *self.timer.borrow_mut() = Some(timer);
        }

        fn finish_run(&self, run_id: u64) {
            self.active_runs.borrow_mut().retain(|run| run.id != run_id);
        }

        fn run_verb(
            &self,
            verb: &str,
            mut request: Value,
            patience: Duration,
            done: impl FnOnce(Result<Zeroizing<Vec<u8>>, RunError>) + 'static,
        ) {
            use gio::SubprocessFlags as Flags;

            request["state"] = match self.state.borrow().as_ref() {
                Some(state) => json!(state.as_str()),
                None => Value::Null,
            };
            let input = Zeroizing::new(request.to_string().into_bytes());
            forget(&mut request);

            let process = match gio::Subprocess::newv(
                &[self.program.as_os_str(), OsStr::new(verb)],
                Flags::STDIN_PIPE | Flags::STDOUT_PIPE,
            ) {
                Ok(process) => process,
                Err(error) => return done(Err(RunError::Spawn(error.message().to_string()))),
            };
            let (Some(stdin), Some(stdout)) = (process.stdin_pipe(), process.stdout_pipe()) else {
                process.force_exit();
                return done(Err(RunError::Spawn(
                    "Could not open helper pipes.".to_owned(),
                )));
            };

            let run_id = self.next_run_id.get();
            self.next_run_id.set(run_id.wrapping_add(1));
            let cancel = gio::Cancellable::new();
            self.active_runs.borrow_mut().push(ActiveRun {
                id: run_id,
                cancel: cancel.clone(),
                process: process.clone(),
            });

            let done = Rc::new(RefCell::new(Some(done)));
            let timer_slot: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
            let timer = {
                let weak = self.me.clone();
                let done = done.clone();
                let cancel = cancel.clone();
                let process = process.clone();
                let timer_slot = timer_slot.clone();
                glib::timeout_add_local_once(patience, move || {
                    timer_slot.borrow_mut().take();
                    if let Some(source) = weak.upgrade() {
                        source.finish_run(run_id);
                    }
                    if let Some(done) = done.borrow_mut().take() {
                        cancel.cancel();
                        process.force_exit();
                        done(Err(RunError::Timeout));
                    }
                })
            };
            *timer_slot.borrow_mut() = Some(timer);

            let complete: RunComplete = {
                let weak = self.me.clone();
                let done = done.clone();
                let timer_slot = timer_slot.clone();
                let process = process.clone();
                Rc::new(move |result| {
                    if let Some(timer) = timer_slot.borrow_mut().take() {
                        timer.remove();
                    }
                    if let Some(source) = weak.upgrade() {
                        source.finish_run(run_id);
                    }
                    process.wait_async(None::<&gio::Cancellable>, |_| {});
                    if let Some(done) = done.borrow_mut().take() {
                        done(result);
                    }
                })
            };

            let stdin_close = stdin.clone();
            let cancel_write = cancel.clone();
            stdin.write_all_async(
                input.to_vec(),
                glib::Priority::DEFAULT,
                Some(&cancel_write),
                move |res| {
                    let _ = res;
                    stdin_close.close_async(
                        glib::Priority::DEFAULT,
                        None::<&gio::Cancellable>,
                        |_| {},
                    );
                },
            );

            let buffer = Rc::new(RefCell::new(Zeroizing::new(Vec::new())));
            read_stdout_chunk(stdout, cancel, process, buffer, complete);
        }

        fn begin_check(&self) {
            if self.stopped.get() {
                return;
            }
            if self.checking.get() {
                self.pending_check.set(true);
                return;
            }
            self.checking.set(true);
            let weak = self.me.clone();
            self.run_verb(
                "check",
                json!({}),
                self.check_timeout.get(),
                move |result| {
                    if let Some(source) = weak.upgrade() {
                        source.handle_check(result);
                    }
                },
            );
        }

        fn handle_check(&self, result: Result<Zeroizing<Vec<u8>>, RunError>) {
            self.checking.set(false);
            if self.stopped.get() {
                return;
            }
            let default_label = self.label.borrow().clone();
            let mut signed_out = Vec::new();
            let next_delay = match result {
                Ok(bytes) => match parse_check_output(&self.id, &default_label, &bytes) {
                    Ok(CheckResponse::Ok {
                        provider,
                        capabilities: _,
                        accounts,
                    }) => {
                        if let Some(provider) = provider {
                            *self.label.borrow_mut() = provider;
                        }
                        let label = self.label.borrow().clone();
                        self.failures.set(0);
                        let now_ms = now_ms();
                        {
                            let mut snapshot = self.snapshot.borrow_mut();
                            for old in &snapshot.accounts {
                                if !accounts.iter().any(|a| a.address == old.address) {
                                    signed_out.push(SignedOut {
                                        source: self.id.clone(),
                                        label: label.clone(),
                                        address: old.address.clone(),
                                    });
                                }
                            }
                            *snapshot = SourceSnapshot {
                                source: self.id.clone(),
                                label,
                                accounts,
                                read_at: now_ms,
                                trouble: None,
                                trouble_detail: None,
                                locked: false,
                            };
                        }
                        self.prune_failed_marks();
                        Some(EVERY)
                    }
                    Ok(CheckResponse::Locked { provider }) => {
                        if let Some(provider) = provider {
                            *self.label.borrow_mut() = provider;
                        }
                        *self.state.borrow_mut() = None;
                        let label = self.label.borrow().clone();
                        self.failures.set(0);
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.label = label;
                        snapshot.accounts.clear();
                        snapshot.trouble = None;
                        snapshot.trouble_detail = None;
                        snapshot.locked = true;
                        None
                    }
                    Ok(CheckResponse::Error(message)) => {
                        let label = self.label.borrow().clone();
                        let failures = self.failures.get().saturating_add(1);
                        self.failures.set(failures);
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.trouble = Some(Trouble::Unreachable);
                        snapshot.trouble_detail = Some(if message.is_empty() {
                            format!("{label} reported an error.")
                        } else {
                            format!("{label}: {message}")
                        });
                        Some(backoff_delay(failures))
                    }
                    Err(trouble) => {
                        let failures = self.failures.get().saturating_add(1);
                        self.failures.set(failures);
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.trouble = Some(trouble);
                        snapshot.trouble_detail = None;
                        Some(backoff_delay(failures))
                    }
                },
                Err(error) => {
                    let label = self.label.borrow().clone();
                    let failures = self.failures.get().saturating_add(1);
                    self.failures.set(failures);
                    let mut snapshot = self.snapshot.borrow_mut();
                    match error {
                        RunError::Oversized => {
                            snapshot.trouble = Some(Trouble::Unreadable);
                            snapshot.trouble_detail = None;
                        }
                        RunError::Timeout => {
                            snapshot.trouble = Some(Trouble::Unreachable);
                            snapshot.trouble_detail =
                                Some(format!("{label} took too long to answer."));
                        }
                        RunError::Spawn(msg) | RunError::Io(msg) => {
                            snapshot.trouble = Some(Trouble::Unreachable);
                            snapshot.trouble_detail = Some(format!("{label}: {msg}"));
                        }
                    }
                    Some(backoff_delay(failures))
                }
            };

            if self.pending_check.replace(false) {
                self.schedule_check(Duration::ZERO);
            } else if let Some(delay) = next_delay {
                self.schedule_check(delay);
            }
            self.emit_changed(signed_out);
        }

        fn prune_failed_marks(&self) {
            let snapshot = self.snapshot.borrow();
            self.failed_marks.borrow_mut().retain(|(address, id), _| {
                snapshot.accounts.iter().any(|account| {
                    account.address == *address
                        && account.messages.iter().any(|m| m.id.as_str() == id)
                })
            });
        }

        fn handle_mark_read(
            &self,
            address: String,
            id: String,
            result: Result<Zeroizing<Vec<u8>>, RunError>,
        ) {
            self.in_flight_marks
                .borrow_mut()
                .remove(&(address.clone(), id.clone()));
            if self.stopped.get() {
                return;
            }
            let label = self.label.borrow().clone();
            match result {
                Ok(bytes) => match parse_mark_read_output(&bytes) {
                    Ok(MarkReadResponse::Ok) => {
                        let mut snapshot = self.snapshot.borrow_mut();
                        if let Some(account) =
                            snapshot.accounts.iter_mut().find(|a| a.address == address)
                        {
                            let before = account.messages.len();
                            account.messages.retain(|m| m.id.as_str() != id);
                            let removed = (before - account.messages.len()) as u32;
                            account.unread = account.unread.saturating_sub(removed);
                        }
                        drop(snapshot);
                        self.emit_changed(vec![]);
                        self.check_soon();
                    }
                    Ok(MarkReadResponse::Locked) => {
                        *self.state.borrow_mut() = None;
                        self.failed_marks
                            .borrow_mut()
                            .insert((address, id), (Unmarked::SignIn, None));
                        self.snapshot.borrow_mut().locked = true;
                        self.emit_changed(vec![]);
                    }
                    Ok(MarkReadResponse::Error(msg)) => {
                        let detail = if msg.is_empty() { None } else { Some(msg) };
                        self.failed_marks
                            .borrow_mut()
                            .insert((address, id), (Unmarked::NoAnswer, detail));
                        self.emit_changed(vec![]);
                    }
                    Err(_) => {
                        self.failed_marks.borrow_mut().insert(
                            (address, id),
                            (
                                Unmarked::NoAnswer,
                                Some(format!("{label} gave an unreadable answer.")),
                            ),
                        );
                        self.emit_changed(vec![]);
                    }
                },
                Err(RunError::Timeout) => {
                    self.failed_marks.borrow_mut().insert(
                        (address, id),
                        (
                            Unmarked::NoAnswer,
                            Some(format!("{label} took too long to answer.")),
                        ),
                    );
                    self.emit_changed(vec![]);
                }
                Err(RunError::Oversized) => {
                    self.failed_marks.borrow_mut().insert(
                        (address, id),
                        (
                            Unmarked::NoAnswer,
                            Some(format!("{label} gave an unreadable answer.")),
                        ),
                    );
                    self.emit_changed(vec![]);
                }
                Err(RunError::Spawn(msg) | RunError::Io(msg)) => {
                    self.failed_marks
                        .borrow_mut()
                        .insert((address, id), (Unmarked::NoAnswer, Some(msg)));
                    self.emit_changed(vec![]);
                }
            }
        }

        fn handle_unlock(&self, result: Result<Zeroizing<Vec<u8>>, RunError>) {
            self.unlocking.set(false);
            if self.stopped.get() {
                return;
            }
            let label = self.label.borrow().clone();
            match result {
                Ok(bytes) => match parse_unlock_output(&bytes) {
                    Ok(UnlockResponse::Unlocked(state)) => {
                        *self.state.borrow_mut() = Some(state);
                        {
                            let mut snapshot = self.snapshot.borrow_mut();
                            snapshot.trouble = None;
                            snapshot.trouble_detail = None;
                        }
                        self.begin_check();
                    }
                    Ok(UnlockResponse::Cancelled | UnlockResponse::Locked) => {
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.locked = true;
                        snapshot.trouble = None;
                        snapshot.trouble_detail = None;
                        drop(snapshot);
                        self.emit_changed(vec![]);
                    }
                    Ok(UnlockResponse::Error(msg)) => {
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.locked = true;
                        snapshot.trouble = Some(Trouble::Unreachable);
                        snapshot.trouble_detail = Some(if msg.is_empty() {
                            format!("{label} could not unlock.")
                        } else {
                            format!("{label}: {msg}")
                        });
                        drop(snapshot);
                        self.emit_changed(vec![]);
                    }
                    Err(trouble) => {
                        let mut snapshot = self.snapshot.borrow_mut();
                        snapshot.locked = true;
                        snapshot.trouble = Some(trouble);
                        snapshot.trouble_detail = None;
                        drop(snapshot);
                        self.emit_changed(vec![]);
                    }
                },
                Err(error) => {
                    let mut snapshot = self.snapshot.borrow_mut();
                    snapshot.locked = true;
                    match error {
                        RunError::Oversized => {
                            snapshot.trouble = Some(Trouble::Unreadable);
                            snapshot.trouble_detail = None;
                        }
                        RunError::Timeout => {
                            snapshot.trouble = Some(Trouble::Unreachable);
                            snapshot.trouble_detail =
                                Some(format!("{label} took too long to unlock."));
                        }
                        RunError::Spawn(msg) | RunError::Io(msg) => {
                            snapshot.trouble = Some(Trouble::Unreachable);
                            snapshot.trouble_detail = Some(format!("{label}: {msg}"));
                        }
                    }
                    drop(snapshot);
                    self.emit_changed(vec![]);
                }
            }
        }
    }

    impl MailSource for HelperSource {
        fn id(&self) -> &SourceId {
            &self.id
        }

        fn label(&self) -> &str {
            // `MailSource::label` returns `&str`; we return the helper name here while
            // `snapshot().label` carries the dynamic provider label.
            &self.helper_name
        }

        fn snapshot(&self) -> SourceSnapshot {
            let mut snapshot = self.snapshot.borrow().clone();
            let in_flight = self.in_flight_marks.borrow();
            let failed = self.failed_marks.borrow();
            for account in &mut snapshot.accounts {
                let before = account.messages.len();
                account.messages.retain_mut(|message| {
                    let key = (account.address.clone(), message.id.as_str().to_owned());
                    if in_flight.contains(&key) {
                        return false;
                    }
                    if let Some((why, detail)) = failed.get(&key) {
                        message.unmarked = Some(*why);
                        message.unmarked_detail = detail.clone();
                    }
                    true
                });
                let hidden = (before - account.messages.len()) as u32;
                account.unread = account.unread.saturating_sub(hidden);
            }
            snapshot
        }

        fn connect_changed(&self, callback: ChangedCallback) {
            *self.changed.borrow_mut() = Some(callback);
        }

        fn check_soon(&self) {
            if self.stopped.get() {
                return;
            }
            self.schedule_check(Duration::ZERO);
        }

        fn mark_read(&self, address: &str, id: &str) {
            if self.stopped.get() {
                return;
            }
            let allowed = {
                let snapshot = self.snapshot.borrow();
                snapshot.accounts.iter().any(|account| {
                    account.address == address
                        && account.can_mark_read
                        && account
                            .messages
                            .iter()
                            .any(|m| m.id.as_str() == id && m.can_mark_read)
                })
            };
            if !allowed {
                return;
            }
            let key = (address.to_owned(), id.to_owned());
            if !self.in_flight_marks.borrow_mut().insert(key.clone()) {
                return;
            }
            self.failed_marks.borrow_mut().remove(&key);
            self.emit_changed(vec![]);

            let weak = self.me.clone();
            let address_owned = key.0;
            let id_owned = key.1;
            self.run_verb(
                "mark_read",
                json!({ "address": address_owned, "id": id_owned }),
                self.mark_read_timeout.get(),
                move |result| {
                    if let Some(source) = weak.upgrade() {
                        source.handle_mark_read(address_owned, id_owned, result);
                    }
                },
            );
        }

        fn unlock(&self) {
            if self.stopped.get() || self.unlocking.get() {
                return;
            }
            self.unlocking.set(true);
            let weak = self.me.clone();
            self.run_verb(
                "unlock",
                json!({}),
                self.unlock_timeout.get(),
                move |result| {
                    if let Some(source) = weak.upgrade() {
                        source.handle_unlock(result);
                    }
                },
            );
        }

        fn stop(&self) {
            self.stopped.set(true);
            self.cancel_timer();
            let runs = std::mem::take(&mut *self.active_runs.borrow_mut());
            for run in runs {
                run.cancel.cancel();
                run.process.force_exit();
            }
            *self.state.borrow_mut() = None;
            self.in_flight_marks.borrow_mut().clear();
            self.failed_marks.borrow_mut().clear();
        }
    }

    impl Drop for HelperSource {
        fn drop(&mut self) {
            self.stop();
        }
    }

    fn read_stdout_chunk(
        stdout: gio::InputStream,
        cancel: gio::Cancellable,
        process: gio::Subprocess,
        buffer: Rc<RefCell<Zeroizing<Vec<u8>>>>,
        complete: RunComplete,
    ) {
        let stdout_next = stdout.clone();
        let cancel_next = cancel.clone();
        stdout.read_bytes_async(
            READ_CHUNK,
            glib::Priority::DEFAULT,
            Some(&cancel),
            move |result| match result {
                Ok(chunk) => {
                    if chunk.is_empty() {
                        let finished = std::mem::replace(
                            &mut *buffer.borrow_mut(),
                            Zeroizing::new(Vec::new()),
                        );
                        complete(Ok(finished));
                        return;
                    }
                    {
                        let mut buf = buffer.borrow_mut();
                        if buf.len().saturating_add(chunk.len()) > MAX_STDOUT_BYTES {
                            cancel_next.cancel();
                            process.force_exit();
                            buf.clear();
                            drop(buf);
                            complete(Err(RunError::Oversized));
                            return;
                        }
                        buf.extend_from_slice(&chunk);
                    }
                    read_stdout_chunk(stdout_next, cancel_next, process, buffer, complete);
                }
                Err(error) => {
                    buffer.borrow_mut().clear();
                    complete(Err(RunError::Io(error.message().to_string())));
                }
            },
        );
    }

    fn backoff_delay(failures: u32) -> Duration {
        RETRY
            .saturating_mul(1u32 << failures.saturating_sub(1).min(5))
            .min(RETRY_MAX)
    }

    fn now_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    }
}

#[cfg(feature = "desktop")]
pub(crate) use desktop::HelperSource;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[cfg(unix)]
    fn write_exec(path: &Path, executable: bool) {
        use std::os::unix::fs::PermissionsExt;
        fs::write(path, "#!/bin/sh\nexit 0\n").unwrap();
        let mode = if executable { 0o755 } else { 0o644 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn validates_helper_names_and_formats_labels() {
        assert!(is_valid_helper_name("fastmail"));
        assert!(is_valid_helper_name("my_helper-2"));
        for bad in ["", ".", "..", "a..b", "a/b", "a\\b", "a b", "-flag", "a\nb"] {
            assert!(!is_valid_helper_name(bad), "should reject {bad:?}");
        }
        assert_eq!(display_label("fastmail"), "Fastmail");
        assert_eq!(display_label("jmap"), "Jmap");
        assert_eq!(display_label(""), "Mail helper");
    }

    #[cfg(unix)]
    #[test]
    fn discovers_helpers_in_priority_order_deduplicates_and_skips_non_executables() {
        let exe_dir = tempfile::tempdir().unwrap();
        let path_dir = tempfile::tempdir().unwrap();

        write_exec(&exe_dir.path().join("canopy-mail-fastmail"), true);
        write_exec(&exe_dir.path().join("canopy-mail-notexec"), false);
        write_exec(&exe_dir.path().join("canopy-mail-"), true);
        write_exec(&exe_dir.path().join("canopy-login-bitwarden"), true);

        write_exec(&path_dir.path().join("canopy-mail-fastmail"), true);
        write_exec(&path_dir.path().join("canopy-mail-alpha"), true);

        let found =
            discover_helpers_in([exe_dir.path().to_path_buf(), path_dir.path().to_path_buf()]);
        assert_eq!(
            found,
            vec![
                DiscoveredHelper {
                    name: "alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    program: path_dir.path().join("canopy-mail-alpha"),
                },
                DiscoveredHelper {
                    name: "fastmail".to_owned(),
                    label: "Fastmail".to_owned(),
                    program: exe_dir.path().join("canopy-mail-fastmail"),
                },
            ]
        );

        let direct = find_helper_in(
            "fastmail",
            [exe_dir.path().to_path_buf(), path_dir.path().to_path_buf()],
        )
        .unwrap();
        assert_eq!(direct.program, exe_dir.path().join("canopy-mail-fastmail"));
        assert!(find_helper_in("missing", [exe_dir.path().to_path_buf()]).is_err());

        let custom_dir = tempfile::tempdir().unwrap();
        let custom_path = custom_dir.path().join("canopy-mail-custom");
        write_exec(&custom_path, true);
        let by_path = find_helper_in(custom_path.to_str().unwrap(), []).unwrap();
        assert_eq!(by_path.label, "Custom");
        assert_eq!(by_path.program, fs::canonicalize(&custom_path).unwrap());
        assert_eq!(by_path.name, by_path.program.to_str().unwrap());
        assert!(is_valid_helper_spec(&by_path.name));
        assert_eq!(label_for_spec(&by_path.name), "Custom");
        let reloaded = find_helper_in(&by_path.name, []).unwrap();
        assert_eq!(reloaded, by_path);
        assert!(find_helper_in("../escape", [exe_dir.path().to_path_buf()]).is_err());
    }

    #[test]
    fn parses_check_output_enforces_urls_caps_and_monogram_only() {
        let source = source_id("fastmail");
        let messages: Vec<Value> = (0..60)
            .map(|i| {
                json!({
                    "id": format!("m-{i}"),
                    "from": "Alice",
                    "fromAddress": "alice@private.test",
                    "subject": format!("Subj {i}"),
                    "snippet": "x".repeat(250),
                    "issued": 1_794_906_753_000_i64 + i,
                    "link": if i == 0 {
                        "javascript:alert(1)"
                    } else if i == 1 {
                        "file:///etc/passwd"
                    } else {
                        "https://app.fastmail.com/mail/Inbox/T1"
                    },
                })
            })
            .collect();
        let accounts: Vec<Value> = (0..12)
            .map(|i| {
                json!({
                    "address": format!("user{i}@fastmail.test"),
                    "unread": 60,
                    "inbox": if i == 0 { "https://app.fastmail.com/mail/Inbox" } else { "data:text/html,hi" },
                    "messages": if i == 0 { messages.clone() } else { vec![] },
                })
            })
            .collect();
        let payload = json!({
            "provider": "Fastmail",
            "capabilities": { "markRead": true },
            "accounts": accounts,
        })
        .to_string();

        let parsed = parse_check_output(&source, "Fastmail", payload.as_bytes()).unwrap();
        let CheckResponse::Ok {
            provider,
            capabilities,
            accounts,
        } = parsed
        else {
            panic!("expected Ok");
        };
        assert_eq!(provider.as_deref(), Some("Fastmail"));
        assert_eq!(
            capabilities,
            SourceCapabilities {
                can_mark_read: true
            }
        );
        assert_eq!(accounts.len(), MAX_ACCOUNTS);
        assert_eq!(accounts[0].logo_policy, LogoPolicy::MonogramOnly);
        assert!(accounts[0].can_mark_read);
        assert_eq!(
            accounts[0].inbox.as_ref().map(Url::as_str),
            Some("https://app.fastmail.com/mail/Inbox")
        );
        assert_eq!(accounts[1].inbox, None);
        assert_eq!(accounts[0].messages.len(), MAX_MESSAGES_PER_ACCOUNT);
        assert_eq!(accounts[0].messages[0].link, None);
        assert_eq!(accounts[0].messages[1].link, None);
        assert_eq!(
            accounts[0].messages[2].link.as_ref().map(Url::as_str),
            Some("https://app.fastmail.com/mail/Inbox/T1")
        );
        assert_eq!(
            accounts[0].messages[0].snippet.chars().count(),
            MAX_SNIPPET_CHARS
        );
    }

    #[test]
    fn parse_check_output_deduplicates_addresses_case_insensitively() {
        let source = source_id("demo");
        let payload = json!({
            "provider": "Demo",
            "accounts": [
                { "address": "ana@example.test", "unread": 2, "messages": [] },
                { "address": "ANA@example.test", "unread": 2, "messages": [] },
                { "address": "bo@example.test", "unread": 1, "messages": [] }
            ]
        })
        .to_string();
        let CheckResponse::Ok { accounts, .. } =
            parse_check_output(&source, "Demo", payload.as_bytes()).unwrap()
        else {
            panic!("expected Ok");
        };
        assert_eq!(
            accounts
                .iter()
                .map(|a| a.address.as_str())
                .collect::<Vec<_>>(),
            ["ana@example.test", "bo@example.test"]
        );
    }

    #[test]
    fn parses_locked_error_and_rejects_malformed_or_oversized_output() {
        let source = source_id("demo");
        assert_eq!(
            parse_check_output(&source, "Demo", br#"{"locked":true,"provider":"Demo"}"#),
            Ok(CheckResponse::Locked {
                provider: Some("Demo".to_owned()),
            })
        );
        let long_err = json!({ "error": "e".repeat(400) }).to_string();
        assert_eq!(
            parse_check_output(&source, "Demo", long_err.as_bytes()),
            Ok(CheckResponse::Error("e".repeat(MAX_ERROR_CHARS)))
        );
        assert_eq!(
            parse_check_output(&source, "Demo", &[0xff, 0xfe]),
            Err(Trouble::Unreadable)
        );
        assert_eq!(
            parse_check_output(&source, "Demo", b"not json"),
            Err(Trouble::Unreadable)
        );
        assert_eq!(
            parse_check_output(&source, "Demo", b"{}"),
            Err(Trouble::Unreadable)
        );
        let huge = vec![b' '; MAX_STDOUT_BYTES + 1];
        assert_eq!(
            parse_check_output(&source, "Demo", &huge),
            Err(Trouble::Unreadable)
        );
    }

    #[test]
    fn parses_mark_read_and_unlock_and_wipes_json_secrets() {
        assert_eq!(parse_mark_read_output(b"{}"), Ok(MarkReadResponse::Ok));
        assert_eq!(
            parse_mark_read_output(br#"{"locked":true}"#),
            Ok(MarkReadResponse::Locked)
        );
        assert_eq!(
            parse_mark_read_output(br#"{"error":"offline"}"#),
            Ok(MarkReadResponse::Error("offline".to_owned()))
        );
        assert!(matches!(
            parse_unlock_output(br#"{"state":"tok-1"}"#),
            Ok(UnlockResponse::Unlocked(state)) if state.as_str() == "tok-1"
        ));
        assert!(matches!(
            parse_unlock_output(br#"{"cancelled":true}"#),
            Ok(UnlockResponse::Cancelled)
        ));
        assert!(matches!(
            parse_unlock_output(br#"{"locked":true}"#),
            Ok(UnlockResponse::Locked)
        ));
        assert!(matches!(
            parse_unlock_output(br#"{"error":"denied"}"#),
            Ok(UnlockResponse::Error(msg)) if msg == "denied"
        ));
        assert!(matches!(
            parse_unlock_output(b"{}"),
            Err(Trouble::Unreadable)
        ));

        let mut value = json!({ "state": "secret-token", "nested": ["a", "b"] });
        forget(&mut value);
        assert_eq!(value, json!({ "state": "", "nested": ["", ""] }));
    }
}
