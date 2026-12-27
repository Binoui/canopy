pub(crate) mod data;
mod themes;

use super::*;
use canopy::{
    address::{CustomSearchTemplate, SearchEngine, SearchPreset, WebOrigin},
    browser::{ImageDownload, ThemeMode},
    import::{self, BrowserKind, DiscoveredProfile},
    login_helper::LoginHelper,
    logins::provider::{self, ConfiguredProvider},
    permissions::SitePermissionEntry,
};

pub(crate) struct Form {
    focus: Field,
    themes: Option<themes::Editor>,
    data: Option<data::Data>,
    profiles: Vec<DiscoveredProfile>,
    providers: Vec<(String, ConfiguredProvider)>,
    permissions: Vec<(WebOrigin, SitePermissionEntry)>,
    cursor: usize,
    template: Address,
    error: Option<String>,
    scroll: gpui::ScrollHandle,
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Theme,
    Colors,
    Search,
    Custom,
    Blocking,
    Site,
    Autofill,
    Manage,
    PageWindows,
    AgentWrites,
    ImageSync,
    Downloads,
    ClearImages,
    Remember,
    BrowsingData,
    Import(usize),
    Permission(usize),
}

const THEMES: [(ThemeMode, &str); 3] = [
    (ThemeMode::Dark, "Dark"),
    (ThemeMode::Light, "Light"),
    (ThemeMode::System, "System"),
];

#[derive(Clone, Copy)]
enum Choice {
    Theme(ThemeMode),
    Colors,
    Preset(SearchPreset),
    Custom,
    Blocking,
    Site,
    Provider(usize),
    Manage,
    PageWindows,
    AgentWrites,
    ImageSync,
    Download(ImageDownload),
    ClearImages,
    Remember,
    BrowsingData,
    Import(usize),
    Revoke(usize),
    Data(data::Action),
}

