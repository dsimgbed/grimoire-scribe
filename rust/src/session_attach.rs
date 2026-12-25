//! Attaching a phone recording sent from the Share page to a finished ink session (fork: Sessions).
//!
//! Handles audio magic-byte validation, header probing (the deliberate gate relaxation before the
//! user's confirmation), candidate session scanning and ranking via `session_align`, committing the
//! uploaded recording next to the chosen session's `.ini`, and formatting the Kindle confirmation
//! prompt.

use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::audio::AudioFail;
use crate::audio_stream::probe;
use crate::fsview::FS_NAME_MAX;
use crate::prelude::*;
use crate::session::{session_active, session_cache_bump, session_ini_read, session_ini_write, sessions_dir, SessionIni};
use crate::session_align::{best_session, line_up, name_start_ms, LineUp, Recording, SessionTimes, UploadClock};
use crate::session_log::{log_decode, Rec};
use crate::upload::unseen;

/// Maximum recording size accepted over `POST /upload-audio` (128 MiB).
pub const AUDIO_UPLOAD_MAX: u64 = 134_217_728;
/// Maximum time allowed for an audio upload body to finish arriving (20 minutes).
pub const AUDIO_BODY_MS: u32 = 1_200_000;
/// Temporary file name in `grimoire/.cache` while an audio upload is arriving or awaiting confirmation.
pub const AUDIO_PART_NAME: &str = "share-audio.part";
/// Number of leading bytes buffered and checked before writing any bytes to the temporary file.
pub const AUDIO_MAGIC_LEN: usize = 12;
/// Fallback display name when an uploaded recording's `X-Grimoire-Name` header is absent or cleans to empty.
pub const AUDIO_FALLBACK: &str = "Recording";

/// A candidate finished session that an uploaded recording can be attached to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttachOffer {
    pub sid: String,
    pub nb_id: String,
    pub nb_title: String,
    pub start_real_ms: i64,
    pub stop_real_ms: i64,
    pub duration_ms: u64,
    pub lineup: LineUp,
    pub replaces: bool,
    pub ambiguous: bool,
}

/// Inspects the leading bytes of an uploaded recording and returns its container extension (`"m4a"`
/// or `"mp3"`), or `None` if the magic bytes do not match either supported format.
///
/// - m4a: bytes 4..8 == `b"ftyp"`
/// - mp3: bytes 0..3 == `b"ID3"`, or byte 0 == `0xFF` and `(byte 1 & 0xE0) == 0xE0`
pub fn audio_ext(first12: &[u8]) -> Option<&'static str> {
    if first12.len() >= 8 && &first12[4..8] == b"ftyp" {
        return Some("m4a");
    }
    if (first12.len() >= 3 && &first12[..3] == b"ID3")
        || (first12.len() >= 2 && first12[0] == 0xFF && (first12[1] & 0xE0) == 0xE0)
    {
        return Some("mp3");
    }
    None
}

/// Returns `true` when the leading bytes identify a supported m4a or mp3 recording.
pub fn audio_magic_ok(first12: &[u8]) -> bool {
    audio_ext(first12).is_some()
}

fn notebook_title(nb_id: &str) -> String {
    let mut info = NotebookInfo::default();
    if store_load_info(nb_id, &mut info) == 0 && !info.name.as_str().is_empty() {
        info.name.as_str().to_string()
    } else {
        nb_id.to_string()
    }
}

struct Candidate {
    sid: String,
    nb_id: String,
    nb_title: String,
    start_real_ms: i64,
    stop_real_ms: i64,
    times: SessionTimes,
    replaces: bool,
}

