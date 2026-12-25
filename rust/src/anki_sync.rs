//! Anki review (fork): the runner for the `anki-sync` helper, which owns the Anki collection and
//! talks to AnkiWeb. Grimoire never reads the collection and never contacts AnkiWeb itself; it
//! runs the helper the way `zotero_sync` runs `zk-sync`, and reads its JSON.
//!
//! Three parts:
//! - one-shot commands (`login`, `status`, `sync`, `full-download`, `full-upload`, `decks`,
//!   `logout`): one process, one JSON object on stdout, run to the end under a wall-clock timeout;
//! - [`AnkiSession`]: `serve --deck ID`, a review over pipes, one JSON reply per request line;
//! - a single-flight background worker for the one-shots (`anki_bg_*`), polled by the UI.
//!
//! Transport invariants, as `zotero_sync`'s: no shell, explicit arguments, `Stdio::null()` stdin
//! except for `login` (the e-mail and password lines) and `serve` (the requests), non-blocking
//! reads under hard byte caps, a bounded wall clock, and every diagnostic scrubbed
//! (`scrub_anki`, on top of `zotero_sync::scrub_error_message`) before it reaches an error or a
//! toast. The AnkiWeb password goes to the child's stdin only: never argv, never a log, and the
//! buffer it was in is zeroed after the write.
//!
//! Every call blocks, up to its timeout: none belongs on the UI thread. The session is driven from
//! a thread of its own (`editor/anki.rs`), the one-shots through `anki_bg_start`.

use crate::cformat;
use crate::i18n::tr;
use crate::json_min::{json_get, json_item, json_string, JsonTok, JsonType};
use crate::zotero_sync::scrub_error_message;

use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

// ---- configuration & constants ----

pub const DEFAULT_ANKI_BIN: &str = "/mnt/us/anki-bridge/bin/anki-sync";
pub const DEFAULT_ANKI_MEDIA_DIR: &str = "/mnt/us/anki-bridge/media";

pub const ANKI_BIN_ENV: &str = "GRIMOIRE_ANKI_BIN";
/// Optional: `--col-dir` for the helper (tests and the headless runner; the helper's own default
/// is `/var/local/anki-bridge`).
pub const ANKI_COL_DIR_ENV: &str = "GRIMOIRE_ANKI_COL_DIR";
/// Optional: `--media-dir` for the helper, and where `anki_media_dir()` says the pictures are.
pub const ANKI_MEDIA_DIR_ENV: &str = "GRIMOIRE_ANKI_MEDIA_DIR";

pub const ANKI_STDOUT_MAX: usize = 4 * 1024 * 1024;
pub const ANKI_STDERR_MAX: usize = 64 * 1024;
pub const ANKI_LOCAL_TIMEOUT_MS: u64 = 15_000;
pub const ANKI_NETWORK_TIMEOUT_MS: u64 = 120_000;
pub const ANKI_FULL_TIMEOUT_MS: u64 = 600_000;
/// The wall limit of `sync`: a first or large media transfer can keep making progress for minutes, and the helper is
/// killed when this runs out (the library itself drops a transfer that stalls for 30 s, so a dead network still ends).
pub const ANKI_SYNC_TIMEOUT_MS: u64 = 600_000;
/// How long a session waits for the reply to one request.
pub const ANKI_REPLY_TIMEOUT_MS: u64 = 10_000;
/// How long a session waits for the helper to leave after `quit`, before it is killed.
const ANKI_QUIT_WAIT_MS: u64 = 2_000;
/// Extra note fields kept from a card's `info` array, at most.
pub const INFO_FIELDS_MAX: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnkiConfig {
    pub bin: String,
    /// `--col-dir`, or empty for the helper's default.
    pub col_dir: String,
    /// `--media-dir`, or empty for the helper's default.
    pub media_dir: String,
    pub local_timeout_ms: u64,
    pub network_timeout_ms: u64,
    /// `sync` (which can carry a long media transfer), apart from the short network limit of login.
    pub sync_timeout_ms: u64,
    pub full_timeout_ms: u64,
    pub reply_timeout_ms: u64,
}

impl Default for AnkiConfig {
    fn default() -> Self {
        Self {
            bin: DEFAULT_ANKI_BIN.to_string(),
            col_dir: String::new(),
            media_dir: String::new(),
            local_timeout_ms: ANKI_LOCAL_TIMEOUT_MS,
            network_timeout_ms: ANKI_NETWORK_TIMEOUT_MS,
            sync_timeout_ms: ANKI_SYNC_TIMEOUT_MS,
            full_timeout_ms: ANKI_FULL_TIMEOUT_MS,
            reply_timeout_ms: ANKI_REPLY_TIMEOUT_MS,
        }
    }
}

static TEST_CONFIG: Mutex<Option<AnkiConfig>> = Mutex::new(None);

