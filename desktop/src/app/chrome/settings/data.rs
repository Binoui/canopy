use super::*;
use canopy::site_data::{SiteDataCategories, SiteDataScope};

#[derive(Default)]
pub(crate) enum Status {
    #[default]
    Idle,
    Clearing(u32),
    Finished(bool),
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Action {
    Site,
    All,
    Cookies,
    Cache,
    Storage,
    Review,
    Cancel,
    Confirm,
    Back,
}
use Action::*;

pub(super) struct Data {
    site: Option<WebOrigin>,
    scope: SiteDataScope,
    categories: SiteDataCategories,
    focus: Action,
}

impl Data {
    pub(super) fn new(site: Option<WebOrigin>) -> Self {
        Self {
            scope: site
                .clone()
                .map_or(SiteDataScope::All, SiteDataScope::Origin),
            focus: if site.is_some() { Site } else { All },
            site,
            categories: SiteDataCategories {
                cookies: true,
                cache: true,
                storage: true,
            },
        }
    }

    fn confirming(&self) -> bool {
        matches!(self.focus, Cancel | Confirm)
    }

    pub(super) fn panel(&self, status: &Status, cx: &mut Context<Shell>) -> Div {
        let c = colors(cx);
        let mut panel = frame().gap(px(12.)).text_size(px(13.));
        let mut control = |title: &str, action, selected| {
            segment(title.to_owned(), selected, Choice::Data(action), cx)
                .when(self.focus == action, |s| s.border_color(rgb(c.green)))
        };
        let kept = c
            .muted()
            .child("Your trees, history, saved text, passwords, and bookmarks stay.");
        if matches!(status, Status::Clearing(_)) {
            panel = panel.child(name("Clearing browsing data…")).child(kept);
        } else if self.confirming() {
            let target = self
                .scope
                .host_label()
                .unwrap_or_else(|| "all sites".into());
            let mut answer = |title: &'static str, action, accept| {
                labeled(
                    title,
                    title,
                    accept,
                    self.focus == action,
                    cx,
                    move |s, cx| s.choose_setting(Choice::Data(action), cx),
                )
            };
            panel = panel
                .child(name("Clear browsing data?"))
                .child(format!("Clear {} for {target}?", self.categories.summary()))
                .when(self.categories.cookies, |s| {
                    s.child("This can sign you out.")
                })
                .when(
                    self.categories.cookies && self.scope.includes_domain(),
                    |s| s.child("Other sites on this domain can lose shared cookies."),
                )
                .child(kept)
                .child(
                    row()
                        .gap(px(8.))
                        .child(answer("Cancel", Cancel, false))
                        .child(answer("Clear data", Confirm, false).text_color(rgb(c.danger))),
                );
        } else {
            let mut scope = segments(c);
            if let Some(site) = &self.site {
                let name = SiteDataScope::Origin(site.clone())
                    .host_label()
                    .unwrap_or_default();
                scope = scope.child(control(
                    &format!("This site · {name}"),
                    Site,
                    self.scope != SiteDataScope::All,
                ));
            }
            panel = panel
                .child(name("Where"))
                .child(scope.child(control("All sites", All, self.scope == SiteDataScope::All)))
                .child(name("What to clear").mt(px(8.)))
                .child(
                    segments(c)
                        .child(control("Cookies", Cookies, self.categories.cookies))
                        .child(control("Cache", Cache, self.categories.cache))
                        .child(control("Site storage", Storage, self.categories.storage)),
                )
                .child(
                    c.muted()
                        .child("Site storage includes offline data and service workers."),
                )
                .child(kept)
                .child(
                    row()
                        .gap(px(8.))
                        .mt(px(6.))
                        .child(labeled(
                            "back",
                            "Back",
                            false,
                            self.focus == Back,
                            cx,
                            |s, cx| s.choose_setting(Choice::Data(Back), cx),
                        ))
                        .when(!self.categories.is_empty(), |s| {
                            s.child(labeled(
                                "review",
                                "Clear…",
                                true,
                                self.focus == Review,
                                cx,
                                |s, cx| s.choose_setting(Choice::Data(Review), cx),
                            ))
                        }),
                )
                .when(self.categories.is_empty(), |s| {
                    s.child("Select at least one category.")
                });
            if let Status::Finished(success) = status {
                panel = panel.child(
                    div()
                        .text_color(rgb(if *success { c.ink } else { c.danger }))
                        .child(message(*success)),
                );
            }
        }
        stack().size_full().child(
            stack()
                .id("data-scroll")
                .size_full()
                .overflow_y_scroll()
                .items_center()
                .px(px(24.))
                .py(px(12.))
                .child(panel),
        )
    }
}

