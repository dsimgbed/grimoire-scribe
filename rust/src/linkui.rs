//! Link to Napture on the Kindle's side (grimoire-link/2, docs/LINK-PROTOCOL.md): the pairing card, the paired
//! computers, and the two questions a paired computer can bring (a PDF it offers, to import or not; a wish to watch
//! the screen, to allow or not).
//!
//! Each sheet is the app's, not a screen's, as the quick settings panel is (quick.rs): its contacts come before the
//! screen's, and app_flush overlays it for the present and puts the screen's own pixels back afterwards, so a question
//! comes up over the home screen, Settings, an app or a notebook alike, and going leaves the screen as it was. It is
//! overlaid after Live view's copy of the present is taken: nothing of a sheet is streamed, and Live view's state is
//! LIVE_PAIRING while the card is up (link::pair_card_open sets it).
//!
//! The card is opened by Settings > Pair a computer only. It shows the number and the computer's name together, only
//! after the computer revealed its part, and says to confirm only if the computer shows the same number; its Confirm
//! takes input about 1 s after the number appears (link::PairCard::confirm_ready). The number is drawn on the card and
//! nowhere else: never in a toast or the log, and Live view never streams it (the simulator's scenarios read it
//! through linkui_probe).
//!
//! The questions come up by themselves, one at a time, never under a contact: a computer's ask to watch at the next
//! lift of the pen or finger, a PDF only after QUIET_MS without input. Their buttons take input about 1 s after they
//! appear (link.rs counts it from the first call that returns the question, so a question is fetched only when it is
//! about to be shown). A key never says yes: Esc and Back answer no, Enter does nothing.
//!
//! While a computer watches through the link, Live view's own chip shows it, as for a browser watching through Share
//! (app.rs live_chip), and Stop on Share's Live view card ends it (link::live_stop_on_kindle); this module draws
//! nothing of its own for it.
//!
//! The link's state is link.rs's (section 14.1's calls); this module only shows it and passes the user's answers back.

use crate::link::{self, LiveQuestion, PairCard, PairFailure, PairPhase, PairRefusal, PeerInfo, PushQuestion};
use crate::prelude::*;

/// Input-free time before a PDF's question comes up over what the user is doing.
pub const QUIET_MS: u32 = 1500;

const H_CANCEL: i32 = 1;
const H_DONE: i32 = 2;
const H_IMPORT: i32 = 3;
const H_PDF_NO: i32 = 4;
const H_ALLOW: i32 = 5;
const H_LIVE_NO: i32 = 6;
const H_FORGET: i32 = 7;
const H_FORGET_ALL: i32 = 8;
const H_FORGET_ALL_YES: i32 = 9;
const H_FORGET_ALL_NO: i32 = 10;
const H_MORE: i32 = 11;
const H_CONFIRM: i32 = 12;

/// The sheet up, if any.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Sheet {
    #[default]
    None,
    /// Settings > Pair a computer
    Card,
    /// Settings > Paired computers
    Peers,
    /// Forget all's question, over Paired computers
    ForgetAll,
    /// a paired computer's PDF, waiting for Import or Decline
    Pdf(PushQuestion),
    /// a paired computer's wish to watch, waiting for Allow or Don't allow
    Live(LiveQuestion),
}

/// The link's sheets and what they show.
#[derive(Default)]
pub struct LinkUi {
    sheet: Sheet,
    rect: Rect,
    hits: HitList,
    /// the pixels the sheet covers for the present under way
    under: Canvas,
    /// what the card shows, as drawn
    card: Option<PairCard>,
    /// Paired computers' list as drawn, and its page
    peers: Vec<PeerInfo>,
    page: usize,
    /// the row a contact on the sheet came down on, and whether it came before the sheet was seen (app_asked_seen)
    down: Option<(i32, i32)>,
    swallow: bool,
    /// the time the question's frame reached the panel was given to the link (link::question_seen)
    seen_told: bool,
    /// a pen or finger is down (seen before any screen): no question comes up under it
    contact: bool,
    /// the device's name was given to the link
    named: bool,
}

/// A name from the network as a sheet shows it: control characters gone, at most `max` characters ("..." after).
fn shown_name(name: &str, max: usize) -> String {
    let clean: String = name.chars().filter(|c| !c.is_control()).collect();
    let clean = clean.trim();
    if clean.chars().count() <= max {
        return clean.to_string();
    }
    format!("{}...", clean.chars().take(max.saturating_sub(1)).collect::<String>())
}

/// A date as Paired computers shows it (2026-12-08), from unix seconds.
fn date_text(t: i64) -> String {
    let tm = local_tm(t);
    format!("{:04}-{:02}-{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday)
}

/// A paired computer's second line: when it paired and when it was last seen, as far as they are known.
fn peer_line(p: &PeerInfo) -> String {
    match (p.paired_s > 0, p.last_seen_s > 0) {
        // TRANSLATORS: Settings > Paired computers, the small line under a computer's name: the day it paired with this
        // Kindle and the day it last reached it (dates as 2026-12-08). About 1000 px at 36 px.
        (true, true) => cformat!(tr("Paired %s, last seen %s"), date_text(p.paired_s).as_str(), date_text(p.last_seen_s).as_str()),
        // TRANSLATORS: Settings > Paired computers, the small line under a computer's name: the day it paired with this
        // Kindle (as 2026-12-08); it has not reached the Kindle since.
        (true, false) => cformat!(tr("Paired %s"), date_text(p.paired_s).as_str()),
        // TRANSLATORS: Settings > Paired computers, the small line under a computer's name: the day it last reached
        // this Kindle (as 2026-12-08).
        (false, true) => cformat!(tr("Last seen %s"), date_text(p.last_seen_s).as_str()),
        (false, false) => String::new(),
    }
}

/// Whether a sheet of the link is up.
pub fn is_open(a: &App) -> bool {
    a.linkui.sheet != Sheet::None
}

/// For app.rs's tests: a computer's ask to watch is on the screen (`up`), or no sheet is.

/// The toast after Forget or Forget all when the list could not be saved yet: the computers are forgotten now, and
/// the list is saved again until it takes the change (a restart before that would bring them back).
fn not_saved_text() -> &'static str {
    // TRANSLATORS: a toast after Forget or Forget all on Settings > Paired computers when the list could not be saved:
    // the computers are forgotten now, and Grimoire tries to save the list again.
    tr("Forgotten, but not saved yet. Grimoire will try again.")
}