fn env_string(var: &str) -> String {
    std::env::var_os(var).map(|v| v.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Thread-safe test override of the config. `None` goes back to the environment and the defaults.
pub fn anki_set_test_config(cfg: Option<AnkiConfig>) {
    if let Ok(mut g) = TEST_CONFIG.lock() {
        *g = cfg;
    }
}

/// The active config: the test override, else the environment, else the Kindle's defaults.
pub fn anki_config() -> AnkiConfig {
    if let Ok(g) = TEST_CONFIG.lock() {
        if let Some(ref cfg) = *g {
            return cfg.clone();
        }
    }
    let bin = env_string(ANKI_BIN_ENV);
    AnkiConfig {
        bin: if bin.is_empty() { DEFAULT_ANKI_BIN.to_string() } else { bin },
        col_dir: env_string(ANKI_COL_DIR_ENV),
        media_dir: env_string(ANKI_MEDIA_DIR_ENV),
        ..AnkiConfig::default()
    }
}

/// Where the helper keeps the pictures and sounds of the cards.
pub fn anki_media_dir() -> PathBuf {
    let m = anki_config().media_dir;
    PathBuf::from(if m.is_empty() { DEFAULT_ANKI_MEDIA_DIR.to_string() } else { m })
}

fn bin_executable_regular(path: &str) -> bool {
    if path.is_empty() || path.contains('\0') {
        return false;
    }
    std::fs::symlink_metadata(path)
        .is_ok_and(|md| !md.file_type().is_symlink() && md.is_file() && (md.permissions().mode() & 0o111) != 0)
}

/// Whether the helper is installed: a regular executable file, not a symlink. Nothing about Anki
/// is shown in Grimoire when it is not.
pub fn anki_available() -> bool {
    bin_executable_regular(&anki_config().bin)
}

// ---- errors ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnkiError {
    /// The helper is not installed.
    NotInstalled,
    /// AnkiWeb refused the sign-in, or the saved key.
    Auth,
    Network,
    /// Another helper process (a review, a sync) holds the collection.
    Busy,
    NoCollection,
    NoLogin,
    /// `full-upload` without the confirmation flag; the runner never leaves it out.
    Refused,
    Timeout,
    /// Anything else, as a scrubbed sentence.
    Bad(String),
}

impl AnkiError {
    /// The words for a toast (about 1700 px at 44 px bold: keep each under about 60 characters).
    /// A `Bad` one is the helper's own text, already scrubbed.
    pub fn message(&self) -> String {
        match self {
            // TRANSLATORS: A toast: Anki cannot be used because its helper program is missing from
            // the Kindle. About 1700 px at 44 px in bold.
            AnkiError::NotInstalled => tr("Anki is not installed on this Kindle.").to_string(),
            // TRANSLATORS: A toast after signing in to AnkiWeb failed (or its saved key was
            // refused). About 1700 px at 44 px in bold.
            AnkiError::Auth => tr("AnkiWeb refused the sign-in. Check the e-mail and password.").to_string(),
            // TRANSLATORS: A toast: AnkiWeb could not be reached, usually Wi-Fi is off. About
            // 1700 px at 44 px in bold.
            AnkiError::Network => tr("Can't reach AnkiWeb. Check the Wi-Fi.").to_string(),
            // TRANSLATORS: A toast: another Anki task (a review or a sync) is using the cards right
            // now. About 1700 px at 44 px in bold.
            AnkiError::Busy => tr("Anki is busy with another task. Try again soon.").to_string(),
            // TRANSLATORS: A toast: there are no cards on this Kindle yet. About 1700 px at 44 px
            // in bold.
            AnkiError::NoCollection => tr("No Anki cards on this Kindle yet. Download them first.").to_string(),
            // TRANSLATORS: A toast: AnkiWeb needs a sign-in first. About 1700 px at 44 px in bold.
            AnkiError::NoLogin => tr("Not signed in to AnkiWeb yet.").to_string(),
            // TRANSLATORS: A toast: Anki did not replace the cards on AnkiWeb, because that needs
            // the owner's confirmation. About 1700 px at 44 px in bold.
            AnkiError::Refused => tr("Anki did not replace AnkiWeb: it needs your confirmation.").to_string(),
            // TRANSLATORS: A toast: the Anki helper did not answer in time and was stopped. About
            // 1700 px at 44 px in bold.
            AnkiError::Timeout => tr("Anki took too long and was stopped.").to_string(),
            AnkiError::Bad(m) => {
                if m.is_empty() {
                    // TRANSLATORS: A toast: Anki failed without saying why. About 1700 px at 44 px
                    // in bold.
                    tr("Anki failed.").to_string()
                } else {
                    m.clone()
                }
            }
        }
    }
}

impl std::fmt::Display for AnkiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for AnkiError {}

fn bad_unreadable() -> AnkiError {
    // TRANSLATORS: A toast: the Anki helper answered with something Grimoire cannot read. About
    // 1700 px at 44 px in bold.
    AnkiError::Bad(tr("Anki sent an answer Grimoire can't read.").to_string())
}

fn bad_too_big() -> AnkiError {
    // TRANSLATORS: A toast: the Anki helper sent far more than it should, and was stopped. About
    // 1700 px at 44 px in bold.
    AnkiError::Bad(tr("Anki sent too much data and was stopped.").to_string())
}

fn bad_stopped() -> AnkiError {
    // TRANSLATORS: A toast: the Anki helper program ended when it should not have. About 1700 px
    // at 44 px in bold.
    AnkiError::Bad(tr("Anki stopped unexpectedly.").to_string())
}

fn bad_exit(code: i32) -> AnkiError {
    // TRANSLATORS: A toast: the Anki helper failed and gave no reason; %d is its exit code. About
    // 1700 px at 44 px in bold.
    AnkiError::Bad(cformat!(tr("Anki failed (code %d)."), code))
}

// ---- scrubbing ----

/// `hkey` is AnkiWeb's key for this account and `skey` its session's: the generic scrubber does not
/// know them. Their values (after `=` or `:`, quoted or not) become `[REDACTED]`.
fn redact_anki_keys(raw: &str) -> String {
    const KEYS: &[&str] = &["hkey", "skey"];
    let bytes = raw.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut out = String::with_capacity(raw.len());
    let mut i = 0;
    while i < bytes.len() {
        if raw.is_char_boundary(i) && (i == 0 || !word(bytes[i - 1])) {
            let hit = KEYS.iter().find(|k| {
                let e = i + k.len();
                e <= bytes.len() && raw.is_char_boundary(e) && raw[i..e].eq_ignore_ascii_case(k) && (e == bytes.len() || !word(bytes[e]))
            });
            if let Some(k) = hit {
                let mut p = i + k.len();
                let mut sep = String::new();
                let skip_blank = |p: &mut usize, sep: &mut String| {
                    while *p < bytes.len() && (bytes[*p] == b' ' || bytes[*p] == b'\t') {
                        sep.push(bytes[*p] as char);
                        *p += 1;
                    }
                };
                if p < bytes.len() && (bytes[p] == b'"' || bytes[p] == b'\'') {
                    sep.push(bytes[p] as char);
                    p += 1;
                }
                skip_blank(&mut p, &mut sep);
                if p < bytes.len() && (bytes[p] == b'=' || bytes[p] == b':') {
                    sep.push(bytes[p] as char);
                    p += 1;
                    skip_blank(&mut p, &mut sep);
                    let mut quote = 0u8;
                    if p < bytes.len() && (bytes[p] == b'"' || bytes[p] == b'\'') {
                        quote = bytes[p];
                        p += 1;
                    }
                    while p < bytes.len() {
                        let b = bytes[p];
                        let end = if quote != 0 {
                            b == quote || b == b'\n' || b == b'\r'
                        } else {
                            b.is_ascii_whitespace() || matches!(b, b',' | b';' | b')' | b']' | b'}' | b'"' | b'\'' | b'>')
                        };
                        if end {
                            break;
                        }
                        p += 1;
                    }
                    out.push_str(&raw[i..i + k.len()]);
                    out.push_str(&sep);
                    if quote != 0 {
                        out.push(quote as char);
                    }
                    out.push_str("[REDACTED]");
                    if quote != 0 && p < bytes.len() && bytes[p] == quote {
                        out.push(quote as char);
                        p += 1;
                    }
                    i = p;
                    continue;
                }
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Helper text made safe for a toast or a log: the account keys, the generic credentials and URLs
/// out, control characters gone, short.
fn scrub_anki(raw: &str) -> String {
    scrub_error_message(&redact_anki_keys(raw))
}

// ---- JSON reading (json_min) ----

struct Doc {
    text: Vec<u8>,
    toks: Vec<JsonTok>,
}

impl Doc {
    /// One JSON object, whole; None for anything else (including an empty text).
    fn parse(bytes: &[u8]) -> Option<Doc> {
        let text = bytes.trim_ascii().to_vec();
        let (mut toks, n) = crate::zotero_bridge::parse_json(&text)?;
        toks.truncate(n.max(0) as usize);
        if toks.first()?.type_ != JsonType::Object {
            return None;
        }
        Some(Doc { text, toks })
    }

    fn get(&self, obj: i32, key: &str) -> Option<i32> {
        let t = json_get(&self.text, &self.toks, obj, key);
        if t < 0 {
            None
        } else {
            Some(t)
        }
    }

    fn type_of(&self, t: i32) -> JsonType {
        self.toks.get(t as usize).map(|k| k.type_).unwrap_or(JsonType::None)
    }

    fn string_at(&self, t: i32) -> Option<String> {
        let tok = self.toks.get(t as usize)?;
        let mut out = Vec::new();
        if !json_string(&self.text, tok, &mut out, self.text.len() + 1) {
            return None;
        }
        Some(String::from_utf8_lossy(&out).into_owned())
    }

    fn str(&self, obj: i32, key: &str) -> Option<String> {
        self.string_at(self.get(obj, key)?)
    }

    fn bool(&self, obj: i32, key: &str) -> Option<bool> {
        match self.type_of(self.get(obj, key)?) {
            JsonType::True => Some(true),
            JsonType::False => Some(false),
            _ => None,
        }
    }

    fn number_at(&self, t: i32) -> Option<i64> {
        let tok = self.toks.get(t as usize)?;
        if tok.type_ != JsonType::Number {
            return None;
        }
        let s = std::str::from_utf8(&self.text[tok.start as usize..tok.end as usize]).ok()?;
        s.parse::<i64>().ok().or_else(|| s.parse::<f64>().ok().filter(|f| f.is_finite()).map(|f| f as i64))
    }

    fn i64(&self, obj: i32, key: &str) -> Option<i64> {
        self.number_at(self.get(obj, key)?)
    }

    /// A count: negative or too big values are clamped.
    fn u32(&self, obj: i32, key: &str) -> Option<u32> {
        self.i64(obj, key).map(|n| n.clamp(0, u32::MAX as i64) as u32)
    }

    /// The items of the array under `key` (token indexes), None when it is not an array.
    fn items(&self, obj: i32, key: &str) -> Option<Vec<i32>> {
        let arr = self.get(obj, key)?;
        if self.type_of(arr) != JsonType::Array {
            return None;
        }
        let n = self.toks[arr as usize].size;
        let mut v = Vec::with_capacity(n.max(0) as usize);
        for i in 0..n {
            let t = json_item(&self.toks, arr, i);
            if t < 0 {
                return None;
            }
            v.push(t);
        }
        Some(v)
    }

    fn strings(&self, obj: i32, key: &str) -> Option<Vec<String>> {
        self.items(obj, key)?.into_iter().map(|t| self.string_at(t)).collect()
    }
}

/// A reply with `"ok":false` (or no `ok: true`) as the error it is: the helper's `error` kind, or
/// `Bad` with its scrubbed message.
fn error_from_doc(d: &Doc) -> AnkiError {
    let kind = d.str(0, "error").unwrap_or_default();
    match kind.as_str() {
        "auth" => AnkiError::Auth,
        "network" => AnkiError::Network,
        "busy" => AnkiError::Busy,
        "no_collection" => AnkiError::NoCollection,
        "no_login" => AnkiError::NoLogin,
        "refused" => AnkiError::Refused,
        _ => AnkiError::Bad(scrub_anki(&d.str(0, "message").unwrap_or_default())),
    }
}

/// `Ok` for an object that says `"ok":true`, else the error it carries.
fn check_ok(d: &Doc) -> Result<(), AnkiError> {
    if d.bool(0, "ok") == Some(true) {
        Ok(())
    } else {
        Err(error_from_doc(d))
    }
}

// ---- subprocess plumbing (no shell, non-blocking pipes, caps, wall clock) ----

fn set_nonblocking(fd: i32) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFL);
        if flags >= 0 {
            let _ = libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
        }
    }
}

/// Reads what a non-blocking pipe has into `buf`. Past `cap` bytes the rest is `Err(())` (when
/// `keep_over` is false) or read and dropped (when true: a pipe that must keep draining so the
/// child never blocks on it). `Ok(true)` while the pipe is open, `Ok(false)` at EOF.
fn drain_fd(fd: i32, buf: &mut Vec<u8>, cap: usize, keep_over: bool) -> Result<bool, ()> {
    let mut chunk = [0u8; 8192];
    loop {
        let n = unsafe { libc::read(fd, chunk.as_mut_ptr() as *mut libc::c_void, chunk.len()) };
        if n > 0 {
            let n = n as usize;
            if buf.len().saturating_add(n) > cap {
                if keep_over {
                    let room = cap.saturating_sub(buf.len());
                    buf.extend_from_slice(&chunk[..room.min(n)]);
                    continue;
                }
                return Err(());
            }
            buf.extend_from_slice(&chunk[..n]);
        } else if n == 0 {
            return Ok(false);
        } else {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if err == libc::EINTR {
                continue;
            }
            if err == libc::EAGAIN || err == libc::EWOULDBLOCK {
                return Ok(true);
            }
            return Ok(false);
        }
    }
}

/// Waits until `fd`s have something (or `ms` pass). A negative fd is skipped.
fn poll2(a: i32, b: i32, ms: i32) {
    let ev = libc::POLLIN | libc::POLLHUP | libc::POLLERR;
    let mut pfds = [libc::pollfd { fd: a, events: ev, revents: 0 }, libc::pollfd { fd: b, events: ev, revents: 0 }];
    let _ = unsafe { libc::poll(pfds.as_mut_ptr(), 2, ms) };
}

/// Writes all of `data` to a pipe without the process being killed when the reader is gone: Grimoire
/// runs with SIGPIPE at its default (mainloop.rs), so it is blocked for this thread while writing and
/// a pending one cleared. False when the write failed (the child left).
fn write_all_pipe(fd: i32, data: &[u8]) -> bool {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
        let mut at = 0usize;
        let mut ok = true;
        while at < data.len() {
            let n = libc::write(fd, data[at..].as_ptr() as *const libc::c_void, data.len() - at);
            if n > 0 {
                at += n as usize;
            } else if n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EINTR) {
                continue;
            } else {
                ok = false;
                break;
            }
        }
        if !ok {
            // A SIGPIPE raised by this write waits, blocked: take it so it is not delivered when the
            // mask is restored.
            let ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            libc::sigtimedwait(&set, std::ptr::null_mut(), &ts);
        }
        libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        ok
    }
}

