//! "Send to…": uploads files to a GitHub repo in one commit through the Git Data API, by running the
//! Kindle's /usr/bin/curl (Grimoire has no TLS code). The token reaches curl only through a `-K`
//! config file (mode 600, deleted when the upload returns); it is never on argv, in a log or in an
//! error text. Request bodies are files in the work dir, never argv.

use crate::prelude::*;
use crate::zotero_bridge::{json_quote, jstr, parse_json};
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Debug, Clone, PartialEq)]
pub enum SendError {
    Offline,
    TokenRejected,
    Forbidden,
    NotFound,
    TooLarge(u64),
    Conflict,
    Export,
    Setup(String),
    Other(String),
}

pub enum GhContent {
    /// Uploaded as a blob (base64), streamed from disk.
    File(PathBuf),
    /// Sent inline as the tree entry's `content`.
    Text(String),
}

pub struct GhUpload {
    pub repo: String,
    pub branch: String,
    pub files: Vec<(String, GhContent)>,
    pub message: String,
}

pub const GH_API: &str = "https://api.github.com";
pub const SEND_TOKEN_FILE: &str = "github_token";
pub const SEND_MAX_PDF_BYTES: u64 = 50 * 1024 * 1024;

const ATTEMPTS: usize = 3;
const RESP_CAP: u64 = 1 << 20;

/// The token in `<send_dir>/github_token`, trimmed.
pub fn send_read_token(send_dir: &Path) -> Result<String, SendError> {
    let t = std::fs::read_to_string(send_dir.join(SEND_TOKEN_FILE)).unwrap_or_default();
    let t = t.trim();
    if t.is_empty() {
        return Err(SendError::Setup("no GitHub token".into()));
    }
    Ok(t.to_string())
}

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

/// Text safe to log or show: the token replaced by `***`, at most 160 characters.
pub fn gh_scrub(text: &str, token: &str) -> String {
    let t = if token.is_empty() { text.to_string() } else { text.replace(token, "***") };
    t.chars().take(160).collect()
}

struct Ctx<'a> {
    curl: &'a str,
    token: &'a str,
    work: &'a Path,
    cfg: PathBuf,
    n: usize,
    files: Vec<PathBuf>,
    /// Size of the largest `File` being sent (what a 413 is reported as).
    largest: u64,
}

impl Drop for Ctx<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.cfg);
        for f in &self.files {
            let _ = std::fs::remove_file(f);
        }
    }
}

struct Reply {
    status: u32,
    body: String,
}

