//! What the chrome view draws, as JSON. Rust decides every position and every string; the
//! HTML view only paints them and reports input back.

use std::collections::{HashMap, HashSet};

use serde_json::{json, Value};

use super::{
    column::ColumnTree,
    days::{Calendar, Civil, LocalCalendar},
    palette::{Group, PaletteItem},
    start,
    strip::{Previous, Strip},
    ChromeFrame, PageFile,
};
use crate::{
    browser::{
        Capture, CaptureKind, Standing, ThemeMode, Visit, VisitId, VisitPreview, VisitState,
    },
    forest::{waiting::WaitState, Dot, ForestProjection},
    shortcuts::{CommandId, Presentation},
    window_layout::{LayoutStamp, Rect, Rows, WindowLayout},
};

#[derive(Clone, Copy, Default)]
pub(crate) struct Surfaces {
    pub start: bool,
    pub palette: Option<VisitId>,
}

pub(crate) fn shortcuts(presentation: Presentation) -> Value {
    let help = start::help(&presentation);
    let bookmark = presentation.text(CommandId::Bookmark);
    let bookmark_hint = if bookmark.is_empty() {
        "Bookmark the page you are on from Settings.".to_owned()
    } else {
        format!("{bookmark} bookmarks the page you are on.")
    };
    let labels: serde_json::Map<_, _> = presentation
        .labels
        .into_iter()
        .map(|(id, label)| (id.into(), json!({"chip": label.chip, "text": label.text})))
        .collect();
    json!({
        "labels": labels,
        "digitLabels": presentation.digit_labels,
        "help": help,
        "bookmarkHint": bookmark_hint,
        "editor": presentation.editor,
        "revision": presentation.revision,
    })
}

pub(super) fn bookmark_value(b: &crate::browser::Bookmark) -> Value {
    json!({
        "id": b.id.get(),
        "label": super::start::bookmark_label(b),
        "title": b.title,
        "host": short_host(&b.url),
        "url": b.url.as_str(),
        "folder": b.folder,
    })
}

pub(crate) fn frame(
    frame: &ChromeFrame,
    suggested: &[crate::suggest::Suggestion],
    layout: WindowLayout,
    surfaces: Surfaces,
) -> Value {
    let forest = &frame.forest;
    let current = forest.current();
    let active = current.and_then(|id| forest.tree_of(id));
    let mut visible = HashSet::new();
    let tabs: Vec<Value> = forest
        .tabs()
        .iter()
        .map(|tree| {
            let rest = super::tabs::rest(forest, tree);
            visible.insert(tree.id.root());
            visible.insert(rest.icon);
            visible.extend(rest.other_site);
            let (line, kind, on_page) = match rest.line {
                super::tabs::RestLine::Page(line) => {
                    let on_page = format!(", on {line}");
                    (line, "page", on_page)
                }
                super::tabs::RestLine::Site(line) => (line, "site", String::new()),
            };
            let tab_playing = frame
                .playing
                .iter()
                .any(|id| forest.tree_of(*id) == Some(tree.id));
            let tab_muted = frame.muted_trees.contains(&tree.id)
                || frame
                    .muted
                    .iter()
                    .any(|id| forest.tree_of(*id) == Some(tree.id));
            let waiting = forest.tree_waiting(tree.id);
            json!({
                "id": tree.id.root().to_string(),
                "rest": tree.last_visit.to_string(),
                "shape": super::session::shape(forest, tree),
                "sites": rest.sites,
                "icon": rest.icon.to_string(),
                "title": tree.title,
                "line": line,
                "lineKind": kind,
                "otherSite": rest.other_site.map(|id| id.to_string()),
                "name": format!("{}{on_page}, {}{}{}{}", tree.title, plural(tree.page_count, "page"), if waiting > 0 { format!(", {} waiting", waiting) } else { String::new() }, if tree.place.pinned() { ", pinned" } else { "" }, if frame.live.contains(&tree.last_visit) { ", still open" } else { "" }),
                "pages": tree.page_count,
                "live": frame.live.contains(&tree.last_visit),
                "playing": tab_playing,
                "muted": tab_muted,
                "pending": tree.dot_count,
                "waiting": waiting,
                "active": Some(tree.id) == active,
                "pinned": tree.place.pinned(),
                "menu": super::tree_card::tab_menu(tree, tab_muted && !tab_playing),
            })
        })
        .collect();
    let start = surfaces
        .start
        .then(|| super::start::value(frame, suggested));
    let reading_tree = frame.reading.as_ref().and_then(|r| forest.tree_of(r.here));
    for tree in forest.trees() {
        if Some(tree.id) == active || Some(tree.id) == reading_tree {
            let mut stack = vec![tree.id.root()];
            while let Some(id) = stack.pop() {
                visible.insert(id);
                stack.extend(forest.children(id).iter().copied());
            }
        }
    }
    visible.extend(surfaces.palette);
    visible.extend(frame.playing.iter().copied());
    if let Some(panes) = frame.panes {
        visible.extend([panes.left, panes.right]);
    }
    visible.extend(frame.page_area.visit());
    if let Some(start) = &start {
        for mini in start["shelf"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| &p["mini"])
            .chain(
                start["suggested"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|p| &p["glyph"]["mini"]),
            )
        {
            for node in mini["nodes"].as_array().into_iter().flatten() {
                if let Some(id) = node["id"].as_str().and_then(|s| s.parse::<VisitId>().ok()) {
                    visible.insert(id);
                }
            }
        }
    }
    let mut visits = serde_json::Map::new();
    for id in visible {
        if let Some(visit) = forest.visit(id) {
            visits.insert(
                id.to_string(),
                visit_value(
                    forest,
                    visit,
                    &frame.loaded,
                    &frame.live,
                    &frame.playing,
                    visit_muted(frame, id),
                ),
            );
        }
    }
    // A new tree has no root until its page commits; its tab is drawn from the address.
    let new_tree = match &frame.pending {
        Some(crate::browser::PendingTarget::NewTree(url)) => Some(new_tree_value(url)),
        _ => None,
    };
    let active_visit = frame
        .reading
        .as_ref()
        .map(|r| r.here)
        .or(current)
        .and_then(|id| forest.visit(id));
    let can_bookmark =
        active_visit.is_some_and(|visit| crate::address::web_url(visit.url.as_str()).is_ok());
    let current_bookmark = active_visit.and_then(|visit| {
        frame
            .bookmarks
            .iter()
            .find(|mark| mark.url.as_str() == visit.url.as_str())
            .map(bookmark_value)
    });
    let bookmark_folders: Vec<_> = super::start::bookmark_folders(&frame.bookmarks)
        .into_iter()
        .map(|f| json!({ "name": f.name, "count": f.count }))
        .collect();
    let session = super::session::value(frame, layout.window().width);
    let current_site_origin = current
        .and_then(|id| frame.forest.visit(id))
        .and_then(|visit| crate::address::WebOrigin::of(&visit.url))
        .and_then(|origin| {
            let scope = crate::pages::SiteDataScope::Origin(origin.clone());
            let host = scope.host_label()?;
            Some(json!({
                "origin": origin.as_str(),
                "host": host,
                "includesDomain": scope.includes_domain(),
            }))
        });
    json!({
        "current": current.map(|id| id.to_string()),
        "panes": frame.panes.map(|panes| json!({
            "left": panes.left.to_string(),
            "right": panes.right.to_string(),
            "detached": panes.detached,
        })),
        "siteOrigin": current_site_origin,
        "newTree": new_tree,
        "chromeMode": frame.chrome_mode.as_str(),
        "session": session,
        "pageArea": page_area_value(&frame.page_area),
        "tabs": tabs,
        "visits": visits,
        "strip": strip(frame, layout),
        "column": column_value(frame, ColumnTree::of(frame).as_ref()),
        "files": files_value(&frame.files),
        "captureEnabled": frame.capture_enabled,
        "pageWindows": frame.page_windows,
        "agentWrites": {
            "label": "Let agents change trees",
            "title": "Programs on this computer can open pages in the background, name trees and put trees away with the canopy command.",
            "on": frame.agent_writes,
        },
        "blocking": {
            "label": "Block ads and trackers",
            "on": frame.blocking.on,
            "detail": frame.blocking.detail,
            "site": frame.blocking.site.as_ref().map(|site| {
                let origin = site.origin.as_str();
                json!({
                    "label": "Block on this site",
                    "detail": origin.split_once("://").map_or(origin, |(_, host)| host),
                    "on": site.on,
                    "origin": origin,
                    "document": site.document.identity(),
                })
            }),
        },
        "permissions": frame.permissions.iter().map(|site| json!({
            "origin": site.origin.as_str(),
            "site": crate::permissions::display_origin(&site.origin),
            "items": site.permissions.iter().map(|entry| json!({
                "kind": entry.kind.as_str(),
                "label": entry.kind.label(),
                "decision": entry.decision.as_str(),
                "decisionLabel": entry.decision.label(),
            })).collect::<Vec<_>>(),
        })).collect::<Vec<_>>(),
        "bookmark": {
            "canBookmark": can_bookmark,
            "current": current_bookmark,
            "folders": bookmark_folders,
        },
        "mail": mail_value(&frame.mail, &frame.mail_view),
        "mailSettings": mail_settings_value(&frame.mail_settings, &frame.mail_helpers),
        "treesHelp": frame.trees_help,
        "theme": match frame.theme {
            ThemeMode::System => "system",
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        },
        "searchEngine": search_engine_value(&frame.search_engine),
        "start": start,
    })
}

fn mail_settings_value(
    settings: &crate::ui::mail_settings::MailSettings,
    available: &[crate::mail::helper::DiscoveredHelper],
) -> Value {
    let mut helpers: Vec<Value> = available
        .iter()
        .map(|helper| {
            json!({
                "name": helper.name,
                "label": helper.label,
                "enabled": settings.helpers.iter().any(|name| name == &helper.name),
            })
        })
        .collect();
    for enabled in &settings.helpers {
        if !available.iter().any(|helper| &helper.name == enabled) {
            helpers.push(json!({
                "name": enabled,
                "label": crate::mail::helper::label_for_spec(enabled),
                "enabled": true,
            }));
        }
    }
    json!({
        "gmail": settings.gmail.name(),
        "gmailSeen": settings.gmail_seen,
        "summary": settings.summary(),
        "helpers": helpers,
    })
}

fn new_tree_value(url: &url::Url) -> Value {
    json!({
        "url": url.as_str(),
        "title": url.host_str().map_or_else(
            || url.to_string(),
            |host| host.trim_start_matches("www.").to_owned(),
        ),
    })
}

fn page_area_value(area: &crate::pages::PageArea) -> Value {
    match area {
        crate::pages::PageArea::Current => Value::Null,
        crate::pages::PageArea::Veiled(crate::browser::PendingTarget::Visit(id)) => {
            json!({ "visit": id.to_string() })
        }
        crate::pages::PageArea::Veiled(crate::browser::PendingTarget::NewTree(url)) => {
            json!({ "newTree": new_tree_value(url) })
        }
    }
}