#[cfg(test)]
pub(crate) fn test_sheet_up(a: &mut App, up: bool) {
    a.linkui.sheet = if up {
        Sheet::Live(LiveQuestion { serial: 1, peer: link::PeerId([0; 16]), peer_name: "Desk".to_string(), left_ms: 30_000, ready: true })
    } else {
        Sheet::None
    };
}

// --- Layout -------------------------------------------------------------------------------------------------------

const ROW_H: f32 = 140.0;
const GAP: f32 = 20.0;
const PEER_H: f32 = 150.0;
/// The card's body above its two button rows.
const CARD_BODY: f32 = 520.0;

/// The rows of Paired computers one page holds (at least one).
fn peers_per_page(ah: i32) -> usize {
    let fixed = ui_px(120.0) + ui_px(72.0) + 2 * (ui_px(ROW_H) + ui_px(GAP));
    ((crate::library::sheet_room(ah) - fixed) / (ui_px(PEER_H) + ui_px(GAP))).max(1) as usize
}

/// The sheet's card for the screen as it is now.
fn sheet_rect(a: &App) -> Rect {
    let (aw, ah) = (a.w, a.h);
    let base = ui_px(120.0) + ui_px(72.0);
    let row = ui_px(ROW_H) + ui_px(GAP);
    let h = match &a.linkui.sheet {
        Sheet::None => return RECT_EMPTY,
        Sheet::Card => base + ui_px(CARD_BODY) + 2 * row,
        Sheet::ForgetAll => base + ui_px(200.0) + 2 * row,
        Sheet::Pdf(_) | Sheet::Live(_) => ui_px(72.0) + ui_px(330.0) + 2 * row,
        Sheet::Peers => {
            let n = a.linkui.peers.len();
            let per = peers_per_page(ah);
            let rows = if n == 0 { 0 } else if n <= per { n } else { per };
            let body = if n == 0 { ui_px(200.0) } else { rows as i32 * (ui_px(PEER_H) + ui_px(GAP)) };
            base + body + if n == 0 { row } else { 2 * row }
        }
    };
    crate::library::sheet_rect(aw, ah, h)
}

/// A button row as the Library's questions draw them: a frame, an icon and its label; the first of a question's
/// rows (`primary`) has the thick frame. A button not `ready` yet is drawn gray, and its tap does nothing.
fn button(c: &mut Canvas, hits: &mut HitList, r: Rect, id: i32, arg: i32, icon: IconKind, label: &str, primary: bool) {
    button_ex(c, hits, r, id, arg, icon, label, primary, true);
}

#[allow(clippy::too_many_arguments)]
fn button_ex(c: &mut Canvas, hits: &mut HitList, r: Rect, id: i32, arg: i32, icon: IconKind, label: &str, primary: bool, ready: bool) {
    let ink = if ready { 0 } else { 150 };
    ui_frame(c, r, ui_px(16.0), 255, true, 0);
    ui_frame(c, r, ui_px(16.0), ink, false, if primary { ui_px(6.0) } else { ui_px(3.0) });
    let side = r.h - ui_px(30.0);
    ui_icon(c, icon, Rect::new(r.x + ui_px(20.0), r.y + ui_px(15.0), side, side), ink);
    font_draw_left(c, FontFace::Bold, ui_text_size(), Rect::new(r.x + r.h + ui_px(10.0), r.y, r.w - r.h - ui_px(30.0), r.h), label, ink);
    hits_add(hits, r, id, arg);
}

/// Why an attempt ended, as the card says it.
fn failure_text(f: PairFailure) -> &'static str {
    match f {
        // TRANSLATORS: the pairing card after Cancel on the Kindle.
        PairFailure::Cancelled => tr("Pairing cancelled."),
        // TRANSLATORS: the pairing card after the computer cancelled the pairing (Napture's Cancel).
        PairFailure::CancelledOnComputer => tr("The computer cancelled the pairing."),
        // TRANSLATORS: the pairing card when the two sides' checks of the pairing did not agree: nothing was paired.
        // Up to three lines of about 1500 px at 44 px.
        PairFailure::Mismatch => tr("The pairing did not check out, so nothing was paired. Open Pair a computer to try again."),
        // TRANSLATORS: the pairing card once its two minutes passed without a pairing.
        PairFailure::Timeout => tr("The time to pair ran out. Open Pair a computer to try again."),
        // TRANSLATORS: the pairing card when a second computer asked to pair during the attempt: nothing was paired.
        PairFailure::AnotherComputer => tr("Another computer asked to pair at the same time, so nothing was paired. Try again."),
        // TRANSLATORS: the pairing card when this Kindle could not save the pairing (its storage).
        PairFailure::Storage => tr("This Kindle could not save the pairing. Try again."),
        PairFailure::Asleep | PairFailure::Off => tr("This pairing has ended. Open Pair a computer again to pair."),
    }
}

/// The card's words for what it shows (the number itself is drawn apart, big; it is never in this text).
fn card_text(card: &PairCard) -> String {
    let name = card.computer.as_deref().map(|n| shown_name(n, 48)).unwrap_or_default();
    match card.phase {
        // TRANSLATORS: the pairing card (Settings > Pair a computer) while it waits for a computer. Napture is the
        // desktop app's name. Up to four lines of about 1500 px at 44 px.
        PairPhase::Waiting | PairPhase::Closed => tr("On your computer, open Napture and pair with this Kindle. A number shows here and on the computer.").to_string(),
        // TRANSLATORS: the pairing card over the six-digit number shown big under it; %s is the computer's name as it
        // calls itself. Confirm pairs the two. Up to three lines of about 1500 px at 44 px.
        PairPhase::Comparing => cformat!(tr("Pair with %s? Confirm only if the computer shows the same number."), name.as_str()),
        // TRANSLATORS: the pairing card after Confirm on the Kindle, while it waits for Confirm on the computer.
        PairPhase::ConfirmedHere => tr("Confirmed on this Kindle. Now confirm on the computer.").to_string(),
        // TRANSLATORS: the pairing card once a computer paired; %s is the computer's name as it calls itself.
        PairPhase::Paired => cformat!(tr("Paired with %s."), name.as_str()),
        PairPhase::Failed(f) => failure_text(f).to_string(),
    }
}