/// Overwrites a buffer that held the password.
fn wipe(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        unsafe { std::ptr::write_volatile(b, 0) };
    }
    std::sync::atomic::compiler_fence(Ordering::SeqCst);
}

/// Overwrites a String that held the password, in place, and empties it.
pub(crate) fn wipe_string(s: &mut String) {
    // SAFETY: zero bytes are valid UTF-8, so the String stays valid.
    wipe(unsafe { s.as_bytes_mut() });
    s.clear();
}

fn spawn_helper(cfg: &AnkiConfig, args: &[&str], stdin_piped: bool) -> Result<std::process::Child, AnkiError> {
    if !bin_executable_regular(&cfg.bin) {
        return Err(AnkiError::NotInstalled);
    }
    if args.iter().any(|a| a.contains('\0')) || cfg.col_dir.contains('\0') || cfg.media_dir.contains('\0') {
        return Err(AnkiError::Bad(scrub_anki("NUL byte in a helper argument")));
    }
    let mut cmd = std::process::Command::new(&cfg.bin);
    if !cfg.col_dir.is_empty() {
        cmd.arg("--col-dir").arg(&cfg.col_dir);
    }
    if !cfg.media_dir.is_empty() {
        cmd.arg("--media-dir").arg(&cfg.media_dir);
    }
    cmd.args(args)
        .stdin(if stdin_piped { std::process::Stdio::piped() } else { std::process::Stdio::null() })
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| AnkiError::Bad(scrub_anki(&e.to_string())))
}

