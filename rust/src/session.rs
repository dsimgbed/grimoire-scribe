//! Ink session recorder (`notebooks/<nb>/sessions/<sid>.{log,ini}`, fork: Sessions).
//!
//! Keeps the single active session's state in a thread-local (like other editor-thread state),
//! buffers change records from thin editor hooks without touching the disk on the pen path, and
//! appends them to the session's `.log` in `session_tick()`. The live page `.qpg` file is never
//! written by this module.

use crate::prelude::*;
use crate::session_log::{page_diff, rec_encode, Rec, StrokeKey, LOG_MAGIC};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Hard session duration cap: 2 hours (7,200,000 ms).
pub const SESSION_MAX_MS: u64 = 7_200_000;
/// Hard session log size cap: 64 MiB.
pub const SESSION_LOG_MAX_BYTES: u64 = 64 * 1024 * 1024;

const FLUSH_INTERVAL_MS: u64 = 2_000;
const FLUSH_RETRY_BACKOFF_MS: u64 = 2_000;
const FLUSH_BYTES_THRESHOLD: usize = 256 * 1024;
const ANCHOR_DRIFT_MS: i128 = 1_000;
const SID_COLLISION_MAX: u32 = 9_999;

struct TestClock {
    boot_ms: u64,
    real_ms: i64,
    boot_id: String,
}

struct ActiveSession {
    sid: String,
    nb_id: String,
    log_path: PathBuf,
    ini_path: PathBuf,
    start_boot_ms: u64,
    start_real_ms: i64,
    boot_id: String,
    last_flush_boot_ms: u64,
    retry_after_boot_ms: u64,
    last_anchor_offset_ms: i128,
    written_bytes: u64,
    buf: Vec<u8>,
    pages: HashMap<u32, Vec<StrokeKey>>,
    pages_order: Vec<u32>,
    ini_pages_len: usize,
}

static SESSION_CACHE_GEN: AtomicU64 = AtomicU64::new(1);

/// Monotonic counter bumped whenever session `.ini` files change (stop, attach, nudge, write).
pub(crate) fn session_cache_gen() -> u64 {
    SESSION_CACHE_GEN.load(Ordering::Acquire)
}

/// Invalidates cached session `.ini` lookups across threads.
pub(crate) fn session_cache_bump() {
    SESSION_CACHE_GEN.fetch_add(1, Ordering::AcqRel);
}

/// Reason a session stopped automatically from `session_tick`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionStopReason {
    TimeLimit,
    SizeLimit,
}

thread_local! {
    static TEST_CLOCK: RefCell<Option<TestClock>> = const { RefCell::new(None) };
    static STATE: RefCell<Option<ActiveSession>> = const { RefCell::new(None) };
    static LAST_AUTO_STOP: RefCell<Option<SessionStopReason>> = const { RefCell::new(None) };
    #[cfg(test)]
    static TEST_FAIL_WRITE_AFTER: RefCell<Option<usize>> = const { RefCell::new(None) };
}

/// Takes and clears the most recent auto-stop reason recorded by `session_tick`.
pub fn session_take_auto_stop() -> Option<SessionStopReason> {
    LAST_AUTO_STOP.with(|c| c.borrow_mut().take())
}

#[cfg(test)]
pub(crate) fn test_set_written_bytes(bytes: u64) {
    STATE.with(|cell| {
        if let Some(st) = cell.borrow_mut().as_mut() {
            st.written_bytes = bytes;
        }
    });
}

/// Summary of the currently running ink session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionInfo {
    pub sid: String,
    pub nb_id: String,
    pub start_real_ms: i64,
    pub elapsed_ms: u64,
}

/// Errors returned by `session_start`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionErr {
    AlreadyRunning,
    Io,
}

/// Metadata stored in `notebooks/<nb>/sessions/<sid>.ini`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionIni {
    pub version: u32,
    pub notebook: String,
    pub start_boot_ms: u64,
    pub start_real_ms: i64,
    pub stop_boot_ms: Option<u64>,
    pub stop_real_ms: Option<i64>,
    pub boot_id: String,
    pub pages: Vec<u32>,
    pub audio: Option<String>,
    pub audio_ms: u64,
    pub offset_ms: i64,
    pub nudge_ms: i64,
    pub approx: bool,
}

impl Default for SessionIni {
    fn default() -> Self {
        Self {
            version: 1,
            notebook: String::new(),
            start_boot_ms: 0,
            start_real_ms: 0,
            stop_boot_ms: None,
            stop_real_ms: None,
            boot_id: String::new(),
            pages: Vec::new(),
            audio: None,
            audio_ms: 0,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        }
    }
}