/// What the card shows changed in a way that needs it drawn again (the time left alone does not).
fn card_changed(old: Option<&PairCard>, new: &PairCard) -> bool {
    old.is_none_or(|o| o.phase != new.phase || o.number != new.number || o.computer != new.computer || o.confirm_ready != new.confirm_ready)
}

fn draw(a: &mut App) {
    let rect = sheet_rect(a);
    let ah = a.h;
    let sheet = a.linkui.sheet.clone();
    let mut hits = HitList::default();
    let (rh, gap) = (ui_px(ROW_H), ui_px(GAP));
    let c = &mut a.screen;
    match &sheet {
        Sheet::None => return,
        Sheet::Card => {
            let card = a.linkui.card.clone().unwrap_or(PairCard { phase: PairPhase::Waiting, number: None, computer: None, left_ms: 0, confirm_ready: false });
            let inner = ui_sheet(c, rect, tr("Pair a computer"));
            let text = card_text(&card);
            let body = ui_px(CARD_BODY) - gap;
            if let Some(n) = card.number.as_ref() {
                font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect::new(inner.x, inner.y, inner.w, ui_px(200.0)), &text, 3, 0, true, 0);
                // (big, to compare from arm's length with the computer's screen)
                let big = Rect::new(inner.x, inner.y + ui_px(200.0), inner.w, body - ui_px(200.0));
                font_draw_centered(c, FontFace::Bold, ui_title_size() * 2.5, big, &n.text(), 0);
            } else {
                font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect::new(inner.x, inner.y, inner.w, body), &text, 5, 0, true, 0);
            }
            let r1 = Rect::new(inner.x, inner.y + ui_px(CARD_BODY), inner.w, rh);
            let r2 = Rect::new(inner.x, r1.y + rh + gap, inner.w, rh);
            match card.phase {
                PairPhase::Comparing => {
                    // TRANSLATORS: the pairing card's button that pairs this Kindle with the computer whose number is
                    // shown. About 600 px at 44 px in bold.
                    button_ex(c, &mut hits, r1, H_CONFIRM, 0, IconKind::Check, tr("Confirm"), true, card.confirm_ready);
                    // TRANSLATORS: the pairing card's button that closes it and ends the pairing.
                    button(c, &mut hits, r2, H_CANCEL, 0, IconKind::Close, tr("Cancel"), false);
                }
                PairPhase::Waiting | PairPhase::ConfirmedHere | PairPhase::Closed => button(c, &mut hits, r2, H_CANCEL, 0, IconKind::Close, tr("Cancel"), false),
                PairPhase::Paired | PairPhase::Failed(_) => button(c, &mut hits, r2, H_DONE, 0, IconKind::Check, tr("Done"), true),
            }
        }
        Sheet::Peers => {
            let inner = ui_sheet(c, rect, tr("Paired computers"));
            let peers = &a.linkui.peers;
            let mut y = inner.y;
            if peers.is_empty() {
                // TRANSLATORS: Settings > Paired computers with no computer paired. Up to two lines of about 1500 px at
                // 44 px.
                let none = tr("No computer is paired. Pair one with Pair a computer.");
                font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect::new(inner.x, y, inner.w, ui_px(200.0) - gap), none, 2, 0, true, 0);
                y += ui_px(200.0);
            } else {
                let per = peers_per_page(ah);
                let pages = peers.len().div_ceil(per);
                let page = a.linkui.page.min(pages - 1);
                for (i, p) in peers.iter().enumerate().skip(page * per).take(per) {
                    let row = Rect::new(inner.x, y, inner.w, ui_px(PEER_H));
                    let fw = ui_px(330.0);
                    let text = Rect::new(row.x + ui_px(10.0), row.y, row.w - fw - ui_px(30.0), row.h);
                    let line = peer_line(p);
                    let name = shown_name(&p.name, 64);
                    if line.is_empty() {
                        font_draw_wrapped_name(c, FontFace::Bold, ui_text_size(), text, &name, 1, 0);
                    } else {
                        font_draw_wrapped_name(c, FontFace::Bold, ui_text_size(), Rect::new(text.x, text.y, text.w, text.h * 3 / 5), &name, 1, 0);
                        font_draw_left(c, FontFace::Regular, ui_small_size(), Rect::new(text.x, text.y + text.h * 3 / 5, text.w, text.h * 2 / 5), &line, 0);
                    }
                    let forget = Rect::new(row.x + row.w - fw, row.y + ui_px(15.0), fw, row.h - ui_px(30.0));
                    // TRANSLATORS: Settings > Paired computers, the button on a computer's row that forgets it: it has to
                    // pair again to reach this Kindle. One word, about 200 px at 44 px in bold.
                    button(c, &mut hits, forget, H_FORGET, i as i32, IconKind::LinkOff, tr("Forget"), false);
                    y += ui_px(PEER_H) + gap;
                }
                let r = Rect::new(inner.x, y, inner.w, rh);
                if pages > 1 {
                    // TRANSLATORS: Settings > Paired computers, when they fill more than one page: the button that shows
                    // the next page; %d is the page shown, %d the pages there are ("Page 1 of 2").
                    let label = cformat!(tr("Page %d of %d"), page as i32 + 1, pages as i32);
                    let half = (r.w - gap) / 2;
                    // TRANSLATORS: Settings > Paired computers, the button that forgets every paired computer at once
                    // (it asks first).
                    button(c, &mut hits, Rect::new(r.x, r.y, half, r.h), H_FORGET_ALL, 0, IconKind::Trash, tr("Forget all"), false);
                    button(c, &mut hits, Rect::new(r.x + half + gap, r.y, half, r.h), H_MORE, 0, IconKind::Next, &label, false);
                } else {
                    button(c, &mut hits, r, H_FORGET_ALL, 0, IconKind::Trash, tr("Forget all"), false);
                }
                y += rh + gap;
            }
            button(c, &mut hits, Rect::new(inner.x, y, inner.w, rh), H_DONE, 0, IconKind::Check, tr("Done"), true);
        }
        Sheet::ForgetAll => {
            // TRANSLATORS: the question before Forget all forgets every computer paired through Napture.
            let inner = ui_sheet(c, rect, tr("Forget all paired computers?"));
            // TRANSLATORS: under Forget all's question: what it means. Up to two lines of about 1500 px at 44 px.
            let what = tr("Each computer has to pair again to reach this Kindle.");
            font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect::new(inner.x, inner.y, inner.w, ui_px(200.0) - gap), what, 2, 0, true, 0);
            let y = inner.y + ui_px(200.0);
            button(c, &mut hits, Rect::new(inner.x, y, inner.w, rh), H_FORGET_ALL_YES, 0, IconKind::Trash, tr("Forget all"), true);
            button(c, &mut hits, Rect::new(inner.x, y + rh + gap, inner.w, rh), H_FORGET_ALL_NO, 0, IconKind::Close, tr("Cancel"), false);
        }
        Sheet::Pdf(o) => {
            let inner = ui_sheet(c, rect, "");
            let q = pdf_ask(o);
            font_draw_wrapped(c, FontFace::Bold, ui_title_size(), Rect::new(inner.x, inner.y, inner.w, ui_px(230.0)), &q, 3, 0, true, 0);
            let size = crate::browser::size_label(o.size);
            font_draw_centered(c, FontFace::Regular, ui_text_size(), Rect::new(inner.x, inner.y + ui_px(230.0), inner.w, ui_px(100.0) - gap), &size, 0);
            let y = inner.y + ui_px(330.0);
            button_ex(c, &mut hits, Rect::new(inner.x, y, inner.w, rh), H_IMPORT, 0, IconKind::Pdf, tr("Import"), true, o.ready);
            // TRANSLATORS: the second answer to a PDF a paired computer offers: it is not sent. About 600 px at 44 px in
            // bold.
            button_ex(c, &mut hits, Rect::new(inner.x, y + rh + gap, inner.w, rh), H_PDF_NO, 0, IconKind::Close, tr("Decline"), false, o.ready);
        }
        Sheet::Live(q) => {
            let inner = ui_sheet(c, rect, "");
            let ask = live_ask(q);
            font_draw_wrapped(c, FontFace::Bold, ui_title_size(), Rect::new(inner.x, inner.y, inner.w, ui_px(200.0)), &ask, 2, 0, true, 0);
            // TRANSLATORS: under the question to watch the screen: the computer can only look, and while it does Live
            // view's small icon shows, as for a browser watching (beside a notebook's panel or in the top right
            // corner). Up to two lines of about 1500 px at 44 px.
            let only = tr("It can only watch: it cannot write or tap. The Live view icon shows while it does.");
            font_draw_wrapped(c, FontFace::Regular, ui_text_size(), Rect::new(inner.x, inner.y + ui_px(200.0), inner.w, ui_px(130.0) - gap), only, 2, 0, true, 0);
            let y = inner.y + ui_px(330.0);
            // TRANSLATORS: the first answer to a paired computer's wish to watch the screen. About 600 px at 44 px in bold.
            button_ex(c, &mut hits, Rect::new(inner.x, y, inner.w, rh), H_ALLOW, 0, IconKind::Eye, tr("Allow"), true, q.ready);
            // TRANSLATORS: the second answer to a paired computer's wish to watch the screen. About 600 px at 44 px in
            // bold.
            button_ex(c, &mut hits, Rect::new(inner.x, y + rh + gap, inner.w, rh), H_LIVE_NO, 0, IconKind::Close, tr("Don't allow"), false, q.ready);
        }
    }
    let u = &mut a.linkui;
    u.rect = rect;
    u.hits = hits;
}

