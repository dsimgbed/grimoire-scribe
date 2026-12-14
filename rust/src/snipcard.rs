//! snipcard.rs: the pinned snip card (fork: Snip; filled in Task 5).

use crate::util::Rect;

#[derive(Clone, Debug, Default)]
pub struct SnipCard {
    pub rect: Rect,
}