impl Ctx<'_> {
    fn scrub(&self, s: &str) -> String {
        gh_scrub(s, self.token)
    }

    /// The token replaced, nothing cut (gh_scrub cuts to 160 characters).
    fn scrub_all(&self, s: &str) -> String {
        if self.token.is_empty() {
            s.to_string()
        } else {
            s.replace(self.token, "***")
        }
    }

    fn call(&mut self, method: &str, path: &str, body: Option<&Path>) -> Result<Reply, SendError> {
        self.call_t(method, path, body, false)
    }

    /// `blob`: the big upload; its time limit grows with the body and a timeout is not "offline".
    fn call_t(&mut self, method: &str, path: &str, body: Option<&Path>, blob: bool) -> Result<Reply, SendError> {
        let mut max_time = 120u64;
        if blob {
            let bytes = body.and_then(|b| std::fs::metadata(b).ok()).map(|m| m.len()).unwrap_or(0);
            max_time = (120 + bytes / 50_000).min(1800);
        }
        self.n += 1;
        let resp = self.work.join(format!("resp-{}.json", self.n));
        self.files.push(resp.clone());
        let url = format!("{GH_API}{path}");
        let mut cmd = Command::new(self.curl);
        cmd.args(["-q", "-sS", "-g", "--connect-timeout", "10", "--max-time"])
            .arg(max_time.to_string())
            .arg("-K")
            .arg(&self.cfg)
            .args(["-X", method, "-H", "Accept: application/vnd.github+json", "-H", "X-GitHub-Api-Version: 2022-11-28"]);
        if let Some(b) = body {
            cmd.arg("--data-binary").arg(format!("@{}", b.display()));
        }
        cmd.arg("-o").arg(&resp).args(["-w", "%{http_code}"]).arg(&url);
        cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let out = cmd.output().map_err(|e| SendError::Other(self.scrub(&format!("cannot run curl: {e}"))))?;
        match out.status.code() {
            Some(0) => {}
            Some(28) if blob => {
                qlog!("send: %s %s -> timed out", method, path);
                return Err(SendError::Other("upload timed out (slow Wi-Fi?)".into()));
            }
            Some(6) | Some(7) | Some(28) | Some(35) => {
                qlog!("send: %s %s -> offline", method, path);
                return Err(SendError::Offline);
            }
            _ => {
                let err = String::from_utf8_lossy(&out.stderr);
                let line = err.lines().next().unwrap_or("curl failed");
                return Err(SendError::Other(self.scrub(line)));
            }
        }
        let status: u32 = String::from_utf8_lossy(&out.stdout).trim().parse().unwrap_or(0);
        qlog!("send: %s %s -> %d", method, path, status as i32);
        let mut text = Vec::new();
        if let Ok(f) = std::fs::File::open(&resp) {
            let _ = f.take(RESP_CAP).read_to_end(&mut text);
        }
        Ok(Reply { status, body: String::from_utf8_lossy(&text).into_owned() })
    }

    fn write_req(&mut self, body: &str) -> Result<PathBuf, SendError> {
        self.n += 1;
        let p = self.work.join(format!("req-{}.json", self.n));
        self.files.push(p.clone());
        std::fs::write(&p, body).map_err(|e| SendError::Other(self.scrub(&format!("cannot write request: {e}"))))?;
        Ok(p)
    }

    /// The error for a non-2xx reply. `lookup`: a 404 means the repo or branch is missing.
    fn fail(&self, r: &Reply, lookup: bool) -> SendError {
        match r.status {
            401 => SendError::TokenRejected,
            403 => SendError::Forbidden,
            404 if lookup => SendError::NotFound,
            413 => SendError::TooLarge(self.largest),
            _ => {
                // The whole message (it is no longer than the body), scrubbed before any cut: a cut first
                // could leave the start of a token that straddles it.
                let msg = parse_json(r.body.as_bytes())
                    .and_then(|(t, _)| jstr(r.body.as_bytes(), &t, 0, "message", r.body.len() + 1))
                    .unwrap_or_default();
                let msg = self.scrub_all(&msg);
                let line = msg.lines().next().unwrap_or("");
                let line = if line.is_empty() { format!("HTTP {}", r.status) } else { line.to_string() };
                SendError::Other(self.scrub(&line))
            }
        }
    }

    fn sha_of(&self, r: &Reply, outer: Option<&str>) -> Result<String, SendError> {
        let b = r.body.as_bytes();
        let bad = || SendError::Other("unexpected GitHub answer".into());
        let (t, _) = parse_json(b).ok_or_else(bad)?;
        let obj = match outer {
            Some(k) => crate::zotero_bridge::jtok(b, &t, 0, k).ok_or_else(bad)?.0,
            None => 0,
        };
        jstr(b, &t, obj, "sha", 128).filter(|s| !s.is_empty()).ok_or_else(bad)
    }
}

fn ok(r: &Reply) -> bool {
    (200..300).contains(&r.status)
}

fn token_ok(t: &str) -> bool {
    !t.is_empty() && !t.chars().any(|c| c == '"' || c == '\\' || c.is_whitespace() || c.is_control())
}

fn branch_ok(b: &str) -> bool {
    !b.is_empty() && !b.starts_with('/') && !b.contains("..") && !b.chars().any(|c| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
}

fn repo_ok(r: &str) -> bool {
    !r.is_empty() && !r.chars().any(|c| c.is_whitespace() || c.is_control() || c == '?' || c == '#')
}

/// Uploads `up.files` as one commit on `up.branch`; returns the new commit's sha.
/// Callers must not run two uploads on the same `work_dir` at once (they share `curl.cfg`).
pub fn gh_upload(curl: &str, token: &str, work_dir: &Path, up: &GhUpload) -> Result<String, SendError> {
    if !token_ok(token) {
        return Err(SendError::Setup("bad GitHub token".into()));
    }
    if !branch_ok(&up.branch) {
        return Err(SendError::Setup("bad branch name".into()));
    }
    if !repo_ok(&up.repo) {
        return Err(SendError::Setup("bad repo name".into()));
    }
    for (_, c) in &up.files {
        if let GhContent::File(p) = c {
            let size = std::fs::metadata(p).map(|m| m.len()).map_err(|_| SendError::Export)?;
            if size > SEND_MAX_PDF_BYTES {
                return Err(SendError::TooLarge(size));
            }
        }
    }
    let cfg = work_dir.join("curl.cfg");
    let mut largest = 0;
    for (_, c) in &up.files {
        if let GhContent::File(p) = c {
            largest = largest.max(std::fs::metadata(p).map(|m| m.len()).unwrap_or(0));
        }
    }
    let mut ctx = Ctx { curl, token, work: work_dir, cfg, n: 0, files: Vec::new(), largest };
    {
        // A leftover file (or symlink) is removed, then the path is made fresh: never followed.
        // Made before anything can fail, so the Drop removes it on every path.
        let _ = std::fs::remove_file(&ctx.cfg);
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&ctx.cfg)
            .map_err(|e| SendError::Setup(format!("cannot write curl config: {e}")))?;
        let text = format!("header = \"Authorization: Bearer {token}\"\nuser-agent = \"grimoire-send\"\n");
        f.write_all(text.as_bytes()).map_err(|e| SendError::Setup(format!("cannot write curl config: {e}")))?;
    }
    upload(&mut ctx, up)
}