/// The PDF question's words.
fn pdf_ask(o: &PushQuestion) -> String {
    // TRANSLATORS: the question when a computer paired through Napture offers a PDF: the computer's name, then the
    // file's name (cut short with "..." when long). Import puts it in the Library; Decline refuses it. Up to three
    // lines of about 1500 px at 44 px in bold.
    cformat!(tr("%s wants to send \"%s\". Import it?"), shown_name(&o.peer_name, 40).as_str(), shown_name(&o.name, 60).as_str())
}

/// The watch question's words.
fn live_ask(q: &LiveQuestion) -> String {
    // TRANSLATORS: the question when a computer paired through Napture asks to show this screen live (Live view); %s
    // is the computer's name. Up to two lines of about 1500 px at 44 px in bold.
    cformat!(tr("%s wants to watch this screen"), shown_name(&q.peer_name, 40).as_str())
}

// --- Showing and hiding -------------------------------------------------------------------------------------------

/// Puts `sheet` up in place of the one up (if any): both places are refreshed, and the new sheet has not been seen
/// yet (app_ask), so a contact that came down before its frame reached the panel answers nothing.
fn show(a: &mut App, sheet: Sheet) {
    let old = if is_open(a) { a.linkui.rect } else { RECT_EMPTY };
    canvas_free(&mut a.linkui.under);
    a.linkui.sheet = sheet;
    a.linkui.down = None;
    a.linkui.swallow = false;
    a.linkui.seen_told = false;
    let r = sheet_rect(a);
    a.linkui.rect = r;
    app_ask(a);
    app_invalidate(a, rect_union(old, r), RefreshMode::Ui);
}

