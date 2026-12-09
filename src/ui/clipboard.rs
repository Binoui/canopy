use std::{cell::Cell, rc::Rc, time::Duration};

use crate::secret::Secret;

const SECRET_TTL: Duration = Duration::from_secs(30);
const TARGET_TEXT: u32 = 1;
const TARGET_HINT: u32 = 2;
const HINT_ATOM: &str = "x-kde-passwordManagerHint";

struct SecretGuard {
    secret: Secret,
    generation: u64,
    owned: Rc<Cell<Option<u64>>>,
}

impl Drop for SecretGuard {
    fn drop(&mut self) {
        if self.owned.get() == Some(self.generation) {
            self.owned.set(None);
        }
    }
}

/// Serves copied passwords on demand via GTK clipboard ownership and clears them once expired.
pub struct SecretClipboard {
    clipboard: gtk::Clipboard,
    generation: Cell<u64>,
    owned: Rc<Cell<Option<u64>>>,
}

impl SecretClipboard {
    pub fn new() -> Self {
        Self {
            clipboard: gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD),
            generation: Cell::new(0),
            owned: Rc::new(Cell::new(None)),
        }
    }

    pub fn copy_secret(&self, secret: Secret) -> bool {
        self.copy_secret_for(secret, SECRET_TTL)
    }

    pub fn copy_secret_for(&self, secret: Secret, ttl: Duration) -> bool {
        let generation = self.generation.get().wrapping_add(1);
        self.generation.set(generation);
        self.owned.set(Some(generation));

        let targets = [
            gtk::TargetEntry::new("UTF8_STRING", gtk::TargetFlags::empty(), TARGET_TEXT),
            gtk::TargetEntry::new(
                "text/plain;charset=utf-8",
                gtk::TargetFlags::empty(),
                TARGET_TEXT,
            ),
            gtk::TargetEntry::new(HINT_ATOM, gtk::TargetFlags::empty(), TARGET_HINT),
        ];

        let guard = SecretGuard {
            secret,
            generation,
            owned: self.owned.clone(),
        };

        let ok = self
            .clipboard
            .set_with_data(&targets, move |_clipboard, selection, info| match info {
                TARGET_TEXT => {
                    selection.set_text(guard.secret.expose());
                }
                TARGET_HINT => {
                    selection.set(&gdk::Atom::intern(HINT_ATOM), 8, b"secret");
                }
                _ => {}
            });

        if !ok {
            if self.owned.get() == Some(generation) {
                self.owned.set(None);
            }
            return false;
        }

        let clipboard = self.clipboard.clone();
        let owned = self.owned.clone();
        glib::timeout_add_local_once(ttl, move || {
            if owned.get() == Some(generation) {
                clipboard.clear();
            }
        });
        true
    }

    pub fn copy_text(&self, text: &str) {
        self.clipboard.set_text(text);
    }

    pub fn is_owned(&self) -> bool {
        self.owned.get().is_some()
    }

    pub fn clear_if_owned(&self) {
        if self.owned.get().is_some() {
            self.clipboard.clear();
        }
    }
}

impl Default for SecretClipboard {
    fn default() -> Self {
        Self::new()
    }
}
