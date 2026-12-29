//! A generic curl runner for the features that call a web API (Ask; Send's own runner is
//! `send_github.rs`): the Kindle's /usr/bin/curl, since Grimoire has no TLS code. A secret header
//! reaches curl only through a `-K` config file (mode 600, written before the call, removed on
//! every path); it is never on argv, in a log or in an error text. Bodies and replies are files.

use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

static CFG_SEQ: AtomicU64 = AtomicU64::new(1);

pub struct CurlCall<'a> {
    pub curl: &'a str,
    pub url: &'a str,
    pub method: &'a str,
    /// (name, value): written to the `-K` file as a header, never to argv.
    pub secret_header: Option<(&'a str, &'a str)>,
    /// Ordinary headers, "Name: value", passed with `-H`.
    pub headers: Vec<String>,
    pub body_file: Option<&'a Path>,
    pub out_file: &'a Path,
    pub header_out_file: Option<&'a Path>,
    /// Holds a per-call `curl-*.cfg` while the call runs.
    pub work_dir: &'a Path,
    pub timeout_s: u32,
    /// fork: Two-way GitHub: curl's `--max-filesize` (a reply bigger than this is refused, exit 63).
    pub max_filesize: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CurlResponse {
    pub status: u16,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NetError {
    /// The connection failed or dropped (curl exit 6, 7, 35, 52, 55, 56): the Wi-Fi is down or flaky.
    NoNetwork,
    /// curl ran out of time (exit 28).
    Timeout,
    /// A non-2xx reply: the status and the first 300 bytes of the body, scrubbed.
    Http(u16, String),
    /// Anything else: bad inputs, curl missing, an unwritable file, any other curl failure.
    Setup(String),
}

/// How much of an error reply's body is kept.
const BODY_CUT: usize = 300;

/// Standard-alphabet, padded base64, streamed.
pub fn base64_encode_to(r: &mut dyn Read, w: &mut dyn Write) -> std::io::Result<()> {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut buf = [0u8; 3 * 4096];
    let mut have = 0usize;
    loop {
        let n = r.read(&mut buf[have..])?;
        have += n;
        // Encode whole triples; keep the rest unless at the end.
        let full = if n == 0 { have } else { have - have % 3 };
        let mut out = Vec::with_capacity(full / 3 * 4 + 4);
        for c in buf[..full].chunks(3) {
            let b = [c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)];
            let v = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            out.push(A[(v >> 18) as usize & 63]);
            out.push(A[(v >> 12) as usize & 63]);
            out.push(if c.len() > 1 { A[(v >> 6) as usize & 63] } else { b'=' });
            out.push(if c.len() > 2 { A[v as usize & 63] } else { b'=' });
        }
        w.write_all(&out)?;
        buf.copy_within(full..have, 0);
        have -= full;
        if n == 0 {
            return Ok(());
        }
    }
}

/// `text` with every copy of `secret` replaced by `***` (nothing is replaced for an empty secret).
pub fn scrub(text: &str, secret: &str) -> String {
    if secret.is_empty() {
        text.to_string()
    } else {
        text.replace(secret, "***")
    }
}

fn header_name_ok(n: &str) -> bool {
    !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A value that can sit inside the config file's quoted string without changing its meaning.
fn header_value_ok(v: &str) -> bool {
    !v.is_empty() && !v.chars().any(|c| c == '"' || c == '\\' || c.is_control())
}

struct Cfg(PathBuf);

impl Drop for Cfg {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs one curl call. The reply body is in `out_file` afterwards (also for an `Http` error).
pub fn curl_run(c: &CurlCall) -> Result<CurlResponse, NetError> {
    let secret = c.secret_header.map(|(_, v)| v).unwrap_or("");
    if let Some((n, v)) = c.secret_header {
        if !header_name_ok(n) || !header_value_ok(v) {
            return Err(NetError::Setup("bad secret header".into()));
        }
    }
    // Made before anything can fail, so the Drop removes it on every path. A leftover file (or
    // symlink) is removed first, then the path is made fresh: never followed.
    let seq = CFG_SEQ.fetch_add(1, Ordering::Relaxed);
    let cfg = Cfg(c.work_dir.join(format!("curl-{}-{seq}.cfg", std::process::id())));
    let _ = std::fs::remove_file(&cfg.0);
    {
        let werr = |e: std::io::Error| NetError::Setup(format!("cannot write curl config: {e}"));
        let mut f = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&cfg.0).map_err(werr)?;
        let mut text = String::new();
        if let Some((n, v)) = c.secret_header {
            text.push_str(&format!("header = \"{n}: {v}\"\n"));
        }
        text.push_str("user-agent = \"grimoire-ask\"\n");
        f.write_all(text.as_bytes()).map_err(werr)?;
    }
    let mut cmd = Command::new(c.curl);
    cmd.args(["-q", "-sS", "-g", "--connect-timeout", "10", "--max-time"])
        .arg(c.timeout_s.to_string())
        .arg("-K")
        .arg(&cfg.0)
        .args(["-X", c.method]);
    for h in &c.headers {
        cmd.arg("-H").arg(h);
    }
    if let Some(b) = c.body_file {
        cmd.arg("--data-binary").arg(format!("@{}", b.display()));
    }
    if let Some(m) = c.max_filesize {
        cmd.arg("--max-filesize").arg(m.to_string());
    }
    if let Some(h) = c.header_out_file {
        cmd.arg("-D").arg(h);
    }
    cmd.arg("-o").arg(c.out_file).args(["-w", "%{http_code}"]).arg(c.url);
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = cmd.output().map_err(|e| NetError::Setup(scrub(&format!("cannot run curl: {e}"), secret)))?;
    drop(cfg);
    match out.status.code() {
        Some(0) => {}
        // 6 resolve, 7 connect, 35 TLS handshake, 52 empty reply, 55 send failed, 56 receive failed:
        // all what a dropping Wi-Fi looks like, so all retryable.
        Some(6) | Some(7) | Some(35) | Some(52) | Some(55) | Some(56) => return Err(NetError::NoNetwork),
        Some(28) => return Err(NetError::Timeout),
        _ => {
            let err = String::from_utf8_lossy(&out.stderr);
            let line = err.lines().next().unwrap_or("curl failed");
            return Err(NetError::Setup(scrub(line, secret).chars().take(160).collect()));
        }
    }
    let status: u16 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
    if (200..300).contains(&status) {
        return Ok(CurlResponse { status });
    }
    if status == 0 {
        return Err(NetError::Setup("curl gave no HTTP status".into()));
    }
    Err(NetError::Http(status, error_body(c.out_file, secret)))
}

/// The first `BODY_CUT` bytes of the reply, scrubbed. A little more than that is read and scrubbed
/// first, so a secret that straddles the cut is replaced whole rather than left half.
fn error_body(file: &Path, secret: &str) -> String {
    let mut buf = Vec::new();
    if let Ok(f) = std::fs::File::open(file) {
        let _ = f.take((BODY_CUT + secret.len()) as u64).read_to_end(&mut buf);
    }
    let text = scrub(&String::from_utf8_lossy(&buf), secret);
    let mut end = text.len().min(BODY_CUT);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_string()
}