fn upload(ctx: &mut Ctx, up: &GhUpload) -> Result<String, SendError> {
    let repo = &up.repo;
    let mut blobs: Vec<Option<String>> = vec![None; up.files.len()];
    for _ in 0..ATTEMPTS {
        let r = ctx.call("GET", &format!("/repos/{repo}/git/ref/heads/{}", up.branch), None)?;
        if !ok(&r) {
            return Err(ctx.fail(&r, true));
        }
        let parent = ctx.sha_of(&r, Some("object"))?;
        let r = ctx.call("GET", &format!("/repos/{repo}/git/commits/{parent}"), None)?;
        if !ok(&r) {
            return Err(ctx.fail(&r, true));
        }
        let base_tree = ctx.sha_of(&r, Some("tree"))?;

        let mut entries = Vec::new();
        for (i, (path, content)) in up.files.iter().enumerate() {
            let tail = match content {
                GhContent::Text(t) => format!("\"content\":{}", json_quote(t)),
                GhContent::File(p) => {
                    if blobs[i].is_none() {
                        blobs[i] = Some(post_blob(ctx, repo, p)?);
                    }
                    format!("\"sha\":{}", json_quote(blobs[i].as_deref().unwrap_or("")))
                }
            };
            entries.push(format!("{{\"path\":{},\"mode\":\"100644\",\"type\":\"blob\",{tail}}}", json_quote(path)));
        }
        let body = format!("{{\"base_tree\":{},\"tree\":[{}]}}", json_quote(&base_tree), entries.join(","));
        let req = ctx.write_req(&body)?;
        let r = ctx.call("POST", &format!("/repos/{repo}/git/trees"), Some(&req))?;
        if !ok(&r) {
            return Err(ctx.fail(&r, false));
        }
        let tree = ctx.sha_of(&r, None)?;

        let body = format!("{{\"message\":{},\"tree\":{},\"parents\":[{}]}}", json_quote(&up.message), json_quote(&tree), json_quote(&parent));
        let req = ctx.write_req(&body)?;
        let r = ctx.call("POST", &format!("/repos/{repo}/git/commits"), Some(&req))?;
        if !ok(&r) {
            return Err(ctx.fail(&r, false));
        }
        let commit = ctx.sha_of(&r, None)?;

        let body = format!("{{\"sha\":{},\"force\":false}}", json_quote(&commit));
        let req = ctx.write_req(&body)?;
        let r = ctx.call("PATCH", &format!("/repos/{repo}/git/refs/heads/{}", up.branch), Some(&req))?;
        if ok(&r) {
            return Ok(commit);
        }
        if r.status != 422 {
            return Err(ctx.fail(&r, false));
        }
    }
    Err(SendError::Conflict)
}

fn post_blob(ctx: &mut Ctx, repo: &str, file: &Path) -> Result<String, SendError> {
    let size = std::fs::metadata(file).map(|m| m.len()).map_err(|_| SendError::Export)?;
    ctx.n += 1;
    let req = ctx.work.join(format!("req-{}.json", ctx.n));
    ctx.files.push(req.clone());
    let werr = |e: std::io::Error| SendError::Other(gh_scrub(&format!("cannot write request: {e}"), ""));
    {
        let mut src = std::fs::File::open(file).map_err(|_| SendError::Export)?;
        let mut w = std::io::BufWriter::new(std::fs::File::create(&req).map_err(werr)?);
        w.write_all(b"{\"content\":\"").map_err(werr)?;
        base64_encode_to(&mut src, &mut w).map_err(werr)?;
        w.write_all(b"\",\"encoding\":\"base64\"}").map_err(werr)?;
        w.flush().map_err(werr)?;
    }
    let r = ctx.call_t("POST", &format!("/repos/{repo}/git/blobs"), Some(&req), true)?;
    if !ok(&r) {
        if r.status == 413 || r.status == 422 {
            return Err(SendError::TooLarge(size));
        }
        return Err(ctx.fail(&r, false));
    }
    ctx.sha_of(&r, None)
}
