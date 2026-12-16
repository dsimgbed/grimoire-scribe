//! Anki review inside the editor (fork). Task 7 builds the real mode here; for now `anki_review_start` only
//! records which deck was asked for, so the deck list (anki_decks.rs, library.rs) has somewhere to hand off to
//! and a scenario can read `editor.mode` (`anki` once a review was started) and `editor.anki.deck` / `.deck_name`.

use super::*;
use std::cell::RefCell;

thread_local! {
    static REQUEST: RefCell<Option<(i64, String)>> = const { RefCell::new(None) };
}

/// The deck list's hand-off: review `deck_id` (named `deck_name`, `A::B` in full).
pub fn anki_review_start(_a: &mut App, deck_id: i64, deck_name: &str) {
    REQUEST.with(|r| *r.borrow_mut() = Some((deck_id, deck_name.to_string())));
}

/// `editor.mode`, `editor.anki.deck`, `editor.anki.deck_name`: None for any other key, or before a review was asked for.
pub fn anki_probe(key: &str) -> Option<String> {
    REQUEST.with(|r| {
        let r = r.borrow();
        let (id, name) = r.as_ref()?;
        match key {
            "mode" => Some("anki".to_string()),
            "anki.deck" => Some(id.to_string()),
            "anki.deck_name" => Some(name.clone()),
            _ => None,
        }
    })
}