struct CmdOutput {
    code: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Runs one helper command to its end: `stdin_data` (if any) written and the pipe closed, stdout and
/// stderr read under their caps, the child killed when `timeout_ms` of wall clock pass.
fn run_oneshot(cfg: &AnkiConfig, args: &[&str], stdin_data: Option<&[u8]>, timeout_ms: u64) -> Result<CmdOutput, AnkiError> {
    let mut child = spawn_helper(cfg, args, stdin_data.is_some())?;
    let kill = |child: &mut std::process::Child| {
        let _ = child.kill();
        let _ = child.wait();
    };
    if let Some(data) = stdin_data {
        if let Some(stdin) = child.stdin.take() {
            // (A helper that left before reading is seen below, by what it printed.)
            let _ = write_all_pipe(stdin.as_raw_fd(), data);
            drop(stdin);
        }
    }
    let (Some(stdout_pipe), Some(stderr_pipe)) = (child.stdout.take(), child.stderr.take()) else {
        kill(&mut child);
        return Err(bad_stopped());
    };
    let (out_fd, err_fd) = (stdout_pipe.as_raw_fd(), stderr_pipe.as_raw_fd());
    set_nonblocking(out_fd);
    set_nonblocking(err_fd);

    let deadline = Instant::now() + Duration::from_millis(timeout_ms.max(1));
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (mut out_open, mut err_open) = (true, true);
    while out_open || err_open {
        let now = Instant::now();
        if now >= deadline {
            kill(&mut child);
            return Err(AnkiError::Timeout);
        }
        let rem = deadline.saturating_duration_since(now).as_millis().clamp(1, 50) as i32;
        poll2(if out_open { out_fd } else { -1 }, if err_open { err_fd } else { -1 }, rem);
        if out_open {
            match drain_fd(out_fd, &mut stdout, ANKI_STDOUT_MAX, false) {
                Ok(open) => out_open = open,
                Err(()) => {
                    kill(&mut child);
                    return Err(bad_too_big());
                }
            }
        }
        if err_open {
            // (Too much stderr is cut, not fatal: the answer is on stdout.)
            err_open = drain_fd(err_fd, &mut stderr, ANKI_STDERR_MAX, true).unwrap_or(false);
        }
    }
    drop(stdout_pipe);
    drop(stderr_pipe);

    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    kill(&mut child);
                    return Err(AnkiError::Timeout);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => {
                kill(&mut child);
                return Err(AnkiError::Bad(scrub_anki(&e.to_string())));
            }
        }
    };
    Ok(CmdOutput { code: status.code().unwrap_or(-1), stdout, stderr })
}