pub(super) fn layout_value(layout: WindowLayout, stamp: LayoutStamp) -> Value {
    let rect = |Rect {
                    x,
                    y,
                    width,
                    height,
                }| [x, y, width, height];
    let rows = match layout.rows() {
        Rows::None => json!([]),
        Rows::One(first) => json!([rect(first)]),
        Rows::Two(first, second) => json!([rect(first), rect(second)]),
    };
    json!({
        "id": stamp.id.to_string(),
        "mode": layout.mode().as_str(),
        "window": rect(layout.window()),
        "fullscreen": layout.fullscreen(),
        "band": rect(layout.band()),
        "rows": rows,
        "content": rect(layout.content()),
        "split": crate::pages::split_content(layout.content()).map(rect),
        "column": {
            "rest": layout.rest().as_str(),
            "restShown": layout.rest_shown().as_str(),
            "widthForcedRail": layout.width_forced_rail(),
            "openMinWidth": crate::window_layout::OPEN_MIN_WIDTH,
            "placement": layout.placement().name(),
            "rect": layout.column().map(rect),
            "session": stamp.rail_session.to_string(),
        }
    })
}

/// Pages playing sound, the one shown most recently first.
pub(crate) fn strip(frame: &ChromeFrame, layout: WindowLayout) -> Value {
    let strip = Strip::of(frame);
    let fit = strip.fit(layout.window().width as usize, layout.shows_column_button());
    let forest = &frame.forest;
    let id = |id: VisitId| id.to_string();
    let steps = strip.reading.map(|reading| json!({
        "previous": reading.previous.as_ref().map(|previous| id(previous.page())),
        "previousTitle": match &reading.previous {
            Some(Previous::InPage { title, .. }) => Some(title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or("Back")),
            _ => None,
        },
        "current": id(reading.here),
        "next": reading.next.map(|next| json!({ "id": id(next), "otherRead": fit.other_read })),
        "canKeep": reading.can_keep,
    }));
    let step_ids = strip.reading.into_iter().flat_map(|r| {
        r.previous
            .as_ref()
            .map(Previous::page)
            .into_iter()
            .chain([r.here])
            .chain(r.next)
    });
    let pages: serde_json::Map<_, _> = step_ids
        .chain(strip.later.ids())
        .filter_map(|page| Some((id(page), page_face(frame, forest.visit(page)?))))
        .collect();
    json!({
        "steps": steps,
        "later": {
            "below": strip.later.below.iter().copied().map(id).collect::<Vec<_>>(),
            "elsewhere": strip.later.elsewhere.iter().copied().map(id).collect::<Vec<_>>(),
        },
        "fit": {
            "visible": fit.visible,
            "named": fit.named,
            "stepWidth": fit.step_width,
            "currentWidth": fit.current_width,
            "namedWidth": fit.named_width,
            "compactPins": fit.compact_pins,
        },
        "pins": {
            "playing": strip.pins.playing.iter().copied().map(id).collect::<Vec<_>>(),
            "unreadMail": strip.pins.unread_mail,
        },
        "pages": pages,
    })
}

fn page_face(frame: &ChromeFrame, visit: &Visit) -> Value {
    page_face_with_dot(frame, visit, frame.forest.dot(visit.id))
}

fn page_face_with_dot(frame: &ChromeFrame, visit: &Visit, dot: Option<Dot>) -> Value {
    let page = visit.id;
    let (state, loaded) = match dot {
        Some(Dot::Queued { .. }) => ("queued", frame.loaded.contains(&page)),
        Some(Dot::Kept { .. }) => (
            "kept",
            frame.live.contains(&page)
                || frame.reading.as_ref().and_then(|r| r.committed) == Some(page),
        ),
        None => ("read", true),
    };
    json!({
        "title": visit.label(),
        "shortName": crate::naming::short_name(&frame.forest, page),
        "site": site_line(visit),
        "url": visit.url.as_str(),
        "state": state,
        "loaded": loaded,
        "playing": frame.playing.contains(&page),
        "muted": visit_muted(frame, page),
    })
}

pub(super) fn column_value(frame: &ChromeFrame, column: Option<&ColumnTree>) -> Value {
    let Some(column) = column else {
        return Value::Null;
    };
    let mut has_files = HashMap::new();
    for file in frame.files.iter().filter(|_| !column.preview) {
        *has_files.entry(file.download.visit).or_insert(false) |= !file.missing;
    }
    let face = |id, put_away| {
        let visit = frame.forest.visit(id).unwrap();
        let mut face = if column.preview {
            page_face_with_dot(frame, visit, crate::forest::stored_dot(visit))
        } else {
            page_face(frame, visit)
        };
        if put_away {
            face["state"] = json!("putAway");
        } else if visit.dismissed_at.is_some() && (!column.preview || id != column.here) {
            face["state"] = json!("dismissed");
        }
        face["live"] = json!(frame.live.contains(&id) && !(column.preview && id == column.here));
        face["files"] = json!(match has_files.get(&id) {
            None => "none",
            Some(true) => "present",
            Some(false) => "missing",
        });
        face
    };
    let nodes: Vec<_> = column
        .nodes
        .iter()
        .map(|node| {
            let put_away: Vec<_> = node
                .put_away
                .iter()
                .map(|head| {
                    json!({
                        "id": head.id.to_string(),
                        "depth": head.depth,
                        "descendants": head.descendants,
                        "face": face(head.id, true),
                    })
                })
                .collect();
            json!({
                "id": node.id.to_string(),
                "depth": node.depth,
                "shownRank": node.shown_rank,
                "children": node.children.iter().map(ToString::to_string).collect::<Vec<_>>(),
                "putAway": put_away,
                "face": face(node.id, false),
            })
        })
        .collect();
    let mut value = json!({
        "tree": column.tree.root().to_string(),
        "here": column.here.to_string(),
        "nodes": nodes,
    });
    if !column.preview {
        value["tidyPages"] = json!(crate::browser::tidy_page_count(
            &frame.forest,
            crate::browser::TidyScope {
                tree: column.tree,
                here: column.here
            },
            &frame.playing,
        ));
    }
    value
}

fn files_value(files: &[PageFile]) -> Value {
    let mut pages = serde_json::Map::new();
    for file in files {
        let download = &file.download;
        let folder = download
            .path
            .parent()
            .and_then(|folder| folder.file_name())
            .map_or_else(|| "the folder".into(), |name| name.to_string_lossy());
        let detail = if file.missing {
            "Moved or deleted".to_owned()
        } else {
            format!("{} · {}", size_text(download.size), ago(download.saved_at))
        };
        let entry = json!({
            "id": download.id,
            "name": download.name(),
            "detail": detail,
                "folder": folder,
            "missing": file.missing,
        });
        if let Value::Array(entries) = pages
            .entry(download.visit.to_string())
            .or_insert_with(|| json!([]))
        {
            entries.push(entry);
        }
    }
    Value::Object(pages)
}

/// A file size the way file managers write it, in decimal units.
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["kB", "MB", "GB", "TB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.;
    let mut unit = 0;
    while value >= 999.5 && unit + 1 < UNITS.len() {
        value /= 1000.;
        unit += 1;
    }
    if value < 9.95 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

pub(super) fn visit_muted(frame: &ChromeFrame, visit: VisitId) -> bool {
    frame.muted.contains(&visit)
        || frame
            .forest
            .tree_of(visit)
            .is_some_and(|tree| frame.muted_trees.contains(&tree))
}

pub(super) fn visit_value(
    forest: &ForestProjection,
    visit: &Visit,
    loaded: &HashSet<VisitId>,
    live: &HashSet<VisitId>,
    playing: &HashSet<VisitId>,
    muted: bool,
) -> Value {
    let wait = if forest.is_settled(visit.id) {
        None
    } else {
        WaitState::of(visit, loaded)
    };
    let dot = forest.dot(visit.id);
    let (dot_name, dot_state, dot_loaded) = match dot {
        Some(Dot::Queued { .. }) => (Some("queued"), ", waiting", wait == Some(WaitState::Loaded)),
        Some(Dot::Kept { .. }) => (
            Some("kept"),
            ", kept for later",
            live.contains(&visit.id) || forest.current() == Some(visit.id),
        ),
        None => (None, "", false),
    };
    let a11y_state = format!(
        "{dot_state}{}{}{}",
        if wait == Some(WaitState::Loaded) {
            ", loaded"
        } else {
            ""
        },
        if live.contains(&visit.id) {
            ", still open"
        } else {
            ""
        },
        if playing.contains(&visit.id) {
            ", playing sound"
        } else if muted {
            ", muted"
        } else {
            ""
        }
    );
    let source = visit.source.as_ref().map(|source| {
        let host = source.page_url.host_str().unwrap_or("the source");
        json!({
            "text": if source.link_text.is_empty() {
                format!("From {host}")
            } else {
                format!("From {host} · {}", source.link_text)
            },
            "citation": forest.citation_parent_matches(visit.id),
            "excerpt": source.excerpt.chars().take(180).collect::<String>(),
        })
    });
    let standing = forest
        .standing(visit.id)
        .unwrap_or_else(|| Standing::of(visit));
    json!({
        "id": visit.id.to_string(),
        "parent": visit.navigation_parent().map(|id| id.to_string()),
        "url": visit.url.as_str(),
        "label": visit.label(),
        "shortName": crate::naming::short_name(forest, visit.id),
        "name": format!("{}{}", visit.label(), a11y_state),
        "site": site_line(visit),
        "dot": dot_name,
        "standing": standing.as_str(),
        "pinned": standing == Standing::Pinned,
        "nodeMenu": node_menu(forest, visit),
        "canPair": forest.is_drawn(visit.id) && forest.tree_of(visit.id) == forest.current().and_then(|id| forest.tree_of(id)),
        "loaded": dot_loaded,
        "live": live.contains(&visit.id),
        "playing": playing.contains(&visit.id),
        "muted": muted,
        "when": match wait { Some(WaitState::NotLoaded) => String::new(), Some(WaitState::Loaded) => "loaded".into(), None => ago(visit.opened_at.unwrap_or(visit.created_at)) },
        "source": source,
    })
}

fn node_menu(forest: &ForestProjection, visit: &Visit) -> Vec<Value> {
    let row = |kind: &str, label: String| json!({ "kind": kind, "label": label });
    let put_away = forest.is_settled(visit.id);
    let mut rows = vec![
        row("open", if put_away { "Reopen" } else { "Open" }.into()),
        row("new-tree", "Open in a new tree".into()),
    ];
    if !put_away {
        rows.push(row(
            if visit.state == VisitState::Queued {
                "branch-queued"
            } else {
                "branch"
            },
            "New branch here".into(),
        ));
    }
    rows.push(row("copy", "Copy address".into()));
    if !put_away && visit.state == VisitState::Opened {
        rows.push(match forest.dot(visit.id) {
            Some(Dot::Kept { .. }) => row("remove-dot", "Remove dot".into()),
            _ => row("keep-for-later", "Keep for later".into()),
        });
    }
    let waiting = forest.pending_descendant_count(visit.id).unwrap_or(0)
        + usize::from(forest.is_waiting(visit.id));
    if !put_away && waiting > 0 {
        rows.push(row(
            "dismiss",
            if forest.is_waiting(visit.id) {
                "Put away".into()
            } else {
                format!("Put away {waiting} waiting")
            },
        ));
    }
    if visit.parent.is_some() {
        if !put_away {
            let label = if forest.children(visit.id).is_empty() {
                "Put away page"
            } else {
                "Put away branch"
            };
            rows.push(row("put-away-branch", label.into()));
        }
        if forest.can_detach_branch(visit.id) {
            rows.push(row("move-to-tree", "Move to its own tree".into()));
        }
    }
    rows.push(row(
        "choose-move-tree",
        if visit.parent.is_none() {
            "Merge into tree…"
        } else {
            "Move to tree…"
        }
        .into(),
    ));
    let (can_pop_own_tree, can_pop_other_tree) = forest.can_pop_page(visit.id);
    if can_pop_own_tree {
        rows.push(row(
            "pop-page-own-tree",
            "Move just this page to its own tree".into(),
        ));
    }
    if can_pop_other_tree {
        rows.push(row("pop-page-tree", "Move this page only…".into()));
    }
    rows.push(row("delete-branch", delete_label(forest, visit.id).into()));
    rows
}

/// What deleting `id` removes: its tree for a root, its branch when pages hang from it.
pub(crate) fn delete_label(forest: &ForestProjection, id: VisitId) -> &'static str {
    if forest.visit(id).is_some_and(|v| v.parent.is_none()) {
        "Delete tree"
    } else if forest.children(id).is_empty() {
        "Delete page"
    } else {
        "Delete branch"
    }
}

