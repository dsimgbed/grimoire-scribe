//! Line-up maths for ink + audio sessions (fork: Sessions).
//!
//! Pure clock alignment between a phone recording uploaded over Share and a Kindle ink session.
//! When the phone uploads a recording, the Share page sends the phone's current wall clock
//! (`phone_now_ms`), the file's `lastModified`, and its timezone offset; the Kindle pairs those
//! with its own `CLOCK_BOOTTIME`, `CLOCK_REALTIME`, and kernel `boot_id` read at upload time.
//!
//! Using the phone's own clock difference (`phone_now_ms - phone_start`) cancels any constant
//! clock skew between phone and Kindle. Mapping that elapsed time onto `CLOCK_BOOTTIME` when the
//! Kindle has not rebooted (`boot_id` matches) makes alignment immune to Kindle sleep and NTP
//! wall-clock jumps. If the Kindle restarted between the session and the upload, alignment falls
//! back to `CLOCK_REALTIME` and marks the result approximate so the owner knows to check and nudge.

/// Measured lag (2026-12-25, owner's Samsung Voice Recorder): actual audio capture starts
/// 1.2 s after the local timestamp embedded in the default filename (`Voice YYMMDD_HHMMSS.m4a`).
pub const NAME_LAG_MS: i64 = 1200;

/// Clock readings taken on both devices at the moment the phone uploads a recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadClock {
    pub phone_now_ms: i64,
    pub kindle_boot_ms: u64,
    pub kindle_real_ms: i64,
    pub boot_id: String,
}

/// Timing metadata extracted from an uploaded recording before attaching it to a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    pub last_modified_ms: i64,
    pub duration_ms: u64,
    pub name_start_ms: Option<i64>,
}

/// Start timestamps, duration, and boot identity of a candidate ink session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTimes {
    pub start_boot_ms: u64,
    pub start_real_ms: i64,
    pub dur_ms: u64,
    pub boot_id: String,
}

/// Computed alignment between a recording and a single ink session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineUp {
    pub offset_ms: i64,
    pub approx: bool,
    pub plausible: bool,
    pub overlap_ms: u64,
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => Some(if is_leap_year(year) { 29 } else { 28 }),
        _ => None,
    }
}

/// Days since Unix epoch (1970-01-01) for a valid proleptic Gregorian civil date.
/// Algorithm by Howard Hinnant (`days_from_civil`).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + (doe as i64) - 719_468
}

fn parse_digits(slice: &[u8]) -> u32 {
    let mut v: u32 = 0;
    for &b in slice {
        v = v * 10 + u32::from(b - b'0');
    }
    v
}

/// Parses `YYMMDD_HHMMSS` or `YYYYMMDD_HHMMSS` anywhere in `name` (not embedded in a longer
/// digit run), interprets it in the phone's local timezone, and returns Unix UTC milliseconds:
/// `local_ms + tz_offset_min * 60_000` (`tz_offset_min` follows JS `Date.getTimezoneOffset()`,
/// e.g. −300 for UTC+5). Returns `None` if no valid timestamp is present.
pub fn name_start_ms(name: &str, tz_offset_min: i32) -> Option<i64> {
    let bytes = name.as_bytes();
    for u in 0..bytes.len() {
        if bytes[u] != b'_' {
            continue;
        }
        let mut d_start = u;
        while d_start > 0 && bytes[d_start - 1].is_ascii_digit() {
            d_start -= 1;
        }
        let mut t_end = u + 1;
        while t_end < bytes.len() && bytes[t_end].is_ascii_digit() {
            t_end += 1;
        }
        let date_len = u - d_start;
        let time_len = t_end - (u + 1);
        if (date_len != 6 && date_len != 8) || time_len != 6 {
            continue;
        }

        let date = &bytes[d_start..u];
        let time = &bytes[u + 1..t_end];
        let (year, month, day) = if date_len == 6 {
            (
                2000 + i64::from(parse_digits(&date[0..2])),
                parse_digits(&date[2..4]),
                parse_digits(&date[4..6]),
            )
        } else {
            (
                i64::from(parse_digits(&date[0..4])),
                parse_digits(&date[4..6]),
                parse_digits(&date[6..8]),
            )
        };
        let hour = parse_digits(&time[0..2]);
        let min = parse_digits(&time[2..4]);
        let sec = parse_digits(&time[4..6]);

        let Some(max_day) = days_in_month(year, month) else {
            continue;
        };
        if day < 1 || day > max_day || hour >= 24 || min >= 60 || sec >= 60 {
            continue;
        }

        let days = days_from_civil(year, month, day);
        let secs_of_day = i64::from(hour) * 3_600 + i64::from(min) * 60 + i64::from(sec);
        let local_ms = i128::from(days) * 86_400_000 + i128::from(secs_of_day) * 1_000;
        let utc_ms = local_ms + i128::from(tz_offset_min) * 60_000;
        if let Ok(ms) = i64::try_from(utc_ms) {
            return Some(ms);
        }
    }
    None
}

