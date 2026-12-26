use std::collections::HashSet;

use url::Url;

use crate::{
    address::{self, web_url},
    browser::{
        match_bookmarks, AddBookmarkResult, Bookmark, BookmarkAction, BookmarkDraft, BookmarkError,
        BookmarkId, BookmarkToggle, BookmarkUrl, Move, NavigationTarget, Place, PlaceResult,
        Placed, TreeId, UpdateBookmarkResult, Visit, VisitId,
    },
    days::{self, Civil},
    forest::{
        find::{sites_line, TreeText},
        waiting::Waiting,
        Dot, ForestProjection,
    },
    naming,
    palette::{web_results, DefaultRow},
    suggest::{self, Inputs as SuggestInputs, Suggestion, SuggestionKey},
};

use super::{
    library::saved_when,
    lifecycle::{self, TreeAct},
    memory::{capture_when, CaptureId},
    sync::{device_map, device_name, elsewhere_groups, ElsewhereGroup},
    tree_badge,
    view::PathContinuation,
    AddressScope, ChromeEffect, Error, TreeBadge, Update, Views,
};

const GROUP_LIMIT: usize = 8;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OmniboxPick {
    Navigate { url: Url, scope: AddressScope },
    Waiting(VisitId),
    Visit(VisitId),
    Bookmark(BookmarkId),
    Tree(TreeId),
    Path { first: Url, second: Url },
    SavedText { page: VisitId, capture: CaptureId },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OmniboxIcon {
    Site { site: String, waiting: bool },
    Path { first: String, second: String },
    Web,
    Search,
    Saved,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OmniboxQuery {
    pub text: String,
    pub scope: AddressScope,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OmniboxGroup {
    Waiting,
    Suggested,
    Web,
    Bookmarks,
    Forest,
    SavedText,
    Elsewhere,
}

impl OmniboxGroup {
    pub fn heading(self) -> &'static str {
        match self {
            Self::Waiting => "Waiting in this tree",
            Self::Suggested => "Suggested",
            Self::Web => "On the web",
            Self::Bookmarks => "Bookmarks",
            Self::Forest => "In your forest",
            Self::SavedText => "Saved text",
            Self::Elsewhere => "Elsewhere",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OmniboxRow {
    pub key: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub icon: OmniboxIcon,
    pub pick: OmniboxPick,
    pub is_default: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OmniboxSection {
    pub group: OmniboxGroup,
    pub heading: String,
    pub rows: Vec<OmniboxRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Omnibox {
    pub query: OmniboxQuery,
    pub sections: Vec<OmniboxSection>,
    pub default_pick: Option<OmniboxPick>,
    pub bookmark_count: usize,
    pub input_hint: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ShelfCard {
    pub tree: TreeBadge,
    pub pages: usize,
    pub waiting: usize,
    pub sites: String,
    pub when: String,
    pub open_on: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookmarkRow {
    pub id: BookmarkId,
    pub title: String,
    pub label: String,
    pub url: Url,
    pub site: String,
    pub folder: Option<String>,
    pub open: OmniboxPick,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookmarkSection {
    pub key: String,
    pub heading: Option<String>,
    pub folder: Option<String>,
    pub rows: Vec<BookmarkRow>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BookmarksList {
    pub sections: Vec<BookmarkSection>,
    pub folders: Vec<String>,
    pub total: usize,
    pub empty: Option<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SuggestionKind {
    Page,
    Tree,
    Path,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SuggestionKeep {
    Bookmark { url: Url, title: String },
    ShelveTree { tree: TreeId },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SuggestionCard {
    pub key: SuggestionKey,
    pub kind: SuggestionKind,
    pub title: String,
    pub why: String,
    pub icon: OmniboxIcon,
    pub open: OmniboxPick,
    pub keep: SuggestionKeep,
    pub keep_label: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Start {
    pub continuations: Vec<super::Continuation>,
    pub recent: Vec<super::PageBadge>,
    pub pins: Vec<super::PageBadge>,
    pub shelf: Vec<ShelfCard>,
    pub elsewhere: Vec<ElsewhereGroup>,
    pub bookmarks: Vec<BookmarkRow>,
    pub suggestions: Vec<SuggestionCard>,
}

impl Views {
    pub fn omnibox(&mut self, query: OmniboxQuery) -> Result<Omnibox, Error> {
        self.omnibox_at(query, days::now_ms())
    }

    pub(crate) fn omnibox_at(
        &mut self,
        query: OmniboxQuery,
        now_ms: i64,
    ) -> Result<Omnibox, Error> {
        let bookmarks = self.browser.bookmarks()?;
        let bookmark_count = bookmarks.len();
        let trimmed = query.text.trim();
        if trimmed.is_empty() {
            return self.empty_omnibox(query, &bookmarks, bookmark_count, now_ms);
        }
        let effective_scope = match &query.scope {
            AddressScope::ThisTree if self.shown_page().is_none() => AddressScope::NewTree,
            scope => scope.clone(),
        };
        let all = self.all_forest()?;
        let visits = self.browser.matching_visits(trimmed, GROUP_LIMIT)?;
        let mut forest_rows: Vec<OmniboxRow> = visits
            .iter()
            .filter_map(|visit| forest_hit_row(&all, visit))
            .collect();

        let needle = trimmed.to_lowercase();
        forest_rows.extend(
            all.trees()
                .iter()
                .filter(|t| t.matches_note(&needle))
                .take(GROUP_LIMIT)
                .map(|t| OmniboxRow {
                    key: format!("note:{}", t.id.root()),
                    title: t.title.clone(),
                    subtitle: t.note.clone(),
                    icon: OmniboxIcon::Site {
                        site: t.root_host.clone(),
                        waiting: false,
                    },
                    pick: OmniboxPick::Tree(t.id),
                    is_default: false,
                }),
        );
        let matched = match_bookmarks(&bookmarks, trimmed, GROUP_LIMIT);
        let bookmark_rows: Vec<OmniboxRow> = matched
            .rows
            .iter()
            .map(|b| bookmark_omnibox_row(b, &effective_scope))
            .collect();

        let today = Civil::at(now_ms, &self.zone);
        let saved_rows: Vec<OmniboxRow> = self
            .browser
            .search_captures(trimmed, GROUP_LIMIT)?
            .into_iter()
            .filter_map(|hit| saved_text_omnibox_row(&all, hit, &today, &self.zone))
            .collect();

        let engine = self.search_engine();
        let web = web_results(
            trimmed,
            engine,
            visits.iter().map(|visit| &visit.url),
            &matched,
            matches!(
                effective_scope,
                AddressScope::NewTree | AddressScope::InSession(_) | AddressScope::NewSession(_)
            ),
        );
        let site_query = web
            .as_ref()
            .is_ok_and(|w| w.default == DefaultRow::SiteOrSearch);
        let typed_group = match effective_scope {
            AddressScope::ThisTree if !site_query => OmniboxGroup::Elsewhere,
            _ => OmniboxGroup::Web,
        };
        let mut web_rows = Vec::new();
        let mut input_hint = None;
        let enter_group = match web {
            Ok(web) => {
                if let Some(url) = web.go {
                    let site = naming::site_key(&url).to_owned();
                    web_rows.push(OmniboxRow {
                        key: format!("go:{url}"),
                        title: format!("Go to {url}"),
                        subtitle: Some(site),
                        icon: OmniboxIcon::Web,
                        pick: OmniboxPick::Navigate {
                            url,
                            scope: effective_scope.clone(),
                        },
                        is_default: false,
                    });
                }
                web_rows.push(web_search_row(trimmed, web.search, engine, effective_scope));
                match web.default {
                    DefaultRow::TypedAddress => Some(typed_group),
                    DefaultRow::Bookmark => Some(OmniboxGroup::Bookmarks),
                    DefaultRow::First | DefaultRow::SiteOrSearch => None,
                }
            }
            Err(err) => {
                input_hint = Some(err.to_string());
                None
            }
        };

        let ordered = if typed_group == OmniboxGroup::Web {
            [
                (OmniboxGroup::Web, web_rows),
                (OmniboxGroup::Bookmarks, bookmark_rows),
                (OmniboxGroup::Forest, forest_rows),
                (OmniboxGroup::SavedText, saved_rows),
            ]
        } else {
            [
                (OmniboxGroup::Forest, forest_rows),
                (OmniboxGroup::Bookmarks, bookmark_rows),
                (OmniboxGroup::Elsewhere, web_rows),
                (OmniboxGroup::SavedText, saved_rows),
            ]
        };
        let mut sections: Vec<OmniboxSection> = ordered
            .into_iter()
            .filter(|(_, rows)| !rows.is_empty())
            .map(|(group, rows)| OmniboxSection {
                group,
                heading: group.heading().into(),
                rows,
            })
            .collect();

        let default_section = enter_group
            .and_then(|group| sections.iter().position(|s| s.group == group))
            .or_else(|| (!sections.is_empty()).then_some(0));
        let default_pick = default_section.map(|idx| {
            let row = &mut sections[idx].rows[0];
            row.is_default = true;
            row.pick.clone()
        });

        Ok(Omnibox {
            query,
            sections,
            default_pick,
            bookmark_count,
            input_hint,
        })
    }

    fn empty_omnibox(
        &mut self,
        query: OmniboxQuery,
        bookmarks: &[Bookmark],
        bookmark_count: usize,
        now_ms: i64,
    ) -> Result<Omnibox, Error> {
        let mut sections = Vec::new();
        if let Some((_, here)) = self.shown_page() {
            let open = self.forest()?;
            let waiting = Waiting::of_at(&open, here);
            let rows: Vec<OmniboxRow> = waiting
                .pages()
                .iter()
                .take(GROUP_LIMIT)
                .map(|visit| {
                    let title = naming::page_name(&visit.title, &visit.url);
                    let site = naming::site_key(&visit.url).to_owned();
                    let subtitle = (title != site).then(|| site.clone());
                    OmniboxRow {
                        key: format!("waiting:{}", visit.id),
                        title,
                        subtitle,
                        icon: OmniboxIcon::Site {
                            site,
                            waiting: true,
                        },
                        pick: OmniboxPick::Waiting(visit.id),
                        is_default: false,
                    }
                })
                .collect();
            if !rows.is_empty() {
                sections.push(OmniboxSection {
                    group: OmniboxGroup::Waiting,
                    heading: OmniboxGroup::Waiting.heading().into(),
                    rows,
                });
            }
        }

        let all = self.all_forest()?;
        let declined = self.browser.declined()?;
        let suggestions = self.admitted_suggestions(&all, bookmarks, &declined, now_ms)?;
        let suggested_rows: Vec<OmniboxRow> = suggestions
            .iter()
            .filter_map(|s| suggestion_omnibox_row(&all, s))
            .collect();
        if !suggested_rows.is_empty() {
            sections.push(OmniboxSection {
                group: OmniboxGroup::Suggested,
                heading: OmniboxGroup::Suggested.heading().into(),
                rows: suggested_rows,
            });
        }

        let quick_bookmarks: Vec<OmniboxRow> = bookmarks
            .iter()
            .take(GROUP_LIMIT)
            .map(|b| bookmark_omnibox_row(b, &query.scope))
            .collect();
        if !quick_bookmarks.is_empty() {
            sections.push(OmniboxSection {
                group: OmniboxGroup::Bookmarks,
                heading: OmniboxGroup::Bookmarks.heading().into(),
                rows: quick_bookmarks,
            });
        }

        Ok(Omnibox {
            query,
            sections,
            default_pick: None,
            bookmark_count,
            input_hint: None,
        })
    }

    pub fn start(&mut self) -> Result<Start, Error> {
        self.start_at(days::now_ms())
    }

    pub(crate) fn start_at(&mut self, now_ms: i64) -> Result<Start, Error> {
        let all = self.all_forest()?;
        let devices = device_map(&self.browser)?;
        let today = Civil::at(now_ms, &self.zone);
        let shelf = all
            .shelf()
            .into_iter()
            .map(|summary| {
                let text = TreeText::new(&all, summary);
                let sites = sites_line(text.hosts(), 2);
                let (stamp, open_on) = match summary.place {
                    Place::Shelf { saved_at, open_on } => (
                        saved_at,
                        open_on.map(|device| device_name(&devices, device)),
                    ),
                    _ => (0, None),
                };
                let at = Civil::at(stamp, &self.zone);
                ShelfCard {
                    tree: tree_badge(&all, summary, None),
                    pages: summary.page_count,
                    waiting: summary.dot_count,
                    sites,
                    when: saved_when(&at, &today),
                    open_on,
                }
            })
            .collect();
        let elsewhere = elsewhere_groups(&all, &devices);

        let raw_bookmarks = self.browser.bookmarks()?;
        let bookmarks = raw_bookmarks.iter().map(bookmark_row).collect();

        let declined = self.browser.declined()?;
        let ranked = self.admitted_suggestions(&all, &raw_bookmarks, &declined, now_ms)?;
        let suggestions = ranked
            .iter()
            .filter_map(|s| suggestion_card(&all, s))
            .collect();

        let recent = self
            .browser
            .recent_addresses(&all, 3)?
            .into_iter()
            .filter_map(|id| all.visit(id).map(super::badge))
            .collect();
        let pins = if let Some(tree) = self.shown_page().and_then(|(_, id)| all.tree_of(id)) {
            self.outline(Some(tree), "")?
                .into_iter()
                .filter(|p| p.pinned)
                .map(|p| p.page)
                .collect()
        } else {
            Vec::new()
        };
        Ok(Start {
            continuations: super::continuations(&all, &devices, now_ms),
            recent,
            pins,
            shelf,
            elsewhere,
            bookmarks,
            suggestions,
        })
    }

    pub fn bookmarks(&mut self, query: &str) -> Result<BookmarksList, Error> {
        let all = self.browser.bookmarks()?;
        let total = all.len();
        let folders = bookmark_folders(&all);
        let trimmed = query.trim();
        if trimmed.is_empty() {
            if all.is_empty() {
                return Ok(BookmarksList {
                    sections: Vec::new(),
                    folders,
                    total: 0,
                    empty: Some("No bookmarks yet.".into()),
                });
            }
            let has_folders = !folders.is_empty();
            let sections = if !has_folders {
                vec![BookmarkSection {
                    key: "all".into(),
                    heading: None,
                    folder: None,
                    rows: all.iter().map(bookmark_row).collect(),
                }]
            } else {
                let mut sections: Vec<BookmarkSection> = Vec::new();
                for bookmark in &all {
                    let key = match &bookmark.folder {
                        None => "unfiled".to_owned(),
                        Some(name) => format!("folder:{name}"),
                    };
                    let row = bookmark_row(bookmark);
                    if sections.last().is_some_and(|s| s.key == key) {
                        sections.last_mut().unwrap().rows.push(row);
                    } else {
                        let heading = Some(
                            bookmark
                                .folder
                                .clone()
                                .unwrap_or_else(|| "Unfiled".to_owned()),
                        );
                        sections.push(BookmarkSection {
                            key,
                            heading,
                            folder: bookmark.folder.clone(),
                            rows: vec![row],
                        });
                    }
                }
                sections
            };
            return Ok(BookmarksList {
                sections,
                folders,
                total,
                empty: None,
            });
        }

        let matched = match_bookmarks(&all, trimmed, all.len());
        if matched.rows.is_empty() {
            return Ok(BookmarksList {
                sections: Vec::new(),
                folders,
                total,
                empty: Some(if total == 0 {
                    "No bookmarks yet.".into()
                } else {
                    "No bookmarks match that search.".into()
                }),
            });
        }
        Ok(BookmarksList {
            sections: vec![BookmarkSection {
                key: "matches".into(),
                heading: None,
                folder: None,
                rows: matched.rows.into_iter().map(bookmark_row).collect(),
            }],
            folders,
            total,
            empty: None,
        })
    }

    fn admitted_suggestions(
        &mut self,
        all: &ForestProjection,
        bookmarks: &[Bookmark],
        declined: &HashSet<SuggestionKey>,
        now_ms: i64,
    ) -> Result<Vec<Suggestion>, Error> {
        if self.shown.is_none() {
            if self.suggested.is_none() {
                self.suggested = Some(self.rank_suggestions(all, bookmarks, declined, now_ms)?);
            }
            return Ok(self
                .suggested
                .as_ref()
                .expect("just populated")
                .iter()
                .filter(|s| suggest::admits(all, bookmarks, declined, s))
                .cloned()
                .collect());
        }
        let ranked = self.rank_suggestions(all, bookmarks, declined, now_ms)?;
        Ok(ranked
            .into_iter()
            .filter(|s| suggest::admits(all, bookmarks, declined, s))
            .collect())
    }

    fn rank_suggestions(
        &self,
        all: &ForestProjection,
        bookmarks: &[Bookmark],
        declined: &HashSet<SuggestionKey>,
        now_ms: i64,
    ) -> Result<Vec<Suggestion>, Error> {
        let arrivals = self.browser.arrivals(all, now_ms - suggest::WINDOW)?;
        let left = all
            .current()
            .and_then(|v| all.tree_of(v))
            .or(self.browser.last_event_tree(all)?);
        Ok(suggest::rank(
            &SuggestInputs {
                forest: all,
                bookmarks,
                declined,
                arrivals: &arrivals,
                chrome: &[],
                left,
            },
            now_ms,
        ))
    }

    pub(super) fn pick(&mut self, pick: OmniboxPick, update: &mut Update) -> Result<(), Error> {
        match pick {
            OmniboxPick::Navigate { url, scope } => {
                let url = web_url(url.as_str()).map_err(|error| Error::Input(error.to_string()))?;
                self.navigate_address(url, scope, update)?;
            }
            OmniboxPick::Waiting(visit) => {
                let Some((_, here)) = self.shown_page() else {
                    return Ok(());
                };
                let open = self.forest()?;
                if open.is_drawn(visit) && open.tree_of(visit) == open.tree_of(here) {
                    self.open(visit, update)?;
                    update.chrome.push(ChromeEffect::Reading(visit));
                }
            }
            OmniboxPick::Visit(visit) => self.reopen_visit(visit, update)?,
            OmniboxPick::Bookmark(id) => {
                let Some(bookmark) = self.browser.bookmark(id)? else {
                    return Ok(());
                };
                self.new_tree(bookmark.url, update)?;
                update.chrome.push(ChromeEffect::EnterPage);
            }
            OmniboxPick::Tree(tree) => match self.open_tree(tree, None, update) {
                Ok(()) | Err(Error::Gone(_)) => {}
                Err(error) => return Err(error),
            },
            OmniboxPick::Path { first, second } => self.open_path(first, second, update)?,
            OmniboxPick::SavedText { page, capture } => {
                update.chrome.push(ChromeEffect::SavedText {
                    page,
                    capture: Some(capture),
                });
            }
        }
        Ok(())
    }

    fn reopen_visit(&mut self, visit: VisitId, update: &mut Update) -> Result<(), Error> {
        if self.forest()?.is_drawn(visit) {
            self.open(visit, update)?;
            update.chrome.push(ChromeEffect::Reading(visit));
            return Ok(());
        }
        let (tree, place) = {
            let all = self.all_forest()?;
            let Some(tree) = all.tree_of(visit) else {
                return Ok(());
            };
            let Some(summary) = all.tree(tree) else {
                return Ok(());
            };
            (tree, summary.place)
        };
        if !place.is_tab() {
            let to = if place.open_elsewhere().is_some() {
                Move::Continue
            } else {
                Move::Open
            };
            self.browser.place_tree(tree, to)?;
            self.moved_places();
        }
        if self.forest()?.is_drawn(visit) {
            self.open(visit, update)?;
        } else {
            self.restore_into_tree(visit, tree, update)?;
        }
        update.chrome.push(ChromeEffect::Reading(visit));
        Ok(())
    }

    fn open_path(&mut self, first: Url, second: Url, update: &mut Update) -> Result<(), Error> {
        let first = web_url(first.as_str()).map_err(|error| Error::Input(error.to_string()))?;
        let second = web_url(second.as_str()).map_err(|error| Error::Input(error.to_string()))?;
        let key = self.load(None, super::Arrival::Add, update, |browser, navigation| {
            browser.navigate(navigation, first, NavigationTarget::Root)
        })?;
        let view = self.views.get_mut(&key).expect("loaded");
        let attempt = view.newest_issued().expect("load just issued");
        let issue = attempt.id;
        let ticket = attempt.ticket().expect("load has a ticket");
        view.path_continuation = Some(PathContinuation {
            ticket,
            issue,
            second,
        });
        self.show(key, update);
        update.chrome.push(ChromeEffect::EnterPage);
        Ok(())
    }

    pub(super) fn bookmark_action(
        &mut self,
        action: BookmarkAction,
        update: &mut Update,
    ) -> Result<(), Error> {
        match action {
            BookmarkAction::Add(draft) => match self.browser.add_bookmark(draft)? {
                AddBookmarkResult::Added(_) => {
                    self.touch();
                    update
                        .chrome
                        .push(ChromeEffect::Notice("Bookmark added".into()));
                }
                AddBookmarkResult::AlreadySaved(_) => {
                    return Err(Error::Input(BookmarkError::DuplicateUrl.to_string()));
                }
            },
            BookmarkAction::BookmarkCurrent => {
                if self.browser.bookmark_current()?.is_some() {
                    self.touch();
                }
            }
            BookmarkAction::ToggleCurrent => match self.browser.toggle_current_bookmark()? {
                BookmarkToggle::Added(_) => self.touch(),
                BookmarkToggle::Removed(removed) => {
                    let message = format!("Removed ‘{}’", removed.label());
                    self.leave_undo(
                        lifecycle::Pending::RemovedBookmarks(removed),
                        message,
                        update,
                    );
                    self.touch();
                }
                BookmarkToggle::NoPage => {}
            },
            BookmarkAction::Update {
                id,
                expected,
                draft,
            } => match self.browser.update_bookmark(id, expected.as_ref(), draft)? {
                UpdateBookmarkResult::Updated(_) => {
                    self.touch();
                    update
                        .chrome
                        .push(ChromeEffect::Notice("Bookmark updated".into()));
                }
                UpdateBookmarkResult::Unchanged(_) => {}
                UpdateBookmarkResult::AlreadySaved(_) => {
                    return Err(Error::Input(BookmarkError::DuplicateUrl.to_string()));
                }
                UpdateBookmarkResult::ChangedElsewhere => {
                    return Err(Error::Input(BookmarkError::ChangedElsewhere.to_string()));
                }
            },
            BookmarkAction::Place { what, to } => match self.browser.place_bookmarks(&what, &to)? {
                PlaceResult::Placed(placement) => {
                    self.touch();
                    if let Some(message) = placement.notice() {
                        update.chrome.push(ChromeEffect::Notice(message));
                    } else if let (Placed::Folder { from, .. }, Some(dest)) =
                        (&placement.what, &placement.folder)
                    {
                        update.chrome.push(ChromeEffect::Notice(format!(
                            "Renamed {} to {}",
                            from.as_str(),
                            dest.as_str()
                        )));
                    }
                }
                PlaceResult::Unchanged => {}
                PlaceResult::Refused(err) => return Err(Error::Input(err.to_string())),
            },
            BookmarkAction::Remove(selection) => {
                let Some(removed) = self.browser.remove_bookmarks(&selection)? else {
                    return Ok(());
                };
                let message = format!("Removed ‘{}’", removed.label());
                self.leave_undo(
                    lifecycle::Pending::RemovedBookmarks(removed),
                    message,
                    update,
                );
                self.touch();
            }
            BookmarkAction::UndoRemove(_) => {}
        }
        Ok(())
    }

    pub(super) fn keep_suggestion(
        &mut self,
        keep: SuggestionKeep,
        update: &mut Update,
    ) -> Result<(), Error> {
        match keep {
            SuggestionKeep::Bookmark { url, title } => {
                let Ok(bookmark_url) = BookmarkUrl::try_from_url(url) else {
                    return Ok(());
                };
                if matches!(
                    self.browser
                        .add_bookmark(BookmarkDraft::new(bookmark_url, &title, None))?,
                    AddBookmarkResult::Added(_)
                ) {
                    self.touch();
                }
            }
            SuggestionKeep::ShelveTree { tree } => {
                self.tree_act(tree, TreeAct::Shelve, update)?;
            }
        }
        Ok(())
    }

    pub(super) fn decline_suggestion(&mut self, key: SuggestionKey) -> Result<(), Error> {
        self.browser.decline(&key)?;
        self.touch();
        Ok(())
    }
}

fn web_search_row(
    trimmed: &str,
    url: Url,
    engine: &address::SearchEngine,
    scope: AddressScope,
) -> OmniboxRow {
    OmniboxRow {
        key: format!("search:{trimmed}"),
        title: format!("Search the web for “{trimmed}”"),
        subtitle: Some(engine.label()),
        icon: OmniboxIcon::Search,
        pick: OmniboxPick::Navigate { url, scope },
        is_default: false,
    }
}

fn bookmark_folders(bookmarks: &[Bookmark]) -> Vec<String> {
    let mut folders = Vec::new();
    for bookmark in bookmarks {
        if let Some(folder) = &bookmark.folder {
            if folders.last() != Some(folder) {
                folders.push(folder.clone());
            }
        }
    }
    folders
}

fn bookmark_row(bookmark: &Bookmark) -> BookmarkRow {
    BookmarkRow {
        id: bookmark.id,
        title: bookmark.title.clone(),
        label: bookmark.label().to_owned(),
        url: bookmark.url.clone(),
        site: naming::site_key(&bookmark.url).to_owned(),
        folder: bookmark.folder.clone(),
        open: OmniboxPick::Bookmark(bookmark.id),
    }
}

fn bookmark_omnibox_row(bookmark: &Bookmark, scope: &AddressScope) -> OmniboxRow {
    let site = naming::site_key(&bookmark.url).to_owned();
    let subtitle = bookmark.folder.clone().unwrap_or_else(|| site.clone());
    OmniboxRow {
        key: format!("bookmark:{}", bookmark.id.get()),
        title: bookmark.label().to_owned(),
        subtitle: Some(subtitle),
        icon: OmniboxIcon::Site {
            site,
            waiting: false,
        },
        pick: match scope {
            AddressScope::ThisTree | AddressScope::NewTree => OmniboxPick::Bookmark(bookmark.id),
            _ => OmniboxPick::Navigate {
                url: bookmark.url.clone(),
                scope: scope.clone(),
            },
        },
        is_default: false,
    }
}

fn forest_hit_row(forest: &ForestProjection, visit: &Visit) -> Option<OmniboxRow> {
    let tree_id = forest.tree_of(visit.id)?;
    let summary = forest.tree(tree_id)?;
    let mut parts = vec![summary.title.clone()];
    match summary.place {
        Place::Tab { .. } => {}
        Place::Shelf { .. } => parts.push("Saved for later".into()),
        Place::History { .. } => parts.push("History".into()),
        Place::Elsewhere { .. } => parts.push("On another device".into()),
    }
    let dot = forest.dot(visit.id);
    match dot {
        Some(Dot::Queued { .. }) => parts.push("Waiting".into()),
        Some(Dot::Kept { .. }) => parts.push("Kept".into()),
        None => {
            if visit.dismissed_at.is_some() {
                parts.push("Skipped".into());
            } else if visit.branch_settled_at.is_some() {
                parts.push("Put away".into());
            }
        }
    }
    Some(OmniboxRow {
        key: format!("visit:{}", visit.id),
        title: naming::page_name(&visit.title, &visit.url),
        subtitle: Some(parts.join(" · ")),
        icon: OmniboxIcon::Site {
            site: naming::site_key(&visit.url).to_owned(),
            waiting: dot.is_some(),
        },
        pick: OmniboxPick::Visit(visit.id),
        is_default: false,
    })
}

fn saved_text_omnibox_row(
    forest: &ForestProjection,
    hit: crate::browser::SearchHit,
    today: &Civil,
    zone: &days::Transitions,
) -> Option<OmniboxRow> {
    let capture = CaptureId(hit.capture_id?);
    let title = if hit.title.trim().is_empty() {
        forest
            .visit(hit.visit)
            .map(|visit| naming::page_name(&visit.title, &visit.url))
            .unwrap_or_else(|| "Saved text".into())
    } else {
        hit.title
    };
    let when = hit.captured_at.map(|ms| capture_when(ms, today, zone));
    let snippet: String = hit.excerpt.split_whitespace().collect::<Vec<_>>().join(" ");
    let subtitle = match (when, snippet.is_empty()) {
        (Some(when), false) => Some(format!("{when} · {snippet}")),
        (Some(when), true) => Some(when),
        (None, false) => Some(snippet),
        (None, true) => None,
    };
    Some(OmniboxRow {
        key: format!("saved:{}", capture.0),
        title,
        subtitle,
        icon: OmniboxIcon::Saved,
        pick: OmniboxPick::SavedText {
            page: hit.visit,
            capture,
        },
        is_default: false,
    })
}

fn suggestion_omnibox_row(forest: &ForestProjection, s: &Suggestion) -> Option<OmniboxRow> {
    let (title, icon, pick) = match s {
        Suggestion::Page { url, title, .. } => {
            web_url(url.as_str()).ok()?;
            let site = naming::site_key(url).to_owned();
            let label = if title.trim().is_empty() {
                site.clone()
            } else {
                title.trim().to_owned()
            };
            (
                label,
                OmniboxIcon::Site {
                    site,
                    waiting: false,
                },
                OmniboxPick::Navigate {
                    url: url.clone(),
                    scope: AddressScope::NewTree,
                },
            )
        }
        Suggestion::Tree { tree, .. } => {
            let summary = forest.tree(*tree)?;
            let badge = tree_badge(forest, summary, None);
            (
                badge.name,
                OmniboxIcon::Site {
                    site: badge.site,
                    waiting: summary.dot_count > 0,
                },
                OmniboxPick::Tree(*tree),
            )
        }
        Suggestion::Path { first, second, .. } => {
            web_url(first.as_str()).ok()?;
            web_url(second.as_str()).ok()?;
            let first_site = naming::site_key(first).to_owned();
            let second_site = naming::site_key(second).to_owned();
            (
                format!("{first_site}, then {second_site}"),
                OmniboxIcon::Path {
                    first: first_site,
                    second: second_site,
                },
                OmniboxPick::Path {
                    first: first.clone(),
                    second: second.clone(),
                },
            )
        }
    };
    Some(OmniboxRow {
        key: format!("suggested:{}", s.key()),
        title,
        subtitle: Some(s.why()),
        icon,
        pick,
        is_default: false,
    })
}

fn suggestion_card(forest: &ForestProjection, s: &Suggestion) -> Option<SuggestionCard> {
    let (kind, title, icon, open, keep, keep_label) = match s {
        Suggestion::Page { url, title, .. } => {
            web_url(url.as_str()).ok()?;
            let site = naming::site_key(url).to_owned();
            let label = if title.trim().is_empty() {
                site.clone()
            } else {
                title.trim().to_owned()
            };
            (
                SuggestionKind::Page,
                label,
                OmniboxIcon::Site {
                    site,
                    waiting: false,
                },
                OmniboxPick::Navigate {
                    url: url.clone(),
                    scope: AddressScope::NewTree,
                },
                SuggestionKeep::Bookmark {
                    url: url.clone(),
                    title: title.clone(),
                },
                "Bookmark".into(),
            )
        }
        Suggestion::Tree { tree, .. } => {
            let summary = forest.tree(*tree)?;
            let badge = tree_badge(forest, summary, None);
            (
                SuggestionKind::Tree,
                badge.name,
                OmniboxIcon::Site {
                    site: badge.site,
                    waiting: summary.dot_count > 0,
                },
                OmniboxPick::Tree(*tree),
                SuggestionKeep::ShelveTree { tree: *tree },
                "Save for later".into(),
            )
        }
        Suggestion::Path { first, second, .. } => {
            web_url(first.as_str()).ok()?;
            web_url(second.as_str()).ok()?;
            let first_site = naming::site_key(first).to_owned();
            let second_site = naming::site_key(second).to_owned();
            (
                SuggestionKind::Path,
                format!("{first_site}, then {second_site}"),
                OmniboxIcon::Path {
                    first: first_site.clone(),
                    second: second_site,
                },
                OmniboxPick::Path {
                    first: first.clone(),
                    second: second.clone(),
                },
                SuggestionKeep::Bookmark {
                    url: first.clone(),
                    title: first_site,
                },
                "Bookmark".into(),
            )
        }
    };
    Some(SuggestionCard {
        key: s.key(),
        kind,
        title,
        why: s.why(),
        icon,
        open,
        keep,
        keep_label,
    })
}