impl Shell {
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        self.exit_fullscreen(true, cx);
        self.cancel_permission();
        self.login_panel = None;
        let template = match self.search_engine.get() {
            SearchEngine::Custom(custom) => custom.as_str().to_owned(),
            SearchEngine::Preset(_) => String::new(),
        };
        let mut providers = vec![
            ("Off".into(), ConfiguredProvider::Off),
            ("Canopy vault".into(), ConfiguredProvider::Vault),
        ];
        providers.extend(
            LoginHelper::discover()
                .into_iter()
                .map(|h| (h.display_name, ConfiguredProvider::Helper(h.name))),
        );
        let cursor = providers
            .iter()
            .position(|(_, p)| *p == self.provider)
            .unwrap_or(0);
        self.mode = Mode::Settings(Box::new(Form {
            focus: Field::Theme,
            themes: None,
            data: None,
            providers,
            profiles: import::discover_profiles(),
            permissions: self
                .permissions
                .store
                .list()
                .into_iter()
                .flat_map(|site| {
                    site.permissions
                        .into_iter()
                        .map(move |entry| (site.origin.clone(), entry))
                })
                .collect(),
            cursor,
            template: Address::selected(template),
            error: self.permissions.save_error.take(),
            scroll: gpui::ScrollHandle::new(),
        }));
        cx.notify();
    }

    fn site_switch(&self) -> Option<(WebOrigin, bool)> {
        self.document?;
        if self.loading.is_some() || self.error.is_some() {
            return None;
        }
        let page = self.tree.location()?;
        Some((
            WebOrigin::of(page)?,
            self.blocking.prefs.site_blocking(page)?,
        ))
    }

    fn change_setting(&mut self, choice: Choice, cx: &mut Context<Self>) -> Result<()> {
        let dark = self.dark();
        let Mode::Settings(form) = &mut self.mode else {
            return Ok(());
        };
        form.error = None;
        match choice {
            Choice::Theme(mode) => {
                form.focus = Field::Theme;
                self.tree.browser.set_theme_mode(mode)?;
                self.theme = mode;
                self.apply_theme(cx);
            }
            Choice::Colors => {
                form.focus = Field::Colors;
                form.themes = Some(themes::Editor::new(&self.themes, dark));
            }
            Choice::Preset(preset) => {
                form.focus = Field::Search;
                self.search_engine.set(SearchEngine::Preset(preset))?;
            }
            Choice::Custom => {
                form.focus = Field::Custom;
                let template = CustomSearchTemplate::parse(form.template.text())?;
                self.search_engine.set(SearchEngine::Custom(template))?;
            }
            Choice::PageWindows => {
                form.focus = Field::PageWindows;
                self.set_page_windows(!self.panes.enabled, cx)?;
            }
            Choice::ImageSync | Choice::Download(_) => {
                let mut settings = self.tree.browser.image_settings()?;
                if let Choice::Download(mode) = choice {
                    form.focus = Field::Downloads;
                    settings.download = mode;
                } else {
                    form.focus = Field::ImageSync;
                    settings.upload_originals = !settings.upload_originals;
                }
                self.tree.browser.set_image_settings(settings)?;
                self.replication.engine.poke();
            }
            Choice::ClearImages => {
                form.focus = Field::ClearImages;
                self.tree.browser.clear_image_cache()?;
                self.notice("Cleared cached images.".into());
            }
            Choice::BrowsingData => {
                form.focus = Field::BrowsingData;
                if matches!(self.clearing, data::Status::Finished(_)) {
                    self.clearing = data::Status::Idle;
                }
                let site = self
                    .tree
                    .location()
                    .filter(|_| {
                        self.document.is_some() && self.loading.is_none() && self.error.is_none()
                    })
                    .and_then(WebOrigin::of);
                form.data = Some(data::Data::new(site));
            }
            Choice::Data(action) => self.data_action(action),
            Choice::Remember => {
                form.focus = Field::Remember;
                self.tree
                    .browser
                    .set_capture_enabled(!self.remember_pages)?;
                self.remember_pages = !self.remember_pages;
                for page in &mut self.live_pages {
                    page.text.cancel();
                }
            }
            Choice::AgentWrites => {
                form.focus = Field::AgentWrites;
                self.agent_writes.set(!self.agent_writes.on())?;
            }
            Choice::Import(index) => {
                let Some(profile) = form.profiles.get(index).cloned() else {
                    return Ok(());
                };
                form.focus = Field::Import(index);
                self.import_browser(profile, cx)?;
            }
            Choice::Blocking => {
                form.focus = Field::Blocking;
                let enabled = !self.blocking.prefs.status().on;
                self.blocking.prefs.set_on(enabled)?;
                if enabled {
                    self.refresh_lists(cx);
                }
            }
            Choice::Site => {
                form.focus = Field::Site;
                if let Some((site, on)) = self.site_switch()
                    && self.blocking.prefs.set_site(site, !on)?
                {
                    self.navigate(Act::Reload, cx);
                }
            }
            Choice::Provider(index) => {
                form.focus = Field::Autofill;
                form.cursor = index;
                let next = form.providers[index].1.clone();
                if next == self.provider
                    && (self.logins.uses_helper() || !matches!(next, ConfiguredProvider::Helper(_)))
                {
                    return Ok(());
                }
                let logins = match &next {
                    ConfiguredProvider::Helper(name) => logins::LoginsUi::with_helper(name, cx)?,
                    _ => logins::LoginsUi::new(),
                };
                provider::configure(&self.dir, &next)?;
                self.provider = next;
                self.apply_provider(logins);
            }
            Choice::Revoke(index) => {
                let Some((origin, entry)) = form.permissions.get(index) else {
                    return Ok(());
                };
                let (origin, kind) = (origin.clone(), entry.kind);
                self.revoke_permission(&origin, kind)?;
                if let Mode::Settings(form) = &mut self.mode {
                    form.permissions.remove(index);
                    form.focus = if form.permissions.is_empty() {
                        Field::Manage
                    } else {
                        Field::Permission(index.min(form.permissions.len() - 1))
                    };
                }
            }
            Choice::Manage => {
                self.exit_fullscreen(true, cx);
                self.mode = Mode::Vault(Box::new(vault::Form::new()));
            }
        }
        Ok(())
    }

    fn choose_setting(&mut self, choice: Choice, cx: &mut Context<Self>) {
        if let Err(error) = self.change_setting(choice, cx)
            && let Mode::Settings(form) = &mut self.mode
        {
            form.error = Some(error.to_string());
        }
        cx.notify();
    }

    pub(crate) fn settings_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        use Field::*;
        let key = &event.keystroke;
        if let Mode::Settings(form) = &self.mode
            && form.themes.is_some()
        {
            return self.theme_key(event, cx);
        }
        if matches!(&self.mode, Mode::Settings(form) if form.data.is_some()) {
            return self.data_key(event, cx);
        }
        if key.key == "escape" {
            return self.dismiss(cx);
        }
        let site = self.site_switch().is_some();
        let Mode::Settings(form) = &mut self.mode else {
            return;
        };
        let name = key.key.as_str();
        let backwards = name == "up" || name == "left" || (name == "tab" && key.modifiers.shift);
        let cycle = |i: usize, n: usize| {
            if backwards {
                (i + n - 1) % n
            } else {
                (i + 1) % n
            }
        };
        if matches!(name, "up" | "down" | "tab") {
            let mut fields = vec![
                Theme,
                Search,
                Custom,
                Blocking,
                Site,
                Autofill,
                Manage,
                PageWindows,
                AgentWrites,
                ImageSync,
                Downloads,
                ClearImages,
                Remember,
                BrowsingData,
            ];
            fields.extend((0..form.profiles.len()).map(Import));
            fields.extend((0..form.permissions.len()).map(Permission));
            if !site {
                fields.retain(|f| *f != Site);
            }
            if name == "tab" {
                fields.insert(1, Colors);
            } else if form.focus == Colors {
                form.focus = Theme;
            }
            let index = fields.iter().position(|f| *f == form.focus).unwrap_or(0);
            let next = cycle(index, fields.len());
            form.focus = fields[next];
            form.scroll.scroll_to_item(
                next + 1
                    + usize::from(matches!(form.focus, Permission(_)))
                        * (1 + usize::from(form.profiles.is_empty()))
                    - usize::from(name == "tab" && next > 0),
            );
            return;
        }
        if form.focus == Custom && name != "enter" {
            form.error = None;
            return edit(&mut form.template, None, event, cx);
        }
        if event.is_held
            || key.modifiers.control
            || key.modifiers.platform
            || key.modifiers.alt
            || !matches!(name, "enter" | "space" | "left" | "right")
        {
            return;
        }
        let choice = match form.focus {
            Theme => {
                let index = THEMES
                    .iter()
                    .position(|(mode, _)| *mode == self.theme)
                    .unwrap();
                Choice::Theme(THEMES[cycle(index, THEMES.len())].0)
            }
            Colors => Choice::Colors,
            Search => {
                let presets = SearchPreset::ALL;
                let index = presets
                    .iter()
                    .position(|p| Some(*p) == self.search_engine.get().preset());
                let next = index.map_or(0, |i| cycle(i, presets.len()));
                Choice::Preset(presets[next])
            }
            Custom => Choice::Custom,
            Blocking => Choice::Blocking,
            Site => Choice::Site,
            Autofill if matches!(name, "left" | "right") => {
                form.cursor = cycle(form.cursor, form.providers.len());
                return;
            }
            Autofill => Choice::Provider(form.cursor),
            Manage => Choice::Manage,
            PageWindows => Choice::PageWindows,
            Remember => Choice::Remember,
            BrowsingData => Choice::BrowsingData,
            AgentWrites if matches!(name, "enter" | "space") => Choice::AgentWrites,
            AgentWrites => return,
            ImageSync if matches!(name, "enter" | "space") => Choice::ImageSync,
            Downloads => {
                let Ok(settings) = self.tree.browser.image_settings() else {
                    return;
                };
                Choice::Download(match (settings.download, name) {
                    (ImageDownload::OnDemand, "left") => ImageDownload::Always,
                    (ImageDownload::Always, "left") | (ImageDownload::OnDemand, _) => {
                        ImageDownload::Wifi
                    }
                    (ImageDownload::Wifi, "left") | (ImageDownload::Always, _) => {
                        ImageDownload::OnDemand
                    }
                    (ImageDownload::Wifi, _) => ImageDownload::Always,
                })
            }
            ClearImages if name == "enter" => Choice::ClearImages,
            ImageSync | ClearImages => return,
            Import(index) if matches!(name, "enter" | "space") => Choice::Import(index),
            Permission(index) if matches!(name, "enter" | "space") => Choice::Revoke(index),
            Import(_) | Permission(_) => return,
        };
        self.choose_setting(choice, cx);
    }

    pub(super) fn settings_panel(&self, form: &Form, cx: &mut Context<Self>) -> Div {
        use Field::*;
        let c = colors(cx);
        if let Some(editor) = &form.themes {
            return editor.panel(cx);
        }
        if let Some(data) = &form.data {
            return data.panel(&self.clearing, cx);
        }
        let engine = self.search_engine.get();
        let search_title = match engine {
            SearchEngine::Preset(_) => "Search engine".to_owned(),
            SearchEngine::Custom(custom) => format!("Search engine · {}", custom.host()),
        };
        let heading = row()
            .justify_between()
            .mb(px(12.))
            .child(
                label("Settings and privacy")
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD),
            )
            .child(
                button("done", cx, Self::dismiss)
                    .px_3()
                    .h(px(32.))
                    .bg(rgb(c.active))
                    .text_color(rgb(c.ink))
                    .child("Done"),
            );
        let mut themes = row().flex_wrap().gap_1();
        for (mode, name) in THEMES {
            themes = themes.child(choice(name, self.theme == mode, Choice::Theme(mode), cx));
        }
        let current = self.themes.active();
        themes = themes.child(
            button("choose-theme", cx, |s, cx| {
                s.choose_setting(Choice::Colors, cx)
            })
            .ml_auto()
            .h(px(31.))
            .px_2()
            .bg(rgb(c.tile))
            .border_1()
            .border_color(rgb(if form.focus == Colors {
                c.green
            } else {
                c.border
            }))
            .child(div().size(px(13.)).rounded_full().bg(rgb(c.green)))
            .child(format!("{} theme", current.label()))
            .child(icon("forward", 15., c.muted)),
        );
        let mut engines = row().flex_wrap().gap_1();
        for preset in SearchPreset::ALL {
            engines = engines.child(choice(
                preset.label(),
                engine.preset() == Some(preset),
                Choice::Preset(preset),
                cx,
            ));
        }
        let custom = button("template", cx, |s, cx| {
            if let Mode::Settings(form) = &mut s.mode {
                form.focus = Field::Custom;
                cx.notify();
            }
        })
        .cursor_text()
        .flex_1()
        .min_w_0()
        .h(px(34.))
        .px_2()
        .bg(rgb(c.bg))
        .border_1()
        .border_color(rgb(if form.focus == Custom {
            c.green
        } else {
            c.border
        }))
        .child(if form.focus == Custom {
            editor(&form.template, "https://example.com/search?q=%s", cx)
        } else if form.template.text().is_empty() {
            c.muted()
                .truncate()
                .child("https://example.com/search?q=%s")
        } else {
            label(form.template.text().to_owned())
        });
        let on = self.blocking.prefs.status().on;
        let mut panel = stack()
            .id("settings-panel")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&form.scroll)
            .items_center()
            .p(px(24.))
            .child(frame().child(heading))
            .child(form.section(Theme, "Appearance", cx).child(themes))
            .child(form.section(Search, &search_title, cx).child(engines))
            .child(
                form.section(Custom, "Custom search URL · Use %s for the query", cx)
                    .child(row().gap_2().child(custom).child(choice(
                        "Save",
                        false,
                        Choice::Custom,
                        cx,
                    ))),
            )
            .child(
                form.section(Blocking, "Block ads and trackers", cx)
                    .child(toggle(on, Choice::Blocking, cx))
                    .when_some(self.blocking.detail().filter(|_| on), |s, detail| {
                        s.child(c.muted().child(detail.to_owned()))
                    }),
            );
        if let Some((origin, blocked)) = self.site_switch() {
            panel = panel.child(
                form.section(Site, "Block on this site", cx).child(
                    row()
                        .gap_2()
                        .child(toggle(blocked, Choice::Site, cx))
                        .child(c.muted().truncate().child(origin.as_str().to_owned())),
                ),
            );
        }
        let mut providers = row().gap_1().flex_wrap();
        for (index, (name, provider)) in form.providers.iter().enumerate() {
            let focus = form.focus == Autofill && form.cursor == index;
            providers = providers.child(
                choice(
                    name.clone(),
                    self.provider == *provider,
                    Choice::Provider(index),
                    cx,
                )
                .when(focus, |button| button.border_color(rgb(c.ink)).underline()),
            );
        }
        let warning = if self.replication.logins.is_none() {
            Some("Canopy couldn’t open the login vault.")
        } else if matches!(self.provider, ConfiguredProvider::Helper(_))
            && !self.logins.uses_helper()
        {
            Some("The selected login helper is unavailable. Password offers are off.")
        } else {
            None
        };
        panel = panel
            .child(
                form.section(Autofill, "Offer to fill and save passwords", cx)
                    .child(providers)
                    .when_some(warning, |s, warning| s.child(c.muted().child(warning))),
            )
            .child(
                frame().mt_2().child(
                    button("manage", cx, |s, cx| s.choose_setting(Choice::Manage, cx))
                        .h(px(38.))
                        .px_3()
                        .bg(rgb(c.tile))
                        .text_color(rgb(c.ink))
                        .border_1()
                        .border_color(rgb(if form.focus == Manage {
                            c.green
                        } else {
                            c.border
                        }))
                        .child("Manage passwords")
                        .child(icon("forward", 15., c.ink)),
                ),
            );
        panel = panel.child(
            form.section(PageWindows, "Page windows", cx)
                .child(toggle(self.panes.enabled, Choice::PageWindows, cx))
                .child(c.muted().child(
                    "Float a page, arrange up to three panes, or open a separate window. Ctrl+E opens the map.",
                )),
        );
        panel = panel.child(
            form.section(AgentWrites, "Let agents change trees", cx)
                .child(toggle(self.agent_writes.on(), Choice::AgentWrites, cx))
                .child(c.muted().child(
                    "Allow local programs to open pages, rename trees, and save or close background trees. They can read page text even when this is off.",
                )),
        );
        if let Ok(images) = self.tree.browser.image_settings() {
            panel = panel
                .child(
                    form.section(ImageSync, "Upload original images", cx)
                        .child(toggle(images.upload_originals, Choice::ImageSync, cx))
                        .child(
                            c.muted()
                                .child("When off, only previews upload with your trees."),
                        ),
                )
                .child(
                    form.section(Downloads, "Download original images", cx)
                        .child(
                            row()
                                .gap_1()
                                .child(choice(
                                    "On demand",
                                    images.download == ImageDownload::OnDemand,
                                    Choice::Download(ImageDownload::OnDemand),
                                    cx,
                                ))
                                .child(choice(
                                    "Wi-Fi only",
                                    images.download == ImageDownload::Wifi,
                                    Choice::Download(ImageDownload::Wifi),
                                    cx,
                                ))
                                .child(choice(
                                    "Always",
                                    images.download == ImageDownload::Always,
                                    Choice::Download(ImageDownload::Always),
                                    cx,
                                )),
                        ),
                )
                .child(
                    form.section(ClearImages, "Image storage", cx)
                        .child(choice(
                            "Clear cached images",
                            false,
                            Choice::ClearImages,
                            cx,
                        ))
                        .child(
                            c.muted()
                                .child("Keeps images you added here or marked to keep offline."),
                        ),
                );
        }
        panel = panel.child(
            form.section(Remember, "Remember pages", cx)
                .child(toggle(self.remember_pages, Choice::Remember, cx))
                .child(c.muted().child(
                    "Save page text for search. Turning this off keeps text you already saved.",
                )),
        );
        panel = panel.child(
            form.section(BrowsingData, "Browsing data", cx)
                .child(choice(
                    "Clear browsing data…",
                    false,
                    Choice::BrowsingData,
                    cx,
                ))
                .child(
                    c.muted()
                        .child("Remove cookies, cache, or site storage for one site or all sites."),
                ),
        );
        if form.profiles.is_empty() {
            panel = panel.child(
                frame()
                    .px_4()
                    .py_2()
                    .child(label("Import from another browser").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        c.muted()
                            .child("No Chrome, Chromium, Brave or Firefox profiles found."),
                    ),
            );
        }
        let busy = matches!(self.imports.status, imports::Status::Running);
        for (index, profile) in form.profiles.iter().enumerate() {
            let title = format!("Import from {} · {}", profile.browser.label(), profile.name);
            let detail = if profile.browser == BrowserKind::Firefox {
                "Copy history and bookmarks into this Canopy profile."
            } else {
                "Copy history, bookmarks, cookies and saved passwords into this profile. Cookies can sign you in. Passwords go to the Canopy vault."
            };
            let mut section = form
                .section(Import(index), &title, cx)
                .child(c.muted().child(detail))
                .child(c.muted().child(profile.path.display().to_string()));
            if !busy {
                section = section.child(
                    row().child(
                        button(("import", index), cx, move |s, cx| {
                            s.choose_setting(Choice::Import(index), cx)
                        })
                        .h(px(32.))
                        .px_3()
                        .bg(rgb(c.active))
                        .text_color(rgb(c.ink))
                        .child("Import"),
                    ),
                );
            }
            panel = panel.child(section);
        }
        panel = panel.child(
            frame()
                .mt_4()
                .mb_2()
                .child(label("Site permissions").font_weight(FontWeight::SEMIBOLD)),
        );
        if form.permissions.is_empty() {
            panel = panel.child(frame().child(c.muted().child("No saved permissions.")));
        }
        for (index, (origin, entry)) in form.permissions.iter().enumerate() {
            panel = panel.child(
                frame().child(
                    row()
                        .py_2()
                        .gap_2()
                        .child(
                            stack()
                                .flex_1()
                                .child(div().child(origin.as_str().to_owned()))
                                .child(c.muted().child(format!(
                                    "{} · {}",
                                    entry.kind.label(),
                                    entry.decision.label()
                                ))),
                        )
                        .child(
                            button(("revoke", index), cx, move |s, cx| {
                                s.choose_setting(Choice::Revoke(index), cx)
                            })
                            .px_3()
                            .h(px(32.))
                            .bg(rgb(c.tile))
                            .border_1()
                            .border_color(rgb(if form.focus == Permission(index) {
                                c.green
                            } else {
                                c.border
                            }))
                            .child("Revoke"),
                        ),
                ),
            );
        }
        stack()
            .size_full()
            .child(panel)
            .map(|s| {
                let status = div().px_6().py_2();
                match &self.imports.status {
                    imports::Status::Idle => s,
                    imports::Status::Running => s.child(status.child("Importing browser data…")),
                    imports::Status::Finished(Ok(message)) => {
                        s.child(status.child(message.clone()))
                    }
                    imports::Status::Finished(Err(error)) => {
                        s.child(status.text_color(rgb(c.danger)).child(error.to_string()))
                    }
                }
            })
            .when_some(self.imports.delivery_error.as_ref(), |s, error| {
                s.child(
                    div()
                        .px_6()
                        .py_2()
                        .text_color(rgb(c.danger))
                        .child(error.clone()),
                )
            })
            .when_some(form.error.as_ref(), |s, error| {
                s.child(
                    div()
                        .px_6()
                        .py_2()
                        .text_color(rgb(c.danger))
                        .child(error.clone()),
                )
            })
    }
}