/// A failed run without an error object of its own: the scrubbed stderr, else the exit code.
fn failure_text(out: &CmdOutput) -> AnkiError {
    let text = scrub_anki(&String::from_utf8_lossy(&out.stderr));
    if text.is_empty() {
        bad_exit(out.code)
    } else {
        AnkiError::Bad(text)
    }
}

/// What a one-shot's output means: its JSON object when it succeeded, else the error. An `"ok":false`
/// reply is an error whatever the exit code; a failure without a JSON object is the scrubbed stderr.
fn interpret(out: &CmdOutput) -> Result<Doc, AnkiError> {
    match Doc::parse(&out.stdout) {
        Some(doc) => {
            check_ok(&doc)?;
            if out.code != 0 {
                return Err(failure_text(out));
            }
            Ok(doc)
        }
        None => {
            if out.code != 0 {
                return Err(failure_text(out));
            }
            Err(bad_unreadable())
        }
    }
}

fn oneshot(args: &[&str], timeout_of: impl Fn(&AnkiConfig) -> u64) -> Result<Doc, AnkiError> {
    let cfg = anki_config();
    let out = run_oneshot(&cfg, args, None, timeout_of(&cfg))?;
    interpret(&out)
}

// ---- one-shot commands ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeckRow {
    pub id: i64,
    /// The full name, `Parent::Child`.
    pub name: String,
    /// How deep it is in the tree (0 is a top-level deck).
    pub level: u32,
    pub new: u32,
    pub learn: u32,
    pub review: u32,
    /// Whether this is a filtered (custom study) deck; `false` from an older helper.
    pub filtered: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnkiStatus {
    pub logged_in: bool,
    pub has_collection: bool,
    /// Unix seconds of the last sync, 0 when never.
    pub last_sync: i64,
    /// Cards due today, all decks.
    pub due: u32,
    /// Reviews on this Kindle that AnkiWeb has not seen.
    pub unsynced: u32,
}

/// What a sync moved. A change is a card, note, review entry, deck, preset, tag or note type, so one answered
/// card is about three: word it as changes, never cards.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SyncCounts {
    /// Changes sent to AnkiWeb.
    pub sent: u32,
    /// Changes received from AnkiWeb.
    pub received: u32,
    /// Cards, notes and decks deleted here, and the deletion sent.
    pub removed_there: u32,
    /// Cards, notes and decks deleted on AnkiWeb, and applied here.
    pub removed_here: u32,
    pub media_up: u32,
    pub media_down: u32,
}

/// What a full download or upload moved: the cards of the collection and the media files.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FullCounts {
    pub cards: u32,
    pub media_up: u32,
    pub media_down: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncResult {
    /// `counts` is None when the helper sent no numbers (an older one): unknown, not zero.
    Synced { media_ok: bool, server_message: String, counts: Option<SyncCounts> },
    /// AnkiWeb wants a full sync: nothing was done, the owner chooses which way.
    FullRequired { upload_ok: bool, download_ok: bool, unsynced: u32 },
}

fn email_password_ok(s: &str) -> bool {
    !s.contains(['\n', '\r', '\0'])
}

/// Signs in to AnkiWeb. The e-mail and the password go to the helper's stdin, one per line, and the
/// buffer they were in is zeroed after.
pub fn anki_login(email: &str, password: &str) -> Result<(), AnkiError> {
    let cfg = anki_config();
    if !bin_executable_regular(&cfg.bin) {
        return Err(AnkiError::NotInstalled);
    }
    if !email_password_ok(email) || !email_password_ok(password) {
        // TRANSLATORS: A toast: the e-mail or the password has a line break in it, which cannot be
        // sent. About 1700 px at 44 px in bold.
        return Err(AnkiError::Bad(tr("The e-mail or password has a line break in it.").to_string()));
    }
    let mut data = Vec::with_capacity(email.len() + password.len() + 2);
    data.extend_from_slice(email.as_bytes());
    data.push(b'\n');
    data.extend_from_slice(password.as_bytes());
    data.push(b'\n');
    let out = run_oneshot(&cfg, &["login"], Some(&data), cfg.network_timeout_ms);
    wipe(&mut data);
    interpret(&out?).map(|_| ())
}

pub fn anki_status() -> Result<AnkiStatus, AnkiError> {
    let d = oneshot(&["status"], |c| c.local_timeout_ms)?;
    Ok(AnkiStatus {
        logged_in: d.bool(0, "logged_in").ok_or_else(bad_unreadable)?,
        has_collection: d.bool(0, "has_collection").ok_or_else(bad_unreadable)?,
        last_sync: d.i64(0, "last_sync").unwrap_or(0),
        due: d.u32(0, "due").unwrap_or(0),
        unsynced: d.u32(0, "unsynced").unwrap_or(0),
    })
}

fn parse_decks(d: &Doc) -> Result<(Vec<DeckRow>, u32), AnkiError> {
    let items = d.items(0, "decks").ok_or_else(bad_unreadable)?;
    let mut rows = Vec::with_capacity(items.len());
    for t in items {
        if d.type_of(t) != JsonType::Object {
            return Err(bad_unreadable());
        }
        rows.push(DeckRow {
            id: d.i64(t, "id").ok_or_else(bad_unreadable)?,
            name: d.str(t, "name").ok_or_else(bad_unreadable)?,
            level: d.u32(t, "level").unwrap_or(0),
            new: d.u32(t, "new").unwrap_or(0),
            learn: d.u32(t, "learn").unwrap_or(0),
            review: d.u32(t, "review").unwrap_or(0),
            filtered: d.bool(t, "filtered").unwrap_or(false),
        });
    }
    Ok((rows, d.u32(0, "due_total").unwrap_or(0)))
}

