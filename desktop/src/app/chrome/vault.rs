use super::*;
use canopy::{
    address::WebOrigin,
    days::now_ms,
    logins::{
        Change as LoginChange, CsvConflictPolicy, CsvImportPreview, DeletedLogin, Entry, Login,
        LoginId, Logins, LoginsError, transfer,
    },
    secret::Secret,
    sync::Zeroizing,
};
use std::{
    cell::OnceCell,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

const SECRET_TTL: Duration = Duration::from_secs(30);
const UNDO_TTL: Duration = Duration::from_secs(10);

pub(crate) struct Form {
    search: Address,
    rows: OnceCell<Result<Rows, LoginsError>>,
    page: Page,
    undo: Option<(Instant, DeletedLogin)>,
    message: Option<String>,
}

struct Rows {
    entries: Vec<Entry>,
    exceptions: Vec<WebOrigin>,
}

enum Page {
    List,
    Revealed(LoginId, Secret, Instant),
    Login(Draft),
    Exception(Address),
    Choosing {
        _task: gpui::Task<()>,
    },
    Import {
        bytes: Zeroizing<Vec<u8>>,
        preview: CsvImportPreview,
    },
    Export(PathBuf),
}

struct Draft {
    original: Option<Entry>,
    site: Address,
    username: Address,
    mask: Address,
    password: Zeroizing<String>,
    focus: Field,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Site,
    Username,
    Password,
}

enum Action {
    Login(Option<Entry>),
    Exception,
    Cancel,
    Reveal(LoginId),
    Copy(LoginId),
    Save,
    Delete(LoginId),
    Undo,
    Allow(WebOrigin),
    Import(CsvConflictPolicy),
    Export,
}

fn origin(site: &Address) -> Result<WebOrigin> {
    let text = site.text().trim();
    ensure!(!text.is_empty(), "Enter a site address.");
    let url = if text.contains("://") {
        Url::parse(text)
    } else {
        Url::parse(&format!("https://{text}"))
    };
    url.ok()
        .filter(|url| url.username().is_empty() && url.password().is_none())
        .and_then(|url| WebOrigin::of(&url))
        .context("Enter an HTTP or HTTPS site without sign-in details.")
}

impl Draft {
    fn new(original: Option<Entry>) -> Self {
        let (site, username) = original
            .as_ref()
            .map(|e| (e.origin.as_str().to_owned(), e.username.clone()))
            .unwrap_or_default();
        Self {
            original,
            site: Address::selected(site),
            username: Address::selected(username),
            mask: Address::selected(String::new()),
            password: Zeroizing::default(),
            focus: Field::Site,
        }
    }

    fn save(&mut self, vault: &Logins) -> Result<()> {
        let origin = origin(&self.site).inspect_err(|_| self.focus = Field::Site)?;
        let username = self.username.text().trim().to_owned();
        let password = (!self.password.is_empty()).then(|| Secret::new(self.password.to_string()));
        let result = if let Some(entry) = &self.original {
            ensure!(
                vault.entries("")?.iter().any(|e| e.id == entry.id
                    && e.changed_ms == entry.changed_ms
                    && e.origin == entry.origin
                    && e.username == entry.username),
                "This login changed. Cancel and reopen it to see the latest version."
            );
            vault.change(
                entry.id,
                LoginChange {
                    origin: Some(origin),
                    username: Some(username),
                    password,
                },
            )
        } else {
            let Some(password) = password else {
                self.focus = Field::Password;
                bail!("Enter a password.");
            };
            vault
                .add(Login {
                    origin,
                    username,
                    password,
                    last_used: now_ms(),
                })
                .map(|_| ())
        };
        if result == Err(LoginsError::Taken) {
            self.focus = Field::Username;
        }
        Ok(result?)
    }
}

impl Form {
    pub(crate) fn new() -> Self {
        Self {
            search: Address::selected(String::new()),
            rows: OnceCell::new(),
            page: Page::List,
            undo: None,
            message: None,
        }
    }

    fn expire_after(ttl: Duration, cx: &mut Context<Shell>) -> Instant {
        let deadline = Instant::now() + ttl;
        cx.spawn(async move |this, cx| {
            async_io::Timer::at(deadline).await;
            let _ = this.update(cx, |shell, cx| {
                if let Mode::Vault(form) = &mut shell.mode {
                    form.undo.take_if(|(until, _)| *until <= deadline);
                    if matches!(form.page, Page::Revealed(_, _, until) if until <= deadline) {
                        form.page = Page::List;
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        deadline
    }

    fn apply(&mut self, action: &Action, vault: &Logins, cx: &mut Context<Shell>) -> Result<bool> {
        self.message = None;
        match action {
            Action::Login(entry) => self.page = Page::Login(Draft::new(entry.clone())),
            Action::Exception => self.page = Page::Exception(Address::selected(String::new())),
            Action::Cancel => self.page = Page::List,
            Action::Reveal(id) => {
                self.page =
                    Page::Revealed(*id, vault.secret(*id)?, Self::expire_after(SECRET_TTL, cx));
            }
            Action::Copy(id) => {
                copy_secret(vault.secret(*id)?, cx);
                self.message = Some("Password copied".into());
            }
            Action::Save => {
                match &mut self.page {
                    Page::Login(draft) => draft.save(vault)?,
                    Page::Exception(site) => vault.never_save(&origin(site)?)?,
                    _ => return Ok(false),
                }
                self.page = Page::List;
                self.message = Some("Saved".into());
                return Ok(true);
            }
            Action::Delete(id) => {
                let deleted = vault.delete(*id)?;
                self.undo = Some((Self::expire_after(UNDO_TTL, cx), deleted));
                return Ok(true);
            }
            Action::Undo => {
                let Some((_, deleted)) = self.undo.take() else {
                    return Ok(false);
                };
                vault.restore(deleted)?;
                self.message = Some("Login restored".into());
                return Ok(true);
            }
            Action::Import(policy) => {
                let Page::Import { bytes, .. } = &self.page else {
                    return Ok(false);
                };
                let result = vault.import_csv(bytes, *policy)?;
                self.message = Some(format!(
                    "{} added, {} updated, {} skipped",
                    result.added,
                    result.updated,
                    result.skipped_conflicts + result.skipped_invalid
                ));
                self.page = Page::List;
                return Ok(true);
            }
            Action::Export => {
                let Page::Export(path) = &self.page else {
                    return Ok(false);
                };
                let count = transfer::export_csv_atomic(vault, path)?;
                self.message = Some(format!("Exported {count} logins"));
                self.page = Page::List;
            }
            Action::Allow(site) => {
                vault.allow_save(site)?;
                return Ok(true);
            }
        }
        Ok(false)
    }
}

pub(super) fn copy_secret(password: Secret, cx: &mut Context<Shell>) {
    static COPY: AtomicU64 = AtomicU64::new(0);
    let tag = format!("canopy-password-{}", COPY.fetch_add(1, Ordering::Relaxed));
    cx.write_to_clipboard(ClipboardItem::new_string_with_metadata(
        password.expose().to_owned(),
        tag.clone(),
    ));
    cx.spawn(async move |_, cx| {
        async_io::Timer::after(SECRET_TTL).await;
        cx.update(|cx| {
            if cx
                .read_from_clipboard()
                .is_some_and(|item| item.metadata() == Some(&tag))
            {
                cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
            }
        });
    })
    .detach();
}

impl Shell {
    fn choose_csv(&mut self, export: bool, cx: &mut Context<Self>) {
        let Mode::Vault(form) = &mut self.mode else {
            return;
        };
        form.message = None;
        let task = cx.spawn(async move |this, cx| {
            let path: Result<Option<PathBuf>> = async {
                if export {
                    let home = std::env::var_os("HOME")
                        .map(PathBuf::from)
                        .context("No home directory")?;
                    let save =
                        cx.update(|cx| cx.prompt_for_new_path(&home, Some("canopy-passwords.csv")));
                    save.await?
                } else {
                    let open = cx.update(|cx| {
                        cx.prompt_for_paths(gpui::PathPromptOptions {
                            files: true,
                            directories: false,
                            multiple: false,
                            prompt: Some("Preview passwords".into()),
                        })
                    });
                    Ok(open.await??.and_then(|mut paths| paths.pop()))
                }
            }
            .await;
            let _ = this.update(cx, |shell, cx| {
                let (Mode::Vault(form), Some(vault)) = (&mut shell.mode, &shell.replication.logins)
                else {
                    return;
                };
                form.page = match path.and_then(|path| match path {
                    None => Ok(Page::List),
                    Some(path) if export => Ok(Page::Export(path)),
                    Some(path) => {
                        let bytes = transfer::read_csv_bounded(&path)?;
                        let preview = vault.preview_csv_import(&bytes)?;
                        Ok(Page::Import { bytes, preview })
                    }
                }) {
                    Ok(page) => page,
                    Err(error) => {
                        form.message = Some(error.to_string());
                        Page::List
                    }
                };
                cx.notify();
            });
        });
        form.page = Page::Choosing { _task: task };
        cx.notify();
    }

    pub(crate) fn refresh_vault(&mut self) {
        if let Mode::Vault(form) = &mut self.mode {
            form.rows.take();
            if matches!(form.page, Page::Revealed(..)) {
                form.page = Page::List;
            }
        }
    }

    fn vault_action(&mut self, action: &Action, cx: &mut Context<Self>) {
        let (Mode::Vault(form), Some(vault)) = (&mut self.mode, &self.replication.logins) else {
            return;
        };
        match form.apply(action, vault, cx) {
            Ok(true) => {
                self.logins.refresh(vault);
                self.close_login_picker();
                self.refresh_vault();
            }
            Ok(false) => {}
            Err(error) => form.message = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(crate) fn vault_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Mode::Vault(form) = &mut self.mode else {
            return;
        };
        let key = &event.keystroke;
        if key.key == "escape" {
            if matches!(form.page, Page::List) {
                return self.open_settings(cx);
            }
            return self.vault_action(&Action::Cancel, cx);
        }
        if key.modifiers.alt {
            return;
        }
        if key.key == "enter" {
            if !event.is_held {
                self.vault_action(&Action::Save, cx);
            }
            return;
        }
        form.message = None;
        match &mut form.page {
            Page::List | Page::Revealed(..) => {
                edit(&mut form.search, None, event, cx);
                self.refresh_vault();
            }
            Page::Choosing { .. } | Page::Import { .. } | Page::Export(_) => {}
            Page::Exception(site) => edit(site, None, event, cx),
            Page::Login(draft) => {
                use Field::*;
                if key.key == "tab" {
                    draft.focus = match (draft.focus, key.modifiers.shift) {
                        (Site, false) | (Password, true) => Username,
                        (Username, false) | (Site, true) => Password,
                        (Password, false) | (Username, true) => Site,
                    };
                } else {
                    match draft.focus {
                        Site => edit(&mut draft.site, None, event, cx),
                        Username => edit(&mut draft.username, None, event, cx),
                        Password => edit(&mut draft.mask, Some(&mut draft.password), event, cx),
                    }
                }
            }
        }
        cx.notify();
    }

    pub(crate) fn vault_panel(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        let c = colors(cx);
        let back = button("vault-back", cx, Self::open_settings)
            .h(px(32.))
            .px(px(8.))
            .child(icon("back", 15., c.muted))
            .child("Settings");
        let title = match &form.page {
            Page::Login(draft) if draft.original.is_some() => "Edit login",
            Page::Login(_) => "Add login",
            Page::Exception(_) => "Never save passwords",
            _ => "Passwords",
        };
        let mut pane = stack()
            .w_full()
            .max_w(px(720.))
            .h_full()
            .gap(px(14.))
            .py(px(26.))
            .child(
                row()
                    .justify_between()
                    .child(
                        label(title)
                            .text_size(px(21.))
                            .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(back),
            );
        if let Some(message) = &form.message {
            pane = pane.child(div().child(message.clone()));
        }
        let edit_form = |fields: Div, cx: &mut Context<Self>| {
            stack().flex_1().child(
                stack().id("vault-editor").overflow_y_scroll().child(
                    fields.flex_shrink_0().gap(px(14.)).child(
                        row()
                            .gap(px(8.))
                            .child(
                                action("Save", 0, Action::Save, cx)
                                    .bg(rgb(c.active))
                                    .text_color(rgb(c.ink)),
                            )
                            .child(action("Cancel", 0, Action::Cancel, cx)),
                    ),
                ),
            )
        };
        let content = match (&self.replication.logins, &form.page) {
            (None, _) => c.muted().child("Canopy couldn’t open the login vault."),
            (Some(vault), Page::List | Page::Revealed(..)) => form.list(vault, cx),
            (_, Page::Choosing { .. }) => c.muted().child("Choose a CSV file…"),
            (_, Page::Import { preview, .. }) => stack()
                .gap_3()
                .child(label("Import passwords").font_weight(FontWeight::SEMIBOLD))
                .child(div().child(format!(
                    "{} new, {} existing, {} invalid",
                    preview.new_count, preview.conflict_count, preview.skipped_invalid
                )))
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(action(
                            "Import new",
                            0,
                            Action::Import(CsvConflictPolicy::Skip),
                            cx,
                        ))
                        .when(preview.conflict_count > 0, |row| {
                            row.child(
                                action(
                                    "Import and overwrite existing",
                                    0,
                                    Action::Import(CsvConflictPolicy::Overwrite),
                                    cx,
                                )
                                .text_color(rgb(c.danger)),
                            )
                        })
                        .child(action("Cancel", 0, Action::Cancel, cx)),
                ),
            (_, Page::Export(path)) => stack()
                .gap_3()
                .child(label("Export all passwords?").font_weight(FontWeight::SEMIBOLD))
                .child(div().child(
                    "Anyone who can open this file can read your passwords. Delete it after use.",
                ))
                .child(div().child(path.display().to_string()))
                .child(
                    row()
                        .gap_2()
                        .child(
                            action("Export unencrypted CSV", 0, Action::Export, cx)
                                .text_color(rgb(c.danger)),
                        )
                        .child(action("Cancel", 0, Action::Cancel, cx)),
                ),
            (_, Page::Exception(site)) => edit_form(
                stack().child(input("Site", site, Field::Site, true, cx)),
                cx,
            ),
            (_, Page::Login(draft)) => {
                let password = if draft.original.is_some() {
                    "Password (leave blank to keep the current one)"
                } else {
                    "Password"
                };
                let mut fields = stack();
                for (title, field, value) in [
                    ("Site", Field::Site, &draft.site),
                    ("Username", Field::Username, &draft.username),
                    (password, Field::Password, &draft.mask),
                ] {
                    fields = fields.child(input(title, value, field, draft.focus == field, cx));
                }
                edit_form(fields, cx)
            }
        };
        stack()
            .size_full()
            .bg(rgb(c.bg))
            .items_center()
            .px(px(24.))
            .child(pane.child(content))
    }
}

fn action(
    name: &'static str,
    index: usize,
    action: Action,
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let c = colors(cx);
    button((name, index), cx, move |s, cx| s.vault_action(&action, cx))
        .flex_shrink_0()
        .px(px(10.))
        .h(px(32.))
        .bg(rgb(c.tile))
        .child(name)
}

fn input(
    title: &'static str,
    value: &Address,
    field: Field,
    focused: bool,
    cx: &mut Context<Shell>,
) -> Div {
    let c = colors(cx);
    stack().gap(px(5.)).child(c.muted().child(title)).child(
        button(title, cx, move |s, cx| {
            if let Mode::Vault(form) = &mut s.mode
                && let Page::Login(draft) = &mut form.page
            {
                draft.focus = field;
                cx.notify();
            }
        })
        .cursor_text()
        .px(px(12.))
        .h(px(38.))
        .bg(rgb(c.tile))
        .border_1()
        .border_color(rgb(if focused { c.green } else { c.border }))
        .child(if focused {
            editor(value, "", cx)
        } else {
            label(value.text().to_owned())
        }),
    )
}

impl Form {
    fn list(&self, vault: &Logins, cx: &mut Context<Shell>) -> Div {
        let c = colors(cx);
        let search = row()
            .flex_1()
            .min_w_0()
            .h(px(36.))
            .gap(px(8.))
            .px(px(12.))
            .bg(rgb(c.tile))
            .rounded(px(6.))
            .border_1()
            .border_color(rgb(c.green))
            .child(icon("search", 16., c.muted))
            .child(editor(&self.search, "Search sites and usernames", cx));
        let mut panel = stack().flex_1().gap(px(12.)).child(
            row().gap(px(10.)).child(search).child(
                action("Add login", 0, Action::Login(None), cx)
                    .bg(rgb(c.active))
                    .text_color(rgb(c.ink)),
            ),
        );
        if let Some((_, deleted)) = &self.undo {
            panel = panel.child(
                row()
                    .gap(px(8.))
                    .child(
                        label(format!("Login removed for {}", deleted.origin().as_str())).flex_1(),
                    )
                    .child(action("Undo", 0, Action::Undo, cx).text_color(rgb(c.ink))),
            );
        }
        let rows = self.rows.get_or_init(|| {
            Ok(Rows {
                entries: vault.entries(self.search.text())?,
                exceptions: vault.never_saves()?,
            })
        });
        let rows = match rows {
            Ok(rows) => rows,
            Err(error) => return panel.child(div().child(error.to_string())),
        };
        let mut list = stack().id("vault-list").flex_1().overflow_y_scroll();
        if rows.entries.is_empty() {
            list = list.child(c.muted().py(px(12.)).child(
                if self.search.text().trim().is_empty() {
                    "No saved logins yet."
                } else {
                    "No matching logins."
                },
            ));
        }
        for (index, entry) in rows.entries.iter().enumerate() {
            let id = entry.id;
            let username = if entry.username.is_empty() {
                "No username"
            } else {
                &entry.username
            };
            let mut item = stack()
                .flex_shrink_0()
                .gap(px(6.))
                .py(px(10.))
                .border_b_1()
                .border_color(rgb(c.border));
            let revealed = match &self.page {
                Page::Revealed(current, password, _) if *current == id => Some(password),
                _ => None,
            };
            let toggle = if revealed.is_some() {
                action("Hide", index, Action::Cancel, cx)
            } else {
                action("Reveal", index, Action::Reveal(id), cx)
            };
            let details = stack()
                .flex_1()
                .min_w(px(140.))
                .child(label(entry.origin.as_str().to_owned()))
                .child(label(username.to_owned()).text_color(rgb(c.muted)));
            let actions = row()
                .gap(px(5.))
                .flex_wrap()
                .child(action("Copy password", index, Action::Copy(id), cx))
                .child(toggle)
                .child(action(
                    "Edit",
                    index,
                    Action::Login(Some(entry.clone())),
                    cx,
                ))
                .child(action("Delete", index, Action::Delete(id), cx));
            item = item.child(row().flex_wrap().gap(px(8.)).child(details).child(actions));
            if let Some(password) = revealed {
                item = item.child(
                    div()
                        .text_color(rgb(c.ink))
                        .child(password.expose().to_owned()),
                );
            }
            list = list.child(item);
        }
        list = list.child(
            row()
                .flex_shrink_0()
                .justify_between()
                .pt(px(20.))
                .pb(px(8.))
                .child(label("Never save passwords").font_weight(FontWeight::SEMIBOLD))
                .child(action("Add site", 0, Action::Exception, cx)),
        );
        for (index, site) in rows.exceptions.iter().enumerate() {
            list = list.child(
                row()
                    .flex_shrink_0()
                    .py(px(5.))
                    .gap(px(8.))
                    .child(label(site.as_str().to_owned()).flex_1())
                    .child(action(
                        "Allow saving",
                        index,
                        Action::Allow(site.clone()),
                        cx,
                    )),
            );
        }
        panel.child(list).child(
            row()
                .gap_2()
                .child(
                    button("import-csv", cx, |s, cx| s.choose_csv(false, cx))
                        .h(px(32.))
                        .px_2()
                        .child("Import CSV…"),
                )
                .child(
                    button("export-csv", cx, |s, cx| s.choose_csv(true, cx))
                        .h(px(32.))
                        .px_2()
                        .child("Export CSV…"),
                ),
        )
    }
}

#[cfg(all(test, debug_assertions))]
mod tests {
    use super::*;
    use canopy::secrets::{FileSecret, Purpose};

    #[test]
    fn editing_preserves_or_replaces_the_password_and_rejects_stale_changes() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let key = FileSecret::new(dir.path(), Purpose::Logins);
        let vault = Logins::open_with(dir.path(), Box::new(key))?;
        let mut add = Draft::new(None);
        add.site.insert("example.test/login");
        add.username.insert("alice");
        assert!(add.save(&vault).is_err());
        add.password.push_str("original");
        add.save(&vault)?;
        let entry = vault.entries("alice example")?.remove(0);
        let id = entry.id;
        assert_eq!(entry.origin.as_str(), "https://example.test");
        assert!(add.save(&vault).is_err());

        let mut edit = Draft::new(Some(entry.clone()));
        edit.site.insert("https://new.test:8443/path");
        edit.username.insert(" bob ");
        edit.save(&vault)?;
        assert_eq!(vault.secret(id)?.expose(), "original");
        let changed = vault.entries("bob new")?.remove(0);
        assert_eq!(changed.origin.as_str(), "https://new.test:8443");
        assert_eq!(changed.username, "bob");

        let mut replace = Draft::new(Some(changed));
        replace.password.push_str("replacement");
        replace.save(&vault)?;
        assert!(Draft::new(Some(entry)).save(&vault).is_err());
        assert_eq!(vault.secret(id)?.expose(), "replacement");
        Ok(())
    }
}