/// The palette's rows, in order. `item` indexes the results Rust keeps for running.
pub(crate) fn palette_rows(
    items: &[(Group, PaletteItem)],
    forest: &ForestProjection,
    search_engine: &crate::address::SearchEngine,
) -> Value {
    let rows: Vec<Value> = items
        .iter()
        .enumerate()
        .filter_map(|(index, (group, item))| {
            let (kind, title, detail, icon) = match item {
                PaletteItem::Tree(id) => {
                    use crate::browser::Place;
                    let tree = forest.tree(*id)?;
                    let place = match tree.place {
                        Place::Tab { .. } => "Open",
                        Place::Shelf { .. } => "Saved for later",
                        Place::History { .. } => "History",
                        Place::Elsewhere { .. } => "On another device",
                    };
                    let detail = tree.note.as_ref().map_or_else(|| format!("{place} · {}", plural(tree.page_count, "page")),|note| format!("{place} · {note}"));
                    ("tree", tree.title.clone(), detail, json!("forest"))
                }
                PaletteItem::Page(id) => {
                    let visit = forest.visit(*id)?;
                    let tree = forest
                        .tree_of(*id)
                        .and_then(|tree| forest.tree(tree))
                        .map(|tree| tree.title.clone())
                        .unwrap_or_default();
                    let pending = match forest.dot(*id) {
                        Some(Dot::Queued { .. }) => " · waiting",
                        Some(Dot::Kept { .. }) => " · kept for later",
                        None if visit.dismissed_at.is_some() => " · skipped",
                        None => "",
                    };
                    let icon = json!({ "url": visit.url.as_str(), "opened": visit.state == VisitState::Opened });
                    let detail = if tree == visit.label() { short_host(&visit.url) } else { &tree };
                    ("page", visit.label().to_owned(), format!("{detail}{pending}"), icon)
                }
                PaletteItem::Saved { title, excerpt, .. } => {
                    let excerpt = excerpt.split_whitespace().collect::<Vec<_>>().join(" ");
                    ("saved", title.clone(), excerpt.chars().take(140).collect(), json!("search"))
                }
                PaletteItem::Suggestion(s) => {
                    let chip = super::start::chip(forest, s);
                    let url = match s {
                        crate::suggest::Suggestion::Page { url, .. } | crate::suggest::Suggestion::Path { first: url, .. } => url,
                        crate::suggest::Suggestion::Tree { tree, .. } => &forest.visit(tree.root()).unwrap().url,
                    };
                    ("suggestion", chip["title"].as_str().unwrap().to_owned(), s.why(), json!({"url":url.as_str(),"opened":true}))
                }
                PaletteItem::Imported(page) => {
                    let host = short_host(&page.url).to_owned();
                    let title = if page.title.trim().is_empty() {
                        host.clone()
                    } else {
                        page.title.clone()
                    };
                    let mut detail_parts = vec![host];
                    if *group
                        == super::palette::Group::Imported(super::palette::ImportedSource::Other)
                    {
                        if let Some(browser) =
                            super::palette::ImportedSource::from_source(page.source.as_deref())
                                .browser_name()
                        {
                            detail_parts.push(browser.to_owned());
                        }
                    }
                    if page.visits > 0 {
                        detail_parts.push(plural(page.visits, "visit"));
                    }
                    (
                        "imported",
                        title,
                        detail_parts.join(" · "),
                        json!({ "url": page.url.as_str(), "opened": true }),
                    )
                }
                PaletteItem::Bookmark(b) => {
                    let host = short_host(&b.url);
                    let detail = b.folder.as_ref().map_or_else(|| host.to_owned(), |f| format!("{host} · {f}"));
                    ("bookmark", super::start::bookmark_label(b).to_owned(), detail, json!({"url": b.url.as_str(), "opened":true}))
                }
                PaletteItem::Go(url) => ("go", format!("Go to {url}"), String::new(), json!("globe")),
                PaletteItem::WebSearch { query, .. } => (
                    "search",
                    format!("Search the web for “{query}”"),
                    search_engine.label(),
                    json!("search"),
                ),
            };
            Some(json!({
                "item": index,
                "group": group.title(),
                "kind": kind,
                "title": title,
                "detail": detail,
                "icon": icon,
            }))
        })
        .collect();
    Value::Array(rows)
}

pub(crate) fn preview(forest: &ForestProjection, id: VisitId, preview: &VisitPreview) -> Value {
    let snippet = preview
        .snippet
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let after = forest.descendant_count(id).unwrap_or(0);
    let meta = match forest.visit(id) {
        Some(visit) if after > 0 => {
            format!("{} · {} after", site_line(visit), plural(after, "page"))
        }
        Some(visit) => site_line(visit),
        None => String::new(),
    };
    json!({ "id": id.to_string(), "title": preview.title, "meta": meta, "snippet": snippet })
}

/// One saved text for the reader, with what its actions can reach.
pub(crate) fn capture(capture: &Capture, visit: &Visit, forest: &ForestProjection) -> Value {
    json!({
        "capture": capture.id,
        "visit": visit.id.to_string(),
        "parent": visit.parent.map(|id| id.to_string()),
        "citation": forest.citation_parent_matches(visit.id),
        "returnLabel": if forest.source_parent_matches(visit.id) { "Back to source" } else { "Back to parent" },
        "title": capture.title,
        "kind": if capture.kind == CaptureKind::Selection { "Selection" } else { "Page" },
        "at": capture.captured_at,
        "url": capture.document_url.as_str(),
        "source": capture.source.as_ref().map(|source| json!({
            "url": source.page_url.as_str(),
            "linkText": source.link_text,
            "excerpt": source.excerpt,
        })),
        "text": capture.text,
    })
}

pub(crate) fn captures(captures: &[Capture]) -> Value {
    Value::Array(
        captures
            .iter()
            .map(|c| json!({ "capture": c.id, "title": c.title, "at": c.captured_at }))
            .collect(),
    )
}

pub(super) fn text_width(text: &str, size: f64, em: f64) -> f64 {
    text.chars().count() as f64 * size * em
}

pub(crate) fn site_line(visit: &Visit) -> String {
    let host = short_host(&visit.url);
    match visit.state {
        VisitState::Queued => format!("{host} · waiting"),
        VisitState::Opened => format!(
            "{host} · {}",
            ago(visit.opened_at.unwrap_or(visit.created_at))
        ),
    }
}

pub(super) use crate::naming::site_key as short_host;

pub(super) fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

pub(crate) fn ago(timestamp_ms: i64) -> String {
    crate::days::ago(timestamp_ms, crate::days::now_ms())
}

pub(super) fn search_engine_value(engine: &crate::address::SearchEngine) -> Value {
    let presets: Vec<Value> = crate::address::SearchPreset::ALL
        .into_iter()
        .map(|preset| {
            json!({
                "id": preset.id(),
                "label": preset.label(),
                "template": preset.template(),
            })
        })
        .collect();
    match engine {
        crate::address::SearchEngine::Preset(preset) => json!({
            "kind": "preset",
            "preset": preset.id(),
            "template": preset.template(),
            "label": preset.label(),
            "presets": presets,
        }),
        crate::address::SearchEngine::Custom(custom) => json!({
            "kind": "custom",
            "preset": Value::Null,
            "template": custom.as_str(),
            "label": custom.host(),
            "presets": presets,
        }),
    }
}

#[cfg(test)]
mod tests {
    fn strip_at(frame: &ChromeFrame, width: f64) -> Value {
        strip(
            frame,
            crate::ui::standalone_layout(width.round() as i32, 800),
        )
    }

