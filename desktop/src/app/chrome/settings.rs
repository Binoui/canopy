pub(crate) mod data;
mod forms;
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
    forms: Option<forms::Panel>,
    profiles: Vec<DiscoveredProfile>,
    providers: Vec<(String, ConfiguredProvider)>,
    permissions: Vec<(WebOrigin, SitePermissionEntry)>,
    cursor: usize,
    template: Address,
    error: Option<String>,
    scroll: gpui::ScrollHandle,
    /// Whether the arrow keys are in use, so the focused setting needs a ring.
    keys: bool,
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
    Forms,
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
    Forms,
    Form(forms::Action),
    Import(usize),
    Revoke(usize),
    Data(data::Action),
}

impl Shell {
    pub(crate) fn open_settings(&mut self, cx: &mut Context<Self>) {
        if self.is_private() {
            return;
        }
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
            forms: None,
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
            keys: false,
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
        let (Mode::Settings(form), Some(dir)) = (&mut self.mode, &self.dir) else {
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
                self.replication.poke();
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
            Choice::Forms => {
                form.focus = Field::Forms;
                form.forms = Some(forms::Panel::new());
            }
            Choice::Form(forms::Action::Back) => {
                form.leave_part();
            }
            Choice::Form(action) => {
                if let Some(panel) = &mut form.forms {
                    panel.activate(action, &mut self.forms, dir)?;
                }
            }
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
                provider::configure(dir, &next)?;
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
        if let Mode::Settings(form) = &mut self.mode
            && let Some(panel) = &mut form.forms
        {
            if let Some(action) = panel.key(event, self.forms.contacts().len(), cx) {
                self.choose_setting(Choice::Form(action), cx);
            }
            return;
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
                Forms,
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
            form.keys = true;
            form.scroll.scroll_to_item(
                next + usize::from(matches!(form.focus, Permission(_)))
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
            Forms => Choice::Forms,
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
        if let Some(panel) = &form.forms {
            return panel.render(&self.forms, form.error.as_deref(), cx);
        }
        let engine = self.search_engine.get();
        let search_title = match engine {
            SearchEngine::Preset(_) => "Search engine".to_owned(),
            SearchEngine::Custom(custom) => format!("Search engine · {}", custom.host()),
        };
        let mut modes = segments(c);
        for (mode, name) in THEMES {
            modes = modes.child(segment(name, self.theme == mode, Choice::Theme(mode), cx));
        }
        let look = clickable("choose-theme", cx, |s, cx| {
            s.choose_setting(Choice::Colors, cx)
        })
        .h(px(34.))
        .px(px(11.))
        .gap(px(8.))
        .rounded(px(9.))
        .bg(rgb(c.tile))
        .hover(|s| s.bg(rgb(c.border)))
        .border_1()
        .border_color(rgb(if form.keys && form.focus == Colors {
            c.green
        } else {
            c.tile
        }))
        .child(div().size(px(12.)).rounded_full().bg(rgb(c.green)))
        .child(format!("{} theme", self.themes.active().label()))
        .child(icon("forward", 14., c.muted));
        let mut engines = segments(c);
        for preset in SearchPreset::ALL {
            engines = engines.child(segment(
                preset.label(),
                engine.preset() == Some(preset),
                Choice::Preset(preset),
                cx,
            ));
        }
        let custom = clickable("template", cx, |s, cx| {
            if let Mode::Settings(form) = &mut s.mode {
                form.focus = Field::Custom;
                cx.notify();
            }
        })
        .cursor_text()
        .flex_1()
        .min_w_0()
        .h(px(34.))
        .px(px(10.))
        .rounded(px(9.))
        .bg(rgb(c.tile))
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
        let detail = self.blocking.detail().filter(|_| on);
        let mut panel = stack()
            .id("settings-panel")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&form.scroll)
            .items_center()
            .px(px(24.))
            .py(px(12.))
            .text_size(px(13.))
            .child(
                form.section(Theme, "Appearance", cx).child(
                    row()
                        .flex_wrap()
                        .justify_between()
                        .gap(px(8.))
                        .child(modes)
                        .child(look),
                ),
            )
            .child(form.section(Search, &search_title, cx).child(engines))
            .child(
                form.section(Custom, "Custom search address · Use %s for the query", cx)
                    .child(row().gap(px(8.)).child(custom).child(labeled(
                        "Save",
                        "Save",
                        false,
                        false,
                        cx,
                        |s, cx| s.choose_setting(Choice::Custom, cx),
                    ))),
            )
            .child(form.line(
                Blocking,
                "Block ads and trackers",
                detail,
                toggle(on, Choice::Blocking, cx),
                cx,
            ));
        if let Some((origin, blocked)) = self.site_switch() {
            panel = panel.child(form.line(
                Site,
                "Block on this site",
                Some(origin.as_str()),
                toggle(blocked, Choice::Site, cx),
                cx,
            ));
        }
        let mut providers = segments(c);
        for (index, (name, provider)) in form.providers.iter().enumerate() {
            let focus = form.keys && form.focus == Autofill && form.cursor == index;
            providers = providers.child(
                segment(
                    name.clone(),
                    self.provider == *provider,
                    Choice::Provider(index),
                    cx,
                )
                .when(focus, |s| s.border_color(rgb(c.ink))),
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
        let push = |name: &'static str, choice: Choice, cx: &mut Context<Self>| {
            labeled(name, name, false, false, cx, move |s, cx| {
                s.choose_setting(choice, cx)
            })
        };
        panel = panel
            .child(
                form.section(Autofill, "Offer to fill and save passwords", cx)
                    .child(providers)
                    .when_some(warning, |s, warning| s.child(c.muted().child(warning))),
            )
            .child(form.line(
                Manage,
                "Saved passwords",
                None,
                push("Manage passwords", Choice::Manage, cx),
                cx,
            ))
            .child(form.line(
                PageWindows,
                "Page windows",
                Some("Float a page, arrange up to three panes, or open a separate window. Ctrl+E opens the map."),
                toggle(self.panes.enabled, Choice::PageWindows, cx),
                cx,
            ))
            .child(form.line(
                AgentWrites,
                "Let agents change trees",
                Some("Allow local programs to open pages, rename trees, and save or close background trees. They can read page text even when this is off."),
                toggle(self.agent_writes.on(), Choice::AgentWrites, cx),
                cx,
            ));
        if let Ok(images) = self.tree.browser.image_settings() {
            let mut downloads = segments(c);
            for (name, mode) in [
                ("On demand", ImageDownload::OnDemand),
                ("Wi-Fi only", ImageDownload::Wifi),
                ("Always", ImageDownload::Always),
            ] {
                downloads = downloads.child(segment(
                    name,
                    images.download == mode,
                    Choice::Download(mode),
                    cx,
                ));
            }
            panel = panel
                .child(form.line(
                    ImageSync,
                    "Upload original images",
                    Some("When off, only previews upload with your trees."),
                    toggle(images.upload_originals, Choice::ImageSync, cx),
                    cx,
                ))
                .child(
                    form.section(Downloads, "Download original images", cx)
                        .child(downloads),
                )
                .child(form.line(
                    ClearImages,
                    "Image storage",
                    Some("Keeps images you added here or marked to keep offline."),
                    push("Clear cached images", Choice::ClearImages, cx),
                    cx,
                ));
        }
        panel = panel
            .child(form.line(
                Remember,
                "Remember pages",
                Some("Save page text for search. Turning this off keeps text you already saved."),
                toggle(self.remember_pages, Choice::Remember, cx),
                cx,
            ))
            .child(form.line(
                BrowsingData,
                "Browsing data",
                Some("Remove cookies, cache, or site storage for one site or all sites."),
                push("Clear browsing data…", Choice::BrowsingData, cx),
                cx,
            ))
            .child(form.line(
                Forms,
                "Forms",
                Some("Manage form history and contacts saved on this device."),
                push("Manage forms", Choice::Forms, cx),
                cx,
            ));
        if form.profiles.is_empty() {
            panel = panel.child(
                frame().child(name("Import from another browser")).child(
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
            let path = profile.path.display().to_string();
            let import = if busy {
                div().into_any_element()
            } else {
                labeled(
                    ("import", index),
                    "Import",
                    false,
                    false,
                    cx,
                    move |s, cx| s.choose_setting(Choice::Import(index), cx),
                )
                .into_any_element()
            };
            panel = panel.child(
                form.line(Import(index), &title, Some(detail), import, cx)
                    .child(c.muted().truncate().child(path)),
            );
        }
        panel = panel.child(
            frame()
                .child(name("Site permissions"))
                .when(form.permissions.is_empty(), |s| {
                    s.child(c.muted().child("No saved permissions."))
                }),
        );
        for (index, (origin, entry)) in form.permissions.iter().enumerate() {
            let detail = format!("{} · {}", entry.kind.label(), entry.decision.label());
            let revoke = labeled(
                ("revoke", index),
                "Revoke",
                false,
                false,
                cx,
                move |s, cx| s.choose_setting(Choice::Revoke(index), cx),
            );
            panel = panel.child(form.line(
                Permission(index),
                origin.as_str(),
                Some(&detail),
                revoke,
                cx,
            ));
        }
        stack()
            .size_full()
            .child(panel)
            .map(|s| {
                let status = div().px(px(38.)).py(px(10.)).text_size(px(12.));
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
                        .px(px(38.))
                        .py(px(10.))
                        .text_size(px(12.))
                        .text_color(rgb(c.danger))
                        .child(error.clone()),
                )
            })
            .when_some(form.error.as_ref(), |s, error| {
                s.child(
                    div()
                        .px(px(38.))
                        .py(px(10.))
                        .text_size(px(12.))
                        .text_color(rgb(c.danger))
                        .child(error.clone()),
                )
            })
    }
}

fn frame() -> Div {
    stack()
        .w_full()
        .max_w(px(620.))
        .flex_shrink_0()
        .py(px(11.))
        .px(px(14.))
        .gap(px(9.))
        .rounded(px(10.))
        .border_1()
        .border_color(gpui::transparent_black())
}

fn name(text: &str) -> Div {
    label(text.to_owned()).font_weight(FontWeight(550.))
}

impl Form {
    pub(super) fn title(&self) -> &'static str {
        if self.themes.is_some() {
            "Themes"
        } else if self.data.is_some() {
            "Browsing data"
        } else if let Some(panel) = &self.forms {
            panel.title()
        } else {
            "Settings"
        }
    }

    /// Returns to the list of settings from one of its parts.
    pub(super) fn leave_part(&mut self) -> bool {
        if let Some(panel) = &mut self.forms {
            self.error = None;
            if !panel.back() {
                self.forms = None;
            }
            return true;
        }
        self.themes.take().is_some() || self.data.take().is_some()
    }

    fn outline(&self, field: Field, cx: &App) -> Div {
        frame().when(self.keys && self.focus == field, |s| {
            s.border_color(rgb(colors(cx).green))
        })
    }

    /// A setting with its choices below its name.
    fn section(&self, field: Field, title: &str, cx: &App) -> Div {
        self.outline(field, cx).child(name(title))
    }

    /// A setting with one control, on the same line.
    fn line(
        &self,
        field: Field,
        title: &str,
        detail: Option<&str>,
        control: impl IntoElement,
        cx: &App,
    ) -> Div {
        self.outline(field, cx).child(
            row()
                .gap(px(20.))
                .child(
                    stack()
                        .flex_1()
                        .gap(px(3.))
                        .child(name(title))
                        .children(detail.map(|text| {
                            colors(cx)
                                .muted()
                                .line_height(px(18.))
                                .child(text.to_owned())
                        })),
                )
                .child(control),
        )
    }
}

/// The track that a group of choices sits in.
fn segments(c: theme::Colors) -> Div {
    row()
        .flex_wrap()
        .self_start()
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(9.))
        .bg(rgb(c.tile))
}

fn segment(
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
    let mark = match action {
        Choice::Data(data::Action::Cookies | data::Action::Cache | data::Action::Storage)
            if active =>
        {
            Some("task")
        }
        Choice::Theme(ThemeMode::Dark) => Some("moon"),
        Choice::Theme(ThemeMode::Light) => Some("sun"),
        Choice::Theme(ThemeMode::System) => Some("monitor"),
        _ => None,
    };
    clickable(id, cx, move |s, cx| s.choose_setting(action, cx))
        .px(px(11.))
        .h(px(28.))
        .gap(px(6.))
        .rounded(px(7.))
        .border_1()
        .border_color(gpui::transparent_black())
        .map(|s| {
            if active {
                s.bg(rgb(c.active))
                    .text_color(rgb(c.ink))
                    .font_weight(FontWeight(550.))
            } else {
                s.text_color(c.soft())
                    .hover(|s| s.bg(rgb(c.border)).text_color(rgb(c.text)))
            }
        })
        .children(mark.map(|mark| icon(mark, 15., if active { c.ink } else { c.muted })))
        .child(name)
}

fn toggle(on: bool, action: Choice, cx: &mut Context<Shell>) -> Stateful<Div> {
    clickable(
        match action {
            Choice::Site => "site",
            Choice::PageWindows => "page-windows",
            Choice::Remember => "remember-pages",
            Choice::AgentWrites => "agent-writes",
            Choice::ImageSync => "image-sync",
            Choice::Form(forms::Action::History) => "form-history",
            _ => "blocking",
        },
        cx,
        move |s, cx| s.choose_setting(action, cx),
    )
    .flex_shrink_0()
    .p(px(5.))
    .child(switch(on, cx))
}
