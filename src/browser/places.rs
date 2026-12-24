use super::{forest_on, now_ms, Browser, Landing, TreeId, VisitId};
use crate::forest::ForestProjection;
use anyhow::{bail, Context, Result};
use rusqlite::{params, OptionalExtension, Transaction, TransactionBehavior};

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct DeviceId(pub ulid::Ulid);

impl std::fmt::Display for DeviceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::str::FromStr for DeviceId {
    type Err = ulid::DecodeError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct ShelfKey(pub String);

const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn digit_index(byte: u8) -> usize {
    match byte {
        b'0'..=b'9' => (byte - b'0') as usize,
        b'A'..=b'Z' => 10 + (byte - b'A') as usize,
        b'a'..=b'z' => 36 + (byte - b'a') as usize,
        _ => 0,
    }
}

/// A base-62 key strictly between `a` and `b` (`a < b`, `None` = no upper bound), never ending
/// in `'0'` and never a prefix of `b`, so appending a tag keeps it between `a` and `b`.
pub(crate) fn midpoint(a: &str, b: Option<&str>) -> String {
    let ab = a.as_bytes();
    if let Some(bs) = b {
        let bb = bs.as_bytes();
        let mut n = 0;
        while n < bb.len() && ab.get(n).copied().unwrap_or(b'0') == bb[n] {
            n += 1;
        }
        if n > 0 {
            let rest_a = a.get(n..).unwrap_or("");
            let rest_b = bs.get(n..).filter(|s| !s.is_empty());
            let mut out = String::from(&bs[..n]);
            out.push_str(&midpoint(rest_a, rest_b));
            return out;
        }
    }
    let da = ab.first().copied().map_or(0, digit_index);
    let db = b
        .and_then(|s| s.as_bytes().first().copied())
        .map_or(DIGITS.len(), digit_index);
    if db > da + 1 {
        return String::from(DIGITS[(da + db).div_ceil(2)] as char);
    }
    let mut out = String::from(DIGITS[da] as char);
    out.push_str(&midpoint(a.get(1..).unwrap_or(""), None));
    out
}

fn tag_from_bits(mut bits: u128) -> String {
    let mut out = String::with_capacity(8);
    for _ in 0..7 {
        out.push(DIGITS[(bits % 62) as usize] as char);
        bits /= 62;
    }
    out.push(DIGITS[1 + (bits % 61) as usize] as char);
    out
}

pub(crate) fn is_valid_order_key(key: &str) -> bool {
    !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric()) && !key.ends_with('0')
}

pub(crate) fn order_key(left: Option<&str>, right: Option<&str>) -> String {
    shelf_key(left, right).0
}

pub(crate) fn legacy_order_key(left: Option<&str>, seed: &str) -> String {
    legacy_shelf_key(left, seed).0
}

pub(crate) fn shelf_key(left: Option<&str>, right: Option<&str>) -> ShelfKey {
    let mut key = midpoint(left.unwrap_or(""), right);
    key.push_str(&tag_from_bits(ulid::Ulid::new().random()));
    ShelfKey(key)
}

fn legacy_tag(root_id: &str) -> String {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    for &byte in root_id.as_bytes() {
        h1 ^= u64::from(byte);
        h1 = h1.wrapping_mul(0x0100_0000_01b3);
        h2 = h2.wrapping_mul(0x0100_0000_01b3);
        h2 ^= u64::from(byte);
    }
    tag_from_bits((u128::from(h1) << 64) | u128::from(h2))
}

pub(crate) fn legacy_shelf_key(left: Option<&str>, root_id: &str) -> ShelfKey {
    let mut key = midpoint(left.unwrap_or(""), None);
    key.push_str(&legacy_tag(root_id));
    ShelfKey(key)
}

pub(crate) fn local_place(holder: Option<DeviceId>, library: &str, me: DeviceId) -> &'static str {
    if holder == Some(me) {
        "tab"
    } else if library == "saved" {
        "shelf"
    } else if holder.is_some() {
        "elsewhere"
    } else {
        "history"
    }
}

pub(super) fn device_id_on(conn: &rusqlite::Connection) -> Result<DeviceId> {
    let id: String = conn.query_row(
        "SELECT device_id FROM sync_state WHERE singleton = 1",
        [],
        |r| r.get(0),
    )?;
    Ok(id.parse()?)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Tab {
        pinned: bool,
    },
    Elsewhere {
        device: DeviceId,
    },
    Shelf {
        saved_at: i64,
        open_on: Option<DeviceId>,
    },
    History {
        settled_at: i64,
    },
}
impl Place {
    pub fn is_tab(self) -> bool {
        matches!(self, Self::Tab { .. })
    }
    pub fn pinned(self) -> bool {
        matches!(self, Self::Tab { pinned: true })
    }
    pub fn open_elsewhere(self) -> Option<DeviceId> {
        match self {
            Self::Elsewhere { device } => Some(device),
            Self::Shelf { open_on, .. } => open_on,
            _ => None,
        }
    }
}
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Spot {
    Tab {
        pinned: bool,
        position: u32,
    },
    Elsewhere {
        device: DeviceId,
    },
    Shelf {
        position: u32,
        key: ShelfKey,
        saved_at: i64,
        open_on: Option<DeviceId>,
    },
    History {
        settled_at: i64,
    },
}
impl Spot {
    pub fn place(&self) -> Place {
        match *self {
            Self::Tab { pinned, .. } => Place::Tab { pinned },
            Self::Elsewhere { device } => Place::Elsewhere { device },
            Self::Shelf {
                saved_at, open_on, ..
            } => Place::Shelf { saved_at, open_on },
            Self::History { settled_at } => Place::History { settled_at },
        }
    }
    pub(super) fn from_row(
        place: &str,
        position: Option<i64>,
        pinned: bool,
        holder: Option<&str>,
        shelf_key: Option<String>,
        library_at: i64,
        shelf_rank: u32,
    ) -> Result<Self> {
        Ok(match (place, position, pinned, holder, shelf_key) {
            ("tab", Some(p), pinned, _, _) => Self::Tab {
                pinned,
                position: p.try_into()?,
            },
            ("elsewhere", None, false, Some(dev), _) => Self::Elsewhere {
                device: dev.parse()?,
            },
            ("shelf", Some(_), false, open_on, Some(key)) => Self::Shelf {
                position: shelf_rank,
                key: ShelfKey(key),
                saved_at: library_at,
                open_on: open_on.map(str::parse).transpose()?,
            },
            ("history", None, false, _, _) => Self::History {
                settled_at: library_at,
            },
            _ => bail!("Invalid tree place."),
        })
    }
    #[cfg(all(test, feature = "desktop"))]
    pub(crate) fn order(&self) -> (u8, bool, u32, Option<DeviceId>, std::cmp::Reverse<i64>) {
        match self {
            Self::Tab { pinned, position } => (0, !pinned, *position, None, std::cmp::Reverse(0)),
            Self::Shelf { position, .. } => (1, false, *position, None, std::cmp::Reverse(0)),
            Self::Elsewhere { device } => (2, false, 0, Some(*device), std::cmp::Reverse(0)),
            Self::History { settled_at } => (3, false, 0, None, std::cmp::Reverse(*settled_at)),
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    First,
    Before(TreeId),
    End,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Move {
    /// Implicit, from an arrival. Claims only a tree nobody holds; a tree held elsewhere stays.
    Open,
    /// Explicit Continue here: claims the tree whoever holds it and rests at its newest arrival.
    Continue,
    Tabs(Slot),
    Pin(bool),
    Shelf(Slot),
    History,
}
/// Where a command puts a tree away.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stow {
    History,
    /// First in saved for later, where the tree card's own "save for later" puts it.
    Saved,
}

#[derive(Debug)]
pub struct ClosedTab {
    tree: TreeId,
    slot: super::standing::ReturnedTab,
}

impl ClosedTab {
    pub fn tree(&self) -> TreeId {
        self.tree
    }
}

/// Why the window's foreground holds a page. A command leaves that page's tree where it is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Held {
    /// The window rests on it: it is the page on screen, or the page the New tree tab covers.
    Shown,
    /// A load that has not committed is heading to it, or opening a page under it.
    Loading,
    /// A switch between pages still shows it, or is bringing it to the screen.
    Switching,
    /// It is playing sound the owner can hear, on screen or not.
    Playing,
}

pub(crate) fn pin_after_drop(left: Option<bool>, right: Option<bool>, was: bool) -> bool {
    match (left, right) {
        (_, Some(true)) => true,
        (Some(false), _) => false,
        _ => was,
    }
}
pub(super) const ORDER: &str = "CASE place WHEN 'tab' THEN 0 WHEN 'shelf' THEN 1 WHEN 'elsewhere' THEN 2 ELSE 3 END, \
     pinned DESC, CASE WHEN place = 'tab' THEN position END, shelf_key, holder, library_at DESC, root_id";
impl Browser {
    pub fn tree_step(&self, tree: TreeId, next: bool) -> Result<Option<Move>> {
        let states = self.tree_states()?;
        let Some(state) = states.iter().find(|s| s.root == tree) else {
            return Ok(None);
        };
        let lane = states
            .iter()
            .filter(|s| match (state.place(), s.place()) {
                (Place::Tab { pinned: a }, Place::Tab { pinned: b }) => a == b,
                (Place::Shelf { .. }, Place::Shelf { .. }) => true,
                _ => false,
            })
            .map(|s| s.root)
            .collect::<Vec<_>>();
        let Some(index) = lane.iter().position(|id| *id == tree) else {
            return Ok(None);
        };
        let slot = if next {
            if index + 1 == lane.len() {
                return Ok(None);
            }
            let after = states
                .iter()
                .position(|s| s.root == lane[index + 1])
                .unwrap()
                + 1;
            states
                .get(after)
                .filter(|s| {
                    matches!(
                        (state.place(), s.place()),
                        (Place::Tab { .. }, Place::Tab { .. })
                            | (Place::Shelf { .. }, Place::Shelf { .. })
                    )
                })
                .map_or(Slot::End, |s| Slot::Before(s.root))
        } else {
            if index == 0 {
                return Ok(None);
            }
            Slot::Before(lane[index - 1])
        };
        Ok(Some(if state.place().is_tab() {
            Move::Tabs(slot)
        } else {
            Move::Shelf(slot)
        }))
    }

    pub fn place_tree(&mut self, tree: TreeId, to: Move) -> Result<Landing> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        place_in(&tx, tree, to, now_ms()?)?;
        let landing = match to {
            Move::Shelf(_) | Move::History => land(&tx)?,
            _ => Landing::Unchanged,
        };
        tx.commit()?;
        Ok(landing)
    }

    pub fn close_tab(&mut self, tree: TreeId) -> Result<Option<(ClosedTab, Landing)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let Some(slot) = capture_tab(&tx, tree)? else {
            return Ok(None);
        };
        place_in(&tx, tree, Move::History, now_ms()?)?;
        let landing = land(&tx)?;
        tx.commit()?;
        Ok(Some((ClosedTab { tree, slot }, landing)))
    }

    pub fn undo_close_tab(&mut self, tab: &ClosedTab) -> Result<bool> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let restored = restore_tab(&tx, tab.tree, tab.slot)?;
        tx.commit()?;
        Ok(restored)
    }

    /// Puts `tree` away for a command, in one transaction, and never lands, so the window
    /// stays on the page it shows. That is why it refuses the tree of the page on screen and
    /// of every page in `held`, and a tree open on another device.
    ///
    /// Gives the forest as it was before the move, for the caller to release that tree's
    /// pages. `None` when the tree was already there: nothing is reordered and no time is
    /// written.
    pub fn stow_tree(
        &mut self,
        tree: TreeId,
        to: Stow,
        held: &[(Held, VisitId)],
    ) -> Result<Option<ForestProjection>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let forest = forest_on(&tx)?;
        let id = tree.root();
        let place = forest
            .tree(tree)
            .with_context(|| format!("Canopy has no tree {id}."))?
            .place;
        if matches!(
            (place, to),
            (Place::History { .. }, Stow::History) | (Place::Shelf { .. }, Stow::Saved)
        ) {
            return Ok(None);
        }
        if place.open_elsewhere().is_some() {
            bail!("The tree {id} is open on another device, so it cannot be put away from here.");
        }
        let shown = forest.current().map(|page| (Held::Shown, page));
        let holds = shown
            .iter()
            .chain(held)
            .find(|(_, page)| forest.tree_of(*page) == Some(tree));
        match holds {
            Some((Held::Shown, _)) => bail!(
                "The Canopy window rests on the tree {id} now, and a command never changes \
                 where it rests."
            ),
            Some((Held::Loading, _)) => bail!(
                "Canopy is opening a page of the tree {id} now, and a command never changes \
                 where the screen is heading."
            ),
            Some((Held::Switching, _)) => bail!(
                "Canopy is switching to or from a page of the tree {id}, so try again in a \
                 moment."
            ),
            Some((Held::Playing, _)) => bail!(
                "A page of the tree {id} is playing sound, and a command never stops what \
                 the user is listening to."
            ),
            None => {}
        }
        let to = match to {
            Stow::History => Move::History,
            Stow::Saved => Move::Shelf(Slot::First),
        };
        place_in(&tx, tree, to, now_ms()?)?;
        tx.commit()?;
        Ok(Some(forest))
    }
    pub fn resume_landing(&mut self) -> Result<Landing> {
        let tx = self.connection.transaction()?;
        let landing = land(&tx)?;
        tx.commit()?;
        Ok(landing)
    }
}
pub(super) fn append_tab(tx: &Transaction, root: VisitId, last: VisitId, at: i64) -> Result<()> {
    tx.execute(
        "INSERT OR IGNORE INTO tree_state(root_id,last_visit_id,holder,library,library_at,place,position,pinned)
         VALUES(?1,?2,(SELECT device_id FROM sync_state WHERE singleton=1),'ordinary',?3,'tab',
                (SELECT COALESCE(MAX(position),-1)+1 FROM tree_state WHERE place='tab'),0)",
        params![root.to_string(), last.to_string(), at],
    )?;
    Ok(())
}
pub(super) fn compact_tabs(tx: &Transaction) -> Result<()> {
    tx.execute(
        &format!(
            "WITH ordered AS MATERIALIZED (
                 SELECT root_id, ROW_NUMBER() OVER (ORDER BY {ORDER}) - 1 AS position
                 FROM tree_state WHERE place='tab'
             )
             UPDATE tree_state SET position=ordered.position FROM ordered
             WHERE tree_state.root_id=ordered.root_id AND tree_state.position<>ordered.position"
        ),
        [],
    )?;
    Ok(())
}

pub(super) fn newest_arrival_in(
    tx: &Transaction,
    tree: TreeId,
    device: Option<DeviceId>,
) -> Result<Option<VisitId>> {
    let device = device.map(|d| d.to_string());
    let id: Option<String> = tx
        .query_row(
            "WITH RECURSIVE branch(id) AS (
                 SELECT ?1
                 UNION ALL
                 SELECT v.id FROM visits v JOIN branch b ON v.parent_id=b.id
             )
             SELECT e.visit_id
             FROM branch b
             JOIN visits v ON v.id=b.id
             JOIN visit_events e ON e.visit_id=b.id
             WHERE v.opened_at IS NOT NULL
               AND (?2 IS NULL OR e.device=?2)
             ORDER BY e.at DESC, e.uid DESC
             LIMIT 1",
            params![tree.root().to_string(), device],
            |r| r.get(0),
        )
        .optional()?;
    id.map(|s| Ok(s.parse()?)).transpose()
}