    fn frame_of(forest: ForestProjection) -> ChromeFrame {
        let reading = forest.current().map(|here| super::super::strip::Reading {
            here,
            committed: Some(here),
            previous: forest
                .visit(here)
                .and_then(|v| v.parent)
                .map(Previous::Page),
            next: None,
            can_keep: true,
        });
        ChromeFrame {
            forest,
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: Default::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            loaded: Default::default(),
            live: Default::default(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading,
            pending: None,
            page_area: Default::default(),
            files: vec![],
            sync_devices: Default::default(),
        }
    }

    use crate::browser::Spot;

    use super::*;
    use crate::browser::{Download, Snapshot, TreeId, TreeState};

    fn chain() -> (ForestProjection, Vec<VisitId>) {
        chain_with_lifecycle(crate::browser::Spot::Tab {
            pinned: false,
            position: 0,
        })
    }
    fn chain_with_lifecycle(spot: Spot) -> (ForestProjection, Vec<VisitId>) {
        chain_length(spot, 3)
    }
    fn chain_length(spot: Spot, length: usize) -> (ForestProjection, Vec<VisitId>) {
        let ids: Vec<VisitId> = (0..length)
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        let visits = ids
            .iter()
            .enumerate()
            .map(|(i, &id)| Visit {
                dismissed_at: None,
                branch_settled_at: None,
                branch_start: false,
                later_at: None,
                seat: None,
                id,
                parent: i.checked_sub(1).map(|p| ids[p]),
                url: url::Url::parse(&format!("https://www.example.org/{i}")).unwrap(),
                title: format!("Page {i}"),
                created_at: 0,
                opened_at: Some(0),
                state: if i == length - 1 {
                    VisitState::Queued
                } else {
                    VisitState::Opened
                },
                source: None,
            })
            .collect();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[length - 2]),
            },
            vec![TreeState {
                last_event_at: None,
                note: None,
                spot,
                root: TreeId(ids[0]),
                last_visit: ids[length - 2],
                name: None,
            }],
        )
        .unwrap();
        (forest, ids)
    }

    #[test]
    fn watched_tab_projects_the_reopened_path_and_only_visible_sites() {
        use crate::chrome::tab_preview::Watch;

        let ids: [VisitId; 12] =
            std::array::from_fn(|i| ulid::Ulid::from(i as u128 + 1).to_string().parse().unwrap());
        let visits = [
            (None, "a", false, false),
            (Some(0), "a", false, true),
            (Some(1), "a", true, false),
            (Some(2), "b", false, false),
            (Some(1), "c", true, false),
            (Some(1), "d", false, true),
            (Some(5), "d", false, false),
            (Some(0), "d", false, false),
            (Some(0), "e", false, false),
            (Some(0), "f", false, false),
            (None, "g", false, false),
            (None, "h", false, false),
        ]
        .into_iter()
        .enumerate()
        .map(|(i, (parent, host, queued, settled))| Visit {
            id: ids[i],
            parent: parent.map(|p| ids[p]),
            title: format!("Page {i}"),
            url: url::Url::parse(&format!("https://{host}.example/{i}")).unwrap(),
            created_at: i as i64,
            opened_at: (!queued).then_some(i as i64),
            dismissed_at: (i == 2).then_some(2),
            later_at: None,
            seat: (i == 7).then_some(crate::browser::SeatMark {
                seat: crate::browser::Seat::Pinned,
                since: 7,
            }),
            branch_settled_at: settled.then_some(1),
            branch_start: false,
            state: if queued {
                VisitState::Queued
            } else {
                VisitState::Opened
            },
            source: None,
        })
        .collect();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[10]),
            },
            [
                (
                    0,
                    3,
                    Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                ),
                (
                    10,
                    10,
                    Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                ),
                (11, 11, Spot::History { settled_at: 1 }),
            ]
            .into_iter()
            .map(|(root, rest, spot)| TreeState {
                root: TreeId(ids[root]),
                last_visit: ids[rest],
                spot,
                name: None,
                last_event_at: None,
                note: None,
            })
            .collect(),
        )
        .unwrap();
        let mut frame = frame_of(forest);
        frame.playing.insert(ids[8]);
        frame.live.extend([ids[1], ids[3]]);
        let watch = |index: usize, ticket: &str| {
            Watch::parse(&json!({ "ticket": ticket, "tree": ids[index].to_string() })).unwrap()
        };
        let request = watch(0, "4");
        let answer = request.answer(&frame, 9, false, false, None).unwrap();
        let card = &answer["card"];
        assert_eq!(answer["ticket"], "4");
        assert_eq!(answer["frameRevision"], "9");
        assert_eq!(card["column"]["here"], ids[3].to_string());
        let nodes = card["column"]["nodes"].as_array().unwrap();
        assert_eq!(
            nodes
                .iter()
                .map(|node| node["id"].as_str().unwrap())
                .collect::<Vec<_>>(),
            [0, 1, 3, 4, 7, 8, 9].map(|i| ids[i].to_string())
        );
        assert_eq!(card["waiting"], 1);
        assert_eq!(nodes[1]["face"]["live"], true);
        assert_eq!(
            nodes[2]["face"]["live"], false,
            "the resting row is drawn as the current row"
        );
        assert_eq!(nodes[3]["face"]["state"], "queued");
        assert_eq!(nodes[4]["face"]["state"], "kept");
        assert_eq!(nodes[5]["face"]["playing"], true);
        assert!(nodes
            .iter()
            .all(|node| node["putAway"] == json!([]) && node["face"]["files"] == "none"));
        assert_eq!(card["sites"]["top"][0]["name"], "a.example");
        assert_eq!(card["sites"]["top"][0]["pages"], 2);
        assert_eq!(card["sites"]["top"][3]["name"], "d.example");
        assert_eq!(card["sites"]["remaining"], 2);
        assert!(frame.forest.is_settled(ids[3]));
        assert!(watch(10, "5")
            .answer(&frame, 9, false, false, None)
            .unwrap()["card"]
            .is_null());
        assert!(watch(11, "5")
            .answer(&frame, 9, false, false, None)
            .unwrap()["card"]
            .is_null());
        assert!(request.answer(&frame, 9, false, true, None).unwrap()["card"].is_null());
        let clear = |ticket| Watch::parse(&json!({ "ticket": ticket, "tree": null })).unwrap();
        assert!(!clear("3").accepts(Some(request)));
        assert!(clear("4").accepts(Some(request)));
        assert!(clear("4").answer(&frame, 9, false, false, None).is_none());
        assert!(!request.accepts(Some(clear("4"))));
        assert!(watch(0, "5").accepts(Some(clear("4"))));
    }

    #[test]
    fn closed_surfaces_omit_history_and_open_surfaces_include_their_pages() {
        let dir = tempfile::tempdir().unwrap();
        let mut browser = crate::browser::Browser::open(&dir.path().join("db")).unwrap();
        let roots = browser
            .add_roots(&[
                url::Url::parse("https://active.example").unwrap(),
                url::Url::parse("https://settled.example").unwrap(),
            ])
            .unwrap();
        browser
            .place_tree(TreeId(roots[1]), crate::browser::Move::History)
            .unwrap();
        browser
            .place_tree(
                TreeId(roots[1]),
                crate::browser::Move::Shelf(crate::browser::Slot::End),
            )
            .unwrap();
        let frame = ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            forest: ForestProjection::from_snapshot(
                browser.snapshot().unwrap(),
                browser.tree_states().unwrap(),
            )
            .unwrap(),
            loaded: Default::default(),
            live: Default::default(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Light,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: vec![],
            sync_devices: Default::default(),
        };
        let closed = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces::default(),
        );
        assert!(closed["forest"].is_null());
        assert!(closed["start"].is_null());
        assert!(closed["visits"][roots[1].to_string()].is_null());
        let scoped = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces {
                palette: Some(roots[1]),
                ..Surfaces::default()
            },
        );
        assert!(scoped["visits"][roots[1].to_string()].is_object());
        let start = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        assert_eq!(start["start"]["shelf"].as_array().unwrap().len(), 1);
        assert!(start["visits"][roots[1].to_string()].is_object());
    }

    #[test]
    fn loaded_frame_serializes_all_three_states() {
        let (forest, ids) = chain();
        let mut frame = ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            forest,
            loaded: HashSet::new(),
            live: HashSet::new(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: vec![],
            sync_devices: Default::default(),
        };
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(800, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        assert_eq!(value["visits"][ids[2].to_string()]["when"], "");
        assert!(value["visits"][ids[2].to_string()]["name"]
            .as_str()
            .unwrap()
            .ends_with(", waiting"));
        frame.live.insert(ids[0]);
        frame.loaded.extend(ids.iter().copied());
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(800, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        assert!(value["visits"][ids[2].to_string()]["name"]
            .as_str()
            .unwrap()
            .ends_with(", waiting, loaded"));
        assert!(value["visits"][ids[0].to_string()]["name"]
            .as_str()
            .unwrap()
            .ends_with(", still open"));
        assert!(!value.to_string().to_lowercase().contains("memory"));
        assert_eq!(value["strip"], strip_at(&frame, 800.));
        assert_eq!(value["visits"][ids[2].to_string()]["loaded"], true);
        assert_eq!(value["visits"][ids[2].to_string()]["dot"], "queued");
        assert_eq!(value["visits"][ids[2].to_string()]["when"], "loaded");
        assert_eq!(value["visits"][ids[0].to_string()]["loaded"], false);
        assert_eq!(value["visits"][ids[0].to_string()]["dot"], Value::Null);
        assert_ne!(value["visits"][ids[0].to_string()]["when"], "loaded");
    }

    #[test]
    fn tabs_describe_inactive_trees_and_follow_the_requested_page() {
        let ids: Vec<VisitId> = (0..4)
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        let visits = [
            (None, "https://www.example.org/start", "Tutorial"),
            (
                Some(ids[0]),
                "https://docs.example.net/async",
                "Tutorial · Async",
            ),
            (None, "https://elsewhere.org/", "Elsewhere"),
            (
                Some(ids[0]),
                "https://example.org/install",
                "Tutorial · Install",
            ),
        ]
        .into_iter()
        .zip(&ids)
        .map(|((parent, url, title), &id)| Visit {
            id,
            parent,
            url: url::Url::parse(url).unwrap(),
            title: title.into(),
            created_at: 0,
            opened_at: Some(0),
            state: VisitState::Opened,
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
            source: None,
        })
        .collect();
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[2]),
            },
            [(ids[0], ids[1], "Tutorial"), (ids[2], ids[2], "Elsewhere")]
                .into_iter()
                .enumerate()
                .map(|(position, (root, last_visit, name))| TreeState {
                    root: TreeId(root),
                    last_visit,
                    name: Some(name.into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: position as _,
                    },
                    last_event_at: None,
                    note: None,
                })
                .collect(),
        )
        .unwrap();
        let mut chrome = frame_of(forest);
        let render = |chrome: &ChromeFrame, start| {
            super::frame(
                chrome,
                &[],
                crate::ui::standalone_layout(1240, 800),
                Surfaces {
                    start,
                    palette: None,
                },
            )
        };
        for start in [false, true] {
            let value = render(&chrome, start);
            let inactive = &value["tabs"][0];
            assert_eq!(inactive["active"], false);
            assert_eq!(inactive["line"], "Async");
            assert_eq!(inactive["lineKind"], "page");
            assert_eq!(inactive["otherSite"], ids[1].to_string());
            assert_eq!(inactive["name"], "Tutorial, on Async, 3 pages");
            assert_eq!(
                value["visits"][ids[1].to_string()]["url"],
                "https://docs.example.net/async"
            );
            assert_eq!(value["tabs"][1]["line"], "elsewhere.org");
            assert_eq!(value["tabs"][1]["lineKind"], "site");
            assert_eq!(value["tabs"][1]["otherSite"], Value::Null);
            assert_eq!(value["tabs"][1]["name"], "Elsewhere, 1 page");
        }
        chrome.forest.show_current(ids[3]);
        let value = render(&chrome, false);
        assert_eq!(value["tabs"][0]["active"], true);
        assert_eq!(value["tabs"][0]["line"], "Install");
        assert_eq!(value["tabs"][0]["otherSite"], Value::Null);
    }

    #[test]
    fn tab_icons_use_the_most_read_site() {
        let pages = [
            ("https://duckduckgo.com/?q=x+twitter", Some(0)),
            ("https://x.com/first", Some(4)),
            ("https://example.org/article", Some(2)),
            ("https://www.x.com/second", Some(3)),
            ("https://duckduckgo.com/?q=another+search", Some(5)),
            ("https://example.org/waiting", None),
        ];
        let ids: Vec<VisitId> = pages
            .iter()
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        for (total, rest, icon, badge) in [
            (6, 3, 3, None),
            (6, 2, 1, Some(2)),
            (3, 2, 2, None),
            (3, 0, 1, Some(0)),
            (1, 0, 0, None),
        ] {
            let visits = pages[..total]
                .iter()
                .enumerate()
                .map(|(index, &(url, opened_at))| Visit {
                    id: ids[index],
                    parent: (index != 0).then_some(ids[0]),
                    url: url::Url::parse(url).unwrap(),
                    title: String::new(),
                    created_at: index as i64,
                    opened_at,
                    state: if opened_at.is_some() {
                        VisitState::Opened
                    } else {
                        VisitState::Queued
                    },
                    dismissed_at: None,
                    branch_settled_at: None,
                    branch_start: false,
                    later_at: None,
                    seat: None,
                    source: None,
                })
                .collect();
            let forest = ForestProjection::from_snapshot(
                Snapshot {
                    visits,
                    current: None,
                },
                vec![TreeState {
                    root: TreeId(ids[0]),
                    last_visit: ids[rest],
                    name: Some("Posts".into()),
                    spot: Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                    last_event_at: None,
                    note: None,
                }],
            )
            .unwrap();
            let value = super::frame(
                &frame_of(forest),
                &[],
                crate::ui::standalone_layout(1240, 800),
                Surfaces::default(),
            );
            let tab = &value["tabs"][0];
            assert_eq!(tab["icon"], ids[icon].to_string());
            assert_eq!(tab["otherSite"], json!(badge.map(|i| ids[i].to_string())));
            assert_eq!(value["visits"][ids[icon].to_string()]["url"], pages[icon].0);
        }
    }

    #[test]
    fn tabs_list_only_open_trees_and_none_is_active_while_the_current_tree_is_settled() {
        use crate::browser::{Browser, Navigation, NavigationTarget, Visibility};
        let dir = tempfile::tempdir().unwrap();
        let mut browser = Browser::open(&dir.path().join("forest.db")).unwrap();
        let url = url::Url::parse("https://example.org/a").unwrap();
        let mut navigation = Navigation::default();
        browser
            .navigate(&mut navigation, url.clone(), NavigationTarget::Root)
            .unwrap();
        let ticket = navigation.pending_ticket().unwrap();
        navigation.started(ticket);
        browser
            .commit_load(&mut navigation, ticket, url, Visibility::Selected)
            .unwrap();
        let current = browser.tree_states().unwrap()[0].root;
        browser
            .add_roots(&[url::Url::parse("https://example.org/b").unwrap()])
            .unwrap();
        browser
            .place_tree(current, crate::browser::Move::History)
            .unwrap();
        let forest = ForestProjection::from_snapshot(
            browser.snapshot().unwrap(),
            browser.tree_states().unwrap(),
        )
        .unwrap();
        let frame = ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            loaded: HashSet::new(),
            live: HashSet::new(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            forest,
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: Vec::new(),
            sync_devices: Default::default(),
        };
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        let tabs = value["tabs"].as_array().unwrap();
        assert_eq!(tabs.len(), 1);
        assert_eq!(tabs[0]["active"], false);
        assert_ne!(tabs[0]["id"], current.root().to_string());
    }

    #[test]
    fn settled_current_pages_stay_scoped_during_a_navigation() {
        let (forest, ids) = chain_with_lifecycle(crate::browser::Spot::History { settled_at: 1 });
        let frame = ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            loaded: HashSet::new(),
            live: HashSet::new(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            forest,
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: Vec::new(),
            sync_devices: Default::default(),
        };
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        assert_eq!(value["tabs"], json!([]));
        assert_eq!(value["current"], ids[1].to_string());
        assert_eq!(value["visits"].as_object().unwrap().len(), 3);
    }
    #[test]
    fn frame_reports_both_visible_visits_and_window_placement() {
        let (forest, ids) = chain();
        let mut chrome = frame_of(forest);
        let render = |chrome: &ChromeFrame| {
            frame(
                chrome,
                &[],
                crate::ui::standalone_layout(1240, 800),
                Surfaces {
                    start: false,
                    palette: None,
                },
            )
        };
        assert_eq!(render(&chrome).get("panes"), Some(&Value::Null));
        for detached in [false, true] {
            chrome.panes = Some(crate::pages::PanePair {
                left: ids[1],
                right: ids[0],
                detached,
            });
            assert_eq!(
                render(&chrome)["panes"],
                json!({
                    "left": ids[1].to_string(),
                    "right": ids[0].to_string(),
                    "detached": detached,
                })
            );
        }
    }

    #[test]
    fn the_frame_carries_the_strip_faces_and_shared_visit_data() {
        let (forest, ids) = chain();
        let frame = frame_of(forest);
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        assert_eq!(value["current"], ids[1].to_string());
        assert_eq!(value["visits"].as_object().unwrap().len(), 3);
        assert_eq!(value["visits"][ids[2].to_string()]["dot"], "queued");
        assert_eq!(
            value["visits"][ids[0].to_string()]["site"],
            format!("example.org · {}", ago(0))
        );
        assert_eq!(value["tabs"][0]["pending"], 1);
        assert_eq!(value["strip"]["steps"]["current"], ids[1].to_string());
        assert_eq!(value["strip"]["steps"]["previous"], ids[0].to_string());
        assert_eq!(
            value["strip"]["later"]["below"],
            json!([ids[2].to_string()])
        );
        assert_eq!(
            value["strip"]["pages"][ids[2].to_string()]["state"],
            "queued"
        );
        assert_eq!(value["theme"], "dark");
        assert_eq!(value["bookmark"]["canBookmark"], true);
        assert_eq!(value["bookmark"]["current"], Value::Null);
        assert!(value["mail"]["pin"].is_null());
        assert!(value.get("forest").is_none());
    }

    #[test]
    fn files_are_listed_under_their_page_oldest_first() {
        let (forest, ids) = chain();
        let file = |id, visit, path: &str, size, missing| PageFile {
            download: Download {
                id,
                visit,
                path: path.into(),
                size,
                source: None,
                saved_at: 0,
            },
            missing,
        };
        let frame = ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            loaded: HashSet::new(),
            live: HashSet::new(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            forest,
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: vec![
                file(
                    1,
                    ids[1],
                    "/home/me/Saved files/report.pdf",
                    1_234_567,
                    false,
                ),
                file(2, ids[0], "/home/me/Saved files/data", 0, true),
                file(3, ids[1], "/home/me/Saved files/report (1).pdf", 812, false),
            ],
            sync_devices: Default::default(),
        };
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        let files = value["files"].as_object().unwrap();
        assert_eq!(files.len(), 2);
        assert_eq!(
            files[&ids[1].to_string()],
            json!([
                { "id": 1, "name": "report.pdf", "detail": format!("1.2 MB · {}", ago(0)),
                  "folder": "Saved files", "missing": false },
                { "id": 3, "name": "report (1).pdf", "detail": format!("812 B · {}", ago(0)),
                  "folder": "Saved files", "missing": false },
            ])
        );
        assert_eq!(
            files[&ids[0].to_string()],
            json!([{ "id": 2, "name": "data", "detail": "Moved or deleted",
                     "folder": "Saved files", "missing": true }])
        );
    }

    #[test]
    fn sizes_read_like_a_file_manager() {
        for (bytes, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (1000, "1.0 kB"),
            (9_949, "9.9 kB"),
            (9_950, "10 kB"),
            (200_000, "200 kB"),
            (999_499, "999 kB"),
            (999_500, "1.0 MB"),
            (1_234_567, "1.2 MB"),
            (48_000_000_000, "48 GB"),
            (u64::MAX, "18446744 TB"),
        ] {
            assert_eq!(size_text(bytes), text, "{bytes}");
        }
    }

    #[test]
    fn inactive_pages_stay_out_of_the_waiting_count_strip_and_palette() {
        let (original, ids) = chain();
        let mut visits: Vec<_> = ids
            .iter()
            .map(|id| original.visit(*id).unwrap().clone())
            .collect();
        visits[1].branch_settled_at = Some(100);
        let mut dismissed = visits[2].clone();
        dismissed.id = ulid::Ulid::new().to_string().parse().unwrap();
        dismissed.parent = Some(ids[0]);
        dismissed.dismissed_at = Some(100);
        visits.push(dismissed);
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[0]),
            },
            vec![TreeState {
                root: TreeId(ids[0]),
                last_visit: ids[0],
                name: None,

                last_event_at: None,
                note: None,
                spot: crate::browser::Spot::Tab {
                    pinned: false,
                    position: 0,
                },
            }],
        )
        .unwrap();
        assert_eq!(forest.tabs()[0].dot_count, 0);
        let frame = ChromeFrame {
            panes: None,
            canopy_layout: Default::default(),
            chrome_mode: Default::default(),
            shown: Default::default(),
            mail: crate::mail::Mail::default(),
            mail_view: Default::default(),
            mail_settings: Default::default(),
            mail_helpers: vec![],
            forest,
            loaded: ids.iter().copied().collect(),
            live: HashSet::new(),
            playing: Default::default(),
            muted: Default::default(),
            muted_trees: Default::default(),
            capture_enabled: true,
            page_windows: false,
            agent_writes: false,
            blocking: Default::default(),
            permissions: Vec::new(),
            search_engine: Default::default(),
            trees_help: true,
            theme: ThemeMode::Dark,
            declined: Default::default(),
            bookmarks: vec![],
            reading: None,
            pending: None,
            page_area: Default::default(),
            files: vec![],
            sync_devices: Default::default(),
        };
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(800, 800),
            Surfaces {
                start: true,
                palette: None,
            },
        );
        assert_eq!(value["visits"][ids[2].to_string()]["dot"], Value::Null);
        assert_eq!(value["visits"][ids[2].to_string()]["loaded"], false);
        assert_eq!(value["strip"]["later"]["below"], json!([]));
        assert_eq!(value["strip"]["later"]["elsewhere"], json!([]));
        let scope = super::super::PaletteScope::NewTree;
        assert!(super::super::palette::results(
            "",
            vec![],
            vec![],
            &[],
            &frame.forest,
            scope,
            &frame.search_engine,
        )
        .0
        .is_empty());
    }

    #[test]
    fn frame_and_palette_rows_reflect_configured_search_engine() {
        let (forest, _) = chain();
        let mut frame = frame_of(forest);
        frame.search_engine = crate::address::SearchEngine::Custom(
            crate::address::CustomSearchTemplate::parse("https://search.example.org/q?s=%s")
                .unwrap(),
        );
        let value = super::frame(
            &frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces::default(),
        );
        assert_eq!(value["searchEngine"]["kind"], "custom");
        assert_eq!(value["searchEngine"]["label"], "search.example.org");
        assert_eq!(
            value["searchEngine"]["template"],
            "https://search.example.org/q?s=%s"
        );
        assert_eq!(
            value["searchEngine"]["presets"].as_array().unwrap().len(),
            5
        );

        let items = vec![(
            Group::Web,
            PaletteItem::WebSearch {
                url: frame.search_engine.search_url("canopy"),
                query: "canopy".to_owned(),
            },
        )];
        let rows = super::palette_rows(&items, &frame.forest, &frame.search_engine);
        assert_eq!(rows[0]["detail"], "search.example.org");
    }

    #[test]
    fn layout_value_exposes_mode_and_rows_for_left_top_and_fullscreen() {
        use crate::window_layout::{Arrangement, ChromeMode, ColumnRest, SidePlacement, Size};
        let size = Size {
            width: 1240,
            height: 800,
        };
        let stamp = LayoutStamp {
            id: 7,
            rail_session: 3,
        };

        let left = layout_value(
            WindowLayout::new(
                size,
                Arrangement::Left {
                    rest: ColumnRest::Open,
                    placement: SidePlacement::Docked,
                },
            ),
            stamp,
        );
        assert_eq!(left["mode"], "left");
        assert_eq!(left["band"], json!([264, 0, 976, 42]));
        assert_eq!(left["rows"], json!([[264, 0, 976, 42]]));
        assert_eq!(left["content"], json!([264, 42, 976, 758]));
        assert_eq!(left["column"]["rect"], json!([0, 0, 264, 800]));

        assert_eq!(left["column"]["rest"], "open");
        assert_eq!(left["column"]["restShown"], "open");
        assert_eq!(left["column"]["widthForcedRail"], false);
        assert_eq!(
            left["column"]["openMinWidth"],
            crate::window_layout::OPEN_MIN_WIDTH
        );

        let narrow_left = layout_value(
            WindowLayout::new(
                Size {
                    width: 820,
                    height: 700,
                },
                Arrangement::Left {
                    rest: ColumnRest::Open,
                    placement: SidePlacement::Rail,
                },
            ),
            stamp,
        );
        assert_eq!(narrow_left["column"]["rest"], "open");
        assert_eq!(narrow_left["column"]["restShown"], "rail");
        assert_eq!(narrow_left["column"]["widthForcedRail"], true);
        assert_eq!(narrow_left["band"], json!([0, 0, 820, 42]));
        assert_eq!(narrow_left["column"]["rect"], json!([0, 42, 44, 658]));

        let top = layout_value(
            WindowLayout::new(
                size,
                Arrangement::Top {
                    rest: ColumnRest::Rail,
                },
            ),
            stamp,
        );
        assert_eq!(top["mode"], "top");
        assert_eq!(top["band"], json!([0, 0, 1240, 82]));
        assert_eq!(top["rows"], json!([[0, 0, 1240, 42], [0, 42, 1240, 40]]));
        assert_eq!(top["content"], json!([0, 82, 1240, 718]));
        assert_eq!(top["column"]["rest"], "rail");
        assert_eq!(top["column"]["restShown"], "rail");
        assert_eq!(top["column"]["widthForcedRail"], false);
        assert!(top["column"]["rect"].is_null());

        let fs = layout_value(
            WindowLayout::new(
                size,
                Arrangement::Fullscreen {
                    mode: ChromeMode::Top,
                    rest: ColumnRest::Open,
                },
            ),
            stamp,
        );
        assert_eq!(fs["mode"], "top");
        assert_eq!(fs["fullscreen"], true);
        assert_eq!(fs["rows"], json!([]));
    }

    #[test]
    fn frame_emits_chrome_mode_session_standing_and_pop_out_menu_actions() {
        let (forest, ids) = chain();
        let mut frame_data = frame_of(forest);
        frame_data.chrome_mode = crate::window_layout::ChromeMode::Top;
        let out = frame(
            &frame_data,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces::default(),
        );
        assert_eq!(out["chromeMode"], "top");
        assert!(out["session"].get("trees").is_none());
        assert_eq!(out["tabs"][0]["waiting"], 1);
        assert_eq!(out["session"]["open"]["tree"], ids[0].to_string());
        assert_eq!(out["visits"][ids[0].to_string()]["standing"], "archived");
        assert_eq!(out["visits"][ids[1].to_string()]["standing"], "active");
        assert_eq!(out["visits"][ids[1].to_string()]["pinned"], false);
        assert_eq!(out["visits"][ids[2].to_string()]["standing"], "waiting");

        let menu_kinds = |id: VisitId| -> Vec<String> {
            out["visits"][id.to_string()]["nodeMenu"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["kind"].as_str().unwrap().to_owned())
                .collect()
        };
        let root_menu = menu_kinds(ids[0]);
        assert!(!root_menu.iter().any(|k| k == "pop-page-own-tree"));
        assert!(!root_menu.iter().any(|k| k == "pop-page-tree"));

        let mid_menu = menu_kinds(ids[1]);
        assert!(mid_menu.iter().any(|k| k == "pop-page-own-tree"));
        assert!(!mid_menu.iter().any(|k| k == "pop-page-tree"));

        let queued_menu = menu_kinds(ids[2]);
        assert!(!queued_menu.iter().any(|k| k == "pop-page-own-tree"));
        assert!(!queued_menu.iter().any(|k| k == "pop-page-tree"));

        let other_root: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let mut two_tree_visits = vec![
            frame_data.forest.visit(ids[0]).unwrap().clone(),
            frame_data.forest.visit(ids[1]).unwrap().clone(),
            frame_data.forest.visit(ids[2]).unwrap().clone(),
        ];
        two_tree_visits.push(Visit {
            id: other_root,
            parent: None,
            url: url::Url::parse("https://other.example/").unwrap(),
            title: "Other".into(),
            created_at: 1,
            opened_at: Some(1),
            state: VisitState::Opened,
            dismissed_at: None,
            branch_settled_at: None,
            branch_start: false,
            later_at: None,
            seat: None,
            source: None,
        });
        let two_tree_forest = ForestProjection::from_snapshot(
            Snapshot {
                visits: two_tree_visits,
                current: Some(ids[1]),
            },
            vec![
                TreeState {
                    root: TreeId(ids[0]),
                    last_visit: ids[1],
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 0,
                    },
                    last_event_at: None,
                    note: None,
                },
                TreeState {
                    root: TreeId(other_root),
                    last_visit: other_root,
                    name: None,
                    spot: Spot::Tab {
                        pinned: false,
                        position: 1,
                    },
                    last_event_at: None,
                    note: None,
                },
            ],
        )
        .unwrap();
        let two_tree_frame = frame_of(two_tree_forest);
        let two_tree_out = frame(
            &two_tree_frame,
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces::default(),
        );
        let mid_two_tree: Vec<String> = two_tree_out["visits"][ids[1].to_string()]["nodeMenu"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["kind"].as_str().unwrap().to_owned())
            .collect();
        assert!(mid_two_tree.iter().any(|k| k == "pop-page-own-tree"));
        assert!(mid_two_tree.iter().any(|k| k == "pop-page-tree"));
    }

    #[test]
    fn tabs_waiting_counts_queued_waiting_and_queued_pinned_pages_only() {
        let ids: Vec<VisitId> = (0..4)
            .map(|_| ulid::Ulid::new().to_string().parse().unwrap())
            .collect();
        let visits = vec![
            Visit {
                id: ids[0],
                parent: None,
                url: url::Url::parse("https://example.org/root").unwrap(),
                title: "Root".into(),
                created_at: 1,
                opened_at: Some(1),
                state: VisitState::Opened,
                dismissed_at: None,
                branch_settled_at: None,
                branch_start: false,
                later_at: None,
                seat: Some(crate::browser::SeatMark {
                    seat: crate::browser::Seat::Active,
                    since: 1,
                }),
                source: None,
            },
            Visit {
                id: ids[1],
                parent: Some(ids[0]),
                url: url::Url::parse("https://example.org/waiting").unwrap(),
                title: "Waiting".into(),
                created_at: 2,
                opened_at: None,
                state: VisitState::Queued,
                dismissed_at: None,
                branch_settled_at: None,
                branch_start: false,
                later_at: None,
                seat: None,
                source: None,
            },
            Visit {
                id: ids[2],
                parent: Some(ids[0]),
                url: url::Url::parse("https://example.org/queued-pin").unwrap(),
                title: "Queued Pin".into(),
                created_at: 3,
                opened_at: None,
                state: VisitState::Queued,
                dismissed_at: None,
                branch_settled_at: None,
                branch_start: false,
                later_at: None,
                seat: Some(crate::browser::SeatMark {
                    seat: crate::browser::Seat::Pinned,
                    since: 3,
                }),
                source: None,
            },
            Visit {
                id: ids[3],
                parent: Some(ids[0]),
                url: url::Url::parse("https://example.org/opened-pin").unwrap(),
                title: "Opened Pin".into(),
                created_at: 4,
                opened_at: Some(4),
                state: VisitState::Opened,
                dismissed_at: None,
                branch_settled_at: None,
                branch_start: false,
                later_at: None,
                seat: Some(crate::browser::SeatMark {
                    seat: crate::browser::Seat::Pinned,
                    since: 4,
                }),
                source: None,
            },
        ];
        let forest = ForestProjection::from_snapshot(
            Snapshot {
                visits,
                current: Some(ids[0]),
            },
            vec![TreeState {
                root: TreeId(ids[0]),
                last_visit: ids[0],
                name: Some("Mixed".into()),
                spot: Spot::Tab {
                    pinned: false,
                    position: 0,
                },
                last_event_at: None,
                note: None,
            }],
        )
        .unwrap();
        assert_eq!(forest.tree_waiting(TreeId(ids[0])), 2);
        let out = frame(
            &frame_of(forest),
            &[],
            crate::ui::standalone_layout(1240, 800),
            Surfaces::default(),
        );
        assert_eq!(out["tabs"][0]["waiting"], 2);
        assert_eq!(out["tabs"][0]["pending"], 3);
        assert!(out["tabs"][0]["name"]
            .as_str()
            .unwrap()
            .contains(", 2 waiting"));
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Grouping {
    #[default]
    Day,
    Sender,
}

impl Grouping {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Sender => "sender",
        }
    }

    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "day" => Some(Self::Day),
            "sender" => Some(Self::Sender),
            _ => None,
        }
    }
}