/// Recovers an unclosed session (missing stop times after a crash or power loss) by decoding
/// `<sid>.log`, deriving `stop_boot_ms` / `stop_real_ms` from the last record timestamp and
/// `pages` from `View`/`Add` order, and atomically rewriting `<sid>.ini`.
fn recover_unclosed_session(sess_dir: &Path, sid: &str, ini_path: &Path, ini: &mut SessionIni) -> bool {
    let log_path = sess_dir.join(format!("{sid}.log"));
    let Ok(bytes) = fs::read(&log_path) else {
        return false;
    };
    let (recs, _) = log_decode(&bytes);
    let mut last_t: u32 = 0;
    let mut pages: Vec<u32> = Vec::new();
    for rec in &recs {
        let (t, page) = match rec {
            Rec::Anchor { t, .. } | Rec::Stop { t } | Rec::Remove { t, .. } => (*t, None),
            Rec::View { t, page } | Rec::Add { t, page, .. } => (*t, Some(*page)),
        };
        if t > last_t {
            last_t = t;
        }
        if let Some(pid) = page {
            if !pages.contains(&pid) {
                pages.push(pid);
            }
        }
    }
    ini.stop_boot_ms = Some(ini.start_boot_ms.saturating_add(last_t as u64));
    ini.stop_real_ms = Some(ini.start_real_ms.saturating_add(last_t as i64));
    if !pages.is_empty() {
        ini.pages = pages;
    }
    session_ini_write(ini_path, ini).is_ok()
}

fn scan_finished_sessions() -> Vec<Candidate> {
    let active = session_active();
    let notebooks_dir = PathBuf::from(store_root()).join("notebooks");
    let Ok(nb_entries) = fs::read_dir(&notebooks_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for nb_ent in nb_entries.flatten() {
        let nb_os = nb_ent.file_name();
        let Some(nb_id) = nb_os.to_str() else { continue };
        if nb_id.is_empty() || nb_id.starts_with('.') {
            continue;
        }
        let sess_dir = nb_ent.path().join("sessions");
        let Ok(sess_entries) = fs::read_dir(&sess_dir) else { continue };
        let mut nb_title_cached: Option<String> = None;
        for s_ent in sess_entries.flatten() {
            let path = s_ent.path();
            if path.extension().and_then(|e| e.to_str()) != Some("ini") {
                continue;
            }
            let Some(sid) = path.file_stem().and_then(|s| s.to_str()) else { continue };
            if sid.is_empty() || sid.starts_with('.') {
                continue;
            }
            let Some(mut ini) = session_ini_read(&path) else { continue };
            if ini.stop_boot_ms.is_none() || ini.stop_real_ms.is_none() {
                if active.as_ref().is_some_and(|a| a.nb_id == nb_id && a.sid == sid) {
                    continue;
                }
                if !recover_unclosed_session(&sess_dir, sid, &path, &mut ini) {
                    continue;
                }
            }
            let (Some(stop_boot), Some(stop_real)) = (ini.stop_boot_ms, ini.stop_real_ms) else {
                continue;
            };
            let nb_title = nb_title_cached
                .get_or_insert_with(|| notebook_title(nb_id))
                .clone();
            let dur_ms = stop_boot.saturating_sub(ini.start_boot_ms);
            let replaces = ini.audio.as_deref().is_some_and(|a| !a.is_empty());
            out.push(Candidate {
                sid: sid.to_string(),
                nb_id: nb_id.to_string(),
                nb_title,
                start_real_ms: ini.start_real_ms,
                stop_real_ms: stop_real,
                times: SessionTimes {
                    start_boot_ms: ini.start_boot_ms,
                    start_real_ms: ini.start_real_ms,
                    dur_ms,
                    boot_id: ini.boot_id,
                },
                replaces,
            });
        }
    }
    out
}

/// Returns `true` when at least one finished (or recoverable crashed) session exists.
pub fn has_candidate_session() -> bool {
    !scan_finished_sessions().is_empty()
}

/// Sidecar result path written by the `BgKind::AudioProbe` child beside `part` in `.cache`.
pub fn audio_probe_result_path(part: &Path, probe_id: &str) -> PathBuf {
    part.with_file_name(format!("share-audio-probe-{probe_id}.txt"))
}

/// Removes any sidecar probe result file left for `probe_id`.
pub fn remove_audio_probe_result(part: &Path, probe_id: &str) {
    let p = audio_probe_result_path(part, probe_id);
    let _ = fs::remove_file(&p);
    let _ = fs::remove_file(p.with_extension("tmp"));
}

/// Background child worker (`BgKind::AudioProbe`): probes `part_path` in the forked child so a
/// large packet scan or decoder panic cannot freeze or abort the UI process. Writes the probed
/// duration in ms to the sidecar file on success and returns 0; returns 1 on failure.
pub fn bg_audio_probe(probe_id: &str, part_path: &str) -> i32 {
    let part = Path::new(part_path);
    let out_path = audio_probe_result_path(part, probe_id);
    let tmp_path = out_path.with_extension("tmp");
    let _ = fs::remove_file(&out_path);
    let _ = fs::remove_file(&tmp_path);
    let Ok(duration_ms) = probe(part) else {
        return 1;
    };
    if duration_ms == 0 {
        return 1;
    }
    if fs::write(&tmp_path, format!("{duration_ms}
")).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return 1;
    }
    if fs::rename(&tmp_path, &out_path).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return 1;
    }
    0
}

/// Reads and removes the duration written by `bg_audio_probe` for `probe_id`.
pub fn read_audio_probe_result(part: &Path, probe_id: &str) -> Option<u64> {
    let out_path = audio_probe_result_path(part, probe_id);
    let text = fs::read_to_string(&out_path).ok();
    remove_audio_probe_result(part, probe_id);
    text.and_then(|s| s.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0)
}

/// Builds and ranks candidate session offers using a previously probed `duration_ms`.
pub fn attach_offer_with_duration(
    duration_ms: u64,
    name: &str,
    up: &UploadClock,
    rec_last_modified_ms: i64,
    tz_offset_min: i32,
    pick: usize,
) -> Vec<AttachOffer> {
    let candidates = scan_finished_sessions();
    if candidates.is_empty() {
        return Vec::new();
    }

    let rec = Recording {
        last_modified_ms: rec_last_modified_ms,
        duration_ms,
        name_start_ms: name_start_ms(name, tz_offset_min),
    };
    let times: Vec<SessionTimes> = candidates.iter().map(|c| c.times.clone()).collect();
    let (_best_idx, ambiguous) = best_session(up, &rec, &times);

    let mut offers: Vec<AttachOffer> = candidates
        .into_iter()
        .map(|c| {
            let lineup = line_up(up, &rec, &c.times);
            AttachOffer {
                sid: c.sid,
                nb_id: c.nb_id,
                nb_title: c.nb_title,
                start_real_ms: c.start_real_ms,
                stop_real_ms: c.stop_real_ms,
                duration_ms,
                lineup,
                replaces: c.replaces,
                ambiguous,
            }
        })
        .collect();

    offers.sort_by(|a, b| match (a.lineup.plausible, b.lineup.plausible) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => b
            .lineup
            .overlap_ms
            .cmp(&a.lineup.overlap_ms)
            .then_with(|| b.stop_real_ms.cmp(&a.stop_real_ms))
            .then_with(|| b.sid.cmp(&a.sid)),
        (false, false) => a
            .replaces
            .cmp(&b.replaces)
            .then_with(|| b.stop_real_ms.cmp(&a.stop_real_ms))
            .then_with(|| b.sid.cmp(&a.sid)),
    });

    let shift = pick % offers.len();
    offers.rotate_left(shift);
    offers
}