/// Sets a thread-local clock override for `boot_ms()`, `real_ms()`, and `boot_id()`.
/// Always compiled (not behind `cfg(test)`) so integration tests in `rust/tests/` can drive time.
#[doc(hidden)]
pub fn test_clock_set(boot_ms: u64, real_ms: i64, boot_id: &str) {
    TEST_CLOCK.with(|c| {
        *c.borrow_mut() = Some(TestClock {
            boot_ms,
            real_ms,
            boot_id: boot_id.to_string(),
        });
    });
}

/// Clears any thread-local clock override set by `test_clock_set`.
#[doc(hidden)]
pub fn test_clock_clear() {
    TEST_CLOCK.with(|c| {
        *c.borrow_mut() = None;
    });
}

fn read_clock(id: libc::clockid_t) -> Option<libc::timespec> {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: clock_gettime writes one timespec into our local.
    if unsafe { libc::clock_gettime(id, &mut ts) } == 0 {
        Some(ts)
    } else {
        None
    }
}

/// Monotonic boot clock in milliseconds (`CLOCK_BOOTTIME`), which keeps counting through sleep.
pub fn boot_ms() -> u64 {
    if let Some(ms) = TEST_CLOCK.with(|c| c.borrow().as_ref().map(|t| t.boot_ms)) {
        return ms;
    }
    let Some(ts) = read_clock(libc::CLOCK_BOOTTIME) else {
        return 0;
    };
    let sec = (ts.tv_sec as i64).max(0) as u64;
    let nsec = (ts.tv_nsec as i64).max(0) as u64;
    sec.saturating_mul(1000).saturating_add(nsec / 1_000_000)
}

/// Wall clock in Unix milliseconds (`CLOCK_REALTIME`).
pub fn real_ms() -> i64 {
    if let Some(ms) = TEST_CLOCK.with(|c| c.borrow().as_ref().map(|t| t.real_ms)) {
        return ms;
    }
    let Some(ts) = read_clock(libc::CLOCK_REALTIME) else {
        return 0;
    };
    (ts.tv_sec as i64)
        .saturating_mul(1000)
        .saturating_add((ts.tv_nsec as i64) / 1_000_000)
}

/// Kernel boot UUID (`/proc/sys/kernel/random/boot_id`), or `""` if unreadable.
pub fn boot_id() -> String {
    if let Some(id) = TEST_CLOCK.with(|c| c.borrow().as_ref().map(|t| t.boot_id.clone())) {
        return id;
    }
    fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// Directory `notebooks/<nb_id>/sessions` under the current store root, or an empty `PathBuf`
/// if `nb_id` is not a valid notebook id.
pub fn sessions_dir(nb_id: &str) -> PathBuf {
    let mut dir = String::new();
    if store_notebook_dir(nb_id, &mut dir, 600) != 0 {
        return PathBuf::new();
    }
    PathBuf::from(dir).join("sessions")
}

/// Reads and parses a session `.ini` file. Returns `None` if unreadable, missing `version=1`, or
/// missing `notebook`. Unknown keys are ignored for forward compatibility.
pub fn session_ini_read(path: &Path) -> Option<SessionIni> {
    let text = fs::read_to_string(path).ok()?;
    let mut ini = SessionIni::default();
    let mut version: Option<u32> = None;

    for raw in text.lines() {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match k {
            "version" => version = v.parse::<u32>().ok(),
            "notebook" => ini.notebook = v.to_string(),
            "start_boot_ms" => {
                if let Ok(n) = v.parse::<u64>() {
                    ini.start_boot_ms = n;
                }
            }
            "start_real_ms" => {
                if let Ok(n) = v.parse::<i64>() {
                    ini.start_real_ms = n;
                }
            }
            "stop_boot_ms" => {
                ini.stop_boot_ms = if v.is_empty() { None } else { v.parse::<u64>().ok() };
            }
            "stop_real_ms" => {
                ini.stop_real_ms = if v.is_empty() { None } else { v.parse::<i64>().ok() };
            }
            "boot_id" => ini.boot_id = v.to_string(),
            "pages" => {
                ini.pages = v
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| s.trim().parse::<u32>().ok())
                    .collect();
            }
            "audio" => {
                ini.audio = if v.is_empty() { None } else { Some(v.to_string()) };
            }
            "audio_ms" => {
                if let Ok(n) = v.parse::<u64>() {
                    ini.audio_ms = n;
                }
            }
            "offset_ms" => {
                if let Ok(n) = v.parse::<i64>() {
                    ini.offset_ms = n;
                }
            }
            "nudge_ms" => {
                if let Ok(n) = v.parse::<i64>() {
                    ini.nudge_ms = n;
                }
            }
            "approx" => {
                ini.approx = matches!(v, "1" | "true");
            }
            _ => {}
        }
    }

    if version != Some(1) || ini.notebook.is_empty() {
        return None;
    }
    ini.version = 1;
    Some(ini)
}