pub struct MailView {
    today: Civil,
    new_after: Option<i64>,
    grouping: Grouping,
}

impl MailView {
    pub(crate) fn new(new_after: Option<i64>, grouping: Grouping) -> Self {
        Self {
            today: LocalCalendar.now(),
            new_after,
            grouping,
        }
    }
}

impl Default for MailView {
    fn default() -> Self {
        Self::new(None, Grouping::Day)
    }
}

const PERSONAL_MAIL: &[&str] = &[
    "aol.com",
    "fastmail.com",
    "free.fr",
    "gmail.com",
    "gmx.com",
    "gmx.de",
    "googlemail.com",
    "hey.com",
    "hotmail.com",
    "hotmail.fr",
    "icloud.com",
    "laposte.net",
    "live.com",
    "live.fr",
    "mac.com",
    "mail.com",
    "me.com",
    "msn.com",
    "orange.fr",
    "outlook.com",
    "outlook.fr",
    "pm.me",
    "proton.me",
    "protonmail.com",
    "protonmail.ch",
    "sfr.fr",
    "wanadoo.fr",
    "yahoo.com",
    "yahoo.fr",
    "ymail.com",
    "zoho.com",
];

fn sender_domain(address: Option<&str>) -> Option<String> {
    let (_, domain) = address?.rsplit_once('@')?;
    match url::Host::parse(domain).ok()? {
        url::Host::Domain(domain) => Some(domain),
        _ => None,
    }
}