/// The decks in tree order, and the cards due today in all of them.
pub fn anki_decks() -> Result<(Vec<DeckRow>, u32), AnkiError> {
    parse_decks(&oneshot(&["decks"], |c| c.local_timeout_ms)?)
}

/// Syncs with AnkiWeb. Never does a full sync: when one is needed it says so (`FullRequired`).
pub fn anki_sync() -> Result<SyncResult, AnkiError> {
    let d = oneshot(&["sync"], |c| c.sync_timeout_ms)?;
    match d.str(0, "result").as_deref() {
        Some("synced") => Ok(SyncResult::Synced {
            media_ok: d.str(0, "media").as_deref() != Some("failed"),
            server_message: scrub_anki(&d.str(0, "server_message").unwrap_or_default()),
            // (`sent` and `received` both there, or the helper is an older one and the numbers are unknown)
            counts: match (d.u32(0, "sent"), d.u32(0, "received")) {
                (Some(sent), Some(received)) => Some(SyncCounts {
                    sent,
                    received,
                    removed_there: d.u32(0, "removed_there").unwrap_or(0),
                    removed_here: d.u32(0, "removed_here").unwrap_or(0),
                    media_up: d.u32(0, "media_up").unwrap_or(0),
                    media_down: d.u32(0, "media_down").unwrap_or(0),
                }),
                _ => None,
            },
        }),
        Some("full_required") => Ok(SyncResult::FullRequired {
            upload_ok: d.bool(0, "upload_ok").unwrap_or(false),
            download_ok: d.bool(0, "download_ok").unwrap_or(false),
            unsynced: d.u32(0, "unsynced").unwrap_or(0),
        }),
        _ => Err(bad_unreadable()),
    }
}

/// Replaces this Kindle's cards with AnkiWeb's (the helper makes a backup first), then the media.
/// A media pass that failed is not an error here. The counts are None from an older helper.
pub fn anki_full_download() -> Result<Option<FullCounts>, AnkiError> {
    oneshot(&["full-download"], |c| c.full_timeout_ms).map(|d| parse_full_counts(&d))
}

fn parse_full_counts(d: &Doc) -> Option<FullCounts> {
    Some(FullCounts { cards: d.u32(0, "cards")?, media_up: d.u32(0, "media_up").unwrap_or(0), media_down: d.u32(0, "media_down").unwrap_or(0) })
}

/// Replaces AnkiWeb's cards with this Kindle's. Only for a caller that has the owner's two
/// confirmations: the flag the helper requires is added here.
pub fn anki_full_upload_confirmed() -> Result<Option<FullCounts>, AnkiError> {
    oneshot(&["full-upload", "--confirm-replace-ankiweb"], |c| c.full_timeout_ms).map(|d| parse_full_counts(&d))
}

pub fn anki_logout() -> Result<(), AnkiError> {
    oneshot(&["logout"], |c| c.local_timeout_ms).map(|_| ())
}

// ---- the review session (`serve --deck ID`) ----

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardView {
    pub id: i64,
    /// New, learning and review cards left today.
    pub counts: [u32; 3],
    /// The question and the answer as rendered HTML, `[sound:]` tags already removed.
    pub q: String,
    pub a: String,
    pub sounds_q: Vec<String>,
    pub sounds_a: Vec<String>,
    /// The deck's audio options (Anki's "don't play audio automatically" negated, and "skip question when replaying
    /// answer" negated): whether a side's sounds play when it shows, and whether the answer replays the question's.
    /// A helper that does not say gives Anki's defaults, both on.
    pub autoplay: bool,
    pub replay_q: bool,
    /// The intervals the four answer buttons would give, such as `<10m`, `4d`.
    pub buttons: [String; 4],
    /// Extra note fields (`(name, html)`), at most [`INFO_FIELDS_MAX`] entries, each HTML cut at
    /// [`crate::anki_card::CARD_HTML_MAX`]; empty from an older helper.
    pub info: Vec<(String, String)>,
    /// The card's own home deck (`Parent::Child`), or `None` when absent or empty.
    pub deck: Option<String>,
}

fn parse_info(d: &Doc, card: i32) -> Vec<(String, String)> {
    let Some(items) = d.items(card, "info") else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len().min(INFO_FIELDS_MAX));
    for t in items {
        if out.len() >= INFO_FIELDS_MAX {
            break;
        }
        if d.type_of(t) != JsonType::Object {
            continue;
        }
        let (Some(name), Some(mut html)) = (d.str(t, "name"), d.str(t, "html")) else {
            continue;
        };
        if html.len() > crate::anki_card::CARD_HTML_MAX {
            let mut end = crate::anki_card::CARD_HTML_MAX;
            while !html.is_char_boundary(end) {
                end -= 1;
            }
            html.truncate(end);
        }
        out.push((name, html));
    }
    out
}

fn parse_card(d: &Doc, card: i32) -> Result<CardView, AnkiError> {
    if d.type_of(card) != JsonType::Object {
        return Err(bad_unreadable());
    }
    let counts = d.items(card, "counts").filter(|v| v.len() == 3).ok_or_else(bad_unreadable)?;
    let mut c = [0u32; 3];
    for (slot, t) in c.iter_mut().zip(counts) {
        *slot = d.number_at(t).ok_or_else(bad_unreadable)?.clamp(0, u32::MAX as i64) as u32;
    }
    let buttons = d.strings(card, "buttons").ok_or_else(bad_unreadable)?;
    let buttons: [String; 4] = buttons.try_into().map_err(|_| bad_unreadable())?;
    Ok(CardView {
        id: d.i64(card, "id").ok_or_else(bad_unreadable)?,
        counts: c,
        q: d.str(card, "q").ok_or_else(bad_unreadable)?,
        a: d.str(card, "a").ok_or_else(bad_unreadable)?,
        sounds_q: d.strings(card, "sounds_q").unwrap_or_default(),
        sounds_a: d.strings(card, "sounds_a").unwrap_or_default(),
        autoplay: d.bool(card, "autoplay").unwrap_or(true),
        replay_q: d.bool(card, "replay_q").unwrap_or(true),
        buttons,
        info: parse_info(d, card),
        deck: d.str(card, "deck").filter(|s| !s.is_empty()),
    })
}