/// Atomically writes `ini` to `path` via a sibling `.tmp` file and rename.
pub fn session_ini_write(path: &Path, ini: &SessionIni) -> std::io::Result<()> {
    let mut out = String::with_capacity(256);
    out.push_str(&format!("version={}\n", ini.version));
    out.push_str(&format!("notebook={}\n", ini.notebook));
    out.push_str(&format!("start_boot_ms={}\n", ini.start_boot_ms));
    out.push_str(&format!("start_real_ms={}\n", ini.start_real_ms));
    match ini.stop_boot_ms {
        Some(v) => out.push_str(&format!("stop_boot_ms={v}\n")),
        None => out.push_str("stop_boot_ms=\n"),
    }
    match ini.stop_real_ms {
        Some(v) => out.push_str(&format!("stop_real_ms={v}\n")),
        None => out.push_str("stop_real_ms=\n"),
    }
    out.push_str(&format!("boot_id={}\n", ini.boot_id));
    out.push_str("pages=");
    for (i, pid) in ini.pages.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&pid.to_string());
    }
    out.push('\n');

    if ini.audio.is_some() || ini.audio_ms != 0 || ini.offset_ms != 0 || ini.nudge_ms != 0 || ini.approx {
        out.push_str(&format!("audio={}\n", ini.audio.as_deref().unwrap_or("")));
        out.push_str(&format!("audio_ms={}\n", ini.audio_ms));
        out.push_str(&format!("offset_ms={}\n", ini.offset_ms));
        out.push_str(&format!("nudge_ms={}\n", ini.nudge_ms));
        out.push_str(&format!("approx={}\n", u8::from(ini.approx)));
    }

    let mut tmp_os = path.as_os_str().to_os_string();
    tmp_os.push(".tmp");
    let tmp = PathBuf::from(tmp_os);

    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(out.as_bytes())?;
        f.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    session_cache_bump();
    Ok(())
}

fn format_sid_base(real_ms_val: i64) -> String {
    let secs = real_ms_val.div_euclid(1000);
    let tm = local_tm(secs);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

fn pick_unique_sid(dir: &Path, real_ms_val: i64) -> Option<String> {
    let base = format_sid_base(real_ms_val);
    let taken = |sid: &str| {
        dir.join(format!("{sid}.log")).exists() || dir.join(format!("{sid}.ini")).exists()
    };
    if !taken(&base) {
        return Some(base);
    }
    for n in 2..=SID_COLLISION_MAX {
        let cand = format!("{base}-{n}");
        if !taken(&cand) {
            return Some(cand);
        }
    }
    None
}

fn encode_add_checked(
    buf: &mut Vec<u8>,
    t: u32,
    page_id: u32,
    key: StrokeKey,
    stroke: &Stroke,
    page_w: i32,
    page_h: i32,
) {
    let before = buf.len();
    let rec = Rec::Add {
        t,
        page: page_id,
        key,
        stroke: Box::new(stroke.clone()),
    };
    rec_encode(&rec, page_w, page_h, buf);
    if buf.len() == before {
        qlog!("session: skipped Add on page %u (encode failed)", page_id);
    }
}

fn elapsed_u32(start_boot_ms: u64, now_boot_ms: u64) -> u32 {
    now_boot_ms.saturating_sub(start_boot_ms).min(u32::MAX as u64) as u32
}

fn total_buffered_bytes(st: &ActiveSession) -> u64 {
    st.written_bytes.saturating_add(st.buf.len() as u64)
}

fn write_buf_bytes(f: &mut fs::File, buf: &[u8]) -> std::io::Result<()> {
    #[cfg(test)]
    if let Some(limit) = TEST_FAIL_WRITE_AFTER.with(|c| c.borrow_mut().take()) {
        let partial = limit.min(buf.len());
        if partial > 0 {
            f.write_all(&buf[..partial])?;
        }
        return Err(std::io::Error::from_raw_os_error(libc::ENOSPC));
    }
    f.write_all(buf)
}

fn flush_buf(st: &mut ActiveSession, now_boot_ms: u64) -> bool {
    if st.buf.is_empty() {
        return true;
    }
    let known_good = st.written_bytes;
    let res = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&st.log_path)
        .and_then(|mut f| match write_buf_bytes(&mut f, &st.buf) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = f.set_len(known_good);
                Err(e)
            }
        });
    match res {
        Ok(()) => {
            st.written_bytes = st.written_bytes.saturating_add(st.buf.len() as u64);
            st.buf.clear();
            st.last_flush_boot_ms = now_boot_ms;
            st.retry_after_boot_ms = 0;
            if st.pages_order.len() > st.ini_pages_len {
                let ini = build_ini(st, None, None);
                if session_ini_write(&st.ini_path, &ini).is_ok() {
                    st.ini_pages_len = st.pages_order.len();
                }
            }
            true
        }
        Err(_) => {
            st.retry_after_boot_ms = now_boot_ms.saturating_add(FLUSH_RETRY_BACKOFF_MS);
            qlog!("session: flush failed for %s", st.sid.as_str());
            false
        }
    }
}