pub(super) fn place_in(tx: &Transaction, tree: TreeId, to: Move, now: i64) -> Result<()> {
    if matches!(to, Move::Tabs(Slot::Before(t)) | Move::Shelf(Slot::Before(t)) if t == tree) {
        return Ok(());
    }
    let me = device_id_on(tx)?;
    let (from, pin, holder_raw, library, library_at, cur_key): (
        String,
        bool,
        Option<String>,
        String,
        i64,
        Option<String>,
    ) = tx
        .query_row(
            "SELECT place,pinned,holder,library,library_at,shelf_key FROM tree_state WHERE root_id=?1",
            [tree.root().to_string()],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                ))
            },
        )
        .optional()?
        .context("This tree no longer exists.")?;
    let holder: Option<DeviceId> = holder_raw.as_deref().map(str::parse).transpose()?;
    match to {
        Move::Open => {
            if holder.is_some() {
                return Ok(());
            }
            tx.execute(
                "UPDATE tree_state
                 SET holder=?2, place='tab',
                     position=(SELECT COALESCE(MAX(position),-1)+1 FROM tree_state WHERE place='tab'),
                     pinned=0
                 WHERE root_id=?1",
                params![tree.root().to_string(), me.to_string()],
            )?;
            compact_tabs(tx)?;
            Ok(())
        }
        Move::Continue => {
            if holder != Some(me) {
                tx.execute(
                    "UPDATE tree_state
                     SET holder=?2, place='tab',
                         position=(SELECT COALESCE(MAX(position),-1)+1 FROM tree_state WHERE place='tab'),
                         pinned=0
                     WHERE root_id=?1",
                    params![tree.root().to_string(), me.to_string()],
                )?;
                compact_tabs(tx)?;
            }
            if let Some(rest) = newest_arrival_in(tx, tree, None)? {
                tx.execute(
                    "UPDATE tree_state SET last_visit_id=?2 WHERE root_id=?1",
                    params![tree.root().to_string(), rest.to_string()],
                )?;
            }
            Ok(())
        }
        Move::History => {
            if library == "settled" && holder != Some(me) {
                return Ok(());
            }
            let new_holder = if holder == Some(me) { None } else { holder };
            let new_place = local_place(new_holder, "settled", me);
            tx.execute(
                "UPDATE tree_state
                 SET holder=?2, library='settled', library_at=?3, shelf_key=NULL,
                     place=?4, position=NULL, pinned=0
                 WHERE root_id=?1",
                params![
                    tree.root().to_string(),
                    new_holder.map(|d| d.to_string()),
                    now,
                    new_place,
                ],
            )?;
            Ok(())
        }
        Move::Shelf(slot) => {
            let new_holder = if holder == Some(me) { None } else { holder };
            let mut stmt = tx.prepare(
                "SELECT root_id, shelf_key FROM tree_state
                 WHERE library='saved' AND root_id<>?1
                 ORDER BY shelf_key, root_id",
            )?;
            let saved = stmt
                .query_map([tree.root().to_string()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let i = match slot {
                Slot::First => 0,
                Slot::End => saved.len(),
                Slot::Before(t) => saved
                    .iter()
                    .position(|(id, _)| *id == t.root().to_string())
                    .unwrap_or(saved.len()),
            };
            let left = i.checked_sub(1).map(|j| saved[j].1.as_str());
            let right = saved.get(i).map(|(_, k)| k.as_str());
            if library == "saved" && new_holder == holder {
                if let Some(cur) = cur_key.as_deref() {
                    if left.is_none_or(|l| l < cur) && right.is_none_or(|r| cur < r) {
                        return Ok(());
                    }
                }
            }
            let key = shelf_key(left, right);
            let new_at = if from == "shelf" { library_at } else { now };
            let new_place = local_place(new_holder, "saved", me);
            tx.execute(
                "UPDATE tree_state
                 SET holder=?2, library='saved', library_at=?3, shelf_key=?4,
                     place=?5, position=0, pinned=0
                 WHERE root_id=?1",
                params![
                    tree.root().to_string(),
                    new_holder.map(|d| d.to_string()),
                    new_at,
                    key.0,
                    new_place,
                ],
            )?;
            Ok(())
        }
        Move::Pin(p) if holder != Some(me) || pin == p => Ok(()),
        Move::Pin(_) | Move::Tabs(_) => {
            let mut stmt = tx.prepare(&format!(
                "SELECT root_id,pinned FROM tree_state WHERE place='tab' AND root_id<>?1 ORDER BY {ORDER}"
            ))?;
            let mut lane = stmt
                .query_map([tree.root().to_string()], |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let i = match to {
                Move::Pin(_) => lane.partition_point(|(_, p)| *p),
                Move::Tabs(Slot::First) => 0,
                Move::Tabs(Slot::End) => lane.len(),
                Move::Tabs(Slot::Before(t)) => lane
                    .iter()
                    .position(|(id, _)| *id == t.root().to_string())
                    .unwrap_or(lane.len()),
                _ => unreachable!(),
            };
            let pinned = match to {
                Move::Pin(p) => p,
                Move::Tabs(_) => pin_after_drop(
                    i.checked_sub(1).map(|j| lane[j].1),
                    lane.get(i).map(|x| x.1),
                    if from == "tab" { pin } else { false },
                ),
                _ => unreachable!(),
            };
            lane.insert(i, (tree.root().to_string(), pinned));
            tx.execute(
                "UPDATE tree_state SET holder=?2, place='tab', position=0, pinned=?3 WHERE root_id=?1",
                params![tree.root().to_string(), me.to_string(), pinned],
            )?;
            for (pos, (id, pin)) in lane.iter().enumerate() {
                tx.execute(
                    "UPDATE tree_state SET position=?2, pinned=?3 WHERE root_id=?1",
                    params![id, pos as i64, pin],
                )?;
            }
            Ok(())
        }
    }
}

pub(super) fn capture_tab(
    tx: &Transaction,
    tree: TreeId,
) -> Result<Option<super::standing::ReturnedTab>> {
    let mut stmt = tx.prepare(&format!(
        "SELECT root_id, pinned FROM tree_state WHERE place='tab' ORDER BY {ORDER}"
    ))?;
    let lane = stmt
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let target = tree.root().to_string();
    let Some(index) = lane.iter().position(|(id, _)| *id == target) else {
        return Ok(None);
    };
    let pinned = lane[index].1;
    let next_in_group = lane[index + 1..]
        .iter()
        .find(|(_, p)| *p == pinned)
        .map(|(id, _)| id.parse().map(TreeId))
        .transpose()?;
    Ok(Some(super::standing::ReturnedTab {
        pinned,
        next_in_group,
    }))
}

pub(super) fn restore_tab(
    tx: &Transaction,
    tree: TreeId,
    returned: super::standing::ReturnedTab,
) -> Result<bool> {
    let me = device_id_on(tx)?;
    let row: Option<(String, Option<String>)> = tx
        .query_row(
            "SELECT place, holder FROM tree_state WHERE root_id=?1",
            [tree.root().to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((place, holder)) = row else {
        return Ok(false);
    };
    if place != "history" || holder.is_some() {
        return Ok(false);
    }
    let mut stmt = tx.prepare(&format!(
        "SELECT root_id, pinned FROM tree_state WHERE place='tab' AND root_id<>?1 ORDER BY {ORDER}"
    ))?;
    let mut lane = stmt
        .query_map([tree.root().to_string()], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let index = returned
        .next_in_group
        .and_then(|next| {
            let next_id = next.root().to_string();
            lane.iter()
                .position(|(id, pinned)| *id == next_id && *pinned == returned.pinned)
        })
        .unwrap_or_else(|| {
            if returned.pinned {
                lane.partition_point(|(_, pinned)| *pinned)
            } else {
                lane.len()
            }
        });
    lane.insert(index, (tree.root().to_string(), returned.pinned));
    tx.execute(
        "UPDATE tree_state SET holder=?2, place='tab', position=0, pinned=?3 WHERE root_id=?1",
        params![tree.root().to_string(), me.to_string(), returned.pinned],
    )?;
    for (pos, (id, pinned)) in lane.iter().enumerate() {
        tx.execute(
            "UPDATE tree_state SET position=?2, pinned=?3 WHERE root_id=?1",
            params![id, pos as i64, pinned],
        )?;
    }
    Ok(true)
}

pub(super) fn land(tx: &Transaction) -> Result<Landing> {
    // A window already resting in a settled tree, after a landing that failed or has not
    // committed, gets a landing again whichever tree is settled now.
    let stranded: Option<bool> = tx.query_row(
            "WITH RECURSIVE ancestry(id, parent_id) AS (
                SELECT id, parent_id FROM visits WHERE id=(SELECT current_id FROM session WHERE singleton=1)
                UNION
                SELECT v.id, v.parent_id FROM visits v JOIN ancestry a ON v.id=a.parent_id
             ) SELECT t.place <> 'tab' FROM ancestry a JOIN tree_state t ON t.root_id=a.id
               WHERE a.parent_id IS NULL",
            [], |row| row.get(0),
        ).optional()?;
    if stranded != Some(true) {
        return Ok(Landing::Unchanged);
    }
    let next: Option<String> = tx.query_row(
            "SELECT t.last_visit_id FROM tree_state t JOIN visits r ON r.id=t.root_id
             WHERE t.place = 'tab'
             ORDER BY (SELECT MAX(e.id) FROM visit_events e WHERE e.visit_id=t.last_visit_id AND e.device IS NULL) IS NULL,
                      (SELECT MAX(e.id) FROM visit_events e WHERE e.visit_id=t.last_visit_id AND e.device IS NULL) DESC,
                      r.created_at DESC, r.rowid DESC LIMIT 1",
            [], |row| row.get(0),
        ).optional()?;
    if let Some(next) = next {
        let visit = next.parse()?;
        Ok(Landing::Restore(visit))
    } else {
        tx.execute("UPDATE session SET current_id=NULL WHERE singleton=1", [])?;
        Ok(Landing::Start)
    }
}

pub(super) fn create_tree_state_triggers(transaction: &Transaction) -> Result<()> {
    for action in ["INSERT", "UPDATE"] {
        transaction.execute_batch(&format!(
                    "CREATE TRIGGER tree_state_validate_{action} BEFORE {action} ON tree_state
                     BEGIN
                        SELECT RAISE(ABORT, 'Invalid tree target') WHERE NOT EXISTS (
                            WITH RECURSIVE ancestry(id, parent_id, opened_at) AS (
                                SELECT id, parent_id, opened_at FROM visits WHERE id=NEW.last_visit_id
                                UNION
                                SELECT v.id, v.parent_id, v.opened_at FROM visits v
                                    JOIN ancestry a ON v.id=a.parent_id
                            )
                            SELECT 1 FROM ancestry WHERE id=NEW.root_id AND parent_id IS NULL
                                AND (SELECT opened_at FROM visits WHERE id=NEW.last_visit_id) IS NOT NULL
                        );
                     END;"
                ))?;
    }

    Ok(())
}
pub(super) const MIGRATE_16: &str = "
        CREATE TABLE tree_state_next (
            root_id TEXT PRIMARY KEY NOT NULL REFERENCES visits(id),
            last_visit_id TEXT NOT NULL REFERENCES visits(id),
            name TEXT,
            place TEXT NOT NULL CHECK(place IN ('tab', 'shelf', 'history')),
            position INTEGER CHECK(position >= 0),
            pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0, 1)),
            placed_at INTEGER NOT NULL,
            CHECK((place = 'history') = (position IS NULL)),
            CHECK(pinned = 0 OR place = 'tab')
        );
        WITH old AS (
            SELECT t.root_id, t.last_visit_id, t.name, t.settled_at, t.pin_order, t.tab_order,
                   r.created_at, r.rowid AS root_rowid,
                   CASE WHEN t.settled_at IS NULL THEN 'tab'
                        WHEN t.pin_order IS NOT NULL THEN 'shelf'
                        ELSE 'history' END AS place
            FROM tree_state t JOIN visits r ON r.id = t.root_id
        )
        INSERT INTO tree_state_next(root_id, last_visit_id, name, place, position, pinned, placed_at)
        SELECT root_id, last_visit_id, name, place,
               CASE place
                   WHEN 'tab' THEN row_number() OVER (PARTITION BY place
                       ORDER BY pin_order IS NULL, tab_order) - 1
                   WHEN 'shelf' THEN row_number() OVER (PARTITION BY place ORDER BY pin_order DESC) - 1
               END,
               place = 'tab' AND pin_order IS NOT NULL,
               COALESCE(settled_at, created_at)
        FROM old;
        DROP TABLE tree_state;
        ALTER TABLE tree_state_next RENAME TO tree_state;
    ";

pub(super) fn migrate_16(tx: &Transaction) -> Result<()> {
    tx.execute_batch(MIGRATE_16)?;
    create_tree_state_triggers(tx)?;
    anyhow::ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Foreign key violation during forest upgrade."
    );
    tx.execute_batch("PRAGMA user_version = 16;")?;
    Ok(())
}

pub(super) fn migrate_19(tx: &Transaction) -> Result<()> {
    let provisional = DeviceId(ulid::Ulid::new()).to_string();
    tx.execute_batch(
        "CREATE TABLE sync_state (
             singleton    INTEGER PRIMARY KEY CHECK (singleton = 1),
             device_id    TEXT NOT NULL,
             enrolled     INTEGER NOT NULL DEFAULT 0 CHECK (enrolled IN (0, 1)),
             applying     INTEGER NOT NULL DEFAULT 0 CHECK (applying IN (0, 1)),
             hlc_ms       INTEGER NOT NULL DEFAULT 0,
             hlc_n        INTEGER NOT NULL DEFAULT 0,
             bound_to     TEXT,
             installation TEXT,
             disconnect   TEXT CHECK (disconnect IN ('signed_out', 'removed', 'sign_out_pending')),
             next_seq     INTEGER NOT NULL DEFAULT 1,
             acked_seq    INTEGER NOT NULL DEFAULT 0,
             CHECK (enrolled = 0 OR bound_to IS NOT NULL)
         );",
    )?;
    tx.execute_batch(super::ledger::SCHEMA_19_TABLES)?;
    tx.execute_batch(
        "CREATE TABLE tree_state_next (
             root_id       TEXT PRIMARY KEY NOT NULL REFERENCES visits(id),
             life          TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
             last_visit_id TEXT NOT NULL REFERENCES visits(id),
             name          TEXT,
             holder        TEXT,
             library       TEXT NOT NULL CHECK (library IN ('ordinary', 'saved', 'settled')),
             library_at    INTEGER NOT NULL,
             shelf_key     TEXT,
             place         TEXT NOT NULL CHECK (place IN ('tab', 'elsewhere', 'shelf', 'history')),
             position      INTEGER CHECK (position >= 0),
             pinned        INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
             CHECK ((library = 'saved') = (shelf_key IS NOT NULL)),
             CHECK ((place IN ('tab', 'shelf')) = (position IS NOT NULL)),
             CHECK (pinned = 0 OR place = 'tab')
         );",
    )?;
    tx.execute(
        "INSERT INTO sync_state(singleton, device_id) VALUES (1, ?1)",
        [&provisional],
    )?;
    let rows = {
        let mut stmt = tx.prepare(
            "SELECT root_id, last_visit_id, name, place, position, pinned, placed_at
             FROM tree_state
             ORDER BY CASE place WHEN 'tab' THEN 0 WHEN 'shelf' THEN 1 ELSE 2 END,
                      pinned DESC, position, placed_at DESC, root_id",
        )?;
        let out = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, bool>(5)?,
                    r.get::<_, i64>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    let mut prev_shelf_key: Option<String> = None;
    let mut shelf_rank: i64 = 0;
    for (root_id, last_visit_id, name, place, position, pinned, placed_at) in rows {
        let (holder, library, key, pos, pin) = match place.as_str() {
            "tab" => (
                Some(provisional.as_str()),
                "ordinary",
                None,
                position,
                pinned,
            ),
            "shelf" => {
                let k = legacy_shelf_key(prev_shelf_key.as_deref(), &root_id);
                prev_shelf_key = Some(k.0.clone());
                let rank = shelf_rank;
                shelf_rank += 1;
                (None, "saved", Some(k.0), Some(rank), false)
            }
            "history" => (None, "settled", None, None, false),
            _ => bail!("Invalid legacy tree place during schema 19 migration."),
        };
        tx.execute(
            "INSERT INTO tree_state_next(root_id, life, last_visit_id, name, holder, library, library_at, shelf_key, place, position, pinned)
             VALUES (?1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                root_id,
                last_visit_id,
                name,
                holder,
                library,
                placed_at,
                key,
                place,
                pos,
                pin,
            ],
        )?;
    }
    tx.execute_batch(
        "DROP TABLE tree_state;
         ALTER TABLE tree_state_next RENAME TO tree_state;",
    )?;
    create_tree_state_triggers(tx)?;
    tx.execute_batch(
        "CREATE TABLE visit_events_next (
             id            INTEGER PRIMARY KEY AUTOINCREMENT,
             uid           TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
             device        TEXT,
             visit_id      TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
             from_visit_id TEXT REFERENCES visits(id) ON DELETE SET NULL,
             kind          TEXT NOT NULL CHECK (kind IN ('new', 'return', 'reload')),
             at            INTEGER NOT NULL
         );
         INSERT INTO visit_events_next(id, uid, visit_id, from_visit_id, kind, at)
             SELECT id, 'legacy:' || id || ':' || visit_id || ':' || kind || ':' || at,
                    visit_id, from_visit_id, kind, at
             FROM visit_events;
         DROP TABLE visit_events;
         ALTER TABLE visit_events_next RENAME TO visit_events;
         CREATE INDEX visit_events_visit ON visit_events(visit_id, at);
         CREATE INDEX visit_events_at    ON visit_events(at, uid);
         CREATE INDEX visit_events_mine  ON visit_events(id) WHERE device IS NULL;",
    )?;
    never_reuse_ids(
        tx,
        "captures",
        "id INTEGER PRIMARY KEY AUTOINCREMENT,
         visit_id TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
         document_url TEXT NOT NULL,
         citation_url TEXT,
         title TEXT NOT NULL,
         body TEXT NOT NULL,
         captured_at INTEGER NOT NULL,
         kind TEXT NOT NULL CHECK(kind IN ('page', 'selection')),
         source_page_url TEXT,
         source_citation_url TEXT,
         source_link_text TEXT,
         source_excerpt TEXT",
    )?;
    never_reuse_ids(
        tx,
        "downloads",
        "id INTEGER PRIMARY KEY AUTOINCREMENT,
         visit_id TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
         path TEXT NOT NULL,
         size INTEGER NOT NULL,
         source_url TEXT,
         saved_at INTEGER NOT NULL",
    )?;
    super::ledger::seed(tx)?;
    super::ledger::install_triggers_for_version(tx, 19)?;
    anyhow::ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Foreign key violation during forest upgrade."
    );
    tx.execute_batch("PRAGMA user_version = 19;")?;
    Ok(())
}

