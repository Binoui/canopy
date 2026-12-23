use super::*;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabKind {
    Web,
    Note,
    Image,
}

pub fn tab_kind(url: &Url) -> TabKind {
    if url.scheme() == "canopy" {
        match url.path().split_once('/') {
            Some(("note", _)) => TabKind::Note,
            Some(("image", _)) => TabKind::Image,
            _ => TabKind::Web,
        }
    } else {
        TabKind::Web
    }
}

pub(super) fn stored_address(raw: &str) -> Result<Url> {
    let Some(suffix) = raw.strip_prefix("canopy:") else {
        return web_url(raw);
    };
    match suffix.split_once('/') {
        Some(("note", id)) if id.parse::<VisitId>().is_ok_and(|key| key.to_string() == id) => (),
        Some(("image", id))
            if id.len() == 64
                && id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) => {}
        _ => bail!("Invalid local tab identifier"),
    }
    Ok(Url::parse(raw)?)
}

pub(super) fn insert_content(
    tx: &rusqlite::Transaction<'_>,
    at: NavigationTarget,
    address: &str,
    title: &str,
) -> Result<VisitId> {
    let parent = match at {
        NavigationTarget::Root => None,
        NavigationTarget::ChildOf(id) => {
            tx.query_row(
                "SELECT 1 FROM visits WHERE id=?1 AND opened_at IS NOT NULL",
                [id.to_string()],
                |_| Ok(()),
            )?;
            Some(id)
        }
        NavigationTarget::Branch(tree) => {
            require_open_tree(tx, tree.root())?;
            Some(tree.root())
        }
    };
    let url = stored_address(address)?;
    let id = VisitId(Ulid::new());
    let now = now_ms()?;
    tx.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at,branch_start) VALUES(?1,?2,?3,?4,?5,?5,?6)",
        params![id.to_string(),parent.map(|p|p.to_string()),url.as_str(),title,now,matches!(at,NavigationTarget::Branch(_))])?;
    if parent.is_none() {
        places::append_tab(tx, id, id, now)?;
    }
    Ok(id)
}

impl Browser {
    pub fn select_native(
        &mut self,
        navigation: &mut Navigation,
        id: VisitId,
        visibility: Visibility,
    ) -> Result<()> {
        let visit = self.visit(id)?;
        anyhow::ensure!(tab_kind(&visit.url) != TabKind::Web, "Expected a local tab");
        if visibility == Visibility::Selected {
            let previous = self.current_id()?;
            let step = match navigation.pending {
                Pending::Requested {
                    intent: Intent::Restore { visit, step },
                    ..
                } if visit == id => step,
                _ => Step::Switch,
            };
            let tx = self.connection.transaction()?;
            record_selection(&tx, id, previous, "return", step, now_ms()?)?;
            tx.commit()?;
        }
        navigation.publish(id, visit.url);
        Ok(())
    }
}
