use std::{borrow::Cow, collections::BTreeMap};

use serde_json::{json, Value};
use wry::http::{header, Method, Request, Response};

use crate::{
    browser::{TreeId, Visit, VisitState},
    forest::Dot,
    pages::{Pages, RestImage, RestKey},
};

use super::{column::ColumnTree, view, ChromeFrame};
use crate::forest::resting_visit;

#[derive(Clone, Copy)]
pub(super) struct Watch {
    ticket: u64,
    tree: Option<TreeId>,
}

impl Watch {
    pub(super) fn parse(message: &Value) -> Option<Self> {
        Some(Self {
            ticket: message["ticket"].as_str()?.parse().ok()?,
            tree: match message.get("tree")? {
                Value::Null => None,
                id => Some(TreeId(id.as_str()?.parse().ok()?)),
            },
        })
    }

    pub(super) fn accepts(self, previous: Option<Self>) -> bool {
        match (self.tree, previous) {
            (Some(_), previous) => previous.is_none_or(|old| self.ticket > old.ticket),
            (None, Some(old)) => self.ticket == old.ticket,
            (None, None) => false,
        }
    }

    pub(super) fn active(self) -> bool {
        self.tree.is_some()
    }

    pub(super) fn answer(
        self,
        frame: &ChromeFrame,
        revision: u64,
        start: bool,
        fullscreen: bool,
        pages: Option<&Pages>,
    ) -> Option<Value> {
        let data = self
            .tree
            .filter(|_| !fullscreen)
            .and_then(|tree| project(frame, tree, start));
        if let Some(pages) = pages {
            pages.request_rest_picture(data.as_ref().map(|(key, _, _)| (self.ticket, *key)));
        }
        let tree = self.tree?;
        let card = data.map(|(key, site, mut card)| {
            card["picture"] = match pages.and_then(|pages| pages.rest_picture(key)) {
                Some(image) => json!({
                    "src": format!("canopy://localhost{IMAGE_PATH}{}/{}/{}",
                        key.tree.root(), key.visit, image.revision),
                    "site": site,
                }),
                None => Value::Null,
            };
            card
        });
        Some(json!({
            "ticket": self.ticket.to_string(),
            "tree": tree.root().to_string(),
            "frameRevision": revision.to_string(),
            "card": card,
        }))
    }
}

fn project(frame: &ChromeFrame, tree: TreeId, start: bool) -> Option<(RestKey, &str, Value)> {
    let forest = &frame.forest;
    if !start
        && [
            forest.current(),
            frame.reading.as_ref().and_then(|reading| reading.committed),
        ]
        .into_iter()
        .flatten()
        .any(|visit| forest.tree_of(visit) == Some(tree))
    {
        return None;
    }
    let tab = forest.tree(tree).filter(|tree| tree.place.is_tab())?;
    let rest = resting_visit(forest, tab, None);
    let column = ColumnTree::for_rest(frame, rest.id)?;
    let mut sites: BTreeMap<&str, (usize, &Visit)> = BTreeMap::new();
    let mut waiting = 0;
    for node in &column.nodes {
        let page = forest.visit(node.id).unwrap();
        waiting += usize::from(matches!(
            crate::forest::stored_dot(page),
            Some(Dot::Queued { .. })
        ));
        let (count, sample) = sites
            .entry(view::short_host(&page.url))
            .or_insert((0, page));
        *count += 1;
        if sample.state == VisitState::Queued && page.state == VisitState::Opened {
            *sample = page;
        }
    }
    let sites = if sites.len() > 1 {
        let mut ranked: Vec<_> = sites.into_iter().collect();
        ranked.sort_by_key(|&(name, (pages, _))| (std::cmp::Reverse(pages), name));
        Some(json!({
            "top": ranked.iter().take(4).map(|&(name, (pages, sample))| json!({
                "name": name, "url": sample.url.as_str(), "opened": sample.state == VisitState::Opened, "pages": pages,
            })).collect::<Vec<_>>(),
            "remaining": ranked.len().saturating_sub(4),
        }))
    } else {
        None
    };
    Some((
        RestKey {
            tree,
            visit: rest.id,
        },
        view::short_host(&rest.url),
        json!({
            "title": tab.title,
            "waiting": waiting,
            "sites": sites,
            "column": view::column_value(frame, Some(&column)),
        }),
    ))
}

pub(super) const IMAGE_PATH: &str = "/tab-preview-image/";

fn image_request(request: &Request<Vec<u8>>) -> Option<RestImage> {
    if request.method() != Method::GET || request.uri().host() != Some("localhost") {
        return None;
    }
    let mut path = request.uri().path().strip_prefix(IMAGE_PATH)?.split('/');
    let tree = TreeId(path.next()?.parse().ok()?);
    let visit = path.next()?.parse().ok()?;
    let revision = path.next()?.parse().ok()?;
    path.next().is_none().then_some(RestImage {
        key: RestKey { tree, visit },
        revision,
    })
}

pub(super) fn image_response(
    request: &Request<Vec<u8>>,
    pages: Option<&Pages>,
) -> Response<Cow<'static, [u8]>> {
    let bytes = image_request(request).and_then(|image| pages?.rest_picture_bytes(image));
    let response = Response::builder().header(header::CACHE_CONTROL, "no-store");
    match bytes {
        Some(bytes) => response
            .header(header::CONTENT_TYPE, "image/jpeg")
            .body(Cow::Owned(bytes)),
        None => response.status(404).body(Cow::<[u8]>::Borrowed(&[])),
    }
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picture_route_requires_an_exact_read_and_the_window() {
        let tree = ulid::Ulid::new();
        let visit = ulid::Ulid::new();
        let url = format!("canopy://localhost{IMAGE_PATH}{tree}/{visit}/1");
        let get = Request::get(&url).body(vec![]).unwrap();
        assert_eq!(
            image_request(&get).unwrap().key.visit.to_string(),
            visit.to_string()
        );

        for request in [
            Request::post(&url).body(vec![]).unwrap(),
            Request::get(format!("{url}/extra")).body(vec![]).unwrap(),
            Request::get(url.replace("localhost", "other"))
                .body(vec![])
                .unwrap(),
        ] {
            assert!(image_request(&request).is_none());
        }
        let closed = image_response(&get, None);
        assert_eq!(closed.status(), 404);
        assert_eq!(closed.headers()[header::CACHE_CONTROL], "no-store");
    }
}
