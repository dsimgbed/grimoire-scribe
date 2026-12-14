//! snipsheet.rs: the Snips tray and viewer (fork: Snip; filled in Task 4).

#[derive(Clone, Debug, Default)]
pub struct SnipSheet {
    pub open: bool,
    pub viewer: bool,
}