/// A review of one deck: the helper's `serve`, which holds the collection (so any one-shot meanwhile
/// is `Busy`) until the session ends. Every answered card is committed before its reply, so a helper
/// killed mid-session loses nothing answered.
///
/// A session is used from one thread that is not the UI thread: each call waits for the reply. It
/// ends with `quit()` or by being dropped, which both say `quit` and reap the helper. A helper that
/// refuses the session (no such deck, no collection, the collection in use) answers like a one-shot
/// and exits: the first request returns that error.
pub struct AnkiSession {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    stdout: std::process::ChildStdout,
    stderr: std::process::ChildStderr,
    out_buf: Vec<u8>,
    err_buf: Vec<u8>,
    reply_timeout_ms: u64,
    /// Why the session cannot go on, once it cannot (the helper was killed, spoke nonsense, left).
    dead: Option<AnkiError>,
    reaped: bool,
}

impl AnkiSession {
    pub fn start(deck_id: i64) -> Result<AnkiSession, AnkiError> {
        let cfg = anki_config();
        let id = deck_id.to_string();
        let mut child = spawn_helper(&cfg, &["serve", "--deck", &id], true)?;
        let (Some(stdin), Some(stdout), Some(stderr)) = (child.stdin.take(), child.stdout.take(), child.stderr.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(bad_stopped());
        };
        set_nonblocking(stdout.as_raw_fd());
        set_nonblocking(stderr.as_raw_fd());
        Ok(AnkiSession {
            child,
            stdin: Some(stdin),
            stdout,
            stderr,
            out_buf: Vec::new(),
            err_buf: Vec::new(),
            reply_timeout_ms: cfg.reply_timeout_ms,
            dead: None,
            reaped: false,
        })
    }

    fn kill_and_reap(&mut self) {
        if !self.reaped {
            self.stdin = None;
            let _ = self.child.kill();
            let _ = self.child.wait();
            self.reaped = true;
        }
    }

    fn fail(&mut self, e: AnkiError) -> AnkiError {
        self.kill_and_reap();
        self.dead = Some(e.clone());
        e
    }

    /// One line of the helper's stdout, within `reply_timeout_ms`.
    fn read_line(&mut self) -> Result<Vec<u8>, AnkiError> {
        let deadline = Instant::now() + Duration::from_millis(self.reply_timeout_ms.max(1));
        let (out_fd, err_fd) = (self.stdout.as_raw_fd(), self.stderr.as_raw_fd());
        let mut out_open = true;
        let mut err_open = true;
        loop {
            if let Some(nl) = self.out_buf.iter().position(|&b| b == b'\n') {
                let mut line: Vec<u8> = self.out_buf.drain(..=nl).collect();
                line.pop();
                return Ok(line);
            }
            if !out_open {
                // EOF: a last line without its newline still counts.
                if !self.out_buf.is_empty() {
                    return Ok(std::mem::take(&mut self.out_buf));
                }
                let why = scrub_anki(&String::from_utf8_lossy(&self.err_buf));
                return Err(self.fail(if why.is_empty() { bad_stopped() } else { AnkiError::Bad(why) }));
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(self.fail(AnkiError::Timeout));
            }
            let rem = deadline.saturating_duration_since(now).as_millis().clamp(1, 50) as i32;
            poll2(out_fd, if err_open { err_fd } else { -1 }, rem);
            match drain_fd(out_fd, &mut self.out_buf, ANKI_STDOUT_MAX, false) {
                Ok(open) => out_open = open,
                Err(()) => return Err(self.fail(bad_too_big())),
            }
            if err_open {
                err_open = drain_fd(err_fd, &mut self.err_buf, ANKI_STDERR_MAX, true).unwrap_or(false);
            }
        }
    }

    /// Sends one request line and returns the reply as an object; a reply with `"ok":false` is that
    /// request's error and the session goes on.
    fn request(&mut self, line: &str) -> Result<Doc, AnkiError> {
        if let Some(e) = &self.dead {
            return Err(e.clone());
        }
        if let Some(stdin) = &self.stdin {
            let mut msg = String::with_capacity(line.len() + 1);
            msg.push_str(line);
            msg.push('\n');
            // (A helper that has gone is seen at the read, by what it left on stdout and stderr.)
            let _ = write_all_pipe(stdin.as_raw_fd(), msg.as_bytes());
        }
        let raw = self.read_line()?;
        let Some(doc) = Doc::parse(&raw) else {
            // Not one JSON object: the two sides are out of step; end it rather than guess.
            return Err(self.fail(bad_unreadable()));
        };
        check_ok(&doc)?;
        Ok(doc)
    }

