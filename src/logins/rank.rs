use std::collections::HashSet;

use super::{LoginId, Source};
use crate::{address::WebOrigin, browser::ledger::Stamp};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Ord, PartialOrd)]
pub(crate) struct ItemUid(pub [u8; 16]);

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub id: LoginId,
    pub source: Source,
    pub origin: WebOrigin,
    pub username: String,
    pub stamp: Stamp,
    pub last_used: i64,
    pub gone: bool,
}

pub(crate) fn visible(rows: Vec<Row>) -> Vec<Row> {
    let shadowed: HashSet<(WebOrigin, String)> = rows
        .iter()
        .filter(|row| row.source == Source::Saved)
        .map(|row| (row.origin.clone(), row.username.clone()))
        .collect();
    rows.into_iter()
        .filter(|row| {
            !row.gone
                && (row.source == Source::Saved
                    || !shadowed.contains(&(row.origin.clone(), row.username.clone())))
        })
        .collect()
}

pub(crate) fn matches(row: &Row, query: &str) -> bool {
    let mut tokens = query.split_whitespace().peekable();
    if tokens.peek().is_none() {
        return true;
    }
    let origin = row.origin.as_str().to_lowercase();
    let username = row.username.to_lowercase();
    tokens.all(|token| {
        let needle = token.to_lowercase();
        origin.contains(&needle) || username.contains(&needle)
    })
}