/// The part of a sender's domain that names the site: `service.tiktok.com` is `tiktok.com`.
/// There is no public suffix list here, so a short or generic second-to-last label
/// (`co.uk`, `gouv.fr`) counts as part of the suffix.
fn sender_site(domain: &str) -> &str {
    const SUFFIX_PARTS: &[&str] = &["com", "org", "net", "gov", "edu", "gouv", "asso"];
    let labels: Vec<&str> = domain.split('.').collect();
    let keep = match labels.len().checked_sub(2).map(|i| labels[i]) {
        Some(part) if part.len() <= 2 || SUFFIX_PARTS.contains(&part) => 3,
        _ => 2,
    };
    let skipped = labels.len().saturating_sub(keep);
    let offset: usize = labels[..skipped].iter().map(|label| label.len() + 1).sum();
    &domain[offset..]
}

fn sender_tile(domain: Option<&str>, allow_logo: bool) -> Value {
    match domain {
        Some(domain) if PERSONAL_MAIL.contains(&domain) => {
            json!({"shape": "round", "icon": null})
        }
        Some(domain) if allow_logo => {
            json!({"shape": "square", "icon": sender_site(domain)})
        }
        _ => json!({"shape": "square", "icon": null}),
    }
}

fn mail_account_key(source: &crate::mail::SourceId, address: &str) -> String {
    format!("{}:{address}", source.as_str())
}

