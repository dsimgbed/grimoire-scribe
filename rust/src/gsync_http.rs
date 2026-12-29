//! Minimal HTTP trait for Drive sync and its `curl_run`-backed implementation.
//!
//! Secrets (the OAuth bearer token and any `HttpBody::Bytes` form body) never appear on `curl`'s
//! argv: bearer tokens go through `net_curl::CurlCall::secret_header` (`-K`, mode 0600) and byte
//! bodies go through a mode-0600 temporary file in `work_dir` removed on every exit path.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::net_curl::{curl_run, scrub, CurlCall, NetError};

const DEFAULT_TIMEOUT_S: u32 = 120;
const ERROR_BODY_READ_CAP: u64 = 64 * 1024;

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Copy)]
pub enum HttpBody<'a> {
    None,
    Bytes(&'a [u8]),
    File(&'a Path),
}

impl fmt::Debug for HttpBody<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpBody::None => f.write_str("HttpBody::None"),
            HttpBody::Bytes(b) => write!(f, "HttpBody::Bytes({} bytes)", b.len()),
            HttpBody::File(p) => f.debug_tuple("HttpBody::File").field(p).finish(),
        }
    }
}

pub struct HttpReq<'a> {
    pub method: &'a str,
    pub url: String,
    pub bearer: Option<&'a str>,
    pub headers: Vec<String>,
    pub body: HttpBody<'a>,
    pub out: Option<&'a Path>,
    pub timeout_s: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResp {
    pub status: u16,
    pub body: Vec<u8>,
    pub headers: Vec<(String, String)>,
}

pub trait Http: Sync {
    fn call(&self, r: &HttpReq) -> Result<HttpResp, NetError>;

    fn work_dir(&self) -> Option<&Path> {
        None
    }

    fn max_concurrency(&self) -> usize {
        1
    }
}

/// Removes stale `gsync-*.tmp` files in `work_dir` left behind by a crashed run.
pub fn sweep_temp(work_dir: &Path) {
    let Ok(entries) = fs::read_dir(work_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name_str) = name.to_str() else {
            continue;
        };
        if !name_str.starts_with("gsync-") || !name_str.ends_with(".tmp") {
            continue;
        }
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                continue;
            }
        }
        let _ = fs::remove_file(entry.path());
    }
}

pub struct CurlHttp {
    pub curl: String,
    pub work_dir: PathBuf,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn create_private_file(path: &Path, contents: Option<&[u8]>) -> Result<TempFileGuard, NetError> {
    let _ = fs::remove_file(path);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut f = opts
        .open(path)
        .map_err(|e| NetError::Setup(format!("cannot create temp file: {e}")))?;
    let guard = TempFileGuard(path.to_path_buf());
    if let Some(bytes) = contents {
        f.write_all(bytes)
            .map_err(|e| NetError::Setup(format!("cannot write temp body: {e}")))?;
    }
    Ok(guard)
}

fn unique_tmp_path(work_dir: &Path, stem: &str) -> PathBuf {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    work_dir.join(format!("{stem}-{}-{seq}.tmp", std::process::id()))
}

fn parse_headers_file(path: &Path) -> Vec<(String, String)> {
    let Ok(bytes) = fs::read(path) else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut headers = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if line.starts_with("HTTP/") {
            headers.clear();
            continue;
        }
        if line.is_empty() {
            continue;
        }
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim();
            if !key.is_empty() {
                headers.push((key.to_string(), v.trim().to_string()));
            }
        }
    }
    headers
}

fn read_capped(path: &Path, cap: u64) -> Option<Vec<u8>> {
    let f = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    f.take(cap).read_to_end(&mut buf).ok()?;
    Some(buf)
}

impl Http for CurlHttp {
    fn work_dir(&self) -> Option<&Path> {
        Some(&self.work_dir)
    }

    fn call(&self, r: &HttpReq) -> Result<HttpResp, NetError> {
        fs::create_dir_all(&self.work_dir)
            .map_err(|e| NetError::Setup(format!("cannot create work_dir: {e}")))?;

        let body_guard = match r.body {
            HttpBody::Bytes(bytes) => {
                let p = unique_tmp_path(&self.work_dir, "gsync-req");
                Some(create_private_file(&p, Some(bytes))?)
            }
            HttpBody::None | HttpBody::File(_) => None,
        };
        let body_file = match r.body {
            HttpBody::None => None,
            HttpBody::Bytes(_) => body_guard.as_ref().map(|g| g.0.as_path()),
            HttpBody::File(p) => Some(p),
        };

        let hdr_guard = create_private_file(&unique_tmp_path(&self.work_dir, "gsync-hdr"), None)?;
        let (_out_guard, out_file_buf);
        let out_file = match r.out {
            Some(p) => {
                _out_guard = None;
                p
            }
            None => {
                let g = create_private_file(
                    &unique_tmp_path(&self.work_dir, "gsync-out"),
                    None,
                )?;
                out_file_buf = g.0.clone();
                _out_guard = Some(g);
                out_file_buf.as_path()
            }
        };

        let auth_val = r.bearer.map(|tok| format!("Bearer {tok}"));
        let secret_header = auth_val.as_deref().map(|v| ("Authorization", v));
        let raw_bearer = r.bearer.unwrap_or("");

        let call = CurlCall {
            curl: &self.curl,
            url: &r.url,
            method: r.method,
            secret_header,
            headers: r.headers.clone(),
            body_file,
            out_file,
            header_out_file: Some(&hdr_guard.0),
            work_dir: &self.work_dir,
            timeout_s: if r.timeout_s == 0 { DEFAULT_TIMEOUT_S } else { r.timeout_s },
            max_filesize: None,
        };

        match curl_run(&call) {
            Ok(cr) => {
                let headers = parse_headers_file(&hdr_guard.0);
                let body = if r.out.is_some() {
                    Vec::new()
                } else {
                    fs::read(out_file)
                        .map_err(|e| NetError::Setup(format!("cannot read response body: {e}")))?
                };
                Ok(HttpResp {
                    status: cr.status,
                    body,
                    headers,
                })
            }
            Err(NetError::Http(status, fallback)) => {
                let headers = parse_headers_file(&hdr_guard.0);
                let body = if r.out.is_some() {
                    read_capped(out_file, ERROR_BODY_READ_CAP)
                        .unwrap_or_else(|| fallback.into_bytes())
                } else {
                    fs::read(out_file).unwrap_or_else(|_| fallback.into_bytes())
                };
                Ok(HttpResp {
                    status,
                    body,
                    headers,
                })
            }
            Err(NetError::NoNetwork) => Err(NetError::NoNetwork),
            Err(NetError::Timeout) => Err(NetError::Timeout),
            Err(NetError::Setup(msg)) => Err(NetError::Setup(scrub(&msg, raw_bearer))),
        }
    }
}