/// Probes `part`'s container header to obtain its duration, scans `notebooks/*/sessions/*.ini` for
/// finished sessions, ranks them best first using `session_align`, and rotates the list by `pick`
/// so `pick % len` is first.
pub fn attach_offer(
    part: &Path,
    name: &str,
    up: &UploadClock,
    rec_last_modified_ms: i64,
    tz_offset_min: i32,
    pick: usize,
) -> Result<Vec<AttachOffer>, AudioFail> {
    let duration_ms = probe(part)?;
    Ok(attach_offer_with_duration(
        duration_ms,
        name,
        up,
        rec_last_modified_ms,
        tz_offset_min,
        pick,
    ))
}

fn valid_sid(sid: &str) -> bool {
    !sid.is_empty()
        && !sid.starts_with('.')
        && !sid.contains('/')
        && !sid.contains('\\')
        && !sid.contains('\0')
        && !sid.contains("..")
}

fn move_file(src: &Path, dst: &Path) -> io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(e) if e.raw_os_error() == Some(libc::EXDEV) => {
            let tmp = dst.with_extension("tmp");
            let copy_res = (|| -> io::Result<()> {
                fs::copy(src, &tmp)?;
                let f = fs::OpenOptions::new().read(true).open(&tmp)?;
                f.sync_all()?;
                drop(f);
                fs::rename(&tmp, dst)?;
                Ok(())
            })();
            if let Err(err) = copy_res {
                let _ = fs::remove_file(&tmp);
                return Err(err);
            }
            let _ = fs::remove_file(src);
            Ok(())
        }
        Err(e) => Err(e),
    }
}