fn single_source_label(accounts: &[crate::mail::Account]) -> Option<&str> {
    let first = accounts.first()?.source_label.as_str();
    (!first.is_empty() && accounts.iter().all(|a| a.source_label == first)).then_some(first)
}

fn trouble_words(trouble: &crate::mail::SourceTrouble) -> String {
    let updated = (trouble.read_at > 0).then(|| format!("Last update {}.", ago(trouble.read_at)));
    let reason = if let Some(detail) = &trouble.detail {
        detail.clone()
    } else {
        match trouble.trouble {
            crate::mail::Trouble::Unreachable => format!("Could not reach {}.", trouble.label),
            crate::mail::Trouble::Unreadable => {
                if trouble.label == "mail" {
                    "The mail feed changed, and Canopy cannot read it.".to_owned()
                } else {
                    format!(
                        "{}'s feed changed, and Canopy cannot read it.",
                        trouble.label
                    )
                }
            }
        }
    };
    match updated {
        Some(updated) => format!("{reason} {updated}"),
        None => reason,
    }
}

fn mail_value(mail: &crate::mail::Mail, view: &MailView) -> Value {
    let unread = mail.unread();
    let account_noun = single_source_label(&mail.accounts).map_or_else(
        || "mail account".to_owned(),
        |label| format!("{label} account"),
    );
    let accounts = plural(mail.accounts.len(), &account_noun);
    let locked_note = match mail.locked_sources.as_slice() {
        [] => None,
        [one] => Some(format!("{} locked", one.label)),
        many => Some(format!("{} mail sources locked", many.len())),
    };
    let name = match (mail.accounts.is_empty(), locked_note) {
        (true, Some(locked)) => locked,
        (false, Some(locked)) => {
            if unread == 0 {
                format!("No unread mail in {accounts}. {locked}")
            } else {
                format!("{unread} unread in {accounts}. {locked}")
            }
        }
        (_, None) => {
            if unread == 0 {
                format!("No unread mail in {accounts}")
            } else {
                format!("{unread} unread in {accounts}")
            }
        }
    };
    let updated = format!("Last update {}", ago(mail.read_at));
    let stale = !mail.troubles.is_empty() || mail.trouble.is_some();
    let notice = if !mail.troubles.is_empty() {
        Some(
            mail.troubles
                .iter()
                .map(trouble_words)
                .collect::<Vec<_>>()
                .join(" "),
        )
    } else {
        mail.trouble.map(|trouble| {
            let label = single_source_label(&mail.accounts).unwrap_or("mail");
            trouble_words(&crate::mail::SourceTrouble {
                source: crate::mail::SourceId::new(""),
                label: label.to_owned(),
                trouble,
                read_at: mail.read_at,
                detail: None,
            })
        })
    };
    let pin = (!mail.accounts.is_empty() || !mail.locked_sources.is_empty()).then(|| {
        json!({
            "count": if unread == 0 { String::new() } else { unread.to_string() },
            "stale": stale,
            "name": if stale && mail.read_at > 0 { format!("{name}. {updated}") } else { name },
        })
    });
    let mut listed: Vec<_> = mail
        .accounts
        .iter()
        .flat_map(|a| a.messages.iter().map(move |m| (a, m)))
        .collect();
    listed.sort_by_key(|(_, m)| std::cmp::Reverse(m.issued));
    let rows: Vec<_> = listed
        .into_iter()
        .map(|(a, m)| {
            let (day, when) = m.issued.map_or_else(
                || ("No date".into(), String::new()),
                |ms| LocalCalendar.civil(ms).timeline(&view.today),
            );
            let ago = m.issued.map(ago).unwrap_or_default();
            let note = m.unmarked.map(|why| {
                if let Some(detail) = &m.unmarked_detail {
                    format!("Not marked read: {detail}")
                } else {
                    unmarked_words(&a.source_label, why)
                }
            });
            let fresh = m
                .issued
                .zip(view.new_after)
                .is_some_and(|(issued, after)| issued > after);
            let mut name = format!("{}, {}", m.from, m.subject);
            if !ago.is_empty() {
                name.push_str(&format!(", {ago}"));
            }
            if let Some(note) = &note {
                name.push_str(&format!(". {note}"));
            }
            if fresh {
                name.insert_str(0, "New. ");
            }
            let sender = m
                .from_address
                .as_ref()
                .map_or_else(|| m.from.clone(), |s| s.to_lowercase());
            let domain = sender_domain(m.from_address.as_deref());
            let allow_logo = matches!(a.logo_policy, crate::mail::LogoPolicy::ProviderProxy(_));
            let can_mark_read = a.can_mark_read && m.can_mark_read;
            let can_open = m.link.is_some() || a.inbox.is_some();
            json!({
                "fresh": fresh,
                "sender": sender,
                "senderSite": allow_logo.then(|| domain.as_deref().map(sender_site)).flatten(),
                "source": a.source.as_str(),
                "account": a.address,
                "accountKey": mail_account_key(&a.source, &a.address),
                "id": m.id.as_str(),
                "from": m.from,
                "subject": m.subject,
                "snippet": m.snippet,
                "day": day,
                "when": when,
                "ago": ago,
                "name": name,
                "tile": sender_tile(domain.as_deref(), allow_logo),
                "canMarkRead": can_mark_read,
                "canOpen": can_open,
                "markName": can_mark_read.then(|| format!("Mark read: {}, {}", m.from, m.subject)),
                "unmarked": note,
            })
        })
        .collect();
    let mut value = json!({
        "pin": pin,
        "notice": notice,
        "rows": rows,
        "grouping": view.grouping.name(),
        "locked": mail.locked_sources.iter().map(|source| json!({
            "source": source.source.as_str(),
            "label": source.label,
        })).collect::<Vec<_>>(),
        "accounts": mail.accounts.iter().enumerate().map(|(hue, a)| {
            let count = if a.unread == 0 { "No unread mail".to_owned() } else { format!("{} unread", a.unread) };
            let more = a.unread.saturating_sub(a.messages.len() as u32);
            json!({
                "source": a.source.as_str(),
                "sourceLabel": a.source_label,
                "key": mail_account_key(&a.source, &a.address),
                "account": a.address,
                "address": a.address,
                "hasInbox": a.inbox.is_some(),
                "count": count,
                "name": format!("Open the inbox of {}, {count}", a.address),
                "more": (more > 0).then(|| format!("{more} more in the inbox")),
                "hue": hue,
            })
        }).collect::<Vec<_>>(),
    });
    if mail.accounts.len() >= 2 {
        let tab = |key: &str, label: &str, owner: &str, count: u32| {
            json!({
                "key": key,
                "label": label,
                "count": if count == 0 { String::new() } else { count.to_string() },
                "name": if count == 0 { format!("{owner}, no unread mail") } else { format!("{owner}, {count} unread") },
            })
        };
        let local = |address: &str| address.split('@').next().unwrap_or(address).to_owned();
        let mut tabs = vec![tab("all", "All", "All accounts", unread)];
        tabs.extend(mail.accounts.iter().enumerate().map(|(hue, a)| {
            let short = local(&a.address);
            let same_address = mail
                .accounts
                .iter()
                .filter(|other| other.address == a.address)
                .count()
                > 1;
            let same_short = mail
                .accounts
                .iter()
                .filter(|other| local(&other.address) == short)
                .count()
                > 1;
            let label = if same_address {
                format!("{} ({})", a.address, a.source_label)
            } else if same_short {
                a.address.clone()
            } else {
                short
            };
            let owner = if same_address {
                format!("{} ({})", a.address, a.source_label)
            } else {
                a.address.clone()
            };
            let key = mail_account_key(&a.source, &a.address);
            let mut value = tab(&key, &label, &owner, a.unread);
            value["source"] = json!(a.source.as_str());
            value["hue"] = json!(hue);
            value
        }));
        value["tabs"] = json!(tabs);
    }
    value
}

fn unmarked_words(label: &str, why: crate::mail::Unmarked) -> String {
    let provider = if label.is_empty() {
        "the mail provider"
    } else {
        label
    };
    match why {
        crate::mail::Unmarked::StillUnread => {
            format!("Not marked read: {provider} still shows it as unread.")
        }
        crate::mail::Unmarked::SignIn => {
            format!("Not marked read: {provider} asked to sign in again.")
        }
        crate::mail::Unmarked::NoAnswer => {
            format!("Not marked read: {provider} did not answer.")
        }
        crate::mail::Unmarked::Unconfirmed => {
            format!("Not marked read: Canopy could not check with {provider}.")
        }
    }
}

#[cfg(test)]
mod mail_tests {
    use super::*;
    use crate::mail::{Mail, Trouble};

    fn value(mail: &Mail) -> Value {
        mail_value(mail, &MailView::default())
    }