fn build_ini(st: &ActiveSession, stop_boot_ms: Option<u64>, stop_real_ms: Option<i64>) -> SessionIni {
    SessionIni {
        version: 1,
        notebook: st.nb_id.clone(),
        start_boot_ms: st.start_boot_ms,
        start_real_ms: st.start_real_ms,
        stop_boot_ms,
        stop_real_ms,
        boot_id: st.boot_id.clone(),
        pages: st.pages_order.clone(),
        audio: None,
        audio_ms: 0,
        offset_ms: 0,
        nudge_ms: 0,
        approx: false,
    }
}

fn finalize_session(mut st: ActiveSession, now_boot_ms: u64, now_real_ms: i64) {
    let t = elapsed_u32(st.start_boot_ms, now_boot_ms);
    rec_encode(
        &Rec::Anchor { t, boot_ms: now_boot_ms, real_ms: now_real_ms },
        0,
        0,
        &mut st.buf,
    );
    rec_encode(&Rec::Stop { t }, 0, 0, &mut st.buf);
    let _ = flush_buf(&mut st, now_boot_ms);
    let ini = build_ini(&st, Some(now_boot_ms), Some(now_real_ms));
    if session_ini_write(&st.ini_path, &ini).is_err() {
        qlog!("session: failed to write final ini for %s", st.sid.as_str());
    }
}

fn note_page_inner(st: &mut ActiveSession, page_id: u32, page: &Page, t: u32) {
    if total_buffered_bytes(st) >= SESSION_LOG_MAX_BYTES {
        return;
    }
    if let Some(prev) = st.pages.get_mut(&page_id) {
        let (added, removed, new_keys) = page_diff(prev, page);
        if added.is_empty() && removed.is_empty() {
            return;
        }
        let written = st.written_bytes;
        for key in removed {
            if written.saturating_add(st.buf.len() as u64) >= SESSION_LOG_MAX_BYTES {
                break;
            }
            rec_encode(&Rec::Remove { t, page: page_id, key }, page.w, page.h, &mut st.buf);
        }
        for idx in added {
            if written.saturating_add(st.buf.len() as u64) >= SESSION_LOG_MAX_BYTES {
                break;
            }
            if let Some(stroke) = page.strokes.get(idx) {
                encode_add_checked(&mut st.buf, t, page_id, new_keys[idx], stroke, page.w, page.h);
            }
        }
        *prev = new_keys;
    } else {
        st.pages_order.push(page_id);
        let mut keys = Vec::with_capacity(page.strokes.len());
        for stroke in &page.strokes {
            let key = crate::session_log::stroke_key(stroke);
            keys.push(key);
            if total_buffered_bytes(st) < SESSION_LOG_MAX_BYTES {
                encode_add_checked(&mut st.buf, t, page_id, key, stroke, page.w, page.h);
            }
        }
        st.pages.insert(page_id, keys);
    }
}

