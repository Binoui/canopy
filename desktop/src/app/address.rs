use std::ops::Range;

#[derive(Default)]
pub struct Address {
    text: String,
    caret: usize,
    anchor: usize,
}

fn single_line(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{2028}' | '\u{2029}')
}

impl Address {
    pub fn selected(mut text: String) -> Self {
        text.retain(single_line);
        Self {
            caret: text.len(),
            anchor: 0,
            text,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub fn insert(&mut self, text: &str) {
        let selection = self.selection();
        let text: String = text.chars().filter(|&c| single_line(c)).collect();
        self.caret = selection.start + text.len();
        self.anchor = self.caret;
        self.text.replace_range(selection, &text);
    }

    pub fn key(&mut self, key: &str, shift: bool) -> bool {
        let selection = self.selection();
        let previous = || self.text.floor_char_boundary(self.caret.saturating_sub(1));
        let next = || self.text.ceil_char_boundary(self.caret + 1);
        self.caret = match key {
            "left" if !shift && !selection.is_empty() => selection.start,
            "right" if !shift && !selection.is_empty() => selection.end,
            "left" => previous(),
            "right" => next(),
            "home" => 0,
            "end" => self.text.len(),
            "select-all" => {
                self.anchor = 0;
                self.caret = self.text.len();
                return true;
            }
            "backspace" | "delete" => {
                if selection.is_empty() {
                    self.anchor = if key == "backspace" {
                        previous()
                    } else {
                        next()
                    };
                }
                self.insert("");
                return true;
            }
            _ => return false,
        };
        if !shift {
            self.anchor = self.caret;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::Address;

    #[test]
    fn paste_replaces_selection_and_keeps_one_line() {
        let mut a = Address::selected("old".into());
        assert_eq!(a.selection(), 0..3);
        a.insert("a\r\n🦀\t\u{2028}b");
        assert_eq!(a.text(), "a🦀b");
        assert_eq!(a.selection(), 6..6);
        assert!(a.key("select-all", false));
        a.insert("new");
        assert_eq!(a.text(), "new");
    }

    #[test]
    fn shift_can_cross_the_anchor_and_replace_backwards() {
        let mut a = Address::selected("é中z".into());
        a.key("home", false);
        a.key("right", false);
        a.key("end", true);
        assert_eq!(a.selection(), 2..6);
        a.key("home", true);
        assert_eq!(a.selection(), 0..2);
        a.insert("🦀");
        assert_eq!(a.text(), "🦀中z");
        assert_eq!(a.selection(), 4..4);
    }

    #[test]
    fn arrows_collapse_selections_at_the_corresponding_edge() {
        let mut a = Address::selected("a🦀b".into());
        a.key("left", false);
        a.key("right", true);
        a.key("right", true);
        assert_eq!(a.selection(), 0..5);
        a.key("right", false);
        assert_eq!(a.selection(), 5..5);
        a.key("left", true);
        a.key("left", false);
        assert_eq!(a.selection(), 1..1);
    }

    #[test]
    fn deletion_respects_utf8_boundaries_and_stops_at_the_edges() {
        let mut a = Address::selected("é🦀中".into());
        a.key("end", false);
        a.key("delete", false);
        a.key("left", false);
        a.key("backspace", false);
        assert_eq!(a.text(), "é中");
        a.key("delete", false);
        a.key("home", false);
        a.key("backspace", false);
        assert_eq!(a.text(), "é");
        a.key("end", true);
        assert!(!a.key("enter", false));
        assert_eq!(a.selection(), 0..2);
        a.key("delete", false);
        assert_eq!(a.text(), "");
        assert_eq!(a.selection(), 0..0);
    }
}