/// Takes the sheet away: its place is refreshed from the screen, which was never drawn over.
fn hide(a: &mut App) {
    if !is_open(a) {
        return;
    }
    let r = a.linkui.rect;
    let u = &mut a.linkui;
    canvas_free(&mut u.under);
    u.sheet = Sheet::None;
    u.rect = RECT_EMPTY;
    u.down = None;
    u.swallow = false;
    hits_clear(&mut u.hits);
    app_invalidate(a, r, RefreshMode::Ui);
}

/// The one-time note on the Link to Napture row was seen (the row or Pair a computer was used).
pub fn repair_note_seen(_a: &mut App) {
    link::old_pairings_noted();
}

/// Settings > Pair a computer: the card opens (link::pair_card_open: Live view streams nothing of the screen and the
/// card is announced on the network while it is up). Only with the link on.
pub fn card_open(a: &mut App) {
    repair_note_seen(a);
    let now = now_ms();
    match link::pair_card_open(now) {
        Ok(()) => {}
        Err(PairRefusal::Off) => {
            // TRANSLATORS: a toast: Settings > Pair a computer while Link to Napture is off. About 1700 px at 44 px in
            // bold.
            app_toast(a, tr("Turn on Link to Napture first."), 3000);
            return;
        }
        Err(PairRefusal::Full) => {
            // TRANSLATORS: a toast: Settings > Pair a computer while 8 computers are paired, the most there can be.
            // About 1700 px at 44 px in bold.
            app_toast(a, tr("8 computers are paired. Forget one first."), 3000);
            return;
        }
        Err(PairRefusal::Unavailable | PairRefusal::Storage) => {
            // TRANSLATORS: a toast: the pairing card could not open (this Kindle cannot keep a pairing now).
            app_toast(a, tr("Couldn't open the pairing card."), 3000);
            return;
        }
    }
    a.linkui.card = Some(link::pair_card(now));
    show(a, Sheet::Card);
}

/// The card closes (Cancel, Done, the link going off, sleep): the attempt under way ends, the announcements stop, and
/// Live view streams the screen again (link::pair_card_close).
fn card_close(a: &mut App, redraw: bool) {
    link::pair_card_close();
    a.linkui.card = None;
    if redraw {
        hide(a);
    } else {
        silent(a);
    }
}

/// Settings > Paired computers.
pub fn peers_open(a: &mut App) {
    a.linkui.peers = link::peers();
    a.linkui.page = 0;
    show(a, Sheet::Peers);
}

/// The sheet goes without a refresh (sleep, or a redraw of the whole screen coming anyway).
fn silent(a: &mut App) {
    let u = &mut a.linkui;
    canvas_free(&mut u.under);
    u.sheet = Sheet::None;
    u.rect = RECT_EMPTY;
    u.down = None;
    hits_clear(&mut u.hits);
}

/// Link to Napture was turned off: the card closes; a question up goes (link.rs ended it with the sessions).
pub fn link_off(a: &mut App) {
    match a.linkui.sheet {
        Sheet::Card => card_close(a, true),
        Sheet::Pdf(_) | Sheet::Live(_) => hide(a),
        _ => {}
    }
}

/// The Kindle goes to sleep: the card closes (its attempt ends), and any other sheet goes with no refresh. Sleep ends
/// every question and the watching with it (link::link_on_sleep).
pub fn linkui_sleep(a: &mut App) {
    if a.linkui.sheet == Sheet::Card {
        card_close(a, false);
    } else {
        silent(a);
    }
    a.linkui.contact = false;
}

pub fn linkui_free(a: &mut App) {
    canvas_free(&mut a.linkui.under);
}

/// Whether a PDF's question may come up now: no contact down, no input for QUIET_MS, no other sheet of the app's up.
fn quiet(a: &App, now: u32) -> bool {
    lifted(a) && now.wrapping_sub(a.last_input) as i32 >= QUIET_MS as i32
}

/// No contact down (no stroke being drawn, no finger) and no other sheet of the app's up.
fn lifted(a: &App) -> bool {
    !a.linkui.contact && !a.pen_action_down && !a.quick.open
}

