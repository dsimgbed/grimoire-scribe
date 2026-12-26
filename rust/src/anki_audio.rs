// anki_audio.rs: what Anki review does with sound (fork: Anki). `ReviewAudio` is one review session's audio: which
// sounds a side has, whether earbuds are connected, what plays now, and what went wrong. It talks to the player
// (audio.rs) and to nothing else: the review screen (editor/anki.rs) asks it to play or stop, calls `tick` for what
// happened meanwhile, and draws what it says (the Play button, the toasts). Nothing here blocks: the player
// decodes, spawns and paces on its own thread, and the earbuds are asked on that thread too.
//
// The rules (the design's "Bluetooth state"):
//  - Before the first sound of a session the earbuds are looked for (`audio_headphones_query`). None connected:
//    nothing is opened, one toast for the session, and the Play button stays (a tap asks again). Connected: the
//    stream is armed, so that its warm-up silence has run by the time the sound comes.
//  - The player failing (`Failed(_, Output)`, whatever its tag: it is reported against the last sound even when
//    none played) pauses audio for the rest of the session: no automatic sound, one toast. A tap on Play tries
//    once more (and asks for the earbuds again); there are never automatic retries.
//  - A sound that cannot be played (a file not synced yet, one that will not decode) is skipped quietly: the log
//    knows, the card's other sounds play, audio is not paused.
//  - A play replaces what plays, and `Finished` of the replaced sound can arrive after the new play was asked
//    for, so events of other sounds than the current one are ignored, and events are not taken in any order.

use crate::anki_sync::{anki_media_dir, CardView};
use crate::audio::{audio_arm, audio_available, audio_disarm, audio_events, audio_headphones, audio_headphones_query, audio_play, audio_stop, AudioEvent, AudioFail};
use std::sync::atomic::{AtomicU64, Ordering};

/// Sound tags are unique for the process, so that a late event of an earlier review is never taken for this one's.
static TAG: AtomicU64 = AtomicU64::new(1);

/// The sounds a side plays by itself (autoplay): each side's own. Like Anki, the answer's are only its own, even when
/// it shows the front (`{{FrontSide}}`; the helper leaves the front's out of `sounds_a`).
pub fn sounds_for(c: &CardView, back: bool) -> Vec<String> {
    if back { c.sounds_a.clone() } else { c.sounds_q.clone() }
}

/// The sounds Play replays: the front's own, or the answer's, which Anki prefixes with the question's when the deck
/// replays it (`replay_q`, "Skip question when replaying answer" off).
pub fn replay_sounds(c: &CardView, back: bool) -> Vec<String> {
    if !back {
        return c.sounds_q.clone();
    }
    let mut v = if c.replay_q { c.sounds_q.clone() } else { Vec::new() };
    v.extend(c.sounds_a.iter().cloned());
    v
}

/// What the screen shows after a call: the toast to put up, and whether the Play button's look changed.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Note {
    pub toast: Option<Toast>,
    pub changed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toast {
    /// No earbuds are connected.
    NoHeadphones,
    /// The player stopped working.
    Stopped,
}

impl Note {
    fn join(&mut self, o: Note) {
        self.toast = self.toast.or(o.toast);
        self.changed |= o.changed;
    }
}

#[derive(Debug, Default)]
pub struct ReviewAudio {
    /// The platform can play (read once, when the review starts: it reads /proc).
    avail: bool,
    /// The session's first card was looked at.
    begun: bool,
    /// Earbuds connected, as the last look said; None before the first look and after a failure.
    hp: Option<bool>,
    /// A look is out, its answer not yet read.
    asking: bool,
    /// Arm the stream when the look says earbuds are there (the first card has sounds).
    want_arm: bool,
    /// A sound waiting for the look.
    pending: Option<Vec<String>>,
    /// The stream is open (armed or a sound has played, and no failure or idle close since).
    armed: bool,
    paused: bool,
    playing: Option<u64>,
    hp_toasted: bool,
    /// The files of the last sound played, and how many sounds were asked for (the scenarios' `anki.audio_*`).
    last: Vec<String>,
    plays: u32,
    toasts: u32,
}

impl ReviewAudio {
    /// A fresh session's audio. Events left from an earlier one are dropped.
    pub fn new() -> Self {
        let _ = audio_events();
        ReviewAudio { avail: audio_available(), ..ReviewAudio::default() }
    }

    /// Whether this device can play (the Play button and the hint show only then).
    pub fn available(&self) -> bool {
        self.avail
    }

    pub fn playing(&self) -> bool {
        self.playing.is_some()
    }

    pub fn paused(&self) -> bool {
        self.paused
    }

