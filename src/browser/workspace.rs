use super::*;
use anyhow::ensure;
use ledger::write_workspace;
use rusqlite::{OptionalExtension, Transaction};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SessionId(VisitId);
impl SessionId {
    pub fn fresh() -> Self {
        Self(VisitId(Ulid::new()))
    }
}
impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for SessionId {
    type Err = ulid::DecodeError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NamedSession {
    pub id: SessionId,
    pub title: String,
    pub trees: Vec<TreeId>,
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NoteVersion {
    pub revision: String,
    pub text: String,
}
type Clock = BTreeMap<String, u64>;

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) enum Record {
    Session {
        id: SessionId,
        title: Option<String>,
    },
    Member {
        life: String,
        session: Option<SessionId>,
    },
    Note(Head),
    Removed {
        note: VisitId,
        writer: VisitId,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Head {
    note: VisitId,
    writer: VisitId,
    owner: VisitId,
    revision: VisitId,
    clock: Clock,
    text: String,
}

impl Record {
    pub(super) fn key(&self) -> String {
        match self {
            Self::Session { id, .. } => format!("s:{id}"),
            Self::Member { life, .. } => format!("m:{life}"),
            Self::Removed { note, writer } => format!("n:{note}:{writer}"),
            Self::Note(h) => format!("n:{}:{}", h.note, h.writer),
        }
    }

    pub(super) fn validate(&self) -> Result<()> {
        match self {
            Self::Session {
                title: Some(title), ..
            } => ensure!(title.len() <= 4096, "Session name too long"),
            Self::Member { life, .. } => {
                ensure!(!life.is_empty() && life.len() <= 256, "Invalid tree life")
            }
            Self::Note(h) => {
                ensure!(
                    h.text.len() <= 128 * 1024,
                    "Notes can contain up to 128 KiB of text"
                );
                ensure!(
                    h.clock.len() <= 512
                        && h.clock.contains_key(&h.writer.to_string())
                        && h.clock.iter().all(|(id, n)| *n > 0
                            && id.parse::<VisitId>().is_ok_and(|v| v.to_string() == *id)),
                    "Invalid note clock"
                );
            }
            _ => {}
        }
        Ok(())
    }
}

fn membership(groups: &[NamedSession]) -> Result<HashMap<TreeId, SessionId>> {
    let mut ids = HashSet::new();
    let mut out = HashMap::new();
    for group in groups {
        ensure!(ids.insert(group.id), "Duplicate session");
        for tree in &group.trees {
            ensure!(
                out.insert(*tree, group.id).is_none(),
                "Tree appears in multiple sessions"
            );
        }
    }
    Ok(out)
}

fn update_groups(
    tx: &Transaction<'_>,
    before: &[NamedSession],
    after: &[NamedSession],
    importing: bool,
) -> Result<()> {
    let old = membership(before)?;
    let new = membership(after)?;
    for group in after {
        if !before
            .iter()
            .any(|g| g.id == group.id && g.title == group.title)
        {
            write_workspace(
                tx,
                Record::Session {
                    id: group.id,
                    title: Some(group.title.clone()),
                },
            )?;
        }
    }
    for group in before {
        if !after.iter().any(|g| g.id == group.id) {
            write_workspace(
                tx,
                Record::Session {
                    id: group.id,
                    title: None,
                },
            )?;
        }
    }
    let mut query = tx.prepare_cached("SELECT life FROM tree_state WHERE root_id=?1")?;
    for &tree in old
        .keys()
        .chain(new.keys().filter(|t| !old.contains_key(t)))
    {
        if old.get(&tree) == new.get(&tree) {
            continue;
        }
        let Some(life) = query
            .query_row([tree.root().to_string()], |r| r.get::<_, String>(0))
            .optional()?
        else {
            if importing || !new.contains_key(&tree) {
                continue;
            }
            bail!("The tree no longer exists.")
        };
        if importing
            && tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sync_ledger WHERE entity='w:m:'||?1)",
                [&life],
                |r| r.get::<_, bool>(0),
            )?
        {
            continue;
        }
        write_workspace(
            tx,
            Record::Member {
                life,
                session: new.get(&tree).copied(),
            },
        )?;
    }
    Ok(())
}

impl Browser {
    pub fn named_sessions(&self) -> Result<Vec<NamedSession>> {
        let mut stmt = self.connection.prepare_cached(
            "SELECT substr(s.entity,5), json_extract(s.value,'$.Session.title'), t.root_id
             FROM sync_ledger m JOIN tree_state t ON t.life=substr(m.entity,5)
             JOIN sync_ledger s ON s.entity='w:s:'||json_extract(m.value,'$.Member.session')
             WHERE m.entity >= 'w:m:' AND m.entity < 'w:m;' AND json_extract(s.value,'$.Session.title') IS NOT NULL
             ORDER BY s.entity,t.root_id")?;
        let mut rows = stmt.query([])?;
        let mut groups = Vec::<NamedSession>::new();
        while let Some(row) = rows.next()? {
            let id = row.get::<_, String>(0)?.parse()?;
            if groups.last().is_none_or(|g| g.id != id) {
                groups.push(NamedSession {
                    id,
                    title: row.get(1)?,
                    trees: vec![],
                });
            }
            groups
                .last_mut()
                .unwrap()
                .trees
                .push(row.get::<_, String>(2)?.parse()?);
        }
        Ok(groups)
    }

    pub fn update_sessions(
        &mut self,
        before: &[NamedSession],
        after: &[NamedSession],
    ) -> Result<()> {
        let tx = self.connection.transaction()?;
        update_groups(&tx, before, after, false)?;
        tx.commit()?;
        Ok(())
    }

    pub fn import_sessions(&mut self, legacy: &[NamedSession]) -> Result<()> {
        let tx = self.connection.transaction()?;
        if tx.execute("INSERT OR IGNORE INTO workspace_local VALUES(1)", [])? == 1 {
            update_groups(&tx, &[], legacy, true)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn create_note(&mut self, at: NavigationTarget, text: &str) -> Result<VisitId> {
        let tx = self.connection.transaction()?;
        let note = VisitId(Ulid::new());
        let id =
            content::insert_content(&tx, at, &format!("canopy:note/{note}"), &note_title(text))?;
        write_head(&tx, note, &[], &[], text)?;
        tx.commit()?;
        Ok(id)
    }

    pub fn note_versions(&self, id: VisitId) -> Result<Vec<NoteVersion>> {
        let note = note_key(&self.connection, id)?;
        let heads = read_heads(&self.connection, note)?;
        let mut versions = Vec::new();
        for head in &heads {
            if !heads
                .iter()
                .any(|h| h.revision != head.revision && h.includes(head))
            {
                versions.push(head.version());
            }
        }
        ensure!(!versions.is_empty(), "Waiting for the note to sync.");
        Ok(versions)
    }

    pub fn save_note(&mut self, id: VisitId, base: &str, text: &str) -> Result<NoteVersion> {
        self.edit_note(id, &[base], text, false)
    }

    pub fn resolve_note(
        &mut self,
        id: VisitId,
        reviewed: &[String],
        text: &str,
    ) -> Result<NoteVersion> {
        let revisions = reviewed.iter().map(String::as_str).collect::<Vec<_>>();
        self.edit_note(id, &revisions, text, true)
    }

    fn edit_note(
        &mut self,
        id: VisitId,
        reviewed: &[&str],
        text: &str,
        resolving: bool,
    ) -> Result<NoteVersion> {
        let tx = self.connection.transaction()?;
        let note = note_key(&tx, id)?;
        let heads = read_heads(&tx, note)?;
        let bases = heads
            .iter()
            .filter(|h| reviewed.contains(&h.revision.to_string().as_str()))
            .collect::<Vec<_>>();
        if resolving {
            ensure!(
                bases.len() >= 2 && bases.len() == reviewed.len(),
                "The note changed. Review the latest versions."
            );
        } else if let Some(h) = bases.first().filter(|h| h.text == text) {
            return Ok(h.version());
        }
        let version = write_head(&tx, note, &heads, &bases, text)?;
        for h in bases {
            tx.execute(
                "INSERT INTO note_history(note,text) VALUES(?1,?2)",
                params![note.to_string(), h.text],
            )?;
        }
        tx.execute("DELETE FROM note_history WHERE note=?1 AND id NOT IN (SELECT id FROM note_history WHERE note=?1 ORDER BY id DESC LIMIT 10)",[note.to_string()])?;
        let title = note_title(text);
        tx.execute(
            "UPDATE visits SET title=?2 WHERE id=?1 AND title<>?2",
            params![id.to_string(), title],
        )?;
        tx.commit()?;
        Ok(version)
    }

    pub fn note_history(&self, id: VisitId) -> Result<Vec<String>> {
        let key = note_key(&self.connection, id)?;
        let mut stmt = self
            .connection
            .prepare("SELECT text FROM note_history WHERE note=?1 ORDER BY id DESC")?;
        let history = stmt
            .query_map([key.to_string()], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(history)
    }
}

/// A note is called after its first written line, without the box of a task.
fn note_title(text: &str) -> String {
    text.lines()
        .map(|line| {
            let line = line.trim();
            ["- [ ]", "- [x]", "- [X]"]
                .iter()
                .find_map(|mark| line.strip_prefix(mark))
                .map_or(line, str::trim)
        })
        .find(|line| !line.is_empty())
        .unwrap_or("New note")
        .chars()
        .take(100)
        .collect()
}

fn note_key(conn: &Connection, id: VisitId) -> Result<VisitId> {
    let address: String = conn.query_row(
        "SELECT url FROM visits WHERE id=?1",
        [id.to_string()],
        |r| r.get(0),
    )?;
    Ok(address
        .strip_prefix("canopy:note/")
        .context("Not a note")?
        .parse()?)
}

impl Head {
    fn version(&self) -> NoteVersion {
        NoteVersion {
            revision: self.revision.to_string(),
            text: self.text.clone(),
        }
    }

    fn includes(&self, other: &Self) -> bool {
        other
            .clock
            .iter()
            .all(|(k, n)| self.clock.get(k).is_some_and(|v| v >= n))
    }
}

fn read_heads(conn: &Connection, note: VisitId) -> Result<Vec<Head>> {
    let mut stmt=conn.prepare_cached("SELECT value FROM sync_ledger WHERE entity>=?1 AND entity<?2 ORDER BY stamp_ms DESC,stamp_n DESC,stamp_dev DESC,entity")?;
    let mut rows = stmt.query(params![format!("w:n:{note}:"), format!("w:n:{note};")])?;
    let mut heads = vec![];
    while let Some(row) = rows.next()? {
        if let Record::Note(head) = serde_json::from_str(&row.get::<_, String>(0)?)? {
            heads.push(head);
        }
    }
    Ok(heads)
}

fn writer_for_edit(owner: VisitId, heads: &[Head], bases: &[&Head]) -> VisitId {
    if let Some(branch) = bases.iter().find(|h| h.owner == owner) {
        return branch.writer;
    }
    let has_unseen_edits = heads
        .iter()
        .any(|h| h.writer == owner && !bases.iter().any(|base| base.includes(h)));
    if has_unseen_edits {
        VisitId(Ulid::new())
    } else {
        owner
    }
}

fn write_head(
    tx: &Transaction<'_>,
    note: VisitId,
    heads: &[Head],
    bases: &[&Head],
    text: &str,
) -> Result<NoteVersion> {
    let mut clock = Clock::new();
    for base in bases {
        for (k, v) in &base.clock {
            let n = clock.entry(k.clone()).or_default();
            *n = (*n).max(*v);
        }
    }
    let owner = VisitId(places::device_id_on(tx)?.0);
    let writer = writer_for_edit(owner, heads, bases);
    let n = clock.entry(writer.to_string()).or_default();
    *n = n.checked_add(1).context("Note clock overflow")?;
    let head = Head {
        note,
        writer,
        owner,
        clock,
        revision: VisitId(Ulid::new()),
        text: text.into(),
    };
    let version = head.version();
    write_workspace(tx, Record::Note(head))?;
    Ok(version)
}

#[derive(Default)]
pub(super) struct RemovedContent {
    notes: Vec<Head>,
    memberships: Vec<(TreeId, SessionId)>,
}

pub(super) fn remove_content(tx: &Transaction<'_>) -> Result<RemovedContent> {
    let mut removed = RemovedContent::default();
    let mut stmt = tx.prepare(
        "SELECT substr(url,13) FROM visits WHERE id IN deleting AND url LIKE 'canopy:note/%'",
    )?;
    for row in stmt.query_map([], |r| r.get::<_, String>(0))? {
        let key = row?;
        let note = key.parse()?;
        for head in read_heads(tx, note)? {
            write_workspace(
                tx,
                Record::Removed {
                    note,
                    writer: head.writer,
                },
            )?;
            removed.notes.push(head);
        }
    }
    let mut stmt=tx.prepare("SELECT t.root_id, m.value FROM tree_state t JOIN sync_ledger m ON m.entity='w:m:'||t.life WHERE t.root_id IN deleting")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if let Record::Member {
            session: Some(session),
            ..
        } = serde_json::from_str(&row.get::<_, String>(1)?)?
        {
            removed
                .memberships
                .push((row.get::<_, String>(0)?.parse()?, session));
        }
    }
    Ok(removed)
}

impl RemovedContent {
    pub(super) fn restore(
        &self,
        tx: &Transaction<'_>,
        copies: &HashMap<VisitId, VisitId>,
    ) -> Result<()> {
        for h in &self.notes {
            write_workspace(tx, Record::Note(h.clone()))?;
        }
        for (old, session) in &self.memberships {
            let life = tx.query_row(
                "SELECT life FROM tree_state WHERE root_id=?1",
                [copies[&old.root()].to_string()],
                |r| r.get(0),
            )?;
            write_workspace(
                tx,
                Record::Member {
                    life,
                    session: Some(*session),
                },
            )?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::note_title;

    #[test]
    fn a_note_is_called_after_its_first_written_line_without_the_box_of_a_task() {
        for (text, title) in [
            ("", "New note"),
            ("\n  \n- [ ] ", "New note"),
            ("Shopping\n- [ ] Milk", "Shopping"),
            ("\n- [ ] Rail pass\n- [ ] Shoes", "Rail pass"),
            ("- [x] Paid", "Paid"),
            ("- [ ] \nLater", "Later"),
            ("- A list", "- A list"),
        ] {
            assert_eq!(note_title(text), title, "{text:?}");
        }
    }
}