/// Every tick: the device's name given to the link once; the card follows the link's state; a question asked comes up
/// when it may, and one no longer asked goes; the link's notices are toasts.
pub fn linkui_tick(a: &mut App, now: u32) {
    if !a.linkui.named && a.settings.link_on {
        a.linkui.named = true;
        link::set_device_name(&crate::library::device_name());
    }
    if a.asleep {
        return;
    }
    if let Some(n) = link::take_notice() {
        match n {
            // (the import that reads it says what it imported)
            link::LinkNotice::PushKept { .. } => qlog!("link: a PDF from a paired computer is in import/"),
            // TRANSLATORS: a toast: a PDF a paired computer was sending did not arrive whole; nothing was imported.
            link::LinkNotice::PushFailed => app_toast(a, tr("The PDF did not arrive whole. Nothing was imported."), 3000),
        }
    }
    match a.linkui.sheet.clone() {
        Sheet::Card => {
            // (once the number's frame reached the panel, Confirm's 1 s counts from then)
            if let (false, Asked::Shown(at)) = (a.linkui.seen_told, a.asked) {
                if a.linkui.card.as_ref().is_some_and(|c| c.phase == PairPhase::Comparing) {
                    link::pair_number_seen(at);
                    a.linkui.seen_told = true;
                }
            }
            let card = link::pair_card(now);
            if card_changed(a.linkui.card.as_ref(), &card) {
                if card.phase == PairPhase::Paired {
                    qlog!("link: a computer paired from the card");
                }
                // (a number new on the card is a question asked: its frame's time is noted, app_ask)
                let number_new = card.number.is_some() && a.linkui.card.as_ref().is_none_or(|o| o.number != card.number);
                a.linkui.card = Some(card);
                if number_new {
                    app_ask(a);
                    a.linkui.seen_told = false;
                }
                let r = a.linkui.rect;
                app_invalidate(a, r, RefreshMode::Ui);
            }
        }
        // (a sheet is its question's by number: one that went, and another as alike as can be in its place, is not it)
        Sheet::Pdf(o) => match { question_told(a, o.serial); link::push_question(now) } {
            Some(q) if q.serial == o.serial => {
                if q.ready != o.ready {
                    a.linkui.sheet = Sheet::Pdf(q);
                    let r = a.linkui.rect;
                    app_invalidate(a, r, RefreshMode::Ui);
                }
            }
            _ => {
                // (no answer in time, or the computer took it back: nothing was imported)
                hide(a);
                app_toast(a, tr("Not imported."), 3000);
            }
        },
        Sheet::Live(q) => match {
            // (the log says when the question reached the panel, so that a slow start can be read from it; never who
            // asks)
            if question_told(a, q.serial) {
                qlog!("link: the watch question is shown");
            }
            link::live_question(now)
        } {
            Some(n) if n.serial == q.serial => {
                if n.ready != q.ready {
                    a.linkui.sheet = Sheet::Live(n);
                    let r = a.linkui.rect;
                    app_invalidate(a, r, RefreshMode::Ui);
                }
            }
            _ => hide(a),
        },
        Sheet::Peers => {
            // (an ask to watch does not wait behind Paired computers, unseen until the computer's 60 s of asking run
            // out: the list closes and the question comes up in its place, at the next lift as anywhere; Forget all's
            // question is answered first)
            if lifted(a) {
                if let Some(q) = link::live_question(now) {
                    show(a, Sheet::Live(q));
                }
            }
        }
        Sheet::ForgetAll => {}
        Sheet::None => {
            // (an ask to watch comes up at the next lift; its 30 s count from here, link.rs's first call)
            if lifted(a) {
                if let Some(q) = link::live_question(now) {
                    show(a, Sheet::Live(q));
                    return;
                }
            }
            if quiet(a, now) && link::push_pending() {
                if let Some(o) = link::push_question(now) {
                    show(a, Sheet::Pdf(o));
                }
            }
        }
    }
}

/// Once the question's frame reached the panel, the link counts its 1 s (and a watch question's 30 s) from then. True
/// at that moment only (once for each question shown).
fn question_told(a: &mut App, serial: u32) -> bool {
    if let (false, Asked::Shown(at)) = (a.linkui.seen_told, a.asked) {
        link::question_seen(serial, at);
        a.linkui.seen_told = true;
        return true;
    }
    false
}

/// The card shows a number: its frame's time is Confirm's (app_ask), and holds back no other answer.
fn card_number_up(a: &App) -> bool {
    a.linkui.sheet == Sheet::Card && a.linkui.card.as_ref().is_some_and(|c| c.number.is_some())
}

/// Whether a contact that came down as `ev` came READY_MS or more after the question's frame reached the panel (the
/// card's number's, for Confirm): a PDF's or a watch's buttons, and Confirm, take nothing that came down sooner
/// (sections 5 and 9.6), down to its lift.
fn question_ready_at(a: &App, ev: &InEvent) -> bool {
    match a.asked {
        Asked::No => true,
        Asked::Drawn => false,
        Asked::Shown(at) => {
            let down = if ev.k_ms != 0 { ev.k_ms } else { ev.t_ms };
            down.wrapping_sub(at) as i32 >= link::READY_MS as i32
        }
    }
}

// --- Contacts -----------------------------------------------------------------------------------------------------

fn act(a: &mut App, id: i32, arg: i32) {
    let now = now_ms();
    match id {
        H_CANCEL => {
            link::pair_cancel();
            card_close(a, true);
        }
        H_DONE if a.linkui.sheet == Sheet::Card => card_close(a, true),
        H_DONE => hide(a),
        H_CONFIRM => {
            if link::pair_confirm(now) {
                a.linkui.card = Some(link::pair_card(now));
                let r = a.linkui.rect;
                app_invalidate(a, r, RefreshMode::Ui);
            }
        }
        H_IMPORT | H_PDF_NO => {
            let Sheet::Pdf(o) = a.linkui.sheet.clone() else { return };
            if link::push_answer(o.serial, id == H_IMPORT, now) {
                hide(a);
                if id == H_PDF_NO {
                    app_toast(a, tr("Not imported."), 3000);
                }
            }
        }
        H_ALLOW | H_LIVE_NO => {
            let Sheet::Live(q) = a.linkui.sheet.clone() else { return };
            if link::live_answer(q.serial, id == H_ALLOW, now) {
                hide(a);
            }
        }
        H_FORGET => {
            let Some(p) = a.linkui.peers.get(arg as usize).cloned() else { return };
            match link::forget(p.id) {
                // TRANSLATORS: a toast after Forget on Settings > Paired computers; %s is the computer's name.
                Some(true) => app_toast(a, &cformat!(tr("Forgot %s."), shown_name(&p.name, 40).as_str()), 3000),
                Some(false) => app_toast(a, not_saved_text(), 4000),
                None => {}
            }
            a.linkui.peers = link::peers();
            let per = peers_per_page(a.h);
            a.linkui.page = a.linkui.page.min(a.linkui.peers.len().saturating_sub(1) / per);
            show(a, Sheet::Peers);
        }
        H_FORGET_ALL => show(a, Sheet::ForgetAll),
        H_FORGET_ALL_YES => {
            if link::forget_all().1 {
                // TRANSLATORS: a toast after Forget all on Settings > Paired computers.
                app_toast(a, tr("Every paired computer is forgotten."), 3000);
            } else {
                app_toast(a, not_saved_text(), 4000);
            }
            a.linkui.peers = link::peers();
            a.linkui.page = 0;
            show(a, Sheet::Peers);
        }
        H_FORGET_ALL_NO => show(a, Sheet::Peers),
        H_MORE => {
            let per = peers_per_page(a.h);
            let pages = a.linkui.peers.len().div_ceil(per).max(1);
            a.linkui.page = (a.linkui.page + 1) % pages;
            show(a, Sheet::Peers);
        }
        _ => {}
    }
}