    /// `off` (nothing open), `armed` (the stream is open, nothing plays), `playing:<tag>`, `paused` (it failed).
    pub fn state(&self) -> String {
        match (self.playing, self.paused, self.armed) {
            (Some(t), _, _) => format!("playing:{t}"),
            (None, true, _) => "paused".to_string(),
            (None, false, true) => "armed".to_string(),
            _ => "off".to_string(),
        }
    }

    pub fn last(&self) -> String {
        self.last.join(",")
    }

    pub fn plays(&self) -> u32 {
        self.plays
    }

    pub fn toasts(&self) -> u32 {
        self.toasts
    }

    /// The session's first card is on: when it has sounds, the earbuds are looked for now and the stream armed once
    /// they are there (a first card with none leaves the stream shut: the first sound opens it, with its warm-up).
    /// Later calls do nothing.
    pub fn start(&mut self, first_has_sounds: bool) {
        if self.begun {
            return;
        }
        self.begun = true;
        if self.avail && first_has_sounds {
            self.want_arm = true;
            self.ask();
        }
    }

    fn ask(&mut self) {
        if !self.asking {
            self.asking = true;
            audio_headphones_query();
        }
    }

    /// Plays `names` in place of what plays. `manual`: the owner asked (the Play button), which tries again after a
    /// failure; an automatic sound is not played while audio is paused. Without a known earbuds look the sound waits
    /// for it.
    pub fn play(&mut self, names: Vec<String>, manual: bool) -> Note {
        let mut note = Note::default();
        if !self.avail || names.is_empty() {
            return note;
        }
        if self.paused {
            if !manual {
                return note;
            }
            // (tries once: the earbuds are asked for again, and a new failure pauses again)
            self.paused = false;
            self.hp = None;
            note.changed = true;
        }
        if self.hp == Some(true) {
            note.join(self.go(names));
        } else {
            self.pending = Some(names);
            self.ask();
        }
        note
    }

    fn go(&mut self, names: Vec<String>) -> Note {
        let tag = TAG.fetch_add(1, Ordering::Relaxed);
        audio_play(&anki_media_dir(), &names, tag);
        self.playing = Some(tag);
        self.armed = true;
        self.plays += 1;
        self.last = names;
        Note { toast: None, changed: true }
    }

    /// Silences what plays (and drops a sound that waits for the earbuds). The stream stays open.
    pub fn stop(&mut self) -> Note {
        self.pending = None;
        let was = self.playing.take().is_some();
        if was {
            audio_stop();
        }
        Note { toast: None, changed: was }
    }

    /// The session's audio ends (leaving, the last card): silence, and the stream closed.
    pub fn end(&mut self) -> Note {
        let note = self.stop();
        self.want_arm = false;
        if self.avail {
            audio_disarm();
        }
        self.armed = false;
        note
    }

    /// What happened since the last call: sounds that finished, the player failing, the earbuds look answered.
    pub fn tick(&mut self) -> Note {
        let mut note = Note::default();
        if !self.avail {
            return note;
        }
        for ev in audio_events() {
            match ev {
                AudioEvent::Finished(t) if self.playing == Some(t) => {
                    self.playing = None;
                    note.changed = true;
                }
                // (any tag: a failure is reported against the last sound even when none played)
                AudioEvent::Failed(_, AudioFail::Output) => note.join(self.failed()),
                AudioEvent::Failed(t, why) => crate::qlog!("anki audio: sound %s skipped: %s", t.to_string().as_str(), format!("{why:?}").as_str()),
                AudioEvent::Closed => self.armed = false,
                AudioEvent::Started(_) | AudioEvent::Finished(_) | AudioEvent::Position(_, _) => {}
            }
        }
        if self.asking {
            if let Some(hp) = audio_headphones() {
                self.asking = false;
                note.join(self.looked(hp));
            }
        }
        note
    }

    fn failed(&mut self) -> Note {
        let was = self.paused;
        self.paused = true;
        self.armed = false;
        self.want_arm = false;
        self.pending = None;
        self.hp = None;
        let had = self.playing.take().is_some();
        let toast = (!was).then(|| {
            self.toasts += 1;
            Toast::Stopped
        });
        Note { toast, changed: had || !was }
    }

    fn looked(&mut self, hp: bool) -> Note {
        self.hp = Some(hp);
        if !hp {
            self.want_arm = false;
            self.pending = None;
            self.armed = false;
            let toast = (!self.hp_toasted).then(|| {
                self.hp_toasted = true;
                self.toasts += 1;
                Toast::NoHeadphones
            });
            return Note { toast, changed: false };
        }
        let mut note = Note::default();
        if self.want_arm || self.pending.is_some() {
            self.want_arm = false;
            if !self.paused {
                audio_arm();
                self.armed = true;
            }
        }
        if let Some(names) = self.pending.take() {
            note.join(self.go(names));
        }
        note
    }
}