/// Starts a new ink session on `(nb_id, page_id, page)`.
///
/// Writes `<sid>.log` (magic, `Anchor`, `View`, and a base `Add` for every stroke currently on
/// `page` at `t = 0`) and `<sid>.ini`. Only one session may run at a time across notebooks.
pub fn session_start(nb_id: &str, page_id: u32, page: &Page) -> Result<SessionInfo, SessionErr> {
    let already = STATE.with(|cell| cell.borrow().is_some());
    if already {
        return Err(SessionErr::AlreadyRunning);
    }

    let dir = sessions_dir(nb_id);
    if dir.as_os_str().is_empty() {
        return Err(SessionErr::Io);
    }
    if fs::create_dir_all(&dir).is_err() {
        return Err(SessionErr::Io);
    }

    let b = boot_ms();
    let r = real_ms();
    let bid = boot_id();
    let sid = pick_unique_sid(&dir, r).ok_or(SessionErr::Io)?;
    let log_path = dir.join(format!("{sid}.log"));
    let ini_path = dir.join(format!("{sid}.ini"));

    let mut initial = Vec::with_capacity(128 + page.strokes.len().saturating_mul(64));
    initial.extend_from_slice(LOG_MAGIC);
    rec_encode(&Rec::Anchor { t: 0, boot_ms: b, real_ms: r }, page.w, page.h, &mut initial);
    rec_encode(&Rec::View { t: 0, page: page_id }, page.w, page.h, &mut initial);

    let mut base_keys = Vec::with_capacity(page.strokes.len());
    for stroke in &page.strokes {
        let key = crate::session_log::stroke_key(stroke);
        base_keys.push(key);
        encode_add_checked(&mut initial, 0, page_id, key, stroke, page.w, page.h);
    }

    let write_log = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&log_path)
        .and_then(|mut f| f.write_all(&initial));
    if write_log.is_err() {
        let _ = fs::remove_file(&log_path);
        return Err(SessionErr::Io);
    }

    let mut pages = HashMap::new();
    pages.insert(page_id, base_keys);

    let st = ActiveSession {
        sid: sid.clone(),
        nb_id: nb_id.to_string(),
        log_path: log_path.clone(),
        ini_path: ini_path.clone(),
        start_boot_ms: b,
        start_real_ms: r,
        boot_id: bid,
        last_flush_boot_ms: b,
        retry_after_boot_ms: 0,
        last_anchor_offset_ms: (r as i128) - (b as i128),
        written_bytes: initial.len() as u64,
        buf: Vec::new(),
        pages,
        pages_order: vec![page_id],
        ini_pages_len: 1,
    };

    let ini = build_ini(&st, None, None);
    if session_ini_write(&ini_path, &ini).is_err() {
        let _ = fs::remove_file(&log_path);
        return Err(SessionErr::Io);
    }

    LAST_AUTO_STOP.with(|c| {
        *c.borrow_mut() = None;
    });
    STATE.with(|cell| {
        *cell.borrow_mut() = Some(st);
    });

    Ok(SessionInfo {
        sid,
        nb_id: nb_id.to_string(),
        start_real_ms: r,
        elapsed_ms: 0,
    })
}

/// Stops the active ink session (if any), flushing pending records, a final `Anchor` + `Stop`,
/// and updating `<sid>.ini`.
pub fn session_stop() {
    let taken = STATE.with(|cell| cell.borrow_mut().take());
    if let Some(st) = taken {
        let now_b = boot_ms();
        let now_r = real_ms();
        finalize_session(st, now_b, now_r);
        session_cache_bump();
    }
}

/// Stops the active ink session only if it belongs to `nb_id`.
pub fn session_stop_if(nb_id: &str) {
    let matches = STATE.with(|cell| {
        cell.borrow().as_ref().is_some_and(|st| st.nb_id == nb_id)
    });
    if matches {
        session_stop();
    }
}

/// Returns a snapshot of the active session's metadata, or `None` if no session is running.
pub fn session_active() -> Option<SessionInfo> {
    let now_b = boot_ms();
    STATE.with(|cell| {
        cell.borrow().as_ref().map(|st| SessionInfo {
            sid: st.sid.clone(),
            nb_id: st.nb_id.clone(),
            start_real_ms: st.start_real_ms,
            elapsed_ms: now_b.saturating_sub(st.start_boot_ms),
        })
    })
}

/// Notes a page ink change on `(nb_id, page_id)`. Buffers records only; never performs disk I/O.
pub fn session_note_page(nb_id: &str, page_id: u32, page: &Page) {
    let now_b = boot_ms();
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return;
        };
        if st.nb_id != nb_id {
            return;
        }
        let t = elapsed_u32(st.start_boot_ms, now_b);
        note_page_inner(st, page_id, page, t);
    });
}

/// Notes a page view change on `(nb_id, page_id)`, logging a `View` record then noting the page.
/// Buffers records only; never performs disk I/O.
pub fn session_note_view(nb_id: &str, page_id: u32, page: &Page) {
    let now_b = boot_ms();
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return;
        };
        if st.nb_id != nb_id {
            return;
        }
        if total_buffered_bytes(st) >= SESSION_LOG_MAX_BYTES {
            return;
        }
        let t = elapsed_u32(st.start_boot_ms, now_b);
        rec_encode(&Rec::View { t, page: page_id }, page.w, page.h, &mut st.buf);
        note_page_inner(st, page_id, page, t);
    });
}

/// Helper for the editor's one-line `mark_changed` hook: skips if no open page or invalid index.
pub fn session_note_open_page(nb_id: &str, page_ids: &[u32], index: i32, page: Option<&Page>) {
    if let (Some(&pid), Some(p)) = (usize::try_from(index).ok().and_then(|i| page_ids.get(i)), page) {
        session_note_page(nb_id, pid, p);
    }
}

/// Helper for the editor's one-line `go_to_page` hook: skips if no open page or invalid index.
pub fn session_note_open_view(nb_id: &str, page_ids: &[u32], index: i32, page: Option<&Page>) {
    if let (Some(&pid), Some(p)) = (usize::try_from(index).ok().and_then(|i| page_ids.get(i)), page) {
        session_note_view(nb_id, pid, p);
    }
}