/// Moves `part` to `notebooks/<nb>/sessions/<sid>.<m4a|mp3>`, updates `audio=`, `audio_ms=`,
/// `offset_ms=`, `nudge_ms=0`, `approx=` in `<sid>.ini`, and removes any older audio file of that
/// session after the new recording and ini are safely in place.
pub fn attach_commit(part: &Path, ext: &str, o: &AttachOffer) -> io::Result<()> {
    if !matches!(ext, "m4a" | "mp3") || !valid_sid(&o.sid) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid audio ext or sid"));
    }
    let dir = sessions_dir(&o.nb_id);
    if dir.as_os_str().is_empty() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "invalid notebook id"));
    }
    let ini_path = dir.join(format!("{}.ini", o.sid));
    let mut ini = session_ini_read(&ini_path)
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "session ini not found"))?;
    let old_audio = ini.audio.clone();

    let new_audio_name = format!("{}.{}", o.sid, ext);
    let dst_path = dir.join(&new_audio_name);
    move_file(part, &dst_path)?;

    ini.audio = Some(new_audio_name.clone());
    ini.audio_ms = o.duration_ms;
    ini.offset_ms = o.lineup.offset_ms;
    ini.nudge_ms = 0;
    ini.approx = o.lineup.approx;

    if let Err(e) = session_ini_write(&ini_path, &ini) {
        if old_audio.as_deref() != Some(new_audio_name.as_str()) {
            let _ = fs::remove_file(&dst_path);
        }
        return Err(e);
    }

    if let Some(old) = old_audio {
        if old != new_audio_name
            && !old.is_empty()
            && !old.contains('/')
            && !old.contains('\\')
            && old != "."
            && old != ".."
        {
            let _ = fs::remove_file(dir.join(old));
        }
    }
    session_cache_bump();
    Ok(())
}

/// Formats the Kindle confirmation question for an audio attachment offer.
pub fn format_offer_question(name: &str, offer: &AttachOffer, clock_12h: bool) -> String {
    let min = offer.duration_ms.div_ceil(60_000).max(1) as i32;
    let mut start = String::new();
    let mut stop = String::new();
    format_clock_short(offer.start_real_ms / 1000, clock_12h, &mut start, 64);
    format_clock_short(offer.stop_real_ms / 1000, clock_12h, &mut stop, 64);
    // TRANSLATORS: confirmation question on the Kindle's Share screen when attaching a recording sent from the phone.
    // %1$s: recording file name, %2$d: duration in minutes (rounded up), %3$s: notebook title, %4$s/%5$s: session start and stop local time (HH:MM).
    // Room: wrapped up to 3 lines inside the Share confirmation sheet.
    cformat!(
        tr("Attach \"%s\" (%d min) to the session of \"%s\", %s\u{2013}%s?"),
        name,
        min,
        offer.nb_title.as_str(),
        start.as_str(),
        stop.as_str()
    )
}

/// Optional warning lines shown below the main question when the offer replaces an existing
/// recording or when the recording's times do not plausibly overlap the session.
pub fn format_offer_notes(offer: &AttachOffer) -> Vec<String> {
    let mut lines = Vec::new();
    if offer.replaces {
        // TRANSLATORS: second line on the Share screen confirmation when the chosen ink session already has a recording attached.
        // Room: one line inside the Share confirmation sheet.
        lines.push(tr("Replaces its recording.").to_string());
    }
    if !offer.lineup.plausible {
        // TRANSLATORS: second line on the Share screen confirmation when the recording's timestamp does not overlap the chosen session, so playback aligns from the session start.
        // Room: wrapped up to 2 lines inside the Share confirmation sheet.
        lines.push(tr("Times don't match; lined up from the session start.").to_string());
    }
    lines
}