    /// The next card, or `None` when today's cards of the deck are done. (Not an `Iterator`: it
    /// blocks on the helper and fails with an error, and the name is the helper's own `next`.)
    #[allow(clippy::should_implement_trait)]
    pub fn next(&mut self) -> Result<Option<CardView>, AnkiError> {
        let doc = self.request(r#"{"cmd":"next"}"#)?;
        let Some(card) = doc.get(0, "card") else {
            return Err(self.fail(bad_unreadable()));
        };
        if doc.type_of(card) == JsonType::Null {
            return Ok(None);
        }
        match parse_card(&doc, card) {
            Ok(c) => Ok(Some(c)),
            Err(e) => Err(self.fail(e)),
        }
    }

    /// Answers card `id` with `rating` 1 (Again) to 4 (Easy) after `ms` of thinking. The answer is
    /// committed by the helper before it replies.
    pub fn answer(&mut self, id: i64, rating: u8, ms: u32) -> Result<(), AnkiError> {
        if !(1..=4).contains(&rating) {
            // TRANSLATORS: A toast that should never appear: an answer button outside the four
            // Anki has. About 1700 px at 44 px in bold.
            return Err(AnkiError::Bad(tr("That is not one of Anki's four answers.").to_string()));
        }
        self.request(&format!(r#"{{"cmd":"answer","id":{id},"rating":{rating},"ms":{ms}}}"#)).map(|_| ())
    }

    /// Takes back the last answer; the card to show again (`next` returns it).
    pub fn undo(&mut self) -> Result<i64, AnkiError> {
        let doc = self.request(r#"{"cmd":"undo"}"#)?;
        match doc.i64(0, "id") {
            Some(id) => Ok(id),
            None => Err(self.fail(bad_unreadable())),
        }
    }

    /// Ends the session: `quit`, then wait for the helper (killed if it does not leave).
    pub fn quit(mut self) {
        self.shutdown();
    }

    fn shutdown(&mut self) {
        if self.reaped {
            return;
        }
        if let Some(stdin) = self.stdin.take() {
            let _ = write_all_pipe(stdin.as_raw_fd(), b"{\"cmd\":\"quit\"}\n");
            drop(stdin);
        }
        let deadline = Instant::now() + Duration::from_millis(ANKI_QUIT_WAIT_MS);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    self.reaped = true;
                    return;
                }
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                _ => break,
            }
        }
        self.kill_and_reap();
    }
}

impl Drop for AnkiSession {
    fn drop(&mut self) {
        self.shutdown();
    }
}

// ---- single-flight background worker for the one-shots ----

/// A one-shot for the background worker. Not `Clone`, and its `Debug` leaves the password out: a `Login`
/// holds the password only until the job is dropped, which wipes it (run, refused or never started).
pub enum AnkiBgJob {
    Status,
    Decks,
    Sync,
    FullDownload,
    FullUpload,
    Login { email: String, password: String },
    Logout,
}

impl std::fmt::Debug for AnkiBgJob {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AnkiBgJob::Status => f.write_str("Status"),
            AnkiBgJob::Decks => f.write_str("Decks"),
            AnkiBgJob::Sync => f.write_str("Sync"),
            AnkiBgJob::FullDownload => f.write_str("FullDownload"),
            AnkiBgJob::FullUpload => f.write_str("FullUpload"),
            AnkiBgJob::Logout => f.write_str("Logout"),
            AnkiBgJob::Login { email, .. } => f.debug_struct("Login").field("email", email).field("password", &"<redacted>").finish(),
        }
    }
}

impl Drop for AnkiBgJob {
    fn drop(&mut self) {
        if let AnkiBgJob::Login { password, .. } = self {
            wipe_string(password);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AnkiBgDone {
    Status(Result<AnkiStatus, AnkiError>),
    Decks(Result<(Vec<DeckRow>, u32), AnkiError>),
    Sync(Result<SyncResult, AnkiError>),
    /// A full download or a full upload (None: an older helper sent no counts).
    Full(Result<Option<FullCounts>, AnkiError>),
    /// A login or a logout.
    Done(Result<(), AnkiError>),
}

enum BgState {
    Running(u64),
    Done(AnkiBgDone),
}

static BG_NEXT_ID: AtomicU64 = AtomicU64::new(1);
static BG_STATE: Mutex<Option<BgState>> = Mutex::new(None);

fn finish_bg(id: u64, done: AnkiBgDone) {
    if let Ok(mut g) = BG_STATE.lock() {
        if matches!(*g, Some(BgState::Running(cur)) if cur == id) {
            *g = Some(BgState::Done(done));
        }
    }
}

fn run_job(job: AnkiBgJob) -> AnkiBgDone {
    match &job {
        AnkiBgJob::Status => AnkiBgDone::Status(anki_status()),
        AnkiBgJob::Decks => AnkiBgDone::Decks(anki_decks()),
        AnkiBgJob::Sync => AnkiBgDone::Sync(anki_sync()),
        AnkiBgJob::FullDownload => AnkiBgDone::Full(anki_full_download()),
        AnkiBgJob::FullUpload => AnkiBgDone::Full(anki_full_upload_confirmed()),
        AnkiBgJob::Logout => AnkiBgDone::Done(anki_logout()),
        AnkiBgJob::Login { email, password } => AnkiBgDone::Done(anki_login(email, password)),
    }
}

/// Starts `job` on a thread of its own. False when another job is running (single flight), when a
/// finished one has not been collected yet (its answer is never silently dropped: `anki_bg_poll` it
/// first), or when no thread could be made; the job (and a login's password) is dropped, wiped, then.
/// Collect the answer with `anki_bg_poll`.
pub fn anki_bg_start(job: AnkiBgJob) -> bool {
    let id = BG_NEXT_ID.fetch_add(1, Ordering::Relaxed);
    {
        let Ok(mut g) = BG_STATE.lock() else { return false };
        if g.is_some() {
            return false;
        }
        *g = Some(BgState::Running(id));
    }
    let spawned = std::thread::Builder::new().name("anki-bg".to_string()).spawn(move || {
        let done = run_job(job);
        finish_bg(id, done);
    });
    if spawned.is_err() {
        if let Ok(mut g) = BG_STATE.lock() {
            *g = None;
        }
        return false;
    }
    true
}

/// Whether a background job is running.
pub fn anki_bg_busy() -> bool {
    BG_STATE.lock().map(|g| matches!(*g, Some(BgState::Running(_)))).unwrap_or(false)
}

/// Takes the finished job's answer, once.
pub fn anki_bg_poll() -> Option<AnkiBgDone> {
    let mut g = BG_STATE.lock().ok()?;
    if matches!(*g, Some(BgState::Done(_))) {
        if let Some(BgState::Done(done)) = g.take() {
            return Some(done);
        }
    }
    None
}

/// Forgets any running or finished job (test harnesses; a running thread's answer is dropped).
pub fn anki_bg_reset() {
    if let Ok(mut g) = BG_STATE.lock() {
        *g = None;
    }
}