/// Every event, before the screen's: contacts are noted (a question waits for their lift); while a sheet is up its
/// contacts are its own: only a tap that came down after the sheet was seen and lifts on the row it came down on
/// answers; any other contact, on the sheet or off it, does nothing, and no stroke starts under it. Returns whether
/// the event was the link's (the screen must not see it).
pub fn linkui_event(a: &mut App, ev: &InEvent) -> bool {
    let ph = app_pointer_phase(ev);
    match ph {
        0 => a.linkui.contact = true,
        2 => a.linkui.contact = false,
        _ => {}
    }
    if a.asleep || !is_open(a) {
        return false;
    }
    if ph < 0 {
        return matches!(ev.type_, InType::PinchBegin | InType::PinchMove | InType::PinchEnd | InType::Gesture);
    }
    if touch_cancelled(ev) {
        a.linkui.down = None;
        return true;
    }
    let at = hits_find(&a.linkui.hits, ev.x, ev.y).map(|h| (h.id, h.arg));
    if ph == 0 {
        // (a question's buttons, and the card's Confirm, take only a contact that came down once they were ready, not
        // one held from before)
        let early = match a.linkui.sheet {
            Sheet::Pdf(_) | Sheet::Live(_) => !question_ready_at(a, ev),
            Sheet::Card => at.is_some_and(|(id, _)| id == H_CONFIRM) && !question_ready_at(a, ev),
            _ => false,
        };
        // (the card's number is asked for Confirm alone: Cancel is never held back by it)
        a.linkui.swallow = (!card_number_up(a) && !app_asked_seen(a, ev)) || early;
        a.linkui.down = at;
        return true;
    }
    if ph != 2 {
        return true;
    }
    let (swallow, down) = (a.linkui.swallow, a.linkui.down.take());
    a.linkui.swallow = false;
    if swallow || at.is_none() || at != down {
        return true;
    }
    if let Some((id, arg)) = at {
        act(a, id, arg);
    }
    true
}

/// A key or a controller's button while a sheet is up, before any keyboard, app, dialog or shortcut: none reaches the
/// screen under it (a page turner turns no page under a question). Esc, and the device's Back, answer the sheet's
/// Cancel, Decline or Don't allow (Done on Paired computers), once its frame has reached the panel (app_asked_seen);
/// every other key and button, Enter too, does nothing: a key never says yes, as Confirm, Allow and Import are taps
/// only. A key's release is not taken (what it ends, Erase while held, ends). True when the sheet took the key.
pub fn linkui_key(a: &mut App, ev: &InEvent) -> bool {
    const ESC: i32 = 1;
    const BACK: i32 = 158;
    if a.asleep || !is_open(a) || ev.type_ != InType::Key {
        return false;
    }
    if !ev.gamepad && (ev.value == ESC || ev.value == BACK) && (card_number_up(a) || app_asked_seen(a, ev)) {
        let no = match a.linkui.sheet {
            Sheet::Card => H_CANCEL,
            Sheet::Peers => H_DONE,
            Sheet::ForgetAll => H_FORGET_ALL_NO,
            Sheet::Pdf(_) => H_PDF_NO,
            Sheet::Live(_) => H_LIVE_NO,
            Sheet::None => return false,
        };
        act(a, no, 0);
    }
    true
}

// --- The present --------------------------------------------------------------------------------------------------

/// The overlay for the present (after Live view took its copy): copies what the sheet covers, draws it, and leaves the
/// screen's own pixels for linkui_uncover after the present. A sheet whose place moved (a turn) is drawn at its new
/// place and has not been seen there yet.
pub fn linkui_cover(a: &mut App, dirty: &mut Rect) -> bool {
    if !is_open(a) {
        return false;
    }
    let old = a.linkui.rect;
    let now = sheet_rect(a);
    if now != old {
        *dirty = rect_union(*dirty, old);
        a.linkui.rect = now;
        app_ask(a);
    }
    if !rect_overlaps(*dirty, now) {
        return false;
    }
    *dirty = rect_union(*dirty, now);
    canvas_free(&mut a.linkui.under);
    if canvas_init(&mut a.linkui.under, now.w, now.h) != 0 {
        return false;
    }
    canvas_blit(&mut a.linkui.under, &a.screen, now, 0, 0);
    draw(a);
    true
}

pub fn linkui_uncover(a: &mut App) {
    if !a.linkui.under.px.is_empty() {
        let (w, h) = (a.linkui.under.w, a.linkui.under.h);
        let r = a.linkui.rect;
        canvas_blit(&mut a.screen, &a.linkui.under, Rect::new(0, 0, w, h), r.x, r.y);
        canvas_free(&mut a.linkui.under);
    }
}

/// What the sheet covers on the panel (the screen guard leaves it out of its comparison).
pub fn linkui_rect(a: &App) -> Rect {
    if is_open(a) { a.linkui.rect } else { RECT_EMPTY }
}

// --- The runner ---------------------------------------------------------------------------------------------------

/// The runner's tap targets (`tap library linkui.NAME`, on any screen): cancel, confirm, done, import, pdf.no, allow,
/// live.no, forget.N (N the row on the page, from 0), forget-all, forget-all.yes, forget-all.no, more.
pub fn control_point(a: &App, name: &str) -> Option<(f32, f32)> {
    let center = |r: Rect| ((r.x + r.w / 2) as f32, (r.y + r.h / 2) as f32);
    if !is_open(a) {
        return None;
    }
    let (id, arg) = match name {
        "cancel" => (H_CANCEL, 0),
        "confirm" => (H_CONFIRM, 0),
        "done" => (H_DONE, 0),
        "import" => (H_IMPORT, 0),
        "pdf.no" => (H_PDF_NO, 0),
        "allow" => (H_ALLOW, 0),
        "live.no" => (H_LIVE_NO, 0),
        "forget-all" => (H_FORGET_ALL, 0),
        "forget-all.yes" => (H_FORGET_ALL_YES, 0),
        "forget-all.no" => (H_FORGET_ALL_NO, 0),
        "more" => (H_MORE, 0),
        n => {
            let i = n.strip_prefix("forget.")?.parse::<i32>().ok()?;
            let per = peers_per_page(a.h) as i32;
            (H_FORGET, a.linkui.page as i32 * per + i)
        }
    };
    a.linkui.hits.h.iter().find(|h| h.id == id && h.arg == arg).map(|h| center(h.r))
}