fn percent_decoded(raw: &[u8]) -> Option<String> {
    let hex = |c: Option<&u8>| c.and_then(|&c| (c as char).to_digit(16));
    let mut o = Vec::with_capacity(raw.len());
    let mut i = 0;
    while i < raw.len() {
        if raw[i] == b'%' {
            let (Some(a), Some(b)) = (hex(raw.get(i + 1)), hex(raw.get(i + 2))) else { return None };
            o.push((a * 16 + b) as u8);
            i += 3;
        } else {
            o.push(raw[i]);
            i += 1;
        }
    }
    Some(String::from_utf8_lossy(&o).into_owned())
}

/// Cleans the percent-encoded `X-Grimoire-Name` header for an uploaded recording (same character
/// sanitization as PDF upload names, without appending `.pdf`).
pub fn audio_upload_name(raw: Option<&[u8]>) -> String {
    let clean = |n: &str| -> Option<String> {
        let mapped: String = n
            .chars()
            .filter(|&c| !unseen(c))
            .map(|c| match c {
                '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{2800}' | '\u{3000}' => ' ',
                '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '\u{fdd0}'..='\u{fdef}' | '\u{fffd}'..='\u{ffff}' => '_',
                c if c.is_control() || matches!(c as u32, 0xe000..=0xf8ff | 0xf0000..=0x10ffff) || (c as u32 & 0xfffe) == 0xfffe => '_',
                c => c,
            })
            .collect();
        let mut s = mapped.trim_matches([' ', '.']).to_string();
        while s.len() > FS_NAME_MAX {
            s.pop();
        }
        let s = s.trim_end_matches([' ', '.']).to_string();
        (!s.is_empty()).then_some(s)
    };
    raw.and_then(percent_decoded).and_then(|n| clean(&n)).unwrap_or_else(|| AUDIO_FALLBACK.to_string())
}

/// Parses a signed decimal `i64` HTTP header value (up to 17 ASCII bytes, optional leading `-`).
pub fn header_i64(v: Option<&[u8]>) -> Option<i64> {
    let v = v?.trim_ascii();
    if v.is_empty() || v.len() > 17 {
        return None;
    }
    let digits = v.strip_prefix(b"-").unwrap_or(v);
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(v).ok()?.parse::<i64>().ok()
}

/// Parses a browser timezone offset in minutes (`-840..=840`) from an HTTP header value.
pub fn header_i32(v: Option<&[u8]>) -> Option<i32> {
    let n = header_i64(v)?;
    (-840..=840).contains(&n).then_some(n as i32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_upload_rules_work() {
        assert_eq!(AUDIO_UPLOAD_MAX, 134_217_728);
        assert_eq!(AUDIO_BODY_MS, 1_200_000);
        assert_eq!(audio_upload_name(Some(b"Voice%20251225_140200.m4a")), "Voice 251225_140200.m4a");
        assert_eq!(audio_upload_name(Some(b"..%2F..%2Fevil.mp3")), "_.._evil.mp3");
        assert_eq!(audio_upload_name(Some(b"x%E2%80%AE.m4a")), "x.m4a");
        assert_eq!(audio_upload_name(Some(b" . ")), AUDIO_FALLBACK);
        assert_eq!(audio_upload_name(None), AUDIO_FALLBACK);
        assert_eq!(header_i64(Some(b"1766671320000")), Some(1_766_671_320_000));
        assert_eq!(header_i64(Some(b" -42 ")), Some(-42));
        assert_eq!(header_i64(Some(b"+5")), None);
        assert_eq!(header_i64(Some(b"")), None);
        assert_eq!(header_i64(Some(b"12a")), None);
        assert_eq!(header_i32(Some(b"-300")), Some(-300));
        assert_eq!(header_i32(Some(b"480")), Some(480));
        assert_eq!(header_i32(Some(b"900")), None);
        assert!(audio_magic_ok(b"\x00\x00\x00\x1cftypM4A "));
        assert!(audio_magic_ok(b"ID3\x04\x00\x00\x00\x00\x00\x00\x00\x00"));
        assert!(audio_magic_ok(&[0xFF, 0xFB, 0x90, 0, 0, 0, 0, 0, 0, 0, 0, 0]));
        assert!(!audio_magic_ok(b"%PDF-1.4\n1 0"));
    }
}