pub(super) fn migrate_20(tx: &Transaction) -> Result<()> {
    tx.execute("UPDATE sync_state SET applying = 1 WHERE singleton = 1", [])?;
    tx.execute_batch(
        "ALTER TABLE visits ADD COLUMN seat TEXT CHECK (seat IS NULL OR seat IN ('active','pinned'));
         ALTER TABLE visits ADD COLUMN seat_at INTEGER;",
    )?;
    let opaque_seats: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT substr(entity, 3), value FROM sync_ledger
             WHERE entity >= 'p:' AND entity < 'p;' AND field = 'seat'",
        )?;
        let out = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    {
        let mut apply_seat =
            tx.prepare("UPDATE visits SET seat = ?2, seat_at = ?3 WHERE id = ?1")?;
        for (visit_id, raw) in opaque_seats {
            if let (_, super::ledger::Value::Seat(Some(mark))) =
                super::ledger::Value::decode("seat", &raw)?
            {
                apply_seat.execute(params![visit_id, mark.seat.as_str(), mark.since])?;
            }
        }
    }
    tx.execute_batch(
        "UPDATE visits
         SET seat = 'active',
             seat_at = COALESCE(later_at, opened_at)
         WHERE opened_at IS NOT NULL
           AND branch_settled_at IS NULL
           AND (
               later_at IS NOT NULL
               OR id = (SELECT current_id FROM session WHERE singleton = 1)
               OR id IN (SELECT last_visit_id FROM tree_state WHERE place = 'tab')
           )
           AND NOT EXISTS (
               SELECT 1 FROM sync_ledger l
               WHERE l.entity = 'p:' || visits.id AND l.field = 'seat'
           );
         INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
         SELECT 'p:' || v.id, 'seat', json_array(v.seat, v.seat_at), 0, 0, s.device_id, 0, 0, 1
         FROM visits v, sync_state s
         WHERE s.singleton = 1
           AND v.seat IS NOT NULL
           AND v.seat_at IS NOT NULL
         ON CONFLICT(entity, field) DO NOTHING;",
    )?;
    super::ledger::reinstall_triggers_for_version(tx, 20)?;
    tx.execute("UPDATE sync_state SET applying = 0 WHERE singleton = 1", [])?;
    anyhow::ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Foreign key violation during forest upgrade."
    );
    tx.execute_batch("PRAGMA user_version = 20;")?;
    Ok(())
}

pub(super) fn migrate_21(tx: &Transaction) -> Result<()> {
    tx.execute("UPDATE sync_state SET applying = 1 WHERE singleton = 1", [])?;
    tx.execute_batch("ALTER TABLE bookmarks ADD COLUMN order_key TEXT NOT NULL DEFAULT '';")?;

    let ledger_keys: Vec<(String, String)> = {
        let mut stmt = tx.prepare(
            "SELECT substr(entity, 3), value FROM sync_ledger
             WHERE entity >= 'b:' AND entity < 'b;' AND field = 'bookmark'",
        )?;
        let out = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        out
    };
    {
        let mut apply_key = tx.prepare("UPDATE bookmarks SET order_key = ?2 WHERE url = ?1")?;
        for (url, raw) in ledger_keys {
            if let (_, super::ledger::Value::Bookmark(Some(bm))) =
                super::ledger::Value::decode("bookmark", &raw)?
            {
                if !bm.key.is_empty() {
                    apply_key.execute(params![url, bm.key])?;
                }
            }
        }
    }

    let enrolled: bool = tx.query_row(
        "SELECT enrolled FROM sync_state WHERE singleton = 1",
        [],
        |r| r.get(0),
    )?;
    if !enrolled {
        let bookmarks: Vec<(i64, String, Option<String>, String)> = {
            let mut stmt = tx.prepare(
                "SELECT id, url, folder, order_key FROM bookmarks
                 ORDER BY folder IS NOT NULL, folder, position, id",
            )?;
            let out = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out
        };
        let mut current_folder: Option<Option<String>> = None;
        let mut prev_key: Option<String> = None;
        let mut set_key = tx.prepare("UPDATE bookmarks SET order_key = ?2 WHERE id = ?1")?;
        let mut sync_row = tx.prepare(
            "UPDATE sync_ledger
             SET value = json_object('added_at', (SELECT added_at FROM bookmarks WHERE id = ?1),
                                     'folder', (SELECT folder FROM bookmarks WHERE id = ?1),
                                     'key', ?2,
                                     'title', (SELECT title FROM bookmarks WHERE id = ?1))
             WHERE entity = 'b:' || ?3 AND field = 'bookmark'",
        )?;
        for (id, url, folder, existing) in bookmarks {
            if current_folder.as_ref() != Some(&folder) {
                current_folder = Some(folder);
                prev_key = None;
            }
            let key = if is_valid_order_key(&existing)
                && prev_key.as_deref().is_none_or(|p| p < existing.as_str())
            {
                existing
            } else {
                let minted = legacy_order_key(prev_key.as_deref(), &url);
                set_key.execute(params![id, &minted])?;
                sync_row.execute(params![id, &minted, &url])?;
                minted
            };
            prev_key = Some(key);
        }
    }

    tx.execute_batch(
        "CREATE TABLE captures_next (
             id                  INTEGER PRIMARY KEY AUTOINCREMENT,
             uid                 TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
             visit_id            TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
             document_url        TEXT NOT NULL,
             citation_url        TEXT,
             title               TEXT NOT NULL,
             body                TEXT NOT NULL,
             captured_at         INTEGER NOT NULL,
             kind                TEXT NOT NULL CHECK(kind IN ('page', 'selection')),
             source_page_url     TEXT,
             source_citation_url TEXT,
             source_link_text    TEXT,
             source_excerpt      TEXT
         );
         INSERT INTO captures_next(
             id, uid, visit_id, document_url, citation_url, title, body, captured_at, kind,
             source_page_url, source_citation_url, source_link_text, source_excerpt
         )
         SELECT id, 'legacy:' || id || ':' || visit_id || ':' || kind || ':' || captured_at,
                visit_id, document_url, citation_url, title, body, captured_at, kind,
                source_page_url, source_citation_url, source_link_text, source_excerpt
         FROM captures;
         DROP TABLE captures;
         ALTER TABLE captures_next RENAME TO captures;
         CREATE INDEX captures_visit ON captures(visit_id, id DESC);
         CREATE TRIGGER captures_insert AFTER INSERT ON captures BEGIN
             INSERT INTO captures_fts(rowid, title, body, document_url, citation_url,
                 source_page_url, source_link_text, source_excerpt)
             VALUES(new.id, new.title, new.body, new.document_url, new.citation_url,
                 new.source_page_url, new.source_link_text, new.source_excerpt);
         END;
         CREATE TRIGGER captures_delete AFTER DELETE ON captures BEGIN
             INSERT INTO captures_fts(captures_fts, rowid, title, body, document_url,
                 citation_url, source_page_url, source_link_text, source_excerpt)
             VALUES('delete', old.id, old.title, old.body, old.document_url,
                 old.citation_url, old.source_page_url, old.source_link_text, old.source_excerpt);
         END;",
    )?;
    super::ledger::seed_captures(tx)?;
    super::ledger::reinstall_triggers_for_version(tx, 21)?;
    tx.execute("UPDATE sync_state SET applying = 0 WHERE singleton = 1", [])?;
    anyhow::ensure!(
        !tx.prepare("PRAGMA foreign_key_check")?.exists([])?,
        "Foreign key violation during forest upgrade."
    );
    tx.execute_batch("PRAGMA user_version = 21;")?;
    Ok(())
}