/// The card's phase as the runner reads it.
fn phase_word(p: PairPhase) -> &'static str {
    match p {
        PairPhase::Closed => "closed",
        PairPhase::Waiting => "waiting",
        PairPhase::Comparing => "comparing",
        PairPhase::ConfirmedHere => "confirmed",
        PairPhase::Paired => "paired",
        PairPhase::Failed(PairFailure::Cancelled) => "failed.cancelled",
        PairPhase::Failed(PairFailure::CancelledOnComputer) => "failed.computer",
        PairPhase::Failed(PairFailure::Mismatch) => "failed.mismatch",
        PairPhase::Failed(PairFailure::Timeout) => "failed.timeout",
        PairPhase::Failed(PairFailure::AnotherComputer) => "failed.another",
        PairPhase::Failed(PairFailure::Asleep) => "failed.asleep",
        PairPhase::Failed(PairFailure::Off) => "failed.off",
        PairPhase::Failed(PairFailure::Storage) => "failed.storage",
    }
}

/// The runner's keys (`linkui.*`): sheet (none, card, peers, forget-all, pdf, live), phase (the card's: waiting,
/// comparing, confirmed, paired, failed.<why>), number (the card's number as drawn, while it shows one), ready
/// (1 when the sheet's yes takes input), text (the card's text), ask (a question's words), peers (Paired computers'
/// names as listed, joined by |), page, rect, note (1 while the Link to Napture row shows its one-time note); and, in
/// sim builds, link.* (link.rs `sim_probe`).
pub fn linkui_probe(a: &App, key: &str, out: &mut String, cap: usize) -> i32 {
    let u = &a.linkui;
    let card = match &u.sheet {
        Sheet::Card => u.card.as_ref(),
        _ => None,
    };
    let text: String = match key {
        "sheet" => match &u.sheet {
            Sheet::None => "none",
            Sheet::Card => "card",
            Sheet::Peers => "peers",
            Sheet::ForgetAll => "forget-all",
            Sheet::Pdf(_) => "pdf",
            Sheet::Live(_) => "live",
        }
        .to_string(),
        "phase" => card.map(|c| phase_word(c.phase)).unwrap_or("").to_string(),
        "number" => card.and_then(|c| c.number.as_ref()).map(|n| n.text()).unwrap_or_default(),
        "ready" => match &u.sheet {
            Sheet::Card => card.is_some_and(|c| c.confirm_ready),
            Sheet::Pdf(o) => o.ready,
            Sheet::Live(q) => q.ready,
            _ => false,
        }
        .then_some("1")
        .unwrap_or("0")
        .to_string(),
        "text" => card.map(card_text).unwrap_or_default(),
        "ask" => match &u.sheet {
            Sheet::Pdf(o) => pdf_ask(o),
            Sheet::Live(q) => live_ask(q),
            _ => String::new(),
        },
        "peers" => u.peers.iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join("|"),
        "page" => u.page.to_string(),
        "rect" => {
            if is_open(a) {
                format!("{} {} {} {}", u.rect.x, u.rect.y, u.rect.w, u.rect.h)
            } else {
                String::new()
            }
        }
        "note" => (link::old_pairings_dropped() as i32).to_string(),
        _ => {
            #[cfg(feature = "sim")]
            if let Some(k) = key.strip_prefix("link.") {
                if let Some(v) = link::sim_probe(k) {
                    csnprintf!(out, cap, "%s", v.as_str());
                    return 0;
                }
            }
            return -1;
        }
    };
    csnprintf!(out, cap, "%s", text.as_str());
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_from_the_network_is_shown_clean_and_short() {
        assert_eq!(shown_name("  Lucía's\u{7}Mac \n", 40), "Lucía'sMac");
        assert_eq!(shown_name("abcdefghij", 5), "abcd...");
        assert_eq!(shown_name("abcde", 5), "abcde");
    }

    #[test]
    fn a_peer_line_says_what_is_known() {
        let p = |paired_s, last_seen_s| PeerInfo { id: link::PeerId([0xa; 16]), name: "Mac".into(), paired_s, last_seen_s, in_session: false };
        assert_eq!(peer_line(&p(0, 0)), "");
        assert!(peer_line(&p(1_765_238_400, 0)).starts_with("Paired 20"));
        assert!(peer_line(&p(0, 1_765_238_400)).starts_with("Last seen 20"));
        assert!(peer_line(&p(1_765_238_400, 1_765_238_400)).contains(", last seen 20"));
    }

    /// The card's words never carry the number (it is drawn on its own, big, on the card only), and name the computer
    /// beside it.
    #[test]
    fn the_cards_text_names_the_computer_and_never_holds_the_number() {
        crate::link::test_reset();
        let card = crate::link::test_card_comparing("Laptop");
        let digits: String = card.number.as_ref().expect("a number").text().replace(' ', "");
        let text = card_text(&card);
        assert!(text.contains("Laptop") && text.contains("same number"), "{text}");
        assert!(!text.contains(&digits[..3]) && !text.contains(&digits[3..]), "{text}");
        assert!(!format!("{card:?}").contains(&digits));
        crate::link::test_reset();
    }

    #[test]
    fn every_way_an_attempt_ends_has_its_words() {
        for f in [
            PairFailure::Cancelled,
            PairFailure::CancelledOnComputer,
            PairFailure::Mismatch,
            PairFailure::Timeout,
            PairFailure::AnotherComputer,
            PairFailure::Asleep,
            PairFailure::Off,
            PairFailure::Storage,
        ] {
            assert!(!failure_text(f).is_empty());
            assert!(phase_word(PairPhase::Failed(f)).starts_with("failed."));
        }
    }
}
