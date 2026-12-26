use canopy::{forest::Dot, map, views};

use super::{BrowserError, MobileBrowser, PageId, TabKind, TreeId};

#[uniffi::export]
impl MobileBrowser {
    /// The map of the tree on screen, or of its whole session.
    pub fn flow(&self) -> Result<Option<FlowMap>, BrowserError> {
        // Only the scale depends on the room, and the phone picks its own.
        let room = map::Room {
            width: 1.0,
            height: 1.0,
        };
        let layout = self.lock()?.flow(room)?;
        let Some(views::SessionMap { session, map, tabs }) = layout() else {
            return Ok(None);
        };
        let views = self.lock()?;
        let cards = map.cards.into_iter().map(|card| {
            let mut card = FlowCard::new(tabs.contains(&card.visit), card);
            match card.kind {
                TabKind::Web => {}
                TabKind::Note => {
                    let versions = views.note_versions(card.visit.clone().parse()?)?;
                    card.excerpt = versions.first().and_then(|note| excerpt(&note.text));
                }
                TabKind::Image => {
                    let image = views.image_tab(card.visit.clone().parse()?)?;
                    let picture = image.preview.or(image.original);
                    card.picture = picture.map(|p| p.to_string_lossy().into_owned());
                }
            }
            Ok(card)
        });
        Ok(Some(FlowMap {
            tree: map.tree.into(),
            session,
            cards: cards.collect::<Result<_, BrowserError>>()?,
        }))
    }
}

/// What a note says first below its title.
fn excerpt(text: &str) -> Option<String> {
    let lines = text.trim_start().lines().skip(1).map(|line| {
        let line = line.trim();
        ["- [ ]", "- [x]", "- [X]"]
            .iter()
            .find_map(|task| line.strip_prefix(task))
            .map_or(line, str::trim_start)
    });
    let shown: Vec<_> = lines.filter(|line| !line.is_empty()).take(3).collect();
    if shown.is_empty() {
        return None;
    }
    Some(shown.join("\n").chars().take(120).collect())
}

#[derive(uniffi::Record)]
pub struct FlowMap {
    pub tree: TreeId,
    /// The name of the session the map shows, if the tree is in one.
    pub session: Option<String>,
    pub cards: Vec<FlowCard>,
}

#[derive(uniffi::Record)]
pub struct FlowCard {
    pub visit: PageId,
    pub tree: TreeId,
    /// Whether the page is open as a tab.
    pub open: bool,
    pub parent: Option<PageId>,
    /// How many cards lead to this one.
    pub depth: f64,
    /// Where it is across the map, with neighbouring cards at least 1 apart.
    pub row: f64,
    pub label: String,
    pub kind: TabKind,
    pub icon_site: String,
    pub excerpt: Option<String>,
    /// The file of an image tab's picture.
    pub picture: Option<String>,
    pub waiting: bool,
    pub here: bool,
    pub on_path: bool,
}

impl FlowCard {
    fn new(open: bool, card: map::FlowCard) -> Self {
        let at = card.rect.origin;
        Self {
            visit: card.visit.into(),
            tree: card.tree.into(),
            open,
            parent: card.parent.map(Into::into),
            depth: (at.y - map::TOP_PAD) / map::ROW_STRIDE,
            row: at.x / map::COLUMN_STRIDE,
            label: card.label,
            kind: card.kind.into(),
            icon_site: card.icon_site,
            excerpt: None,
            picture: None,
            waiting: matches!(card.dot, Some(Dot::Queued { .. })),
            here: card.here,
            on_path: card.on_path,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_excerpt_is_what_a_note_says_first_below_its_title() {
        let said = |text| excerpt(text);
        assert_eq!(said("Shelf sizes"), None);
        assert_eq!(said("Shelf sizes\n\n"), None);
        assert_eq!(
            said("\nShelf sizes\n\n  Two oak shelves.\nMore"),
            Some("Two oak shelves.\nMore".into())
        );
        assert_eq!(
            said("Shelf sizes\n- [x] Measure\n- [ ]\n- [ ] Paint\nHang\nTidy up"),
            Some("Measure\nPaint\nHang".into())
        );
    }
}