/// Computes the audio offset, overlap, plausibility, and approximation flag for `rec` against `s`.
pub fn line_up(up: &UploadClock, rec: &Recording, s: &SessionTimes) -> LineUp {
    let (phone_start, approx_src) = match rec.name_start_ms {
        Some(t) => (i128::from(t) + i128::from(NAME_LAG_MS), false),
        None => (i128::from(rec.last_modified_ms) - i128::from(rec.duration_ms), true),
    };
    let ago = i128::from(up.phone_now_ms) - phone_start;

    let same_boot = !up.boot_id.is_empty() && up.boot_id == s.boot_id;
    let (rec_start, sess_start, base_approx) = if same_boot {
        (i128::from(up.kindle_boot_ms) - ago, i128::from(s.start_boot_ms), approx_src)
    } else {
        (i128::from(up.kindle_real_ms) - ago, i128::from(s.start_real_ms), true)
    };

    let rec_end = rec_start + i128::from(rec.duration_ms);
    let sess_end = sess_start + i128::from(s.dur_ms);
    let lo = rec_start.max(sess_start);
    let hi = rec_end.min(sess_end);
    let overlap_ms = if hi > lo { u64::try_from(hi - lo).unwrap_or(u64::MAX) } else { 0 };

    let min_dur = rec.duration_ms.min(s.dur_ms);
    let threshold = 30_000u64.min(min_dur / 2);
    let plausible = overlap_ms > 0 && overlap_ms >= threshold;

    let (offset_ms, approx) = if plausible {
        let raw_offset = sess_start - rec_start;
        let clamped = raw_offset.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
        (clamped, base_approx)
    } else {
        (0, true)
    };

    LineUp { offset_ms, approx, plausible, overlap_ms }
}

/// Converts a session log timestamp (`log_t`, ms since session start) to a position in the
/// recording (`max(0, log_t + offset_ms + nudge_ms)`).
pub fn audio_pos_ms(log_t: u32, offset_ms: i64, nudge_ms: i64) -> u64 {
    let pos = i128::from(log_t) + i128::from(offset_ms) + i128::from(nudge_ms);
    if pos <= 0 {
        0
    } else {
        u64::try_from(pos).unwrap_or(u64::MAX)
    }
}

/// Picks the plausible session with the largest overlap against `rec`, returning
/// `(best_index, ambiguous)` where `ambiguous` is true when the second-best plausible overlap is
/// at least 80% of the best.
pub fn best_session(
    up: &UploadClock,
    rec: &Recording,
    all: &[SessionTimes],
) -> (Option<usize>, bool) {
    let mut best: Option<(usize, u64)> = None;
    let mut second_ov: u64 = 0;

    for (i, s) in all.iter().enumerate() {
        let lu = line_up(up, rec, s);
        if !lu.plausible {
            continue;
        }
        match best {
            None => best = Some((i, lu.overlap_ms)),
            Some((_, best_ov)) if lu.overlap_ms > best_ov => {
                second_ov = best_ov;
                best = Some((i, lu.overlap_ms));
            }
            Some(_) => {
                if lu.overlap_ms > second_ov {
                    second_ov = lu.overlap_ms;
                }
            }
        }
    }

    match best {
        None => (None, false),
        Some((idx, best_ov)) => {
            let ambiguous = u128::from(second_ov) * 5 >= u128::from(best_ov) * 4;
            (Some(idx), ambiguous)
        }
    }
}