    #[test]
    fn unread_rows_interleave_keep_feed_order_for_ties_and_draw_sender_tiles() {
        let local = |day, hour| {
            glib::DateTime::from_local(2026, 11, day, hour, 12, 0.)
                .unwrap()
                .to_unix()
                * 1000
        };
        let mut mail = crate::mail::fixture();
        let entry = |subject: &str, issued, from_address: Option<&str>| {
            let mut row = mail.accounts[0].messages[0].clone();
            row.subject = subject.to_owned();
            row.issued = issued;
            row.from_address = from_address.map(str::to_owned);
            row
        };
        let today = local(18, 9);
        let ana_rows = vec![
            entry("today", Some(today), Some("jo@GMAIL.COM")),
            entry("tie in feed", Some(today), None),
            entry("older", Some(local(16, 11)), Some("bot@mail.example.org")),
            entry("undated first", None, None),
            entry("undated second", None, None),
        ];
        let mut bo = mail.accounts[0].clone();
        bo.address = "bo@example.test".into();
        bo.messages = vec![
            entry("tie in second account", Some(today), None),
            entry("yesterday", Some(local(17, 10)), None),
            entry("undated last", None, None),
        ];
        mail.accounts[0].messages = ana_rows;
        mail.accounts.push(bo);
        let frame = mail_value(
            &mail,
            &MailView {
                today: LocalCalendar.civil(today),
                ..MailView::default()
            },
        );
        let rows = frame["rows"].as_array().unwrap();
        let field = |key: &str| {
            rows.iter()
                .map(|r| r[key].as_str().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            field("subject"),
            [
                "today",
                "tie in feed",
                "tie in second account",
                "yesterday",
                "older",
                "undated first",
                "undated second",
                "undated last",
            ]
        );
        assert_eq!(
            field("day"),
            [
                "Today",
                "Today",
                "Today",
                "Yesterday",
                "Earlier this week",
                "No date",
                "No date",
                "No date",
            ]
        );
        assert_eq!(
            field("when"),
            ["09:12", "09:12", "09:12", "10:12", "16 Nov", "", "", ""]
        );
        assert_eq!(rows[0]["tile"], json!({"shape": "round", "icon": null}));
        assert_eq!(rows[1]["tile"], json!({"shape": "square", "icon": null}));
        assert_eq!(
            rows[4]["tile"],
            json!({"shape": "square", "icon": "example.org"})
        );
        assert_eq!(rows[0]["sender"], "jo@gmail.com");
        assert_eq!(rows[1]["sender"], "A sender");
        assert_eq!(rows[4]["sender"], "bot@mail.example.org");
        assert_eq!(rows[4]["senderSite"], "example.org");
        for (domain, site) in [
            ("service.tiktok.com", "tiktok.com"),
            ("a.b.example.org", "example.org"),
            ("github.com", "github.com"),
            ("mail.amazon.co.uk", "amazon.co.uk"),
            ("impots.gouv.fr", "impots.gouv.fr"),
            ("localhost", "localhost"),
        ] {
            assert_eq!(sender_site(domain), site);
        }
        assert_eq!(frame["grouping"], "day");
        assert_eq!(
            mail_value(&mail, &MailView::new(None, Grouping::Sender))["grouping"],
            "sender"
        );
        assert_eq!(rows[2]["account"], "bo@example.test");
        assert_eq!(frame["accounts"][0]["hue"], 0);
        assert_eq!(frame["accounts"][1]["hue"], 1);
        assert!(frame["accounts"][0].get("rows").is_none());
    }

    #[test]
    fn only_dated_mail_strictly_after_the_previous_look_is_fresh() {
        let mut mail = crate::mail::fixture();
        let sample = &mail.accounts[0].messages[0];
        let issued = sample.issued.unwrap();
        mail.accounts[0].messages = [Some(issued + 1), Some(issued), Some(issued - 1), None]
            .into_iter()
            .map(|date| {
                let mut row = sample.clone();
                row.issued = date;
                row
            })
            .collect();
        let fresh = |view: MailView| {
            mail_value(&mail, &view)["rows"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["fresh"].as_bool().unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(fresh(MailView::default()), [false, false, false, false]);
        assert_eq!(
            fresh(MailView::new(Some(issued), Grouping::Day)),
            [true, false, false, false]
        );
    }

    #[test]
    fn marks_name_real_targets_and_explain_each_failure() {
        let mut mail = crate::mail::fixture();
        assert_eq!(value(&mail)["rows"][0]["canMarkRead"], false);
        assert!(value(&mail)["rows"][0]["markName"].is_null());
        mail.accounts[0].messages[0].link =
            Some(url::Url::parse("https://mail.google.com/mail/u/0?message_id=111").unwrap());
        mail.accounts[0].messages[0].can_mark_read = true;
        let row = |m: &crate::mail::Mail| value(m)["rows"][0].clone();
        assert_eq!(row(&mail)["canMarkRead"], true);
        assert_eq!(row(&mail)["markName"], "Mark read: A sender, A subject");
        assert!(row(&mail)["unmarked"].is_null());
        for (why, words) in [
            (
                crate::mail::Unmarked::NoAnswer,
                "Not marked read: Gmail did not answer.",
            ),
            (
                crate::mail::Unmarked::SignIn,
                "Not marked read: Gmail asked to sign in again.",
            ),
            (
                crate::mail::Unmarked::StillUnread,
                "Not marked read: Gmail still shows it as unread.",
            ),
            (
                crate::mail::Unmarked::Unconfirmed,
                "Not marked read: Canopy could not check with Gmail.",
            ),
        ] {
            mail.accounts[0].messages[0].unmarked = Some(why);
            assert_eq!(row(&mail)["unmarked"], words);
            assert!(row(&mail)["name"].as_str().unwrap().ends_with(words));
        }
        mail.accounts[0].source_label = "Fastmail".into();
        mail.accounts[0].messages[0].unmarked = Some(crate::mail::Unmarked::NoAnswer);
        assert_eq!(
            row(&mail)["unmarked"],
            "Not marked read: Fastmail did not answer."
        );
    }

    #[test]
    fn account_tabs_have_stable_keys_unambiguous_labels_and_unread_names() {
        let mut mail = crate::mail::fixture();
        assert!(value(&Mail::default()).get("tabs").is_none());
        assert!(value(&mail).get("tabs").is_none());
        let mut second = mail.accounts[0].clone();
        second.address = "bo@example.test".into();
        second.unread = 0;
        mail.accounts.push(second);
        assert_eq!(
            value(&mail)["tabs"],
            json!([
                {"key":"all", "label":"All", "count":"3", "name":"All accounts, 3 unread"},
                {"key":"gmail:ana@example.test", "source":"gmail", "label":"ana", "count":"3", "name":"ana@example.test, 3 unread","hue":0},
                {"key":"gmail:bo@example.test", "source":"gmail", "label":"bo", "count":"", "name":"bo@example.test, no unread mail","hue":1}
            ])
        );
        mail.accounts[1].address = "ana@work.test".into();
        mail.accounts[0].unread = 0;
        let frame = value(&mail);
        assert_eq!(frame["tabs"][0]["count"], "");
        assert_eq!(frame["tabs"][0]["name"], "All accounts, no unread mail");
        assert_eq!(frame["tabs"][1]["label"], "ana@example.test");
        assert_eq!(frame["tabs"][2]["label"], "ana@work.test");
        mail.accounts[1].source = crate::mail::SourceId::new("fastmail");
        mail.accounts[1].source_label = "Fastmail".into();
        mail.accounts[1].address = "ana@example.test".into();
        let frame = value(&mail);
        assert_eq!(frame["tabs"][1]["key"], "gmail:ana@example.test");
        assert_eq!(frame["tabs"][1]["label"], "ana@example.test (Gmail)");
        assert_eq!(frame["tabs"][2]["key"], "fastmail:ana@example.test");
        assert_eq!(frame["tabs"][2]["label"], "ana@example.test (Fastmail)");
    }

    #[test]
    fn monogram_only_and_multi_source_remove_gmail_leaks_and_capabilities() {
        let mut mail = crate::mail::fixture();
        let non_gmail = crate::mail::Account {
            source: crate::mail::SourceId::new("imap"),
            source_label: "IMAP".into(),
            address: "pat@corp.test".into(),
            unread: 2,
            messages: vec![crate::mail::Message {
                id: crate::mail::MessageId::new("m-1"),
                from: "Pat".into(),
                from_address: Some("pat@updates.corp.test".into()),
                subject: "No links".into(),
                snippet: "Body".into(),
                issued: Some(1_794_906_754_000),
                link: None,
                can_mark_read: false,
                unmarked: None,
                unmarked_detail: None,
            }],
            inbox: None,
            logo_policy: crate::mail::LogoPolicy::MonogramOnly,
            can_mark_read: false,
        };
        mail.accounts.push(non_gmail);
        mail.troubles.push(crate::mail::SourceTrouble {
            source: crate::mail::SourceId::new("imap"),
            label: "IMAP".into(),
            trouble: Trouble::Unreachable,
            read_at: 1_794_906_753_000,
            detail: None,
        });
        mail.trouble = Some(Trouble::Unreachable);
        let frame = value(&mail);
        assert!(frame["pin"]["name"]
            .as_str()
            .unwrap()
            .starts_with("5 unread in 2 mail accounts."));
        assert!(frame["notice"]
            .as_str()
            .unwrap()
            .starts_with("Could not reach IMAP."));
        let row = &frame["rows"][0];
        assert_eq!(row["source"], "imap");
        assert!(row["senderSite"].is_null());
        assert_eq!(row["tile"], json!({"shape": "square", "icon": null}));
        assert_eq!(row["canMarkRead"], false);
        assert!(row["markName"].is_null());
        assert_eq!(row["canOpen"], false);
        assert_eq!(frame["accounts"][0]["hasInbox"], true);
        assert_eq!(frame["accounts"][1]["hasInbox"], false);
    }

    #[test]
    fn the_frame_hides_mail_without_accounts_and_names_counts_rows_and_staleness() {
        assert!(value(&Mail::default())["pin"].is_null());
        let mut mail = crate::mail::fixture();
        let frame = value(&mail);
        assert_eq!(frame["pin"]["count"], "3");
        assert_eq!(frame["pin"]["name"], "3 unread in 1 Gmail account");
        assert_eq!(frame["pin"]["stale"], false);
        assert_eq!(frame["accounts"][0]["account"], "ana@example.test");
        assert_eq!(frame["accounts"][0]["more"], "2 more in the inbox");
        assert_eq!(
            frame["rows"][0]["ago"],
            ago(mail.accounts[0].messages[0].issued.unwrap())
        );
        for (trouble, prefix) in [
            (Trouble::Unreachable, "Could not reach Gmail."),
            (Trouble::Unreadable, "Gmail's feed changed"),
        ] {
            mail.trouble = Some(trouble);
            let frame = value(&mail);
            assert_eq!(frame["pin"]["stale"], true);
            assert!(frame["notice"].as_str().unwrap().starts_with(prefix));
            assert!(frame["pin"]["name"]
                .as_str()
                .unwrap()
                .contains("Last update"));
        }
        mail.accounts[0].unread = 0;
        let frame = value(&mail);
        assert_eq!(frame["pin"]["count"], "");
        assert!(frame["pin"]["name"]
            .as_str()
            .unwrap()
            .starts_with("No unread mail"));
        assert_eq!(frame["accounts"][0]["count"], "No unread mail");
        assert!(frame["accounts"][0]["more"].is_null());
    }

    #[test]
    fn mail_settings_value_serializes_mode_seen_helpers_and_summary() {
        use crate::{
            mail::helper::DiscoveredHelper,
            ui::mail_settings::{GmailMode, MailSettings},
        };
        assert_eq!(
            mail_settings_value(
                &MailSettings {
                    gmail: GmailMode::Auto,
                    gmail_seen: false,
                    helpers: vec![],
                },
                &[],
            ),
            json!({ "gmail": "auto", "gmailSeen": false, "summary": "Auto", "helpers": [] })
        );
        let discovered = vec![
            DiscoveredHelper {
                name: "demo".into(),
                label: "Demo".into(),
                program: "/usr/bin/canopy-mail-demo".into(),
            },
            DiscoveredHelper {
                name: "fastmail".into(),
                label: "Fastmail".into(),
                program: "/usr/bin/canopy-mail-fastmail".into(),
            },
        ];
        assert_eq!(
            mail_settings_value(
                &MailSettings {
                    gmail: GmailMode::On,
                    gmail_seen: true,
                    helpers: vec!["fastmail".into()],
                },
                &discovered,
            ),
            json!({
                "gmail": "on",
                "gmailSeen": true,
                "summary": "Gmail + Fastmail",
                "helpers": [
                    { "name": "demo", "label": "Demo", "enabled": false },
                    { "name": "fastmail", "label": "Fastmail", "enabled": true },
                ]
            })
        );
        assert_eq!(
            mail_settings_value(
                &MailSettings {
                    gmail: GmailMode::Off,
                    gmail_seen: true,
                    helpers: vec![],
                },
                &[],
            ),
            json!({ "gmail": "off", "gmailSeen": true, "summary": "Off", "helpers": [] })
        );
    }

    #[test]
    fn locked_source_shows_pin_and_serializes_unlock_entry() {
        let mut mail = Mail::default();
        mail.locked_sources.push(crate::mail::LockedSource {
            source: crate::mail::SourceId::new("helper:demo"),
            label: "Demo".into(),
        });
        let frame = value(&mail);
        assert_eq!(frame["pin"]["count"], "");
        assert_eq!(frame["pin"]["name"], "Demo locked");
        assert_eq!(
            frame["locked"],
            json!([{ "source": "helper:demo", "label": "Demo" }])
        );
    }
}