fn frame() -> Div {
    stack().w_full().max_w(px(620.)).flex_shrink_0()
}

impl Form {
    fn section(&self, field: Field, title: &str, cx: &App) -> Div {
        let c = colors(cx);
        frame()
            .py(px(9.))
            .px(px(15.))
            .gap(px(7.))
            .rounded(px(12.))
            .border_1()
            .border_color(gpui::transparent_black())
            .when(self.focus == field, |s| {
                s.bg(rgb(c.chrome)).border_color(rgb(c.green))
            })
            .child(label(title.to_owned()).font_weight(FontWeight::SEMIBOLD))
    }
}

fn choice(
    name: impl Into<gpui::SharedString>,
    active: bool,
    action: Choice,
    cx: &mut Context<Shell>,
) -> Stateful<Div> {
    let c = colors(cx);
    let name = name.into();
    let id = match action {
        Choice::Provider(index) => gpui::ElementId::from(("provider", index)),
        _ => gpui::ElementId::from(name.clone()),
    };
    button(id, cx, move |s, cx| s.choose_setting(action, cx))
        .px(px(11.))
        .h(px(31.))
        .border_1()
        .border_color(rgb(if active { c.green } else { c.border }))
        .bg(rgb(if active { c.active } else { c.tile }))
        .when(active, |s| {
            s.text_color(rgb(c.ink)).font_weight(FontWeight::SEMIBOLD)
        })
        .when_some(
            match action {
                Choice::Data(
                    data::Action::Cookies | data::Action::Cache | data::Action::Storage,
                ) if active => Some("task"),
                Choice::Theme(ThemeMode::Dark) => Some("moon"),
                Choice::Theme(ThemeMode::Light) => Some("sun"),
                Choice::Theme(ThemeMode::System) => Some("monitor"),
                _ => None,
            },
            |s, mark| s.child(icon(mark, 16., if active { c.ink } else { c.muted })),
        )
        .child(name)
}

fn toggle(on: bool, action: Choice, cx: &mut Context<Shell>) -> Stateful<Div> {
    let c = colors(cx);
    button(
        match action {
            Choice::Site => "site",
            Choice::PageWindows => "page-windows",
            Choice::Remember => "remember-pages",
            Choice::AgentWrites => "agent-writes",
            Choice::ImageSync => "image-sync",
            _ => "blocking",
        },
        cx,
        move |s, cx| s.choose_setting(action, cx),
    )
    .gap_2()
    .h(px(26.))
    .child(
        row()
            .rounded_full()
            .p(px(3.))
            .w(px(32.))
            .bg(rgb(if on { c.green } else { c.faint }))
            .when(on, |s| s.justify_end())
            .child(div().rounded_full().size(px(13.)).bg(rgb(c.bg))),
    )
    .child(if on { "On" } else { "Off" })
}