/// Rebuilds `table` with `columns`, an `AUTOINCREMENT` key among them, keeping its rows, ids,
/// indexes and triggers. An id handed out once is then never handed out again, so a row that
/// waits outside the table with its page comes back under its own id.
fn never_reuse_ids(tx: &Transaction, table: &str, columns: &str) -> Result<()> {
    let dependents: Vec<String> = tx
        .prepare(
            "SELECT sql FROM sqlite_schema
             WHERE tbl_name = ?1 AND type IN ('index', 'trigger') AND sql IS NOT NULL",
        )?
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let names: String = tx.query_row(
        "SELECT group_concat('\"' || name || '\"', ', ') FROM pragma_table_info(?1)",
        [table],
        |r| r.get(0),
    )?;
    tx.execute_batch(&format!(
        "CREATE TABLE {table}_next ({columns});
         INSERT INTO {table}_next({names}) SELECT {names} FROM {table};
         DROP TABLE {table};
         ALTER TABLE {table}_next RENAME TO {table};"
    ))?;
    for sql in dependents {
        tx.execute_batch(&sql)?;
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct DeleteId(ulid::Ulid);
impl std::fmt::Display for DeleteId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::str::FromStr for DeleteId {
    type Err = ulid::DecodeError;
    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        s.parse().map(Self)
    }
}

pub struct Deleted {
    id: DeleteId,
    /// Trees deleted whole.
    trees: Vec<TreeId>,
    /// Each deleted page with no deleted parent, and the parent it hung from.
    heads: Vec<(VisitId, Option<VisitId>)>,
    visits: std::collections::HashSet<VisitId>,
    tables: Vec<Rows>,
    content: Box<super::workspace::RemovedContent>,
    /// Surviving arrivals whose `from` the delete nulled, by uid, with the page they came from.
    nulled: Vec<(String, String)>,
    declined: Vec<String>,
    /// Trees whose last page was deleted: (that page, the page they resume at now).
    retargeted: Vec<(VisitId, VisitId)>,
}
impl Deleted {
    pub fn id(&self) -> DeleteId {
        self.id
    }
    pub fn trees(&self) -> &[TreeId] {
        &self.trees
    }
    pub fn pages(&self) -> usize {
        self.visits.len()
    }
    pub(crate) fn visits(&self) -> impl Iterator<Item = VisitId> + '_ {
        self.visits.iter().copied()
    }
    pub fn holds(&self, id: VisitId) -> bool {
        self.visits.contains(&id)
    }
}
struct Rows {
    table: String,
    columns: Vec<String>,
    values: Vec<Vec<rusqlite::types::Value>>,
}
impl Rows {
    fn read(tx: &Transaction, table: &str, predicate: &str) -> Result<Self> {
        let mut stmt = tx.prepare(&format!(
            "SELECT rowid,* FROM {table} WHERE {predicate} ORDER BY rowid"
        ))?;
        let columns = stmt
            .column_names()
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>();
        let values = stmt
            .query_map([], |r| (0..columns.len()).map(|i| r.get(i)).collect())?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Self {
            table: table.to_owned(),
            columns,
            values,
        })
    }
    fn restore_fresh(
        &self,
        tx: &Transaction,
        id_map: &std::collections::HashMap<String, String>,
        me: DeviceId,
    ) -> Result<()> {
        use rusqlite::types::Value;
        let remap = |val: &Value| -> Value {
            match val {
                Value::Text(s) => Value::Text(id_map.get(s).cloned().unwrap_or_else(|| s.clone())),
                other => other.clone(),
            }
        };
        if self.table == "tree_state" {
            let col = |name: &str| {
                self.columns
                    .iter()
                    .position(|c| c == name)
                    .unwrap_or_else(|| panic!("missing tree_state column {name}"))
            };
            let existing_keys = {
                let mut stmt = tx.prepare(
                    "SELECT shelf_key FROM tree_state WHERE library='saved' ORDER BY shelf_key",
                )?;
                let out = stmt
                    .query_map([], |r| r.get::<_, String>(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?;
                out
            };
            let mut order: Vec<usize> = (0..self.values.len()).collect();
            let key_col = col("shelf_key");
            order.sort_by(|&a, &b| {
                let ka = match &self.values[a][key_col] {
                    Value::Text(s) => Some(s.as_str()),
                    _ => None,
                };
                let kb = match &self.values[b][key_col] {
                    Value::Text(s) => Some(s.as_str()),
                    _ => None,
                };
                ka.cmp(&kb)
            });
            let mut prev_new_key: Option<String> = None;
            for idx in order {
                let row = &self.values[idx];
                let root_id = remap(&row[col("root_id")]);
                let last_visit_id = remap(&row[col("last_visit_id")]);
                let name = row[col("name")].clone();
                let library = match &row[col("library")] {
                    Value::Text(s) => s.as_str(),
                    _ => bail!("Invalid library in deleted tree_state."),
                };
                let library_at = row[col("library_at")].clone();
                let old_place = match &row[col("place")] {
                    Value::Text(s) => s.as_str(),
                    _ => bail!("Invalid place in deleted tree_state."),
                };
                let new_holder = (old_place == "tab").then_some(me);
                let new_place = local_place(new_holder, library, me);
                let new_key = if library == "saved" {
                    let old_key = match &row[key_col] {
                        Value::Text(s) => s.as_str(),
                        _ => "",
                    };
                    let left_existing = existing_keys
                        .iter()
                        .rev()
                        .find(|k| k.as_str() < old_key)
                        .map(String::as_str);
                    let right = existing_keys
                        .iter()
                        .find(|k| k.as_str() > old_key)
                        .map(String::as_str);
                    let left = match (left_existing, prev_new_key.as_deref()) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (Some(a), None) => Some(a),
                        (None, Some(b)) => Some(b),
                        (None, None) => None,
                    };
                    let minted = shelf_key(left, right).0;
                    prev_new_key = Some(minted.clone());
                    Value::Text(minted)
                } else {
                    Value::Null
                };
                let (position, pinned) = match new_place {
                    "tab" => (row[col("position")].clone(), row[col("pinned")].clone()),
                    "shelf" => (Value::Integer(0), Value::Integer(0)),
                    _ => (Value::Null, Value::Integer(0)),
                };
                tx.execute(
                    "INSERT INTO tree_state(root_id,last_visit_id,name,holder,library,library_at,shelf_key,place,position,pinned)
                     VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",
                    params![
                        root_id,
                        last_visit_id,
                        name,
                        new_holder.map(|d| d.to_string()),
                        library,
                        library_at,
                        new_key,
                        new_place,
                        position,
                        pinned,
                    ],
                )?;
                if !matches!(row[col("note")], Value::Null) {
                    tx.execute(
                        "UPDATE tree_state SET note=?1 WHERE root_id=?2",
                        params![row[col("note")], root_id],
                    )?;
                }
            }
            return Ok(());
        }
        // visit_events keep their ids, which no other row can hold, so local history keeps
        // its order; captures and downloads take fresh ids on the restored copy.
        let columns = self
            .columns
            .iter()
            .enumerate()
            .filter(|(i, c)| {
                if *i == 0 {
                    return false;
                }
                if matches!(self.table.as_str(), "captures" | "downloads") && c.as_str() == "id" {
                    return false;
                }
                if matches!(self.table.as_str(), "visit_events" | "captures") && c.as_str() == "uid"
                {
                    return false;
                }
                true
            })
            .collect::<Vec<_>>();
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({})",
            self.table,
            columns
                .iter()
                .map(|(_, c)| format!("\"{c}\""))
                .collect::<Vec<_>>()
                .join(","),
            vec!["?"; columns.len()].join(",")
        );
        for row in &self.values {
            let mut owned = Vec::with_capacity(columns.len());
            for &(i, col) in &columns {
                let value = match (self.table.as_str(), col.as_str()) {
                    ("visits", "id" | "parent_id")
                    | ("origins" | "captures" | "downloads" | "visit_events", "visit_id") => {
                        remap(&row[i])
                    }
                    ("visit_events", "from_visit_id") => match &row[i] {
                        Value::Text(s) => {
                            if let Some(mapped) = id_map.get(s) {
                                Value::Text(mapped.clone())
                            } else if tx.query_row(
                                "SELECT EXISTS(SELECT 1 FROM visits WHERE id=?1)",
                                [s],
                                |r| r.get::<_, bool>(0),
                            )? {
                                Value::Text(s.clone())
                            } else {
                                Value::Null
                            }
                        }
                        other => other.clone(),
                    },
                    _ => row[i].clone(),
                };
                owned.push(value);
            }
            tx.execute(&sql, rusqlite::params_from_iter(owned.iter()))?;
        }
        Ok(())
    }
}
pub(crate) fn visit_references(tx: &Transaction) -> Result<Vec<(String, String, String)>> {
    let mut stmt=tx.prepare("SELECT m.name,f.\"from\",f.on_delete FROM sqlite_master m,pragma_foreign_key_list(m.name) f WHERE m.type='table' AND f.\"table\"='visits' ORDER BY m.name,f.\"from\"")?;
    let rows = stmt
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(rows)
}
impl Browser {
    /// Deletes settled trees. Trees no longer in History are left alone.
    pub fn delete_trees(
        &mut self,
        trees: &[TreeId],
    ) -> Result<Option<(DeleteId, Deleted, Landing)>> {
        let mut roots = vec![];
        for tree in trees {
            if !roots.contains(&tree.root())
                && self.connection.query_row(
                    "SELECT EXISTS(SELECT 1 FROM tree_state WHERE root_id=?1 AND place='history')",
                    [tree.root().to_string()],
                    |r| r.get::<_, bool>(0),
                )?
            {
                roots.push(tree.root());
            }
        }
        self.delete_heads(&roots, None)
    }
    /// Deletes `head` and every page opened from it, in any place. A root deletes its whole
    /// tree. When the current page is inside an open tree's branch, the window lands on the
    /// nearest ancestor left.
    pub fn delete_branch(&mut self, head: VisitId) -> Result<Option<(DeleteId, Deleted, Landing)>> {
        let forest =
            crate::forest::ForestProjection::from_snapshot(self.snapshot()?, self.tree_states()?)?;
        let Some(visit) = forest.visit(head) else {
            return Ok(None);
        };
        let open = forest
            .tree_of(head)
            .and_then(|t| forest.tree(t))
            .is_some_and(|t| t.place.is_tab());
        let landing = match visit.parent {
            Some(parent)
                if open
                    && forest
                        .current()
                        .is_some_and(|id| forest.path(id).contains(&head)) =>
            {
                Some(Landing::Restore(
                    forest
                        .path(parent)
                        .into_iter()
                        .rev()
                        .find(|id| !forest.is_settled(*id))
                        .context("No unsettled ancestor.")?,
                ))
            }
            _ => None,
        };
        self.delete_heads(&[head], landing)
    }
    fn delete_heads(
        &mut self,
        heads: &[VisitId],
        landing: Option<Landing>,
    ) -> Result<Option<(DeleteId, Deleted, Landing)>> {
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(
            "CREATE TEMP TABLE IF NOT EXISTS deleting(id TEXT PRIMARY KEY); DELETE FROM deleting;",
        )?;
        let mut kept = vec![];
        for head in heads {
            let parent: Option<Option<String>> = tx
                .query_row(
                    "SELECT parent_id FROM visits WHERE id=?1",
                    [head.to_string()],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(parent) = parent else { continue };
            let parent: Option<VisitId> = parent.map(|p| p.parse()).transpose()?;
            kept.push((*head, parent));
            tx.execute("WITH RECURSIVE branch(id) AS (SELECT ?1 UNION ALL SELECT v.id FROM visits v JOIN branch b ON v.parent_id=b.id) INSERT OR IGNORE INTO deleting SELECT id FROM branch",[head.to_string()])?;
        }
        if kept.is_empty() {
            return Ok(None);
        }
        let heads = kept;
        let visits = tx
            .prepare("SELECT id FROM deleting")?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .into_iter()
            .map(|s| s.parse().map_err(anyhow::Error::from))
            .collect::<Result<_>>()?;
        let mut tables = vec![Rows::read(&tx, "visits", "id IN deleting")?];
        for (table, column, action) in visit_references(&tx)? {
            match action.as_str() {
                "CASCADE" => {
                    tables.push(Rows::read(&tx, &table, &format!("{column} IN deleting"))?)
                }
                "SET NULL" if table == "visit_events" && column == "from_visit_id" => {}
                "NO ACTION"
                    if matches!(
                        (table.as_str(), column.as_str()),
                        ("visits", "parent_id")
                            | ("tree_state", "root_id")
                            | ("tree_state", "last_visit_id")
                            | ("session", "current_id")
                    ) => {}
                _ => bail!("Uncovered visit reference {table}.{column}"),
            }
        }
        tables.push(Rows::read(&tx, "tree_state", "root_id IN deleting")?);
        // A waiting page's arrivals wait in sync_held; theirs lose `from` as the table's do.
        let nulled = tx
            .prepare(
                "SELECT uid, from_visit_id FROM visit_events
                 WHERE from_visit_id IN deleting AND visit_id NOT IN deleting
                 UNION ALL
                 SELECT json_extract(row, '$.uid'), json_extract(row, '$.from_visit_id')
                 FROM sync_held
                 WHERE tbl = 'visit_events' AND json_extract(row, '$.from_visit_id') IN deleting",
            )?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        tx.execute(
            "UPDATE sync_held SET row = json_set(row, '$.from_visit_id', NULL)
             WHERE tbl = 'visit_events' AND json_extract(row, '$.from_visit_id') IN deleting",
            [],
        )?;
        let roots: Vec<TreeId> = heads
            .iter()
            .filter(|(_, parent)| parent.is_none())
            .map(|(head, _)| TreeId(*head))
            .collect();
        let declined = roots
            .iter()
            .map(|t| format!("tree {}", t.root()))
            .filter(|key| {
                tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM declined_suggestions WHERE key=?1)",
                    [key],
                    |r| r.get::<_, bool>(0),
                )
                .unwrap_or(false)
            })
            .collect::<Vec<_>>();
        // A tree that keeps its root but loses its last page resumes at the nearest page
        // opened above the branch.
        let mut retargeted = vec![];
        for (head, parent) in &heads {
            let Some(parent) = parent else { continue };
            let last: Option<String> = tx.query_row("SELECT t.last_visit_id FROM tree_state t WHERE t.last_visit_id IN deleting AND t.root_id NOT IN deleting AND t.last_visit_id IN (WITH RECURSIVE branch(id) AS (SELECT ?1 UNION ALL SELECT v.id FROM visits v JOIN branch b ON v.parent_id=b.id) SELECT id FROM branch)",[head.to_string()],|r|r.get(0)).optional()?;
            let Some(last) = last else { continue };
            let keep: String = tx.query_row("WITH RECURSIVE up(id,parent_id,opened_at,depth) AS (SELECT id,parent_id,opened_at,0 FROM visits WHERE id=?1 UNION ALL SELECT v.id,v.parent_id,v.opened_at,u.depth+1 FROM visits v JOIN up u ON v.id=u.parent_id) SELECT id FROM up WHERE opened_at IS NOT NULL ORDER BY depth LIMIT 1",[parent.to_string()],|r|r.get(0)).optional()?.context("No opened page is left above this branch.")?;
            tx.execute(
                "UPDATE tree_state SET last_visit_id=?2 WHERE last_visit_id=?1",
                params![last, keep],
            )?;
            retargeted.push((last.parse()?, keep.parse()?));
        }
        // An open tree deleted whole leaves Tabs first, so the landing treats it as settled.
        tx.execute(
            "UPDATE tree_state SET place='history',position=NULL,pinned=0 WHERE root_id IN deleting AND place<>'history'",
            [],
        )?;
        let landing = match landing {
            Some(landing) => landing,
            None => land(&tx)?,
        };
        tx.execute(
            "UPDATE session SET current_id=NULL WHERE current_id IN deleting",
            [],
        )?;
        let content = super::workspace::remove_content(&tx)?;
        tx.execute("DELETE FROM tree_state WHERE root_id IN deleting", [])?;
        for key in &declined {
            tx.execute("DELETE FROM declined_suggestions WHERE key=?1", [key])?;
        }
        tx.execute("DELETE FROM visits WHERE id IN deleting", [])?;
        tx.commit()?;
        let id = DeleteId(ulid::Ulid::new());
        Ok(Some((
            id,
            Deleted {
                id,
                trees: roots,
                heads,
                visits,
                tables,
                content: Box::new(content),
                nulled,
                declined,
                retargeted,
            },
            landing,
        )))
    }
    /// Restores a fresh copy of the deleted rows and returns the copy's ids by old id,
    /// so callers holding an old id (a pending put-away undo) can follow it. Empty when
    /// nothing was restored.
    pub fn undo_delete(
        &mut self,
        id: DeleteId,
        deleted: &Deleted,
    ) -> Result<std::collections::HashMap<VisitId, VisitId>> {
        if id != deleted.id || self.undone_deletes.contains(&id) {
            return Ok(Default::default());
        }
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("PRAGMA defer_foreign_keys=ON")?;
        let exists = |id: VisitId| {
            tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM visits WHERE id=?1)",
                [id.to_string()],
                |r| r.get::<_, bool>(0),
            )
            .unwrap_or(true)
        };
        if deleted
            .heads
            .iter()
            .any(|(_, parent)| parent.is_some_and(|p| !exists(p)))
        {
            return Ok(Default::default());
        }
        let mut old_ids: Vec<VisitId> = deleted.visits.iter().copied().collect();
        old_ids.sort_by_key(|v| v.0);
        let mut fresh = std::collections::BTreeSet::new();
        while fresh.len() < old_ids.len() {
            let candidate = ulid::Ulid::new();
            if !deleted.visits.contains(&VisitId(candidate)) {
                fresh.insert(candidate);
            }
        }
        let copies: std::collections::HashMap<VisitId, VisitId> = old_ids
            .into_iter()
            .zip(fresh)
            .map(|(old, new)| (old, VisitId(new)))
            .collect();
        let id_map: std::collections::HashMap<String, String> = copies
            .iter()
            .map(|(old, new)| (old.to_string(), new.to_string()))
            .collect();
        let me = device_id_on(&tx)?;
        for table in &deleted.tables {
            table.restore_fresh(&tx, &id_map, me)?;
        }
        deleted.content.restore(&tx, &copies)?;
        for (uid, from) in &deleted.nulled {
            let mapped = id_map.get(from).unwrap_or(from);
            tx.execute(
                "UPDATE visit_events SET from_visit_id=?2 WHERE uid=?1 AND from_visit_id IS NULL",
                params![uid, mapped],
            )?;
            tx.execute(
                "UPDATE sync_held SET row = json_set(row, '$.from_visit_id', ?2)
                 WHERE tbl = 'visit_events' AND json_extract(row, '$.uid') = ?1
                   AND json_extract(row, '$.from_visit_id') IS NULL",
                params![uid, mapped],
            )?;
        }
        for key in &deleted.declined {
            let remapped = key
                .strip_prefix("tree ")
                .and_then(|old| id_map.get(old))
                .map(|new| format!("tree {new}"))
                .unwrap_or_else(|| key.clone());
            tx.execute(
                "INSERT OR IGNORE INTO declined_suggestions(key) VALUES(?1)",
                [remapped],
            )?;
        }
        for (last, keep) in &deleted.retargeted {
            let old = last.to_string();
            let mapped = id_map.get(&old).unwrap_or(&old);
            tx.execute(
                "UPDATE tree_state SET last_visit_id=?1 WHERE last_visit_id=?2 AND root_id=(WITH RECURSIVE up(id,parent_id) AS (SELECT id,parent_id FROM visits WHERE id=?1 UNION ALL SELECT v.id,v.parent_id FROM visits v JOIN up u ON v.id=u.parent_id) SELECT id FROM up WHERE parent_id IS NULL)",
                params![mapped, keep.to_string()],
            )?;
        }
        compact_tabs(&tx)?;
        tx.commit()?;
        self.undone_deletes.insert(id);
        Ok(copies)
    }
}
#[cfg(test)]
fn strip_v21_columns(tx: &Transaction) {
    tx.execute_batch(
        "ALTER TABLE tree_state DROP COLUMN note; DROP TRIGGER clear_branch_start; ALTER TABLE visits DROP COLUMN branch_start;",
    )
    .unwrap();
    tx.execute_batch(
        "DELETE FROM sync_ledger WHERE field = 'capture';
         UPDATE sync_ledger
         SET value = json_set(value, '$.key', '')
         WHERE field = 'bookmark' AND value <> 'null';
         ALTER TABLE bookmarks DROP COLUMN order_key;
         CREATE TABLE captures_v20 (
             id                  INTEGER PRIMARY KEY AUTOINCREMENT,
             visit_id            TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
             document_url        TEXT NOT NULL,
             citation_url        TEXT,
             title               TEXT NOT NULL,
             body                TEXT NOT NULL,
             captured_at         INTEGER NOT NULL,
             kind                TEXT NOT NULL CHECK(kind IN ('page', 'selection')),
             source_page_url     TEXT,
             source_citation_url TEXT,
             source_link_text    TEXT,
             source_excerpt      TEXT
         );
         INSERT INTO captures_v20(
             id, visit_id, document_url, citation_url, title, body, captured_at, kind,
             source_page_url, source_citation_url, source_link_text, source_excerpt
         )
         SELECT id, visit_id, document_url, citation_url, title, body, captured_at, kind,
                source_page_url, source_citation_url, source_link_text, source_excerpt
         FROM captures;
         DROP TABLE captures;
         ALTER TABLE captures_v20 RENAME TO captures;
         CREATE INDEX captures_visit ON captures(visit_id, id DESC);
         CREATE TRIGGER captures_insert AFTER INSERT ON captures BEGIN
             INSERT INTO captures_fts(rowid, title, body, document_url, citation_url,
                 source_page_url, source_link_text, source_excerpt)
             VALUES(new.id, new.title, new.body, new.document_url, new.citation_url,
                 new.source_page_url, new.source_link_text, new.source_excerpt);
         END;
         CREATE TRIGGER captures_delete AFTER DELETE ON captures BEGIN
             INSERT INTO captures_fts(captures_fts, rowid, title, body, document_url,
                 citation_url, source_page_url, source_link_text, source_excerpt)
             VALUES('delete', old.id, old.title, old.body, old.document_url,
                 old.citation_url, old.source_page_url, old.source_link_text, old.source_excerpt);
         END;",
    )
    .unwrap();
}