/// Periodic maintenance called from `editor_tick`:
/// - Auto-stops at `SESSION_MAX_MS` (2 h) or when the log reaches `SESSION_LOG_MAX_BYTES` (64 MiB).
/// - Appends an `Anchor` record if `real_ms - boot_ms` moved by > 1000 ms since the last anchor.
/// - Flushes buffered records to `<sid>.log` when >= 2 s elapsed since the last write or >= 256 KiB
///   is buffered.
pub fn session_tick() {
    let stop_reason = STATE.with(|cell| {
        let guard = cell.borrow();
        let st = guard.as_ref()?;
        let now_b = boot_ms();
        let elapsed = now_b.saturating_sub(st.start_boot_ms);
        if elapsed >= SESSION_MAX_MS {
            Some(SessionStopReason::TimeLimit)
        } else if total_buffered_bytes(st) >= SESSION_LOG_MAX_BYTES {
            Some(SessionStopReason::SizeLimit)
        } else {
            None
        }
    });

    if let Some(reason) = stop_reason {
        LAST_AUTO_STOP.with(|c| {
            *c.borrow_mut() = Some(reason);
        });
        session_stop();
        return;
    }

    let now_b = boot_ms();
    let now_r = real_ms();
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some(st) = guard.as_mut() else {
            return;
        };
        let cur_offset = (now_r as i128) - (now_b as i128);
        if (cur_offset - st.last_anchor_offset_ms).abs() > ANCHOR_DRIFT_MS {
            let t = elapsed_u32(st.start_boot_ms, now_b);
            rec_encode(
                &Rec::Anchor { t, boot_ms: now_b, real_ms: now_r },
                0,
                0,
                &mut st.buf,
            );
            st.last_anchor_offset_ms = cur_offset;
        }

        let since_flush = now_b.saturating_sub(st.last_flush_boot_ms);
        if !st.buf.is_empty()
            && now_b >= st.retry_after_boot_ms
            && (since_flush >= FLUSH_INTERVAL_MS || st.buf.len() >= FLUSH_BYTES_THRESHOLD)
        {
            flush_buf(st, now_b);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session_log::log_decode;

    struct Guard(PathBuf);
    impl Guard {
        fn new(tag: &str) -> Self {
            session_stop();
            test_clock_clear();
            let base = std::env::var("GRIMOIRE_TEST_TMP")
                .map(PathBuf::from)
                .unwrap_or_else(|_| std::env::temp_dir());
            let root = base.join(format!("grimoire-session-unit-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&root);
            assert_eq!(store_init(root.to_str().unwrap()), 0);
            Self(root)
        }
    }
    impl Drop for Guard {
        fn drop(&mut self) {
            session_stop();
            TEST_FAIL_WRITE_AFTER.with(|c| *c.borrow_mut() = None);
            test_clock_clear();
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn stroke_sample(seed: u32, x0: f32, y0: f32) -> Box<Stroke> {
        let mut params = ToolParams::default();
        tool_params_default(TOOL_PENCIL, &mut params);
        let mut s = stroke_new(TOOL_PENCIL, &params, seed);
        for i in 0..4 {
            stroke_append(
                &mut s,
                &PenSample {
                    x: x0 + i as f32 * 5.0,
                    y: y0 + i as f32 * 3.0,
                    pressure: 0.5,
                    t_ms: i * 10,
                    ..Default::default()
                },
                300.0,
            );
        }
        s
    }

    #[test]
    fn open_page_and_view_helpers_skip_missing_or_invalid_index() {
        let _g = Guard::new("hook_helpers");
        let nb = "nb-hooks";
        test_clock_set(1_000, 1_766_670_000_000, "b1");

        let mut p1 = page_new(1860, 2480, PAPER_BLANK);
        let info = session_start(nb, 10, &p1).expect("start");
        let page_ids = [10u32, 20u32];

        // Out-of-bounds / negative / None page are safe no-ops.
        test_clock_set(1_200, 1_766_670_000_200, "b1");
        session_note_open_page(nb, &page_ids, -1, Some(&p1));
        session_note_open_page(nb, &page_ids, 9, Some(&p1));
        session_note_open_page(nb, &page_ids, 0, None);
        session_note_open_view(nb, &page_ids, -1, Some(&p1));
        session_note_open_view(nb, &page_ids, 0, None);

        // Valid open page + open view forward to session_note_page / session_note_view.
        let s1 = stroke_sample(1, 10.0, 20.0);
        let k1 = crate::session_log::stroke_key(&s1);
        page_add(&mut p1, s1);
        session_note_open_page(nb, &page_ids, 0, Some(&p1));

        let mut p2 = page_new(1860, 2480, PAPER_BLANK);
        let s2 = stroke_sample(2, 40.0, 50.0);
        let k2 = crate::session_log::stroke_key(&s2);
        page_add(&mut p2, s2);
        test_clock_set(1_500, 1_766_670_000_500, "b1");
        session_note_open_view(nb, &page_ids, 1, Some(&p2));

        session_stop();
        let bytes = fs::read(sessions_dir(nb).join(format!("{}.log", info.sid))).unwrap();
        let (recs, clean) = log_decode(&bytes);
        assert!(clean);
        assert!(recs.iter().any(|r| matches!(r, Rec::Add { t: 200, page: 10, key, .. } if *key == k1)));
        assert!(recs.iter().any(|r| matches!(r, Rec::View { t: 500, page: 20 })));
        assert!(recs.iter().any(|r| matches!(r, Rec::Add { t: 500, page: 20, key, .. } if *key == k2)));
    }

    #[test]
    fn tick_flushes_at_256kib_threshold_and_stops_at_64mib_cap() {
        let _g = Guard::new("thresholds");
        let nb = "nb-thresh";
        test_clock_set(5_000, 1_766_670_005_000, "b2");

        let page = page_new(1860, 2480, PAPER_BLANK);
        let info = session_start(nb, 1, &page).expect("start");
        let log_path = sessions_dir(nb).join(format!("{}.log", info.sid));
        let start_len = fs::metadata(&log_path).unwrap().len();

        // Buffer >= 256 KiB of valid Stop/View records at t = 100 ms (< 2 s): tick must flush immediately.
        test_clock_set(5_100, 1_766_670_005_100, "b2");
        STATE.with(|cell| {
            let mut g = cell.borrow_mut();
            let st = g.as_mut().unwrap();
            while st.buf.len() < FLUSH_BYTES_THRESHOLD {
                rec_encode(&Rec::View { t: 100, page: 1 }, 1860, 2480, &mut st.buf);
            }
        });
        session_tick();
        assert!(
            fs::metadata(&log_path).unwrap().len() >= start_len + FLUSH_BYTES_THRESHOLD as u64,
            "tick must flush once >= 256 KiB buffered even before 2 s"
        );
        assert!(session_active().is_some());

        // Simulate written_bytes hitting the 64 MiB cap without writing 64 MiB to disk.
        STATE.with(|cell| {
            let mut g = cell.borrow_mut();
            let st = g.as_mut().unwrap();
            st.written_bytes = SESSION_LOG_MAX_BYTES;
        });
        test_clock_set(5_200, 1_766_670_005_200, "b2");
        session_tick();
        assert!(session_active().is_none(), "session must auto-stop at 64 MiB log cap");
    }

    #[test]
    fn editor_hooks_wire_pen_turn_tick_and_close() {
        let _g = Guard::new("editor_hooks");
        ui_init(300.0);
        assert_eq!(font_init(), 0);

        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("HookTest", "", PAPER_BLANK, &mut nb), 0);
        assert!(store_add_page(&mut nb, 1, PAPER_BLANK) >= 0);
        let nb_id = nb.id.as_str().to_string();
        let pid1 = nb.page_ids[0];
        let pid2 = nb.page_ids[1];

        let mut a = App { w: 1000, h: 1400, dpi: 300.0, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, 1000, 1400), 0);
        settings_default(&mut a.settings);
        crate::editor::editor_init(&mut a);
        a.scr = ScreenId::Editor;
        crate::editor::editor_open_notebook(&mut a, &nb_id);

        let boot0 = 200_000u64;
        let real0 = 1_766_670_200_000i64;
        test_clock_set(boot0, real0, "boot-hooks");

        // Start session on currently open page 1 (empty).
        let empty = page_new(1000, 1400, PAPER_BLANK);
        let info = session_start(&nb_id, pid1, &empty).expect("session_start");
        let log_path = sessions_dir(&nb_id).join(format!("{}.log", info.sid));
        let len_after_start = fs::metadata(&log_path).unwrap().len();

        // 1. mark_changed hook: draw a stroke with PenDown -> PenMove -> PenUp.
        test_clock_set(boot0 + 400, real0 + 400, "boot-hooks");
        let down = InEvent {
            type_: InType::PenDown,
            x: 300.0,
            y: 400.0,
            pressure: 0.6,
            t_ms: 10,
            ..Default::default()
        };
        let mov = InEvent {
            type_: InType::PenMove,
            x: 360.0,
            y: 450.0,
            pressure: 0.6,
            t_ms: 26,
            ..Default::default()
        };
        let up = InEvent {
            type_: InType::PenUp,
            x: 420.0,
            y: 500.0,
            pressure: 0.0,
            t_ms: 42,
            ..Default::default()
        };
        crate::editor::editor_event(&mut a, &down);
        crate::editor::editor_event(&mut a, &mov);
        crate::editor::editor_event(&mut a, &up);
        assert_eq!(
            fs::metadata(&log_path).unwrap().len(),
            len_after_start,
            "pen lift must buffer only, no disk write"
        );

        // 2. editor_tick hook: advancing >= 2s flushes the buffered stroke to disk.
        test_clock_set(boot0 + 2_500, real0 + 2_500, "boot-hooks");
        a.asleep = true;
        crate::editor::editor_tick(&mut a, 2_500);
        a.asleep = false;
        assert!(
            fs::metadata(&log_path).unwrap().len() > len_after_start,
            "editor_tick must flush buffered session records after 2s"
        );
        let (recs_mid, clean_mid) = log_decode(&fs::read(&log_path).unwrap());
        assert!(clean_mid);
        assert!(
            recs_mid.iter().any(|r| matches!(r, Rec::Add { t: 400, page, .. } if *page == pid1)),
            "mark_changed hook must log Add on page {pid1}: {recs_mid:?}"
        );

        // 3. go_to_page hook: turning to page 2 logs View(pid2).
        test_clock_set(boot0 + 3_000, real0 + 3_000, "boot-hooks");
        assert!(crate::editor::editor_shortcut(&mut a, SHORTCUT_NEXT_PAGE));

        // 4. close_notebook hook (via editor_free): stops the active session and updates ini.
        test_clock_set(boot0 + 3_500, real0 + 3_500, "boot-hooks");
        crate::editor::editor_free(&mut a);
        assert!(session_active().is_none(), "close_notebook hook must stop session");

        let (recs_end, clean_end) = log_decode(&fs::read(&log_path).unwrap());
        assert!(clean_end);
        assert!(
            recs_end.iter().any(|r| matches!(r, Rec::View { t: 3_000, page } if *page == pid2)),
            "go_to_page hook must log View for page {pid2}: {recs_end:?}"
        );
        assert!(matches!(recs_end.last(), Some(Rec::Stop { t: 3_500 })));

        let ini = session_ini_read(&sessions_dir(&nb_id).join(format!("{}.ini", info.sid))).unwrap();
        assert_eq!(ini.pages, vec![pid1, pid2]);
        assert_eq!(ini.stop_boot_ms, Some(boot0 + 3_500));
    }

    #[test]
    fn partial_write_rolls_back_and_backs_off() {
        let _g = Guard::new("partial_write");
        let nb = "nb-partial-write";
        let boot0 = 50_000u64;
        let real0 = 1_766_670_050_000i64;
        test_clock_set(boot0, real0, "b-pw");

        let mut p1 = page_new(1860, 2480, PAPER_BLANK);
        let info = session_start(nb, 1, &p1).expect("start");
        let log_path = sessions_dir(nb).join(format!("{}.log", info.sid));
        let len_good = fs::metadata(&log_path).unwrap().len();

        test_clock_set(boot0 + 500, real0 + 500, "b-pw");
        p1.strokes.push(stroke_sample(7, 100.0, 200.0));
        session_note_page(nb, 1, &p1);

        // Simulate ENOSPC after 7 partial bytes on the first flush attempt.
        TEST_FAIL_WRITE_AFTER.with(|c| *c.borrow_mut() = Some(7));
        test_clock_set(boot0 + 2_100, real0 + 2_100, "b-pw");
        session_tick();

        assert_eq!(
            fs::metadata(&log_path).unwrap().len(),
            len_good,
            "failed partial write must truncate log back to known-good length"
        );

        // Within the 2 s backoff window, session_tick must NOT retry yet.
        test_clock_set(boot0 + 3_500, real0 + 3_500, "b-pw");
        session_tick();
        assert_eq!(
            fs::metadata(&log_path).unwrap().len(),
            len_good,
            "must back off 2 s before retrying flush"
        );

        // Once 2 s have passed since the failure, retry succeeds cleanly with no corrupted seam.
        test_clock_set(boot0 + 4_100, real0 + 4_100, "b-pw");
        session_tick();
        assert!(
            fs::metadata(&log_path).unwrap().len() > len_good,
            "retry after backoff must append buffered records"
        );

        test_clock_set(boot0 + 5_000, real0 + 5_000, "b-pw");
        session_stop();
        let bytes = fs::read(&log_path).unwrap();
        let (recs, clean) = log_decode(&bytes);
        assert!(clean, "log after rollback and retry must decode cleanly");
        assert!(recs.iter().any(|r| matches!(r, Rec::Add { t: 500, page: 1, .. })));
        assert!(matches!(recs.last(), Some(Rec::Stop { t: 5_000 })));
    }
}