fn message(success: bool) -> &'static str {
    if success {
        "Cleared browsing data."
    } else {
        "Chromium could not clear all the selected data."
    }
}

impl Shell {
    pub(crate) fn cleared(&mut self, request: u32, success: bool) {
        if matches!(self.clearing, Status::Clearing(id) if id == request) {
            self.clearing = Status::Finished(success);
            if !matches!(&self.mode, Mode::Settings(form) if form.data.is_some()) {
                self.notice(message(success).into());
            }
        }
    }

    pub(super) fn data_action(&mut self, action: Action) {
        let Mode::Settings(form) = &mut self.mode else {
            return;
        };
        let Some(data) = &mut form.data else { return };
        if matches!(self.clearing, Status::Clearing(_)) {
            return;
        }
        self.clearing = Status::Idle;
        if data.confirming() {
            data.focus = Review;
            if action != Confirm {
                return;
            }
            let scope = match &data.scope {
                SiteDataScope::All => "all",
                SiteDataScope::Origin(origin) => origin.as_str(),
            };
            let SiteDataCategories {
                cookies,
                cache,
                storage,
            } = data.categories;
            let args = serde_json::json!({ "scope": scope, "cookies": cookies, "cache": cache, "storage": storage });
            self.next_request += 1;
            let request = self.next_request;
            if let Some(run) = self.page.run() {
                self.clearing = Status::Clearing(request);
                run.page.send(format!("clear-data {request} {args}"));
            } else {
                self.clearing = Status::Finished(false);
            }
            return;
        }
        data.focus = action;
        match action {
            Site => {
                if let Some(site) = &data.site {
                    data.scope = SiteDataScope::Origin(site.clone());
                }
            }
            All => data.scope = SiteDataScope::All,
            Cookies => data.categories.cookies ^= true,
            Cache => data.categories.cache ^= true,
            Storage => data.categories.storage ^= true,
            Review if !data.categories.is_empty() => data.focus = Cancel,
            Back => form.data = None,
            _ => {}
        }
    }

    pub(super) fn data_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) {
        let Mode::Settings(form) = &mut self.mode else {
            return;
        };
        let Some(data) = &mut form.data else { return };
        let key = &event.keystroke;
        let name = key.key.as_str();
        if event.is_held || key.modifiers.control || key.modifiers.alt || key.modifiers.platform {
            return;
        }
        let action = match name {
            _ if matches!(self.clearing, Status::Clearing(_)) => return,
            "escape" if data.confirming() => Cancel,
            "escape" => Back,
            "enter" | "space" => data.focus,
            "left" | "right" if matches!(data.focus, Site | All) => {
                if data.focus == Site || data.site.is_none() {
                    All
                } else {
                    Site
                }
            }
            "tab" | "up" | "down" | "left" | "right" => {
                let fields: &[Action] = if data.confirming() {
                    &[Cancel, Confirm]
                } else {
                    &[
                        if data.scope == SiteDataScope::All {
                            All
                        } else {
                            Site
                        },
                        Cookies,
                        Cache,
                        Storage,
                        Review,
                        Back,
                    ]
                };
                let i = fields
                    .iter()
                    .position(|f| *f == data.focus)
                    .unwrap_or_default();
                let back = matches!(name, "up" | "left") || (name == "tab" && key.modifiers.shift);
                let step = if back { fields.len() - 1 } else { 1 };
                data.focus = fields[(i + step) % fields.len()];
                if data.focus == Review && data.categories.is_empty() {
                    data.focus = if back { Storage } else { Back };
                }
                cx.notify();
                return;
            }
            _ => return,
        };
        self.data_action(action);
        cx.notify();
    }
}