#[cfg(test)]
pub(super) fn legacy_20(c: &rusqlite::Connection) {
    let tx = c.unchecked_transaction().unwrap();
    super::ledger::drop_capture_triggers(&tx).unwrap();
    strip_v21_columns(&tx);
    super::ledger::install_triggers_for_version(&tx, 20).unwrap();
    tx.execute_batch("PRAGMA user_version = 20;").unwrap();
    tx.commit().unwrap();
}

#[cfg(test)]
pub(super) fn legacy_19(c: &rusqlite::Connection) {
    let tx = c.unchecked_transaction().unwrap();
    super::ledger::drop_capture_triggers(&tx).unwrap();
    strip_v21_columns(&tx);
    tx.execute_batch(
        "DELETE FROM sync_ledger WHERE field = 'seat';
         ALTER TABLE visits DROP COLUMN seat;
         ALTER TABLE visits DROP COLUMN seat_at;",
    )
    .unwrap();
    super::ledger::install_triggers_for_version(&tx, 19).unwrap();
    tx.execute_batch("PRAGMA user_version = 19;").unwrap();
    tx.commit().unwrap();
}
#[cfg(test)]
pub(super) fn legacy_18(c: &rusqlite::Connection) {
    {
        let tx = c.unchecked_transaction().unwrap();
        super::ledger::drop_capture_triggers(&tx).unwrap();
        strip_v21_columns(&tx);
        tx.commit().unwrap();
    }
    super::ledger::drop_for_legacy_18(c).unwrap();
    c.execute_batch(
        "ALTER TABLE visits DROP COLUMN seat;
         ALTER TABLE visits DROP COLUMN seat_at;
         DROP TRIGGER tree_state_validate_INSERT; DROP TRIGGER tree_state_validate_UPDATE;
         ALTER TABLE tree_state RENAME TO places_19;
         CREATE TABLE tree_state (
             root_id TEXT PRIMARY KEY NOT NULL REFERENCES visits(id),
             last_visit_id TEXT NOT NULL REFERENCES visits(id),
             name TEXT,
             place TEXT NOT NULL CHECK(place IN ('tab', 'shelf', 'history')),
             position INTEGER CHECK(position >= 0),
             pinned INTEGER NOT NULL DEFAULT 0 CHECK(pinned IN (0, 1)),
             placed_at INTEGER NOT NULL,
             CHECK((place = 'history') = (position IS NULL)),
             CHECK(pinned = 0 OR place = 'tab')
         );
         INSERT INTO tree_state(root_id, last_visit_id, name, place, position, pinned, placed_at)
         SELECT root_id, last_visit_id, name,
                CASE WHEN place = 'elsewhere' THEN 'history' ELSE place END,
                CASE place
                    WHEN 'tab' THEN position
                    WHEN 'shelf' THEN row_number() OVER (PARTITION BY place ORDER BY shelf_key, root_id) - 1
                END,
                pinned, library_at
         FROM places_19;
         DROP TABLE places_19;
         ALTER TABLE visit_events RENAME TO events_19;
         CREATE TABLE visit_events (
             id INTEGER PRIMARY KEY,
             visit_id TEXT NOT NULL REFERENCES visits(id) ON DELETE CASCADE,
             from_visit_id TEXT REFERENCES visits(id) ON DELETE SET NULL,
             kind TEXT NOT NULL CHECK(kind IN ('new', 'return', 'reload')),
             at INTEGER NOT NULL
         );
         INSERT INTO visit_events(id, visit_id, from_visit_id, kind, at)
         SELECT id, visit_id, from_visit_id, kind, at FROM events_19 WHERE device IS NULL;
         DROP TABLE events_19;
         CREATE INDEX visit_events_visit ON visit_events(visit_id, at);
         CREATE INDEX visit_events_at ON visit_events(at);
         DROP TABLE sync_state;
         PRAGMA user_version = 18;",
    )
    .unwrap();
    let tx = c.unchecked_transaction().unwrap();
    create_tree_state_triggers(&tx).unwrap();
    tx.commit().unwrap();
}
#[cfg(test)]
pub(super) fn legacy_14(c: &rusqlite::Connection) {
    legacy_18(c);
    c.execute_batch("DROP TRIGGER tree_state_validate_INSERT; DROP TRIGGER tree_state_validate_UPDATE;
        ALTER TABLE tree_state RENAME TO places_15;
        CREATE TABLE tree_state(root_id TEXT PRIMARY KEY NOT NULL REFERENCES visits(id),last_visit_id TEXT NOT NULL REFERENCES visits(id),name TEXT,settled_at INTEGER CHECK(settled_at>0),pin_order INTEGER CHECK(pin_order>0));
        INSERT INTO tree_state SELECT root_id,last_visit_id,name,CASE WHEN place='tab' THEN NULL ELSE placed_at END,CASE WHEN pinned=1 OR place='shelf' THEN position+1 END FROM places_15;
        DROP TABLE places_15;") .unwrap();
    let tx = c.unchecked_transaction().unwrap();
    create_tree_state_triggers(&tx).unwrap();
    tx.commit().unwrap();
}
#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    fn browser() -> Browser {
        Browser::with_connection(Connection::open_in_memory().unwrap()).unwrap()
    }
    fn roots(b: &mut Browser, n: usize) -> Vec<TreeId> {
        b.add_roots(
            &(0..n)
                .map(|i| url::Url::parse(&format!("https://example.org/{i}")).unwrap())
                .collect::<Vec<_>>(),
        )
        .unwrap()
        .into_iter()
        .map(TreeId)
        .collect()
    }
    #[test]
    fn put_away_undo_follows_the_copy_after_delete_and_undo() {
        let mut b = browser();
        let t = roots(&mut b, 2)[0];
        let c = VisitId(ulid::Ulid::new());
        b.connection
            .execute(
                "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,'https://example.org/c','T',10,10)",
                params![c.to_string(), t.root().to_string()],
            )
            .unwrap();
        let mut put = b.put_away_branches(&[c]).unwrap().unwrap();
        let (id, deleted, _) = b.delete_branch(t.root()).unwrap().unwrap();
        let copies = b.undo_delete(id, &deleted).unwrap();
        put.batch.remap(&copies);
        assert_eq!(put.batch.heads(), [copies[&c]]);
        assert!(!b.undo_put_away(&put.batch).unwrap().is_empty());
        assert!(b.visit(copies[&c]).unwrap().branch_settled_at.is_none());
    }
    #[test]
    fn migration_14_maps_each_combination_once() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(include_str!("../../tests/fixtures/schema-v14.sql"))
            .unwrap();
        let ids = (1..=5)
            .map(|i| ulid::Ulid::from(i as u128).to_string())
            .collect::<Vec<_>>();
        for (i, id) in ids.iter().enumerate() {
            c.execute("INSERT INTO visits(id,url,created_at,opened_at) VALUES(?1,'https://example.org',1,1)",[id]).unwrap();
            c.execute("INSERT INTO tree_state(root_id,last_visit_id,settled_at,pin_order) VALUES(?1,?1,?2,?3)",params![id,if i>=2 {Some(2)}else{None},match i {1=>Some(1),3=>Some(2),4=>Some(3),_=>None}]).unwrap();
        }
        let b = Browser::with_connection(c).unwrap();
        let states = b.tree_states().unwrap();
        assert_eq!(
            states
                .iter()
                .map(|s| s.root.root().to_string())
                .collect::<Vec<_>>(),
            [1, 0, 4, 3, 2].map(|i| ids[i].clone())
        );
        assert_eq!(
            states.iter().map(|s| s.place()).collect::<Vec<_>>(),
            vec![
                Place::Tab { pinned: true },
                Place::Tab { pinned: false },
                Place::Shelf {
                    saved_at: 2,
                    open_on: None,
                },
                Place::Shelf {
                    saved_at: 2,
                    open_on: None,
                },
                Place::History { settled_at: 2 }
            ]
        );
        let b = Browser::with_connection(b.connection).unwrap();
        assert_eq!(states, b.tree_states().unwrap());
        assert_eq!(
            b.connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            24
        );
        assert_eq!(
            b.connection
                .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                .unwrap(),
            "ok"
        );
        assert!(!b
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
    }
    #[test]
    fn migration_15_keeps_reordered_tabs_and_removes_the_old_order_column() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forest.sqlite3");
        let c = Connection::open(&path).unwrap();
        c.execute_batch(include_str!("../../tests/fixtures/schema-v14.sql"))
            .unwrap();
        let ids = (1..=6)
            .map(|i| ulid::Ulid::from(i as u128).to_string())
            .collect::<Vec<_>>();
        for (i, id) in ids.iter().enumerate() {
            c.execute("INSERT INTO visits(id,url,created_at,opened_at) VALUES(?1,'https://example.org',?2,1)",params![id,i]).unwrap();
            c.execute("INSERT INTO tree_state(root_id,last_visit_id,settled_at,pin_order) VALUES(?1,?1,?2,?3)",params![id,if i>=4 {Some(2)}else{None},match i {0|2=>Some(i+1),5=>Some(9),_=>None}]).unwrap();
        }
        c.execute_batch("ALTER TABLE tree_state ADD COLUMN tab_order INTEGER CHECK(tab_order >= 0);
            UPDATE tree_state SET tab_order=CASE root_id WHEN '00000000000000000000000001' THEN 3 WHEN '00000000000000000000000002' THEN 2 WHEN '00000000000000000000000003' THEN 1 WHEN '00000000000000000000000004' THEN 0 END;
            PRAGMA user_version=15;").unwrap();
        drop(c);
        let b = Browser::open(&path).unwrap();
        let states = b.tree_states().unwrap();
        assert_eq!(
            states
                .iter()
                .map(|s| s.root.root().to_string())
                .collect::<Vec<_>>(),
            [2, 0, 3, 1, 5, 4].map(|i| ids[i].clone())
        );
        assert_eq!(
            b.connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            24
        );
        assert!(!b
            .connection
            .prepare("SELECT 1 FROM pragma_table_info('tree_state') WHERE name='tab_order'")
            .unwrap()
            .exists([])
            .unwrap());
        assert!(!b
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
        drop(b);
        assert_eq!(Browser::open(&path).unwrap().tree_states().unwrap(), states);
    }

    #[test]
    fn keyboard_steps_stop_at_group_edges_and_keep_pins() {
        let mut b = browser();
        let t = roots(&mut b, 6);
        for id in &t[..3] {
            b.place_tree(*id, Move::Pin(true)).unwrap();
        }
        let current = b.current_id().unwrap();
        for (id, next) in [(t[0], false), (t[2], true), (t[3], false), (t[5], true)] {
            assert_eq!(b.tree_step(id, next).unwrap(), None);
        }
        for (id, next, expected) in [
            (t[1], true, vec![t[0], t[2], t[1], t[3], t[4], t[5]]),
            (t[1], false, t.clone()),
            (t[4], false, vec![t[0], t[1], t[2], t[4], t[3], t[5]]),
            (t[4], true, t.clone()),
        ] {
            b.place_tree(id, b.tree_step(id, next).unwrap().unwrap())
                .unwrap();
            let states = b.tree_states().unwrap();
            assert_eq!(states.iter().map(|s| s.root).collect::<Vec<_>>(), expected);
            assert_eq!(
                states
                    .iter()
                    .map(|s| s.place().pinned())
                    .collect::<Vec<_>>(),
                [true, true, true, false, false, false]
            );
            assert_eq!(b.current_id().unwrap(), current);
        }
    }

    #[test]
    fn undo_close_respects_a_new_holder_or_place() -> Result<()> {
        let mut b = browser();
        let t = roots(&mut b, 3);
        b.place_tree(t[0], Move::Pin(true))?;
        let (tab, _) = b.close_tab(t[0])?.unwrap();
        b.place_tree(t[0], Move::Open)?;
        assert!(!b.undo_close_tab(&tab)?);
        assert_eq!(b.tree_states()?.last().unwrap().root, t[0]);
        assert_eq!(place_of(&b, t[0]), Place::Tab { pinned: false });

        let (tab, _) = b.close_tab(t[0])?.unwrap();
        b.place_tree(t[0], Move::Shelf(Slot::First))?;
        assert!(!b.undo_close_tab(&tab)?);
        assert!(matches!(place_of(&b, t[0]), Place::Shelf { .. }));

        let (tab, _) = b.close_tab(t[1])?.unwrap();
        let other = DeviceId(ulid::Ulid::new());
        b.connection.execute(
            "UPDATE tree_state SET holder=?2, place='elsewhere' WHERE root_id=?1",
            params![t[1].root().to_string(), other.to_string()],
        )?;
        assert!(!b.undo_close_tab(&tab)?);
        assert!(b.close_tab(t[1])?.is_none());
        assert_eq!(place_of(&b, t[1]), Place::Elsewhere { device: other });
        Ok(())
    }

    #[test]
    fn places_verbs_converge_and_reopening_appends_unpinned() {
        let mut b = browser();
        let t = roots(&mut b, 4);
        for to in [
            Move::Pin(true),
            Move::Pin(false),
            Move::Tabs(Slot::Before(t[0])),
            Move::Shelf(Slot::First),
            Move::Shelf(Slot::End),
            Move::History,
            Move::Open,
        ] {
            b.place_tree(t[2], to).unwrap();
            let once = b.tree_states().unwrap();
            b.place_tree(t[2], to).unwrap();
            assert_eq!(once, b.tree_states().unwrap());
        }
        assert_eq!(b.tree_states().unwrap().last().unwrap().root, t[2]);
        b.place_tree(t[0], Move::Pin(true)).unwrap();
        b.place_tree(t[0], Move::Shelf(Slot::First)).unwrap();
        assert!(matches!(
            b.tree_states().unwrap().last().unwrap().place(),
            Place::Shelf { .. }
        ));
        b.place_tree(t[0], Move::Open).unwrap();
        assert_eq!(
            b.tree_states().unwrap().last().unwrap().place(),
            Place::Tab { pinned: false }
        );
        for sql in [
            "UPDATE tree_state SET place='shelf',pinned=1",
            "UPDATE tree_state SET place='history',position=1",
        ] {
            assert!(b.connection.execute(sql, []).is_err());
        }
    }
    #[test]
    fn pin_after_drop_table() {
        for (left, right, expected) in [
            (None, None, [false, true]),
            (None, Some(false), [false, true]),
            (None, Some(true), [true, true]),
            (Some(false), None, [false, false]),
            (Some(false), Some(false), [false, false]),
            (Some(false), Some(true), [true, true]),
            (Some(true), None, [false, true]),
            (Some(true), Some(false), [false, true]),
            (Some(true), Some(true), [true, true]),
        ] {
            for (i, was) in [false, true].into_iter().enumerate() {
                assert_eq!(pin_after_drop(left, right, was), expected[i]);
            }
        }
    }
    #[test]
    fn visit_references_are_known_and_integer_keys_have_no_referrers() {
        let mut b = browser();
        let tx = b.connection.transaction().unwrap();
        assert_eq!(
            visit_references(&tx).unwrap(),
            vec![
                ("captures", "visit_id", "CASCADE"),
                ("downloads", "visit_id", "CASCADE"),
                ("origins", "visit_id", "CASCADE"),
                ("session", "current_id", "NO ACTION"),
                ("tree_state", "last_visit_id", "NO ACTION"),
                ("tree_state", "root_id", "NO ACTION"),
                ("visit_events", "from_visit_id", "SET NULL"),
                ("visit_events", "visit_id", "CASCADE"),
                ("visits", "parent_id", "NO ACTION")
            ]
            .into_iter()
            .map(|(a, b, c)| (a.into(), b.into(), c.into()))
            .collect::<Vec<_>>()
        );
        assert!(!tx.prepare("SELECT 1 FROM sqlite_master m,pragma_foreign_key_list(m.name) f WHERE m.type='table' AND (f.\"table\" IN ('captures','downloads','visit_events') OR (f.\"table\"='visits' AND f.\"to\"<>'id'))").unwrap().exists([]).unwrap());
        for (table, _, action) in visit_references(&tx).unwrap() {
            let integer_key: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info(?1) WHERE pk>0 AND type='INTEGER')", [&table], |r| r.get(0)).unwrap();
            let sql: String = tx
                .query_row(
                    "SELECT sql FROM sqlite_schema WHERE name=?1",
                    [&table],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(
                action != "CASCADE" || !integer_key || sql.contains("AUTOINCREMENT"),
                "{table} would hand a waiting row's id to another row"
            );
        }
    }
    fn all_rows(
        b: &mut Browser,
        normalize: bool,
    ) -> Vec<(String, Vec<Vec<rusqlite::types::Value>>)> {
        let names=b.connection.prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'captures_fts_%' ORDER BY name").unwrap().query_map([],|r|r.get::<_,String>(0)).unwrap().collect::<rusqlite::Result<Vec<_>>>().unwrap();
        let tx = b.connection.transaction().unwrap();
        names
            .into_iter()
            .map(|name| {
                if name == "sync_ledger" {
                    let mut stmt = tx
                        .prepare("SELECT * FROM sync_ledger ORDER BY entity, field")
                        .unwrap();
                    let cols = stmt.column_count();
                    let values = stmt
                        .query_map([], |r| (0..cols).map(|i| r.get(i)).collect())
                        .unwrap()
                        .collect::<rusqlite::Result<Vec<Vec<rusqlite::types::Value>>>>()
                        .unwrap();
                    return (name, values);
                }
                let mut rows = Rows::read(&tx, &name, "1").unwrap();
                if normalize {
                    let integer =
                        matches!(name.as_str(), "captures" | "downloads" | "visit_events");
                    rows.values = rows
                        .values
                        .into_iter()
                        .map(|r| {
                            r.into_iter()
                                .enumerate()
                                .filter(|(i, _)| *i != 0 && !(integer && rows.columns[*i] == "id"))
                                .map(|(_, v)| v)
                                .collect()
                        })
                        .collect();
                    rows.values.sort_by_key(|r| format!("{r:?}"));
                }
                (name, rows.values)
            })
            .collect()
    }
    fn enrich(b: &mut Browser, tree: TreeId, external: TreeId) {
        let id = tree.root().to_string();
        let child = ulid::Ulid::new().to_string();
        let queued = ulid::Ulid::new().to_string();
        b.connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at,scroll_y,branch_settled_at) VALUES(?1,?2,'https://child.test','Child',2,2,32,3)",params![child,id]).unwrap();
        b.connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,dismissed_at) VALUES(?1,?2,'https://waiting.test','Waiting',3,4)",params![queued,child]).unwrap();
        b.connection
            .execute(
                "UPDATE tree_state SET last_visit_id=?2 WHERE root_id=?1",
                params![id, child],
            )
            .unwrap();
        let other = external.root().to_string();
        b.connection
            .execute(
                "INSERT INTO origins VALUES(?1,'https://source.test',NULL,'link','excerpt')",
                [&id],
            )
            .unwrap();
        b.connection.execute("INSERT INTO captures(visit_id,document_url,title,body,captured_at,kind) VALUES(?1,'https://example.org','Captured','distinctiveword',1,'page')",[&id]).unwrap();
        b.connection.execute("INSERT INTO downloads(visit_id,path,size,saved_at) VALUES(?1,'/fixture/kept.pdf',12,1)",[&id]).unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,from_visit_id,kind,at) VALUES(?1,?2,'return',1)",
                params![other, id],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'new',1)",
                [&id],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO declined_suggestions VALUES(?1)",
                [format!("tree {id}")],
            )
            .unwrap();
        b.add_bookmark(crate::browser::BookmarkDraft::new(
            crate::browser::BookmarkUrl::try_from_url(
                url::Url::parse("https://example.org").unwrap(),
            )
            .unwrap(),
            "Kept",
            None,
        ))
        .unwrap();
    }
    #[derive(Debug, Eq, PartialEq)]
    struct NodeSig {
        url: String,
        title: String,
        created_at: i64,
        opened_at: Option<i64>,
        later_at: Option<i64>,
        dismissed_at: Option<i64>,
        branch_settled_at: Option<i64>,
        children: Vec<NodeSig>,
    }

    #[derive(Debug, Eq, PartialEq)]
    struct TreeSig {
        root: NodeSig,
        title: String,
        place: Place,
        rest_url: String,
    }

    fn node_sig(forest: &crate::forest::ForestProjection, id: VisitId) -> NodeSig {
        let v = forest.visit(id).unwrap();
        let mut kids = forest.children(id).to_vec();
        kids.sort_by_key(|c| (forest.visit(*c).unwrap().created_at, c.to_string()));
        NodeSig {
            url: v.url.to_string(),
            title: v.title.clone(),
            created_at: v.created_at,
            opened_at: v.opened_at,
            later_at: v.later_at,
            dismissed_at: v.dismissed_at,
            branch_settled_at: v.branch_settled_at,
            children: kids.into_iter().map(|c| node_sig(forest, c)).collect(),
        }
    }

    fn forest_signature(b: &Browser) -> Vec<TreeSig> {
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        forest
            .trees()
            .iter()
            .map(|t| TreeSig {
                root: node_sig(&forest, t.id.root()),
                title: t.title.clone(),
                place: t.place,
                rest_url: forest.visit(t.last_visit).unwrap().url.to_string(),
            })
            .collect()
    }

    fn event_uids(b: &Browser) -> std::collections::HashSet<String> {
        b.connection
            .prepare("SELECT uid FROM visit_events")
            .unwrap()
            .query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    fn tree_lives(b: &Browser) -> std::collections::HashMap<TreeId, String> {
        b.connection
            .prepare("SELECT root_id, life FROM tree_state")
            .unwrap()
            .query_map([], |r| {
                Ok((TreeId(r.get::<_, String>(0)?.parse().unwrap()), r.get(1)?))
            })
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap()
    }

    #[test]
    fn undo_restores_fresh_copy_and_reused_integer_keys() {
        for reuse in [false, true] {
            let mut b = browser();
            let t = roots(&mut b, 2);
            enrich(&mut b, t[1], t[0]);
            b.place_tree(t[1], Move::History).unwrap();
            let before_sig = forest_signature(&b);
            let old_life = tree_lives(&b)[&t[1]].clone();
            let old_uids = event_uids(&b);
            let (id, deleted, _) = b.delete_trees(&[t[0], t[1]]).unwrap().unwrap();
            b.undo_delete(DeleteId(ulid::Ulid::new()), &deleted)
                .unwrap();
            assert!(b.visit(t[1].root()).is_err());
            assert!(b.search("distinctiveword").unwrap().is_empty());
            assert_eq!(b.bookmarks().unwrap().len(), 1);
            assert!(b.delete_trees(&[t[1]]).unwrap().is_none());
            if reuse {
                let fresh = roots(&mut b, 1)[0];
                enrich(&mut b, fresh, t[0]);
            }
            b.undo_delete(id, &deleted).unwrap();
            assert!(b.visit(t[1].root()).is_err());
            if !reuse {
                assert_eq!(forest_signature(&b), before_sig);
            }
            let restored_tree = b
                .tree_states()
                .unwrap()
                .into_iter()
                .find(|s| matches!(s.place(), Place::History { .. }))
                .unwrap();
            assert_ne!(restored_tree.root, t[1]);
            assert_ne!(tree_lives(&b)[&restored_tree.root], old_life);
            let new_event_uids: Vec<String> = b
                .connection
                .prepare("SELECT uid FROM visit_events WHERE visit_id=?1")
                .unwrap()
                .query_map([restored_tree.root.root().to_string()], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert!(!new_event_uids.is_empty());
            assert!(new_event_uids.iter().all(|u| !old_uids.contains(u)));
            assert!(!b.search("distinctiveword").unwrap().is_empty());
            assert!(b
                .downloads()
                .unwrap()
                .iter()
                .any(|d| d.visit == restored_tree.root.root()));
            assert!(b.visit(restored_tree.root.root()).unwrap().source.is_some());
            assert!(b.declined().unwrap().contains(
                &format!("tree {}", restored_tree.root.root())
                    .parse()
                    .unwrap()
            ));
            let nulled_restored: i64 = b
                .connection
                .query_row(
                    "SELECT COUNT(*) FROM visit_events WHERE visit_id=?1 AND from_visit_id=?2",
                    params![
                        t[0].root().to_string(),
                        restored_tree.root.root().to_string()
                    ],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(nulled_restored, 1);
            let after_once = all_rows(&mut b, reuse);
            b.undo_delete(id, &deleted).unwrap();
            assert_eq!(after_once, all_rows(&mut b, reuse));
            assert!(!b
                .connection
                .prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap());
        }
    }
    fn page(b: &mut Browser, parent: VisitId) -> VisitId {
        let id: VisitId = ulid::Ulid::new().to_string().parse().unwrap();
        let at: i64 = b
            .connection
            .query_row(
                "SELECT COALESCE(MAX(created_at),0)+1 FROM visits",
                [],
                |r| r.get(0),
            )
            .unwrap();
        b.connection.execute("INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,'https://page.test','Page',?3,?3)",params![id.to_string(),parent.to_string(),at]).unwrap();
        id
    }
    #[test]
    fn deleting_a_branch_keeps_the_tree_and_undo_restores_it() {
        let mut b = browser();
        let t = roots(&mut b, 2);
        let root = t[0].root();
        let child = page(&mut b, root);
        let leaf = page(&mut b, child);
        let sibling = page(&mut b, root);
        b.connection.execute("INSERT INTO captures(visit_id,document_url,title,body,captured_at,kind) VALUES(?1,'https://page.test','Captured','branchword',1,'page')",[leaf.to_string()]).unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,from_visit_id,kind,at) VALUES(?1,?2,'return',1)",
                params![sibling.to_string(), leaf.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "UPDATE tree_state SET last_visit_id=?2 WHERE root_id=?1",
                params![root.to_string(), leaf.to_string()],
            )
            .unwrap();
        b.connection
            .execute("UPDATE session SET current_id=?1", [leaf.to_string()])
            .unwrap();
        let before_sig = forest_signature(&b);
        let (id, deleted, landing) = b.delete_branch(child).unwrap().unwrap();
        assert_eq!(landing, Landing::Restore(root));
        assert!(deleted.trees().is_empty());
        assert_eq!(deleted.pages(), 2);
        assert!(deleted.holds(leaf) && !deleted.holds(sibling));
        assert!(b.visit(child).is_err() && b.visit(leaf).is_err());
        assert!(b.visit(sibling).is_ok());
        assert!(b.search("branchword").unwrap().is_empty());
        let state = b
            .tree_states()
            .unwrap()
            .into_iter()
            .find(|s| s.root.root() == root)
            .unwrap();
        assert_eq!(state.last_visit, root);
        assert!(state.place().is_tab());
        assert_eq!(b.snapshot().unwrap().current, None);
        b.undo_delete(id, &deleted).unwrap();
        assert!(b.visit(child).is_err() && b.visit(leaf).is_err());
        assert_eq!(forest_signature(&b), before_sig);
        let state = b
            .tree_states()
            .unwrap()
            .into_iter()
            .find(|s| s.root.root() == root)
            .unwrap();
        assert_ne!(state.last_visit, root);
        assert_ne!(state.last_visit, leaf);
        assert!(!b.search("branchword").unwrap().is_empty());
        let from_restored: i64 = b
            .connection
            .query_row(
                "SELECT COUNT(*) FROM visit_events WHERE visit_id=?1 AND from_visit_id=?2",
                params![sibling.to_string(), state.last_visit.to_string()],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(from_restored, 1);
        assert!(!b
            .connection
            .prepare("PRAGMA foreign_key_check")
            .unwrap()
            .exists([])
            .unwrap());
    }
    #[test]
    fn a_branch_outside_the_current_page_keeps_the_window_where_it_is() {
        let mut b = browser();
        let root = roots(&mut b, 1)[0].root();
        let child = page(&mut b, root);
        let other = page(&mut b, root);
        b.connection
            .execute("UPDATE session SET current_id=?1", [other.to_string()])
            .unwrap();
        let (_, _, landing) = b.delete_branch(child).unwrap().unwrap();
        assert_eq!(landing, Landing::Unchanged);
        assert_eq!(b.snapshot().unwrap().current, Some(other));
    }
    #[test]
    fn deleting_an_open_root_removes_its_tab_and_undo_returns_it() {
        let mut b = browser();
        let t = roots(&mut b, 3);
        b.place_tree(t[1], Move::Pin(true)).unwrap();
        page(&mut b, t[1].root());
        b.connection
            .execute(
                "UPDATE session SET current_id=?1",
                [t[1].root().to_string()],
            )
            .unwrap();
        let before_sig = forest_signature(&b);
        let old_life = tree_lives(&b)[&t[1]].clone();
        let (id, deleted, landing) = b.delete_branch(t[1].root()).unwrap().unwrap();
        assert!(matches!(landing, Landing::Restore(v) if v != t[1].root()));
        assert_eq!(deleted.trees(), &[t[1]]);
        assert_eq!(deleted.pages(), 2);
        assert!(!b.tree_states().unwrap().iter().any(|s| s.root == t[1]));
        b.undo_delete(id, &deleted).unwrap();
        assert_eq!(forest_signature(&b), before_sig);
        let state = b
            .tree_states()
            .unwrap()
            .into_iter()
            .find(|s| s.place().pinned())
            .unwrap();
        assert_ne!(state.root, t[1]);
        assert_ne!(tree_lives(&b)[&state.root], old_life);
    }
    #[test]
    fn undo_of_a_branch_refuses_when_its_parent_is_gone() {
        let mut b = browser();
        let tree = roots(&mut b, 1)[0];
        let child = page(&mut b, tree.root());
        let (id, branch, _) = b.delete_branch(child).unwrap().unwrap();
        let (tree_id, whole, _) = b.delete_branch(tree.root()).unwrap().unwrap();
        b.undo_delete(id, &branch).unwrap();
        assert_eq!(b.snapshot().unwrap().visits.len(), 0);
        b.undo_delete(tree_id, &whole).unwrap();
        b.undo_delete(id, &branch).unwrap();
        assert_eq!(b.snapshot().unwrap().visits.len(), 1);
    }
    #[test]
    fn failed_undo_keeps_the_record_and_delete_is_durable() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("forest.sqlite3");
        let mut b = Browser::open(&path).unwrap();
        let tree = roots(&mut b, 1)[0];
        b.place_tree(tree, Move::History).unwrap();
        let (_, record, _) = b.delete_trees(&[tree]).unwrap().unwrap();
        b.connection.execute_batch("CREATE TRIGGER reject_restore BEFORE INSERT ON visits BEGIN SELECT RAISE(ABORT,'refused'); END").unwrap();
        assert!(b.undo_delete(record.id(), &record).is_err());
        assert!(b.visit(tree.root()).is_err());
        b.connection
            .execute_batch("DROP TRIGGER reject_restore")
            .unwrap();
        b.undo_delete(record.id(), &record).unwrap();
        let restored = b.tree_states().unwrap()[0].root;
        assert_ne!(restored, tree);
        b.delete_trees(&[restored]).unwrap();
        drop(b);
        assert!(Browser::open(&path)
            .unwrap()
            .tree_states()
            .unwrap()
            .is_empty());
    }
    #[test]
    fn sync_off_identity() {
        let mut b = browser();
        let mut add = |parent: Option<VisitId>, url: &str, title: &str, at: i64, opened: bool| {
            let id = VisitId(ulid::Ulid::new());
            b.connection
                .execute(
                    "INSERT INTO visits(id,parent_id,url,title,created_at,opened_at) VALUES(?1,?2,?3,?4,?5,?6)",
                    params![
                        id.to_string(),
                        parent.map(|p| p.to_string()),
                        url,
                        title,
                        at,
                        opened.then_some(at)
                    ],
                )
                .unwrap();
            if parent.is_none() {
                let tx = b.connection.transaction().unwrap();
                append_tab(&tx, id, id, at).unwrap();
                tx.commit().unwrap();
            }
            if opened {
                b.connection
                    .execute(
                        "INSERT INTO visit_events(visit_id,from_visit_id,kind,at) VALUES(?1,?2,'new',?3)",
                        params![id.to_string(), parent.map(|p| p.to_string()), at],
                    )
                    .unwrap();
            }
            id
        };
        let t0 = add(None, "https://t0.test/", "T0", 10, true);
        let t1 = add(None, "https://t1.test/", "T1", 11, true);
        let t2 = add(None, "https://t2.test/", "T2", 12, true);
        let t3 = add(None, "https://t3.test/", "T3", 13, true);
        let _c0 = add(Some(t0), "https://c0.test/", "C0", 14, true);
        let c1 = add(Some(t0), "https://c1.test/", "C1", 15, true);
        let c2 = add(Some(t0), "https://c2.test/", "C2", 16, true);
        let _deep = add(Some(c1), "https://deep.test/", "D", 17, true);
        let _waiting = add(Some(c1), "https://waiting.test/", "W", 18, false);
        b.set_later(c2, true).unwrap();
        b.place_tree(TreeId(t1), Move::Shelf(Slot::End)).unwrap();
        b.place_tree(TreeId(t2), Move::Shelf(Slot::First)).unwrap();
        b.place_tree(TreeId(t3), Move::History).unwrap();
        b.rename_tree(TreeId(t1), "named").unwrap();

        for target_url in [
            "https://c1.test/",
            "https://deep.test/",
            "https://t0.test/",
            "https://t1.test/",
            "https://t2.test/",
            "https://t3.test/",
        ] {
            let before = forest_signature(&b);
            let old_lives = tree_lives(&b);
            let old_uids = event_uids(&b);
            let target = b
                .snapshot()
                .unwrap()
                .visits
                .into_iter()
                .find(|v| v.url.as_str() == target_url)
                .unwrap()
                .id;
            let (id, deleted, _) = b.delete_branch(target).unwrap().unwrap();
            b.undo_delete(id, &deleted).unwrap();
            assert!(b.visit(target).is_err());
            assert_eq!(forest_signature(&b), before, "undo of {target_url}");
            let restored = b
                .snapshot()
                .unwrap()
                .visits
                .into_iter()
                .find(|v| v.url.as_str() == target_url)
                .unwrap()
                .id;
            assert_ne!(restored, target);
            if !deleted.trees().is_empty() {
                let new_life = &tree_lives(&b)[&TreeId(restored)];
                assert_ne!(new_life, &old_lives[&TreeId(target)]);
            }
            let restored_uids: Vec<String> = b
                .connection
                .prepare("SELECT uid FROM visit_events WHERE visit_id=?1")
                .unwrap()
                .query_map([restored.to_string()], |r| r.get(0))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap();
            assert!(restored_uids.iter().all(|u| !old_uids.contains(u)));
            assert!(!b
                .connection
                .prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap());
        }
    }
    #[test]
    fn gpt_delete_open_and_gemini_5a_delete_any_place() {
        let other = DeviceId(ulid::Ulid::new());
        for (place, holder, library, key, pos) in [
            ("tab", None, "ordinary", None, Some(0i64)),
            ("shelf", None, "saved", Some("V12345671"), Some(0i64)),
            ("elsewhere", Some(other.to_string()), "ordinary", None, None),
        ] {
            let mut b = browser();
            let me = b.device_id().unwrap().to_string();
            let root = VisitId(ulid::Ulid::new());
            b.connection
                .execute(
                    "INSERT INTO visits(id,url,title,created_at,opened_at) VALUES(?1,'https://p.test/','P',1,1)",
                    [root.to_string()],
                )
                .unwrap();
            let holder_val = if place == "tab" { Some(me) } else { holder };
            b.connection
                .execute(
                    "INSERT INTO tree_state(root_id,last_visit_id,holder,library,library_at,shelf_key,place,position)
                     VALUES(?1,?1,?2,?3,1,?4,?5,?6)",
                    params![root.to_string(), holder_val, library, key, place, pos],
                )
                .unwrap();
            let (id, deleted, _) = b.delete_branch(root).unwrap().unwrap();
            assert_eq!(b.snapshot().unwrap().visits.len(), 0);
            b.undo_delete(id, &deleted).unwrap();
            assert_eq!(b.snapshot().unwrap().visits.len(), 1);
        }
    }
    #[test]
    fn attach_then_detach_gives_a_new_life() {
        let mut b = browser();
        let t = roots(&mut b, 2);
        let original_life = tree_lives(&b)[&t[1]].clone();
        b.move_pages(
            super::super::MoveSet::Branch(t[1].root()),
            super::super::MoveTo::Page(t[0].root()),
        )
        .unwrap();
        assert!(!tree_lives(&b).contains_key(&t[1]));
        b.move_pages(
            super::super::MoveSet::Branch(t[1].root()),
            super::super::MoveTo::OwnTree(super::super::TabPlacement::End),
        )
        .unwrap();
        let new_life = tree_lives(&b)[&t[1]].clone();
        assert_ne!(new_life, original_life);
    }
    #[test]
    fn a_deleted_tree_feeds_no_suggestion() {
        use crate::{
            forest::ForestProjection,
            suggest::{self, Inputs, Suggestion},
        };
        let mut b = browser();
        let tree = roots(&mut b, 1)[0];
        b.queue_link(
            tree.root(),
            url::Url::parse("https://waiting.test").unwrap(),
            super::super::SourceContext {
                page_url: url::Url::parse("https://example.org/0").unwrap(),
                citation_url: None,
                link_text: "Waiting".into(),
                excerpt: String::new(),
            },
        )
        .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'return',1)",
                [tree.root().to_string()],
            )
            .unwrap();
        b.place_tree(tree, Move::History).unwrap();
        let rank = |b: &Browser| {
            let forest =
                ForestProjection::from_snapshot(b.snapshot().unwrap(), b.tree_states().unwrap())
                    .unwrap();
            let arrivals = b.arrivals(&forest, 0).unwrap();
            suggest::rank(
                &Inputs {
                    forest: &forest,
                    bookmarks: &[],
                    declined: &Default::default(),
                    arrivals: &arrivals,
                    chrome: &[],
                    left: None,
                },
                2 * suggest::DAY,
            )
        };
        assert!(rank(&b)
            .iter()
            .any(|s| matches!(s,Suggestion::Tree {tree:t,..} if *t==tree)));
        b.delete_trees(&[tree]).unwrap();
        assert!(rank(&b).is_empty());
    }
    #[test]
    fn migration_19_preserves_rows_order_places_and_deterministic_ids() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("v18.sqlite3");
        let copy_a = dir.path().join("copy-a.sqlite3");
        let copy_b = dir.path().join("copy-b.sqlite3");
        let (expected_sig, expected_order) = {
            let mut b = Browser::open(&src).unwrap();
            let t = roots(&mut b, 6);
            page(&mut b, t[0].root());
            b.place_tree(t[1], Move::Pin(true)).unwrap();
            b.place_tree(t[2], Move::Tabs(Slot::First)).unwrap();
            b.place_tree(t[3], Move::Shelf(Slot::End)).unwrap();
            b.place_tree(t[4], Move::Shelf(Slot::First)).unwrap();
            b.place_tree(t[5], Move::History).unwrap();
            b.rename_tree(t[3], "Saved named").unwrap();
            for (idx, root) in t.iter().enumerate() {
                b.connection
                    .execute(
                        "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'new',?2)",
                        params![root.root().to_string(), 100 + idx as i64],
                    )
                    .unwrap();
            }
            let sig = forest_signature(&b);
            let order: Vec<TreeId> = b
                .tree_states()
                .unwrap()
                .into_iter()
                .map(|s| s.root)
                .collect();
            legacy_18(&b.connection);
            assert_eq!(
                b.connection
                    .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                18
            );
            (sig, order)
        };
        std::fs::copy(&src, &copy_a).unwrap();
        std::fs::copy(&src, &copy_b).unwrap();
        let a = Browser::open(&copy_a).unwrap();
        let b = Browser::open(&copy_b).unwrap();
        for inst in [&a, &b] {
            assert_eq!(
                inst.connection
                    .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                24
            );
            assert_eq!(
                inst.connection
                    .query_row("PRAGMA integrity_check", [], |r| r.get::<_, String>(0))
                    .unwrap(),
                "ok"
            );
            assert!(!inst
                .connection
                .prepare("PRAGMA foreign_key_check")
                .unwrap()
                .exists([])
                .unwrap());
            assert_eq!(forest_signature(inst), expected_sig);
            let order: Vec<TreeId> = inst
                .tree_states()
                .unwrap()
                .into_iter()
                .map(|s| s.root)
                .collect();
            assert_eq!(order, expected_order);
            for (root, life) in tree_lives(inst) {
                assert_eq!(life, root.root().to_string());
            }
            let me = inst.device_id().unwrap().to_string();
            let bad_holders: i64 = inst
                .connection
                .query_row(
                    "SELECT COUNT(*) FROM tree_state
                     WHERE (place='tab' AND (holder IS NOT ?1 OR library<>'ordinary'))
                        OR (place='shelf' AND (holder IS NOT NULL OR library<>'saved' OR shelf_key IS NULL))
                        OR (place='history' AND (holder IS NOT NULL OR library<>'settled' OR shelf_key IS NOT NULL))",
                    [&me],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(bad_holders, 0);
        }
        assert_ne!(a.device_id().unwrap(), b.device_id().unwrap());
        let shelf_keys = |inst: &Browser| -> Vec<(String, String)> {
            inst.connection
                .prepare("SELECT root_id, shelf_key FROM tree_state WHERE library='saved' ORDER BY shelf_key")
                .unwrap()
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };
        assert_eq!(shelf_keys(&a), shelf_keys(&b));
        assert_eq!(event_uids(&a), event_uids(&b));
        assert!(event_uids(&a).iter().all(|u| u.starts_with("legacy:")));
    }
    #[test]
    fn single_device_saved_open_close_save_and_continue_rules() {
        let mut b = browser();
        let t = roots(&mut b, 2);
        let me = b.device_id().unwrap();
        b.place_tree(t[0], Move::Shelf(Slot::First)).unwrap();
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        assert_eq!(forest.shelf().len(), 1);
        assert_eq!(forest.shelf()[0].id, t[0]);
        assert!(!forest.tabs().iter().any(|x| x.id == t[0]));

        b.place_tree(t[0], Move::Open).unwrap();
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        assert!(forest.shelf().is_empty());
        assert!(forest.tabs().iter().any(|x| x.id == t[0]));
        let (holder, library, key): (Option<String>, String, Option<String>) = b
            .connection
            .query_row(
                "SELECT holder, library, shelf_key FROM tree_state WHERE root_id=?1",
                [t[0].root().to_string()],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(holder, Some(me.to_string()));
        assert_eq!(library, "saved");
        assert!(key.is_some());

        b.place_tree(t[0], Move::History).unwrap();
        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        assert!(forest.shelf().is_empty());
        assert!(!forest.tabs().iter().any(|x| x.id == t[0]));
        assert_eq!(forest.history().len(), 1);
        assert_eq!(forest.history()[0].id, t[0]);

        let other = DeviceId(ulid::Ulid::new());
        let child = page(&mut b, t[1].root());
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,device,kind,at) VALUES(?1,?2,'new',999999)",
                params![child.to_string(), other.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "UPDATE tree_state SET holder=?2, place='elsewhere', position=NULL, pinned=0 WHERE root_id=?1",
                params![t[1].root().to_string(), other.to_string()],
            )
            .unwrap();
        b.place_tree(t[1], Move::Open).unwrap();
        assert_eq!(
            b.tree_states()
                .unwrap()
                .into_iter()
                .find(|s| s.root == t[1])
                .unwrap()
                .place(),
            Place::Elsewhere { device: other }
        );
        b.place_tree(t[1], Move::Shelf(Slot::First)).unwrap();
        assert!(matches!(
            b.tree_states()
                .unwrap()
                .into_iter()
                .find(|s| s.root == t[1])
                .unwrap()
                .place(),
            Place::Shelf {
                open_on: Some(d),
                ..
            } if d == other
        ));
        b.place_tree(t[1], Move::Continue).unwrap();
        let continued = b
            .tree_states()
            .unwrap()
            .into_iter()
            .find(|s| s.root == t[1])
            .unwrap();
        assert_eq!(continued.place(), Place::Tab { pinned: false });
        assert_eq!(continued.last_visit, child);
    }
    fn show(b: &Browser, page: VisitId) {
        b.connection
            .execute("UPDATE session SET current_id=?1", [page.to_string()])
            .unwrap();
    }
    fn place_of(b: &Browser, tree: TreeId) -> Place {
        let states = b.tree_states().unwrap();
        states.iter().find(|s| s.root == tree).unwrap().place()
    }
    fn shelf(b: &Browser) -> Vec<TreeId> {
        let states = b.tree_states().unwrap();
        let saved = states
            .iter()
            .filter(|s| matches!(s.place(), Place::Shelf { .. }));
        saved.map(|s| s.root).collect()
    }
    #[test]
    fn stow_puts_a_tree_in_history_or_first_on_the_shelf_and_leaves_the_shown_page() {
        let mut b = browser();
        let t = roots(&mut b, 4);
        show(&b, t[0].root());
        b.place_tree(t[1], Move::Shelf(Slot::End)).unwrap();
        let before = b.stow_tree(t[2], Stow::History, &[]).unwrap().unwrap();
        assert!(before.tree(t[2]).unwrap().place.is_tab());
        assert!(matches!(place_of(&b, t[2]), Place::History { .. }));
        assert!(b.stow_tree(t[3], Stow::Saved, &[]).unwrap().is_some());
        assert_eq!(shelf(&b), [t[3], t[1]]);
        assert_eq!(b.current_id().unwrap(), Some(t[0].root()));
        assert!(b.stow_tree(t[2], Stow::Saved, &[]).unwrap().is_some());
        assert_eq!(shelf(&b), [t[2], t[3], t[1]]);
        assert!(b.stow_tree(t[1], Stow::History, &[]).unwrap().is_some());
        assert_eq!(shelf(&b), [t[2], t[3]]);
        let tabs: Vec<TreeId> = b
            .tree_states()
            .unwrap()
            .iter()
            .filter(|s| s.place().is_tab())
            .map(|s| s.root)
            .collect();
        assert_eq!(tabs, [t[0]]);
    }
    #[test]
    fn stow_never_lands_where_the_owners_own_move_would() {
        // The window rests in a tree that is already in History, and the last tab goes.
        let stranded = || {
            let mut b = browser();
            let t = roots(&mut b, 2);
            b.place_tree(t[0], Move::History).unwrap();
            show(&b, t[0].root());
            (b, t)
        };
        let (mut b, t) = stranded();
        assert_eq!(b.place_tree(t[1], Move::History).unwrap(), Landing::Start);
        assert_eq!(b.current_id().unwrap(), None);
        let (mut b, t) = stranded();
        b.stow_tree(t[1], Stow::History, &[]).unwrap().unwrap();
        assert_eq!(b.current_id().unwrap(), Some(t[0].root()));
    }
    #[test]
    fn stowing_a_tree_that_is_already_there_moves_nothing() {
        let mut b = browser();
        let t = roots(&mut b, 4);
        b.place_tree(t[1], Move::Shelf(Slot::End)).unwrap();
        b.place_tree(t[2], Move::Shelf(Slot::End)).unwrap();
        b.stow_tree(t[3], Stow::History, &[]).unwrap().unwrap();
        let before = b.tree_states().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(3));
        assert!(b.stow_tree(t[3], Stow::History, &[]).unwrap().is_none());
        assert!(
            b.stow_tree(t[2], Stow::Saved, &[]).unwrap().is_none(),
            "a saved tree keeps its place on the shelf"
        );
        assert_eq!(b.tree_states().unwrap(), before);
        assert_eq!(shelf(&b), [t[1], t[2]]);
    }
    #[test]
    fn stow_refuses_a_tree_the_foreground_holds_or_another_device_has_open() {
        let mut b = browser();
        let t = roots(&mut b, 6);
        let id = |i: usize| t[i].root();
        let shown = page(&mut b, id(0));
        show(&b, shown);
        let loading = page(&mut b, id(1));
        let switching = page(&mut b, id(2));
        let playing = page(&mut b, id(4));
        let other = DeviceId(ulid::Ulid::new());
        b.connection
            .execute(
                "UPDATE tree_state SET holder=?2, place='elsewhere', position=NULL, pinned=0 WHERE root_id=?1",
                params![id(3).to_string(), other.to_string()],
            )
            .unwrap();
        let held = [
            (Held::Loading, loading),
            (Held::Switching, switching),
            (Held::Playing, playing),
        ];
        let unknown = TreeId(shown);
        let before = (b.tree_states().unwrap(), b.current_id().unwrap());
        for to in [Stow::History, Stow::Saved] {
            let refusal =
                |b: &mut Browser, tree| b.stow_tree(tree, to, &held).unwrap_err().to_string();
            assert_eq!(
                refusal(&mut b, t[0]),
                format!(
                    "The Canopy window rests on the tree {} now, and a command never changes \
                     where it rests.",
                    id(0)
                )
            );
            assert_eq!(
                refusal(&mut b, t[1]),
                format!(
                    "Canopy is opening a page of the tree {} now, and a command never changes \
                     where the screen is heading.",
                    id(1)
                )
            );
            assert_eq!(
                refusal(&mut b, t[2]),
                format!(
                    "Canopy is switching to or from a page of the tree {}, so try again in a \
                     moment.",
                    id(2)
                )
            );
            assert_eq!(
                refusal(&mut b, t[3]),
                format!(
                    "The tree {} is open on another device, so it cannot be put away from here.",
                    id(3)
                )
            );
            assert_eq!(
                refusal(&mut b, t[4]),
                format!(
                    "A page of the tree {} is playing sound, and a command never stops what \
                     the user is listening to.",
                    id(4)
                )
            );
            assert_eq!(
                refusal(&mut b, unknown),
                format!("Canopy has no tree {shown}.")
            );
            assert_eq!((b.tree_states().unwrap(), b.current_id().unwrap()), before);
        }
        assert!(b.stow_tree(t[5], Stow::History, &held).unwrap().is_some());
    }
    #[test]
    fn a_saved_tree_open_on_another_device_stays_saved_and_is_not_closed_from_here() {
        let mut b = browser();
        let t = roots(&mut b, 1);
        let other = DeviceId(ulid::Ulid::new());
        b.connection
            .execute(
                "UPDATE tree_state SET holder=?2, place='elsewhere', position=NULL, pinned=0 WHERE root_id=?1",
                params![t[0].root().to_string(), other.to_string()],
            )
            .unwrap();
        b.place_tree(t[0], Move::Shelf(Slot::First)).unwrap();
        let before = b.tree_states().unwrap();
        assert_eq!(place_of(&b, t[0]).open_elsewhere(), Some(other));
        assert!(b.stow_tree(t[0], Stow::Saved, &[]).unwrap().is_none());
        assert!(b
            .stow_tree(t[0], Stow::History, &[])
            .unwrap_err()
            .to_string()
            .contains("is open on another device"));
        assert_eq!(b.tree_states().unwrap(), before);
    }
    #[test]
    fn shelf_reorder_writes_one_row() {
        let mut b = browser();
        let t = roots(&mut b, 5);
        for tree in &t {
            b.place_tree(*tree, Move::Shelf(Slot::End)).unwrap();
        }
        let shelf_order = |b: &Browser| -> Vec<TreeId> {
            b.tree_states()
                .unwrap()
                .into_iter()
                .filter(|s| matches!(s.place(), Place::Shelf { .. }))
                .map(|s| s.root)
                .collect()
        };
        assert_eq!(shelf_order(&b), t);

        let shelf_keys = |b: &Browser| -> Vec<(String, Option<String>)> {
            let mut stmt = b
                .connection
                .prepare("SELECT root_id, shelf_key FROM tree_state ORDER BY root_id")
                .unwrap();
            stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
                .collect::<rusqlite::Result<_>>()
                .unwrap()
        };

        let keys_before = shelf_keys(&b);
        let before = b.connection.total_changes();
        b.place_tree(t[3], Move::Shelf(Slot::First)).unwrap();
        // One tree_state row updated plus one sync_state clock step and one sync_ledger upsert.
        assert_eq!(b.connection.total_changes() - before, 3);
        assert_eq!(
            keys_before
                .iter()
                .zip(shelf_keys(&b).iter())
                .filter(|(a, b)| a != b)
                .count(),
            1
        );
        assert_eq!(shelf_order(&b), vec![t[3], t[0], t[1], t[2], t[4]]);

        let keys_before = shelf_keys(&b);
        let before = b.connection.total_changes();
        b.place_tree(t[4], Move::Shelf(Slot::Before(t[1]))).unwrap();
        assert_eq!(b.connection.total_changes() - before, 3);
        assert_eq!(
            keys_before
                .iter()
                .zip(shelf_keys(&b).iter())
                .filter(|(a, b)| a != b)
                .count(),
            1
        );
        assert_eq!(shelf_order(&b), vec![t[3], t[0], t[4], t[1], t[2]]);

        let keys_before = shelf_keys(&b);
        let before = b.connection.total_changes();
        b.place_tree(t[3], Move::Shelf(Slot::End)).unwrap();
        assert_eq!(b.connection.total_changes() - before, 3);
        assert_eq!(
            keys_before
                .iter()
                .zip(shelf_keys(&b).iter())
                .filter(|(a, b)| a != b)
                .count(),
            1
        );
        assert_eq!(shelf_order(&b), vec![t[0], t[4], t[1], t[2], t[3]]);
    }
    #[test]
    fn midpoint_and_shelf_key_never_tie_or_prefix() {
        let mut state: u64 = 0x5eed_cafe_1234_5678;
        let mut next = || -> usize {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            (state >> 33) as usize
        };
        for _round in 0..30 {
            let mut keys: Vec<String> = Vec::new();
            for _ in 0..200 {
                let slot = next() % (keys.len() + 1);
                let left = slot.checked_sub(1).map(|i| keys[i].as_str());
                let right = keys.get(slot).map(String::as_str);
                let m = midpoint(left.unwrap_or(""), right);
                if let Some(r) = right {
                    assert!(!r.starts_with(&m), "midpoint {m} is a prefix of {r}");
                }
                assert!(!m.ends_with('0'));
                let k = shelf_key(left, right).0;
                assert!(left.is_none_or(|l| l < k.as_str()));
                assert!(right.is_none_or(|r| k.as_str() < r));
                assert!(!k.ends_with('0'));
                keys.insert(slot, k);
            }
        }
    }
    #[test]
    fn local_event_readers_ignore_remote_arrivals() {
        let mut b = browser();
        let t = roots(&mut b, 3);
        let child_a = page(&mut b, t[0].root());
        let child_b = page(&mut b, t[0].root());
        let remote = DeviceId(ulid::Ulid::new()).to_string();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,kind,at) VALUES(?1,'new',10)",
                [t[1].root().to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,from_visit_id,kind,at) VALUES(?1,?2,'new',20)",
                params![child_a.to_string(), t[0].root().to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,from_visit_id,kind,at) VALUES(?1,?2,'return',30)",
                params![t[0].root().to_string(), child_a.to_string()],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,device,kind,at) VALUES(?1,?2,'new',5)",
                params![t[2].root().to_string(), &remote],
            )
            .unwrap();
        b.connection
            .execute(
                "INSERT INTO visit_events(visit_id,device,kind,at) VALUES(?1,?2,'new',40)",
                params![child_b.to_string(), &remote],
            )
            .unwrap();
        b.connection
            .execute(
                "UPDATE session SET current_id=?1",
                [t[0].root().to_string()],
            )
            .unwrap();

        let forest = crate::forest::ForestProjection::from_snapshot(
            b.snapshot().unwrap(),
            b.tree_states().unwrap(),
        )
        .unwrap();
        assert_eq!(b.last_event_tree(&forest).unwrap(), Some(t[0]));
        assert_eq!(b.previous_tree().unwrap(), Some(t[1]));
        assert_eq!(b.forward(&forest, t[0].root()).unwrap(), Some(child_a));
        assert_eq!(b.recent_pages(&forest, 5).unwrap(), vec![child_a]);
        let showings = b.showings().unwrap();
        assert_eq!(showings.times(child_a), 1);
        assert_eq!(showings.times(child_b), 0);
        assert_eq!(
            b.place_tree(t[0], Move::History).unwrap(),
            Landing::Restore(t[1].root())
        );
        let arrivals = b.arrivals(&forest, 0).unwrap();
        assert_eq!(arrivals[0].visit, t[2].root());
        assert_eq!(arrivals.last().unwrap().visit, child_b);
    }

    #[test]
    fn migration_20_fresh_and_historical_upgrades_succeed() {
        let fresh = browser();
        assert_eq!(
            fresh
                .connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            24
        );
        let root = VisitId(ulid::Ulid::new());
        assert!(fresh
            .connection
            .execute(
                "INSERT INTO visits(id, url, title, created_at, opened_at, seat, seat_at)
                 VALUES (?1, 'https://bad.test/', 'Bad', 1, 1, 'bogus', 1)",
                [root.to_string()],
            )
            .is_err());
        fresh.ledger_check().unwrap();

        for (fixture, version_label) in [
            (include_str!("../../tests/fixtures/schema-v8.sql"), "v8"),
            (include_str!("../../tests/fixtures/schema-v14.sql"), "v14"),
        ] {
            let c = Connection::open_in_memory().unwrap();
            c.execute_batch(fixture).unwrap();
            let tab_root = VisitId(ulid::Ulid::new());
            let settled_root = VisitId(ulid::Ulid::new());
            c.execute(
                "INSERT INTO visits(id, url, title, created_at, opened_at) VALUES (?1, 'https://tab.test/', 'Tab', 100, 110)",
                [tab_root.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO visits(id, url, title, created_at, opened_at) VALUES (?1, 'https://hist.test/', 'Hist', 100, 120)",
                [settled_root.to_string()],
            )
            .unwrap();
            c.execute(
                "INSERT INTO tree_state(root_id, last_visit_id, settled_at) VALUES (?1, ?1, NULL), (?2, ?2, 200)",
                params![tab_root.to_string(), settled_root.to_string()],
            )
            .unwrap();
            let b = Browser::with_connection(c).unwrap();
            assert_eq!(
                b.connection
                    .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                    .unwrap(),
                24,
                "{version_label} must upgrade to schema 24"
            );
            assert_eq!(
                b.visit(tab_root).unwrap().seat,
                Some(super::super::SeatMark {
                    seat: super::super::Seat::Active,
                    since: 110,
                }),
                "{version_label} tab rest must be seated Active"
            );
            assert_eq!(
                b.visit(settled_root).unwrap().seat,
                None,
                "{version_label} settled tree root must not be seated"
            );
            b.ledger_check().unwrap();
        }
    }

    #[test]
    fn migration_20_v19_preserves_opaque_seat_and_backfills_without_clearing_later() {
        use super::super::{Seat, SeatMark};

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("v19.sqlite3");
        let mut b = Browser::open(&path).unwrap();
        let t = roots(&mut b, 4);
        let tab_root = t[0].root();
        let shelf_root = t[1].root();
        let history_root = t[2].root();
        let opaque_pinned_root = t[3].root();

        let kept_child = page(&mut b, tab_root);
        let older_opened = page(&mut b, tab_root);
        let settled_kept = page(&mut b, tab_root);
        let opaque_archived = page(&mut b, tab_root);
        let opaque_unknown = page(&mut b, tab_root);
        let queued = b
            .queue_link(
                tab_root,
                url::Url::parse("https://queued.test/").unwrap(),
                super::super::SourceContext {
                    page_url: url::Url::parse("https://example.org/0").unwrap(),
                    citation_url: None,
                    link_text: "Queued".to_owned(),
                    excerpt: String::new(),
                },
            )
            .unwrap();

        b.place_tree(t[1], Move::Shelf(Slot::End)).unwrap();
        b.place_tree(t[2], Move::History).unwrap();
        for id in [kept_child, settled_kept, opaque_archived] {
            b.connection
                .execute(
                    "UPDATE visits SET later_at = 2500 WHERE id = ?1",
                    [id.to_string()],
                )
                .unwrap();
        }
        b.put_away_branches(&[settled_kept]).unwrap();
        show(&b, shelf_root);

        let kept_later = b.visit(kept_child).unwrap().later_at.unwrap();
        let tab_opened = b.visit(tab_root).unwrap().opened_at.unwrap();
        let shelf_opened = b.visit(shelf_root).unwrap().opened_at.unwrap();

        legacy_19(&b.connection);

        let peer = DeviceId(ulid::Ulid::new());
        for (visit, val, ms) in [
            (opaque_pinned_root, "[\"pinned\",5000]", 5000i64),
            (opaque_archived, "null", 5100),
            (opaque_unknown, "[\"snoozed\",5200]", 5200),
        ] {
            b.connection
                .execute(
                    "INSERT INTO sync_ledger(entity, field, value, stamp_ms, stamp_n, stamp_dev, stamp_cut, out_seq, mine)
                     VALUES (?1, 'seat', ?2, ?3, 0, ?4, 0, NULL, 0)",
                    params![format!("p:{visit}"), val, ms, peer.to_string()],
                )
                .unwrap();
        }
        b.connection
            .execute(
                "UPDATE sync_state SET hlc_ms = MAX(hlc_ms, 5200) WHERE singleton = 1",
                [],
            )
            .unwrap();
        drop(b);

        let upgraded = Browser::open(&path).unwrap();
        assert_eq!(
            upgraded
                .connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            24
        );
        assert_eq!(
            upgraded.visit(opaque_pinned_root).unwrap().seat,
            Some(SeatMark {
                seat: Seat::Pinned,
                since: 5000,
            })
        );
        assert_eq!(upgraded.visit(opaque_archived).unwrap().seat, None);
        assert_eq!(upgraded.visit(opaque_unknown).unwrap().seat, None);
        assert_eq!(
            upgraded.visit(kept_child).unwrap().seat,
            Some(SeatMark {
                seat: Seat::Active,
                since: kept_later,
            })
        );
        assert_eq!(
            upgraded.visit(kept_child).unwrap().later_at,
            Some(kept_later),
            "passive v20 upgrade must not clear later_at"
        );
        assert_eq!(
            upgraded.visit(tab_root).unwrap().seat,
            Some(SeatMark {
                seat: Seat::Active,
                since: tab_opened,
            })
        );
        assert_eq!(
            upgraded.visit(shelf_root).unwrap().seat,
            Some(SeatMark {
                seat: Seat::Active,
                since: shelf_opened,
            }),
            "session.current_id must be seated Active even in a shelf tree"
        );
        assert_eq!(upgraded.visit(older_opened).unwrap().seat, None);
        assert_eq!(upgraded.visit(settled_kept).unwrap().seat, None);
        assert_eq!(upgraded.visit(history_root).unwrap().seat, None);
        assert_eq!(upgraded.visit(queued).unwrap().seat, None);

        let stamp_of = |visit: VisitId| -> Option<(String, i64, u32)> {
            upgraded
                .connection
                .query_row(
                    "SELECT value, stamp_ms, stamp_n FROM sync_ledger
                     WHERE entity = ?1 AND field = 'seat'",
                    [format!("p:{visit}")],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()
                .unwrap()
        };
        assert_eq!(
            stamp_of(opaque_pinned_root),
            Some(("[\"pinned\",5000]".to_owned(), 5000, 0))
        );
        assert_eq!(
            stamp_of(opaque_archived),
            Some(("null".to_owned(), 5100, 0))
        );
        assert_eq!(
            stamp_of(opaque_unknown),
            Some(("[\"snoozed\",5200]".to_owned(), 5200, 0))
        );
        assert_eq!(
            stamp_of(kept_child),
            Some((format!("[\"active\",{kept_later}]"), 0, 0))
        );
        assert_eq!(stamp_of(older_opened), None);
        assert_eq!(stamp_of(settled_kept), None);
        assert_eq!(stamp_of(queued), None);

        upgraded.ledger_check().unwrap();
    }
}
