// test_session_attach.rs: Task 6 — Send a recording from the Share page.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use grimoire::audio::AudioFail;
use grimoire::app::{App, Asked, ScreenId};
use grimoire::bgjob::{bg_poll_job, BgKind};
use grimoire::prelude::{FixedStr, PEN_REOPEN_MS};
use grimoire::canvas::canvas_init;
use grimoire::font::font_init;
use grimoire::httpd::{
    httpd_acquire, httpd_audio_probe_done, httpd_poll, httpd_release, httpd_stop,
    httpd_upload_answer, httpd_upload_audio_cycle, httpd_upload_audio_question,
    httpd_upload_discard, httpd_upload_question, httpd_upload_state, UploadEnd, UploadState,
    HTTPD_LIVE, HTTPD_SHARE,
};
use grimoire::input::{InEvent, InType};
use grimoire::share::{
    share_control_point, share_enter, share_event, share_free, share_init, share_leave, share_tick,
};
use grimoire::ui::ui_init;
use grimoire::util::now_ms;
use grimoire::paper::PAPER_BLANK;
use grimoire::session::{
    session_ini_read, session_ini_write, sessions_dir, test_clock_clear, test_clock_set,
    SessionIni,
};
use grimoire::session_align::UploadClock;
use grimoire::session_attach::{
    attach_commit, attach_offer, audio_magic_ok, format_offer_notes, format_offer_question,
    AttachOffer, AUDIO_UPLOAD_MAX,
};
use grimoire::store::{store_create, store_init, NotebookInfo};
use grimoire::upload::{audio_part_path, part_path};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/audio")
        .join(name)
}

fn temp_root(tag: &str) -> PathBuf {
    let base = std::env::var("GRIMOIRE_TEST_TMP").unwrap_or_else(|_| "/tmp".to_string());
    let dir = PathBuf::from(base).join(format!("sess-attach-{}-{tag}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn free_port() -> i32 {
    let l = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    l.local_addr().unwrap().port() as i32
}

fn connect(port: i32) -> TcpStream {
    let s = TcpStream::connect(("127.0.0.1", port as u16)).unwrap();
    s.set_nonblocking(true).unwrap();
    s
}

fn poll_audio_bg() {
    let mut done = -1;
    let mut done_id = FixedStr::new();
    let r = bg_poll_job(Some(&mut done), Some(&mut done_id));
    if done == BgKind::AudioProbe as i32 {
        httpd_audio_probe_done(done_id.as_str(), r > 0);
    }
}

fn poll_server() {
    httpd_poll();
    poll_audio_bg();
}

fn send_all(s: &mut TcpStream, b: &[u8]) -> bool {
    let mut at = 0;
    let until = Instant::now() + Duration::from_secs(30);
    while at < b.len() {
        match s.write(&b[at..]) {
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                poll_server();
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => return false,
        }
        assert!(Instant::now() < until, "timed out sending request");
    }
    httpd_poll();
    true
}

fn read_until_eof(mut s: TcpStream) -> (String, String) {
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        poll_server();
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => break,
        }
        assert!(Instant::now() < until, "timed out reading reply");
    }
    let at = out
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(out.len(), |i| i + 4);
    (
        String::from_utf8_lossy(&out[..at]).into_owned(),
        String::from_utf8_lossy(&out[at..]).into_owned(),
    )
}

fn read_early(s: &mut TcpStream, want: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 4096];
    let until = Instant::now() + Duration::from_secs(10);
    while !out.windows(want.len()).any(|w| w == want) {
        poll_server();
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(1));
            }
            Err(_) => break,
        }
        assert!(Instant::now() < until, "timed out waiting for early reply");
    }
    out
}

fn poll_until(mut cond: impl FnMut() -> bool) -> bool {
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        poll_server();
        if cond() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    false
}

fn fetch_token(port: i32) -> (String, String) {
    let mut s = connect(port);
    let req = format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
    assert!(send_all(&mut s, req.as_bytes()));
    let (head, body) = read_until_eof(s);
    assert!(head.starts_with("HTTP/1.0 200 OK"), "unexpected head: {head}");
    const AT: &str = "window.GRIMOIRE_UPLOAD_AUDIO={\"token\":\"";
    let i = body.find(AT).expect("missing GRIMOIRE_UPLOAD_AUDIO token");
    let tok = body[i + AT.len()..i + AT.len() + 32].to_string();
    (tok, body)
}

fn make_session(
    nb_title: &str,
    sid: &str,
    start_boot_ms: u64,
    start_real_ms: i64,
    dur_ms: u64,
    boot_id: &str,
    audio: Option<&str>,
) -> (String, PathBuf) {
    let mut nb = NotebookInfo::default();
    assert_eq!(store_create(nb_title, "", PAPER_BLANK, &mut nb), 0);
    let nb_id = nb.id.as_str().to_string();
    let dir = sessions_dir(&nb_id);
    fs::create_dir_all(&dir).unwrap();
    let ini = SessionIni {
        version: 1,
        notebook: nb_id.clone(),
        start_boot_ms,
        start_real_ms,
        stop_boot_ms: Some(start_boot_ms + dur_ms),
        stop_real_ms: Some(start_real_ms + dur_ms as i64),
        boot_id: boot_id.to_string(),
        pages: vec![nb.page_ids[0]],
        audio: audio.map(|s| s.to_string()),
        audio_ms: if audio.is_some() { 60_000 } else { 0 },
        offset_ms: 0,
        nudge_ms: 0,
        approx: false,
    };
    let ini_path = dir.join(format!("{sid}.ini"));
    session_ini_write(&ini_path, &ini).unwrap();
    (nb_id, ini_path)
}

#[test]
fn magic_accepts_m4a_and_mp3_rejects_pdf() {
    let m4a = fs::read(fixture("speech60.m4a")).unwrap();
    let mp3 = fs::read(fixture("speech60.mp3")).unwrap();
    assert!(audio_magic_ok(&m4a[..12]), "real m4a header accepted");
    assert!(audio_magic_ok(&mp3[..12]), "real mp3 ID3 header accepted");
    assert!(
        audio_magic_ok(&[0xFF, 0xFB, 0x90, 0x64, 0, 0, 0, 0, 0, 0, 0, 0]),
        "raw mp3 frame sync accepted"
    );
    assert!(
        audio_magic_ok(&[0xFF, 0xE0, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]),
        "0xFF 0xE0 sync accepted"
    );
    assert!(!audio_magic_ok(b"%PDF-1.4\n1 0"), "PDF rejected");
    assert!(
        !audio_magic_ok(&[0xFF, 0xDF, 0x00, 0x00, 0, 0, 0, 0, 0, 0, 0, 0]),
        "0xFF 0xDF rejected"
    );
    assert!(!audio_magic_ok(b"hello world!"), "plain text rejected");
    assert!(!audio_magic_ok(b""), "empty rejected");
}

#[test]
fn offer_picks_overlapping_session() {
    std::thread::spawn(|| {
        let root = temp_root("offer_overlap");
        assert_eq!(store_init(root.to_str().unwrap()), 0);

        // Two finished sessions on boot "b1":
        // s_old: 10:00:00 - 10:01:00 UTC (boot 100_000..160_000)
        // s_match: 14:02:00 - 14:03:00 UTC (boot 14_620_000..14_680_000)
        let base_real: i64 = 1_766_671_320_000; // 2025-12-25 14:02:00 UTC
        let (_nb_old, _) = make_session(
            "History",
            "s-old",
            100_000,
            base_real - 14_520_000,
            60_000,
            "b1",
            None,
        );
        let (nb_phys, _) = make_session(
            "Physics",
            "s-match",
            14_620_000,
            base_real,
            60_000,
            "b1",
            None,
        );

        // Upload happens 2 minutes after s_match ended (14:05:00 UTC).
        let up_boot = 14_620_000 + 180_000;
        let up_real = base_real + 180_000;
        test_clock_set(up_boot, up_real, "b1");
        let up = UploadClock {
            phone_now_ms: up_real,
            kindle_boot_ms: grimoire::session::boot_ms(),
            kindle_real_ms: grimoire::session::real_ms(),
            boot_id: grimoire::session::boot_id(),
        };

        // Copy speech60.m4a to a `.part` path to confirm probe works on `.part`.
        let part = root.join("share-audio.part");
        fs::copy(fixture("speech60.m4a"), &part).unwrap();

        // Recording filename timestamp: 2025-12-25 14:02:00 UTC (tz = 0), so rec starts at +1200 ms.
        let offers = attach_offer(
            &part,
            "Voice 251225_140200.m4a",
            &up,
            base_real + 62_000,
            0,
            0,
        )
        .expect("attach_offer succeeds");

        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].sid, "s-match");
        assert_eq!(offers[0].nb_id, nb_phys);
        assert_eq!(offers[0].nb_title, "Physics");
        assert!(offers[0].lineup.plausible);
        assert!(!offers[0].lineup.approx);
        assert!(!offers[0].replaces);
        assert!(!offers[0].ambiguous);
        assert_eq!(offers[0].lineup.offset_ms, -1_200);
        assert!((59_950..=60_050).contains(&offers[0].duration_ms));

        // pick = 1 rotates the second candidate to the front.
        let rotated = attach_offer(
            &part,
            "Voice 251225_140200.m4a",
            &up,
            base_real + 62_000,
            0,
            1,
        )
        .expect("attach_offer pick=1");
        assert_eq!(rotated[0].sid, "s-old");
        assert_eq!(rotated[1].sid, "s-match");

        // Question string formatting check.
        let q = format_offer_question("Voice 251225_140200.m4a", &offers[0], false);
        let want_min = offers[0].duration_ms.div_ceil(60_000).max(1);
        let prefix = format!("Attach \"Voice 251225_140200.m4a\" ({want_min} min) to the session of \"Physics\", ");
        assert!(q.starts_with(&prefix), "unexpected question: {q}");
        let mut exact_1m = offers[0].clone();
        exact_1m.duration_ms = 60_000;
        assert!(format_offer_question("rec.m4a", &exact_1m, false).starts_with("Attach \"rec.m4a\" (1 min) "));
        exact_1m.duration_ms = 60_001;
        assert!(format_offer_question("rec.m4a", &exact_1m, false).starts_with("Attach \"rec.m4a\" (2 min) "));
        assert!(q.ends_with('?'));
        assert!(q.contains('\u{2013}'), "en-dash between times: {q}");
        assert!(format_offer_notes(&offers[0]).is_empty());
        assert!(format_offer_notes(&rotated[0])
            .iter()
            .any(|l| l == "Times don't match; lined up from the session start."));

        test_clock_clear();
    })
    .join()
    .unwrap();
}

#[test]
fn offer_marks_replaces() {
    std::thread::spawn(|| {
        let root = temp_root("offer_replaces");
        assert_eq!(store_init(root.to_str().unwrap()), 0);

        let base_real: i64 = 1_766_671_320_000;
        let (_nb, _) = make_session(
            "Chemistry",
            "s-has-audio",
            10_000,
            base_real,
            60_000,
            "b2",
            Some("s-has-audio.mp3"),
        );

        let up = UploadClock {
            phone_now_ms: base_real + 120_000,
            kindle_boot_ms: 130_000,
            kindle_real_ms: base_real + 120_000,
            boot_id: "b2".to_string(),
        };

        let part = root.join("share-audio.part");
        fs::copy(fixture("speech60.m4a"), &part).unwrap();

        let offers = attach_offer(
            &part,
            "Voice 251225_140200.m4a",
            &up,
            base_real + 61_000,
            0,
            0,
        )
        .expect("attach_offer");
        assert_eq!(offers.len(), 1);
        assert!(offers[0].replaces);
        assert!(format_offer_notes(&offers[0])
            .iter()
            .any(|l| l == "Replaces its recording."));
    })
    .join()
    .unwrap();
}

#[test]
fn commit_moves_file_and_writes_ini() {
    std::thread::spawn(|| {
        let root = temp_root("commit_moves");
        assert_eq!(store_init(root.to_str().unwrap()), 0);

        let base_real: i64 = 1_766_671_320_000;
        let (nb_id, ini_path) = make_session(
            "Biology",
            "s-commit",
            50_000,
            base_real,
            60_000,
            "b3",
            Some("s-commit.mp3"),
        );
        let dir = sessions_dir(&nb_id);
        let old_audio = dir.join("s-commit.mp3");
        fs::write(&old_audio, b"old-mp3-bytes").unwrap();

        let part = root.join("share-audio.part");
        let expected_bytes = fs::read(fixture("speech60.m4a")).unwrap();
        fs::write(&part, &expected_bytes).unwrap();

        let up = UploadClock {
            phone_now_ms: base_real + 90_000,
            kindle_boot_ms: 140_000,
            kindle_real_ms: base_real + 90_000,
            boot_id: "b3".to_string(),
        };
        let offers = attach_offer(
            &part,
            "Voice 251225_140200.m4a",
            &up,
            base_real + 61_000,
            0,
            0,
        )
        .expect("attach_offer");
        let offer: &AttachOffer = &offers[0];

        attach_commit(&part, "m4a", offer).expect("attach_commit");

        assert!(!part.exists(), "part file moved away");
        let new_audio = dir.join("s-commit.m4a");
        assert!(new_audio.exists(), "new m4a file exists");
        assert_eq!(fs::read(&new_audio).unwrap(), expected_bytes);
        assert!(!old_audio.exists(), "older mp3 file removed after commit");

        let ini = session_ini_read(&ini_path).expect("ini readable");
        assert_eq!(ini.audio.as_deref(), Some("s-commit.m4a"));
        assert_eq!(ini.audio_ms, offer.duration_ms);
        assert_eq!(ini.offset_ms, offer.lineup.offset_ms);
        assert_eq!(ini.nudge_ms, 0);
        assert_eq!(ini.approx, offer.lineup.approx);
    })
    .join()
    .unwrap();
}

#[test]
fn declined_leaves_nothing() {
    std::thread::spawn(|| {
        let root = temp_root("declined");
        assert_eq!(store_init(root.to_str().unwrap()), 0);

        let base_real: i64 = 1_766_671_320_000;
        let (nb_id, ini_path) = make_session(
            "Math",
            "s-decline",
            10_000,
            base_real,
            60_000,
            "b4",
            None,
        );
        let ini_before = fs::read_to_string(&ini_path).unwrap();
        test_clock_set(130_000, base_real + 120_000, "b4");

        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, index_html) = fetch_token(port);

        // Verify Share index box: has Send a recording, NO accept attribute in its script.
        assert!(index_html.contains("id=upload-audio"));
        assert!(index_html.contains("Send a recording to the Kindle"));
        assert!(index_html.contains("/upload-audio"));
        let audio_script = index_html
            .split("window.GRIMOIRE_UPLOAD_AUDIO=")
            .nth(1)
            .unwrap_or("");
        assert!(!audio_script.contains(".accept"), "no accept attribute on audio input");

        let body = fs::read(fixture("speech60.m4a")).unwrap();
        let req_head = format!(
            "POST /upload-audio HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Origin: http://127.0.0.1:{port}\r\n\
             Sec-Fetch-Site: same-origin\r\n\
             X-Grimoire-Token: {tok}\r\n\
             X-Grimoire-Name: Voice%20251225_140200.m4a\r\n\
             X-Grimoire-Phone-Now: {}\r\n\
             X-Grimoire-Last-Modified: {}\r\n\
             X-Grimoire-Phone-Tz: 0\r\n\
             Content-Length: {}\r\n\r\n",
            base_real + 120_000,
            base_real + 61_000,
            body.len()
        );
        let mut s = connect(port);
        assert!(send_all(&mut s, req_head.as_bytes()));
        assert!(send_all(&mut s, &body));

        assert!(poll_until(|| httpd_upload_question().is_some()));
        let (serial, _name, _size, code) = httpd_upload_question().unwrap();
        let aq = httpd_upload_audio_question().expect("audio question present");
        assert_eq!(aq.0, serial);
        assert_eq!(aq.2, code);
        assert_eq!(aq.3.sid, "s-decline");
        assert_eq!(aq.4, 1);

        // Decline on the Kindle.
        assert!(httpd_upload_answer(serial, false).is_none());
        let (head, reply_body) = read_until_eof(s);
        assert!(head.starts_with("HTTP/1.0 200 OK"), "head={head}");
        assert!(
            reply_body.starts_with(&format!("code {code}\n")),
            "reply_body={reply_body}"
        );
        assert_eq!(reply_body.trim_end().rsplit('\n').next(), Some("declined on the Kindle"));

        assert!(!Path::new(&audio_part_path()).exists(), "part file removed");
        assert_eq!(fs::read_to_string(&ini_path).unwrap(), ini_before, "ini unchanged");
        assert!(!sessions_dir(&nb_id).join("s-decline.m4a").exists());
        assert_eq!(httpd_upload_state(), UploadState::None);

        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();
}

#[test]
fn oversize_refused_before_body() {
    std::thread::spawn(|| {
        let root = temp_root("oversize");
        assert_eq!(store_init(root.to_str().unwrap()), 0);

        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let req_head = format!(
            "POST /upload-audio HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Origin: http://127.0.0.1:{port}\r\n\
             Sec-Fetch-Site: same-origin\r\n\
             X-Grimoire-Token: {tok}\r\n\
             X-Grimoire-Name: huge.m4a\r\n\
             X-Grimoire-Phone-Now: 1766671440000\r\n\
             X-Grimoire-Last-Modified: 1766671380000\r\n\
             X-Grimoire-Phone-Tz: 0\r\n\
             Content-Length: {}\r\n\r\n",
            AUDIO_UPLOAD_MAX + 1
        );
        let mut s = connect(port);
        assert!(send_all(&mut s, req_head.as_bytes()));
        // Do NOT send any body bytes — server must refuse immediately from headers alone!
        let early = read_early(&mut s, b"\r\n\r\n");
        let early_str = String::from_utf8_lossy(&early);
        assert!(
            early_str.starts_with("HTTP/1.0 413"),
            "expected 413 before body, got: {early_str}"
        );
        assert!(!Path::new(&audio_part_path()).exists(), "no part file created");
        assert_eq!(httpd_upload_state(), UploadState::None);

        httpd_stop();
    })
    .join()
    .unwrap();
}

#[test]
fn http_attach_and_cycle_and_broken_audio_cleanup() {
    // 1. Broken m4a (valid magic, invalid container) -> 415 and no leftover part.
    std::thread::spawn(|| {
        let root = temp_root("broken_http");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let base_real: i64 = 1_766_671_320_000;
        let (_nb, ini_path) = make_session("Art", "s-art", 10_000, base_real, 60_000, "b5", None);
        let ini_before = fs::read_to_string(&ini_path).unwrap();
        test_clock_set(130_000, base_real + 120_000, "b5");

        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = fs::read(fixture("broken.m4a")).unwrap();
        let req_head = format!(
            "POST /upload-audio HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Origin: http://127.0.0.1:{port}\r\n\
             Sec-Fetch-Site: same-origin\r\n\
             X-Grimoire-Token: {tok}\r\n\
             X-Grimoire-Name: broken.m4a\r\n\
             X-Grimoire-Phone-Now: {}\r\n\
             X-Grimoire-Last-Modified: {}\r\n\
             X-Grimoire-Phone-Tz: 0\r\n\
             Content-Length: {}\r\n\r\n",
            base_real + 120_000,
            base_real + 61_000,
            body.len()
        );
        let mut s = connect(port);
        assert!(send_all(&mut s, req_head.as_bytes()));
        assert!(send_all(&mut s, &body));
        let (head, _) = read_until_eof(s);
        assert!(head.starts_with("HTTP/1.0 415"), "expected 415 for broken.m4a, got {head}");
        assert!(!Path::new(&audio_part_path()).exists(), "part removed on probe failure");
        assert_eq!(fs::read_to_string(&ini_path).unwrap(), ini_before);
        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();

    // 2. Full attach over HTTP with 2 sessions, cycling candidate via httpd_upload_audio_cycle.
    std::thread::spawn(|| {
        let root = temp_root("attach_http");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let base_real: i64 = 1_766_671_320_000;
        let (nb1, ini1) = make_session("One", "s-1", 10_000, base_real, 60_000, "b6", None);
        let (nb2, ini2) = make_session(
            "Two",
            "s-2",
            100_000,
            base_real - 10_000_000,
            60_000,
            "b6",
            None,
        );
        test_clock_set(130_000, base_real + 120_000, "b6");

        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let req_head = format!(
            "POST /upload-audio HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Origin: http://127.0.0.1:{port}\r\n\
             Sec-Fetch-Site: same-origin\r\n\
             X-Grimoire-Token: {tok}\r\n\
             X-Grimoire-Name: Voice%20251225_140200.mp3\r\n\
             X-Grimoire-Phone-Now: {}\r\n\
             X-Grimoire-Last-Modified: {}\r\n\
             X-Grimoire-Phone-Tz: 0\r\n\
             Content-Length: {}\r\n\r\n",
            base_real + 120_000,
            base_real + 61_000,
            body.len()
        );
        let mut s = connect(port);
        assert!(send_all(&mut s, req_head.as_bytes()));
        assert!(send_all(&mut s, &body));

        assert!(poll_until(|| httpd_upload_question().is_some()));
        let (serial, _, _, code) = httpd_upload_question().unwrap();
        let aq = httpd_upload_audio_question().unwrap();
        assert_eq!(aq.3.sid, "s-1");
        assert_eq!(aq.4, 2);

        // Cycle to s-2, then attach to s-2!
        assert!(httpd_upload_audio_cycle(serial));
        let aq2 = httpd_upload_audio_question().unwrap();
        assert_eq!(aq2.3.sid, "s-2");

        let ans = httpd_upload_answer(serial, true);
        assert_eq!(ans, Some(Ok("s-2.mp3".to_string())));

        let (head, reply_body) = read_until_eof(s);
        assert!(head.starts_with("HTTP/1.0 200 OK"));
        assert!(reply_body.starts_with(&format!("code {code}\n")));
        assert_eq!(reply_body.trim_end().rsplit('\n').next(), Some("attached"));
        assert!(!Path::new(&audio_part_path()).exists());
        assert!(sessions_dir(&nb2).join("s-2.mp3").exists());
        assert!(!sessions_dir(&nb1).join("s-1.mp3").exists());
        assert_eq!(session_ini_read(&ini1).unwrap().audio, None);
        assert_eq!(session_ini_read(&ini2).unwrap().audio.as_deref(), Some("s-2.mp3"));

        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();

    // Confirm broken.m4a fails attach_offer directly with AudioFail::Decode.
    let err = attach_offer(
        &fixture("broken.m4a"),
        "broken.m4a",
        &UploadClock {
            phone_now_ms: 0,
            kindle_boot_ms: 0,
            kindle_real_ms: 0,
            boot_id: String::new(),
        },
        0,
        0,
        0,
    );
    assert_eq!(err, Err(AudioFail::Decode));
}


fn status_line(head: &str) -> &str {
    head.lines().next().unwrap_or("")
}

fn post_audio_request(port: i32, tok: &str, name: &str, phone_now: i64, last_mod: i64, body: &[u8]) -> TcpStream {
    let req_head = format!(
        "POST /upload-audio HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Origin: http://127.0.0.1:{port}\r\n\
         Sec-Fetch-Site: same-origin\r\n\
         X-Grimoire-Token: {tok}\r\n\
         X-Grimoire-Name: {name}\r\n\
         X-Grimoire-Phone-Now: {phone_now}\r\n\
         X-Grimoire-Last-Modified: {last_mod}\r\n\
         X-Grimoire-Phone-Tz: 0\r\n\
         Content-Length: {}\r\n\r\n",
        body.len()
    );
    let mut s = connect(port);
    assert!(send_all(&mut s, req_head.as_bytes()));
    assert!(send_all(&mut s, body));
    s
}

#[test]
fn upload_audio_gate_parity_with_upload() {
    std::thread::spawn(|| {
        let root = temp_root("gate_parity");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE | HTTPD_LIVE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = b"%PDF-1.4\n1 0 obj\n%%EOF\n";
        let wrong_tok = "0".repeat(32);

        struct Case<'a> {
            label: &'a str,
            want_status: &'a str,
            headers: String,
        }
        let cases = [
            Case {
                label: "wrong_token",
                want_status: "HTTP/1.0 401",
                headers: format!(
                    "Host: 127.0.0.1:{port}\r\n\
                     Origin: http://127.0.0.1:{port}\r\n\
                     Sec-Fetch-Site: same-origin\r\n\
                     X-Grimoire-Token: {wrong_tok}\r\n\
                     X-Grimoire-Name: clip.m4a\r\n\
                     X-Grimoire-Phone-Now: 1766671440000\r\n\
                     X-Grimoire-Last-Modified: 1766671380000\r\n\
                     Content-Length: {}\r\n",
                    body.len()
                ),
            },
            Case {
                label: "missing_token",
                want_status: "HTTP/1.0 401",
                headers: format!(
                    "Host: 127.0.0.1:{port}\r\n\
                     Origin: http://127.0.0.1:{port}\r\n\
                     Sec-Fetch-Site: same-origin\r\n\
                     X-Grimoire-Name: clip.m4a\r\n\
                     X-Grimoire-Phone-Now: 1766671440000\r\n\
                     X-Grimoire-Last-Modified: 1766671380000\r\n\
                     Content-Length: {}\r\n",
                    body.len()
                ),
            },
            Case {
                label: "foreign_origin",
                want_status: "HTTP/1.0 403",
                headers: format!(
                    "Host: 127.0.0.1:{port}\r\n\
                     Origin: http://evil.example\r\n\
                     X-Grimoire-Token: {tok}\r\n\
                     X-Grimoire-Name: clip.m4a\r\n\
                     X-Grimoire-Phone-Now: 1766671440000\r\n\
                     X-Grimoire-Last-Modified: 1766671380000\r\n\
                     Content-Length: {}\r\n",
                    body.len()
                ),
            },
            Case {
                label: "cross_site",
                want_status: "HTTP/1.0 403",
                headers: format!(
                    "Host: 127.0.0.1:{port}\r\n\
                     Sec-Fetch-Site: cross-site\r\n\
                     X-Grimoire-Token: {tok}\r\n\
                     X-Grimoire-Name: clip.m4a\r\n\
                     X-Grimoire-Phone-Now: 1766671440000\r\n\
                     X-Grimoire-Last-Modified: 1766671380000\r\n\
                     Content-Length: {}\r\n",
                    body.len()
                ),
            },
            Case {
                label: "chunked_body",
                want_status: "HTTP/1.0 411",
                headers: format!(
                    "Host: 127.0.0.1:{port}\r\n\
                     Origin: http://127.0.0.1:{port}\r\n\
                     Sec-Fetch-Site: same-origin\r\n\
                     X-Grimoire-Token: {tok}\r\n\
                     X-Grimoire-Name: clip.m4a\r\n\
                     X-Grimoire-Phone-Now: 1766671440000\r\n\
                     X-Grimoire-Last-Modified: 1766671380000\r\n\
                     Transfer-Encoding: chunked\r\n"
                ),
            },
            Case {
                label: "duplicate_content_length",
                want_status: "HTTP/1.0 400",
                headers: format!(
                    "Host: 127.0.0.1:{port}\r\n\
                     Origin: http://127.0.0.1:{port}\r\n\
                     Sec-Fetch-Site: same-origin\r\n\
                     X-Grimoire-Token: {tok}\r\n\
                     X-Grimoire-Name: clip.m4a\r\n\
                     X-Grimoire-Phone-Now: 1766671440000\r\n\
                     X-Grimoire-Last-Modified: 1766671380000\r\n\
                     Content-Length: {}\r\n\
                     Content-Length: {}\r\n",
                    body.len(),
                    body.len()
                ),
            },
        ];

        for c in &cases {
            let mut statuses = Vec::new();
            for path in ["/upload", "/upload-audio"] {
                let req = format!("POST {path} HTTP/1.1\r\n{}\r\n", c.headers);
                let mut s = connect(port);
                assert!(send_all(&mut s, req.as_bytes()), "{}:{path} head", c.label);
                let _ = send_all(&mut s, body);
                let (head, _) = read_until_eof(s);
                let st = status_line(&head).to_string();
                assert!(
                    st.starts_with(c.want_status),
                    "{}:{path}: expected {}, got {st:?}",
                    c.label,
                    c.want_status
                );
                assert!(!Path::new(&audio_part_path()).exists(), "{}:{path}: audio part leaked", c.label);
                assert!(!Path::new(&part_path()).exists(), "{}:{path}: pdf part leaked", c.label);
                statuses.push(st);
            }
            assert_eq!(statuses[0], statuses[1], "{}: /upload and /upload-audio status mismatch", c.label);
        }

        // PDF body sent to /upload-audio must be refused with 415 and leave no audio part
        // (create a candidate session so the route reaches magic-byte checking instead of 409).
        let _ = make_session("GateNB", "s-gate", 10_000, 1_766_671_320_000, 60_000, "b-gate", None);
        let s = post_audio_request(port, &tok, "paper.pdf", 1_766_671_440_000, 1_766_671_380_000, body);
        let (head, _) = read_until_eof(s);
        assert!(
            status_line(&head).starts_with("HTTP/1.0 415"),
            "pdf sent to /upload-audio: expected 415, got {:?}",
            status_line(&head)
        );
        assert!(!Path::new(&audio_part_path()).exists(), "pdf to audio route left part file");
        assert_eq!(httpd_upload_state(), UploadState::None);

        // Share closed (HTTPD_LIVE keeps server listening, HTTPD_SHARE released): both routes return 403.
        httpd_release(HTTPD_SHARE);
        let mut closed_statuses = Vec::new();
        for path in ["/upload", "/upload-audio"] {
            let req = format!(
                "POST {path} HTTP/1.1\r\n\
                 Host: 127.0.0.1:{port}\r\n\
                 Origin: http://127.0.0.1:{port}\r\n\
                 Sec-Fetch-Site: same-origin\r\n\
                 X-Grimoire-Token: {tok}\r\n\
                 X-Grimoire-Name: clip.m4a\r\n\
                 X-Grimoire-Phone-Now: 1766671440000\r\n\
                 X-Grimoire-Last-Modified: 1766671380000\r\n\
                 Content-Length: {}\r\n\r\n",
                body.len()
            );
            let mut s = connect(port);
            assert!(send_all(&mut s, req.as_bytes()));
            let _ = send_all(&mut s, body);
            let (head, _) = read_until_eof(s);
            let st = status_line(&head).to_string();
            assert!(st.starts_with("HTTP/1.0 403"), "share_closed:{path}: expected 403, got {st:?}");
            assert!(!Path::new(&audio_part_path()).exists());
            closed_statuses.push(st);
        }
        assert_eq!(closed_statuses[0], closed_statuses[1], "share_closed status mismatch");

        httpd_stop();
    })
    .join()
    .unwrap();
}

#[test]
fn audio_part_removed_on_every_exit() {
    let base_real: i64 = 1_766_671_320_000;

    // 1. Magic-byte 415 (body >= 12 bytes, neither m4a nor mp3)
    std::thread::spawn(move || {
        let root = temp_root("exit_magic415");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let _ = make_session("MagicNB", "s-magic", 10_000, base_real, 60_000, "b-magic", None);
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let garbage = b"NOT_AN_AUDIO_FILE_AT_ALL_0123456";
        let s = post_audio_request(port, &tok, "bad.bin", base_real + 120_000, base_real + 61_000, garbage);
        let (head, _) = read_until_eof(s);
        assert!(status_line(&head).starts_with("HTTP/1.0 415"), "expected 415, got {head}");
        assert!(!Path::new(&audio_part_path()).exists(), "magic-byte 415 left share-audio.part");
        assert_eq!(httpd_upload_state(), UploadState::None);
        httpd_stop();
    })
    .join()
    .unwrap();

    // 2. 409 no session
    std::thread::spawn(move || {
        let root = temp_root("exit_nosess409");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        test_clock_set(130_000, base_real + 120_000, "b-none");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let s = post_audio_request(port, &tok, "clip.mp3", base_real + 120_000, base_real + 61_000, &body);
        let (head, _) = read_until_eof(s);
        assert!(status_line(&head).starts_with("HTTP/1.0 409"), "expected 409, got {head}");
        assert!(!Path::new(&audio_part_path()).exists(), "409 no session left share-audio.part");
        assert_eq!(httpd_upload_state(), UploadState::None);
        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();

    // 3. No answer on the Kindle (question timeout)
    std::thread::spawn(move || {
        let root = temp_root("exit_timeout");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let (_nb, _ini) = make_session("TimeoutNB", "s-to", 10_000, base_real, 60_000, "b-to", None);
        test_clock_set(130_000, base_real + 120_000, "b-to");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        #[cfg(feature = "sim")]
        std::env::set_var("GRIMOIRE_UPLOAD_ASK_MS", "100");

        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let s = post_audio_request(port, &tok, "clip.mp3", base_real + 120_000, base_real + 61_000, &body);
        assert!(poll_until(|| httpd_upload_question().is_some()));
        assert!(Path::new(&audio_part_path()).exists(), "part should exist while asking");

        #[cfg(feature = "sim")]
        {
            assert!(poll_until(|| httpd_upload_question().is_none()), "question should time out");
            std::env::remove_var("GRIMOIRE_UPLOAD_ASK_MS");
        }
        #[cfg(not(feature = "sim"))]
        httpd_upload_discard(UploadEnd::NoAnswer);

        let (_head, reply_body) = read_until_eof(s);
        assert_eq!(
            reply_body.trim_end().rsplit('\n').next(),
            Some("no answer on the Kindle"),
            "unexpected timeout reply: {reply_body:?}"
        );
        assert!(!Path::new(&audio_part_path()).exists(), "question timeout left share-audio.part");
        assert_eq!(httpd_upload_state(), UploadState::None);
        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();

    // 4. Kindle asleep
    std::thread::spawn(move || {
        let root = temp_root("exit_asleep");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let (_nb, _ini) = make_session("SleepNB", "s-slp", 10_000, base_real, 60_000, "b-slp", None);
        test_clock_set(130_000, base_real + 120_000, "b-slp");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let s = post_audio_request(port, &tok, "clip.mp3", base_real + 120_000, base_real + 61_000, &body);
        assert!(poll_until(|| httpd_upload_question().is_some()));
        assert!(Path::new(&audio_part_path()).exists(), "part should exist while asking");

        httpd_upload_discard(UploadEnd::Asleep);
        let (_head, reply_body) = read_until_eof(s);
        assert_eq!(
            reply_body.trim_end().rsplit('\n').next(),
            Some("the Kindle is asleep"),
            "unexpected asleep reply: {reply_body:?}"
        );
        assert!(!Path::new(&audio_part_path()).exists(), "Kindle asleep left share-audio.part");
        assert_eq!(httpd_upload_state(), UploadState::None);
        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();

    // 5. Commit failure (session ini removed before Attach)
    std::thread::spawn(move || {
        let root = temp_root("exit_commit_fail");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let (_nb, ini_path) = make_session("FailNB", "s-cf", 10_000, base_real, 60_000, "b-cf", None);
        test_clock_set(130_000, base_real + 120_000, "b-cf");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let s = post_audio_request(port, &tok, "clip.mp3", base_real + 120_000, base_real + 61_000, &body);
        assert!(poll_until(|| httpd_upload_question().is_some()));
        assert!(Path::new(&audio_part_path()).exists(), "part should exist while asking");
        let (serial, _, _, _) = httpd_upload_question().unwrap();

        fs::remove_file(&ini_path).unwrap();
        let ans = httpd_upload_answer(serial, true);
        assert!(matches!(ans, Some(Err(_))), "expected commit failure, got {ans:?}");

        let (_head, reply_body) = read_until_eof(s);
        assert_eq!(
            reply_body.trim_end().rsplit('\n').next(),
            Some("could not keep it"),
            "unexpected commit failure reply: {reply_body:?}"
        );
        assert!(!Path::new(&audio_part_path()).exists(), "commit failure left share-audio.part");
        assert_eq!(httpd_upload_state(), UploadState::None);
        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();
}

#[test]
fn audio_question_timeout_and_tap_race_toast_not_attached() {
    let base_real: i64 = 1_766_671_320_000;

    // Case A: audio question ends externally (timeout / drop) -> share_tick toasts "Not attached."
    std::thread::spawn(move || {
        let root = temp_root("toast_timeout");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (_nb, _ini) = make_session("ToastNB1", "s-t1", 10_000, base_real, 60_000, "b-t1", None);
        test_clock_set(130_000, base_real + 120_000, "b-t1");

        let port = free_port();
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, a.w, a.h), 0);
        a.settings.http_port = port;
        share_init(&mut a);
        a.scr = ScreenId::Share;
        share_enter(&mut a);

        let (tok, _) = fetch_token(port);
        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let s = post_audio_request(port, &tok, "clip.mp3", base_real + 120_000, base_real + 61_000, &body);
        assert!(poll_until(|| {
            share_tick(&mut a, now_ms());
            share_control_point(&a, "ask.attach").is_some()
        }));

        httpd_upload_discard(UploadEnd::NoAnswer);
        share_tick(&mut a, now_ms());

        assert!(share_control_point(&a, "ask.attach").is_none(), "sheet should be dismissed");
        assert_eq!(a.toast.as_str(), "Not attached.");

        let _ = read_until_eof(s);
        share_leave(&mut a);
        share_free(&mut a);
        test_clock_clear();
    })
    .join()
    .unwrap();

    // Case B: audio question ends right before user taps Attach -> ask_answer toasts "Not attached."
    std::thread::spawn(move || {
        let root = temp_root("toast_race");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        ui_init(300.0);
        assert_eq!(font_init(), 0);
        let (_nb, _ini) = make_session("ToastNB2", "s-t2", 10_000, base_real, 60_000, "b-t2", None);
        test_clock_set(130_000, base_real + 120_000, "b-t2");

        let port = free_port();
        let mut a = App { w: 1860, h: 2480, dpi: 300.0, ..Default::default() };
        assert_eq!(canvas_init(&mut a.screen, a.w, a.h), 0);
        a.settings.http_port = port;
        share_init(&mut a);
        a.scr = ScreenId::Share;
        share_enter(&mut a);

        let (tok, _) = fetch_token(port);
        let body = fs::read(fixture("speech60.mp3")).unwrap();
        let s = post_audio_request(port, &tok, "clip.mp3", base_real + 120_000, base_real + 61_000, &body);
        assert!(poll_until(|| {
            share_tick(&mut a, now_ms());
            share_control_point(&a, "ask.attach").is_some()
        }));
        let (ax, ay) = share_control_point(&a, "ask.attach").unwrap();
        let t = now_ms();
        a.asked = Asked::Shown(t.wrapping_sub(PEN_REOPEN_MS + 10));

        // Upload ends before the tap arrives and before share_tick runs.
        httpd_upload_discard(UploadEnd::NoAnswer);
        share_event(&mut a, &InEvent { type_: InType::TouchDown, x: ax, y: ay, t_ms: t, ..Default::default() });
        share_event(&mut a, &InEvent { type_: InType::TouchUp, x: ax, y: ay, t_ms: t + 50, ..Default::default() });

        assert!(share_control_point(&a, "ask.attach").is_none(), "sheet should be dismissed");
        assert_eq!(a.toast.as_str(), "Not attached.");

        let _ = read_until_eof(s);
        share_leave(&mut a);
        share_free(&mut a);
        test_clock_clear();
    })
    .join()
    .unwrap();
}

#[test]
fn crashed_session_without_stop_is_recovered() {
    std::thread::spawn(move || {
        use grimoire::page::{page_new, stroke_append, stroke_new};
        use grimoire::prelude::{PenSample, ToolParams, TOOL_BALLPOINT};
        use grimoire::session::{session_start, session_stop};
        use grimoire::session_log::{rec_encode, stroke_key, Rec, LOG_MAGIC};
        use grimoire::store::{store_add_page, store_save_info};

        let root = temp_root("recover_crash");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let base_real: i64 = 1_766_671_320_000;

        let mut nb = NotebookInfo::default();
        assert_eq!(store_create("CrashedNB", "", PAPER_BLANK, &mut nb), 0);
        assert!(store_add_page(&mut nb, 1, PAPER_BLANK) >= 0);
        assert_eq!(store_save_info(&mut nb), 0);
        let nb_id = nb.id.as_str().to_string();
        let p1 = nb.page_ids[0];
        let p2 = nb.page_ids[1];
        let dir = sessions_dir(&nb_id);
        fs::create_dir_all(&dir).unwrap();

        let make_s = |seed: u32, x0: f32| {
            let mut s = stroke_new(TOOL_BALLPOINT, &ToolParams::default(), seed);
            stroke_append(&mut s, &PenSample { x: x0, y: 100.0, pressure: 0.5, t_ms: 0, ..Default::default() }, 300.0);
            stroke_append(&mut s, &PenSample { x: x0 + 20.0, y: 110.0, pressure: 0.5, t_ms: 20, ..Default::default() }, 300.0);
            s
        };
        let s1 = make_s(1, 100.0);
        let s2 = make_s(2, 200.0);

        let mut log_bytes = Vec::new();
        log_bytes.extend_from_slice(LOG_MAGIC);
        rec_encode(&Rec::Anchor { t: 0, boot_ms: 10_000, real_ms: base_real }, 1860, 2480, &mut log_bytes);
        rec_encode(&Rec::View { t: 0, page: p1 }, 1860, 2480, &mut log_bytes);
        rec_encode(&Rec::Add { t: 10_000, page: p1, key: stroke_key(&s1), stroke: s1 }, 1860, 2480, &mut log_bytes);
        rec_encode(&Rec::View { t: 20_000, page: p2 }, 1860, 2480, &mut log_bytes);
        rec_encode(&Rec::Add { t: 45_000, page: p2, key: stroke_key(&s2), stroke: s2 }, 1860, 2480, &mut log_bytes);
        fs::write(dir.join("s-crashed.log"), &log_bytes).unwrap();

        let ini_path = dir.join("s-crashed.ini");
        let crashed_ini = SessionIni {
            version: 1,
            notebook: nb_id.clone(),
            start_boot_ms: 10_000,
            start_real_ms: base_real,
            stop_boot_ms: None,
            stop_real_ms: None,
            boot_id: "b-rec".to_string(),
            pages: vec![p1],
            audio: None,
            audio_ms: 0,
            offset_ms: 0,
            nudge_ms: 0,
            approx: false,
        };
        session_ini_write(&ini_path, &crashed_ini).unwrap();

        // Also start a currently-active session on the same notebook: it must NOT be recovered.
        test_clock_set(100_000, base_real + 90_000, "b-rec");
        let empty_page = page_new(1860, 2480, PAPER_BLANK);
        let active_info = session_start(&nb_id, p1, &empty_page).expect("start active");

        let up = UploadClock {
            phone_now_ms: base_real + 120_000,
            kindle_boot_ms: 130_000,
            kindle_real_ms: base_real + 120_000,
            boot_id: "b-rec".to_string(),
        };
        let offers = attach_offer(&fixture("speech60.m4a"), "clip.m4a", &up, base_real + 60_000, 0, 0).unwrap();
        assert_eq!(offers.len(), 1, "only crashed session should be recovered, not active one");
        assert_eq!(offers[0].sid, "s-crashed");
        assert_eq!(offers[0].stop_real_ms, base_real + 45_000);

        let updated = session_ini_read(&ini_path).expect("recovered ini");
        assert_eq!(updated.stop_boot_ms, Some(55_000));
        assert_eq!(updated.stop_real_ms, Some(base_real + 45_000));
        assert_eq!(updated.pages, vec![p1, p2]);

        let active_ini = session_ini_read(&dir.join(format!("{}.ini", active_info.sid))).unwrap();
        assert!(active_ini.stop_boot_ms.is_none(), "active session must stay unstopped");

        session_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();
}

#[test]
fn upload_audio_refuses_409_before_body_when_no_session() {
    std::thread::spawn(move || {
        let root = temp_root("m5_409_early");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let base_real: i64 = 1_766_671_320_000;
        test_clock_set(130_000, base_real + 120_000, "b-m5");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        // Send headers ONLY with a large Content-Length and zero body bytes.
        let req = format!(
            "POST /upload-audio HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Origin: http://127.0.0.1:{port}\r\n\
             Sec-Fetch-Site: same-origin\r\n\
             X-Grimoire-Token: {tok}\r\n\
             X-Grimoire-Name: clip.m4a\r\n\
             X-Grimoire-Phone-Now: {}\r\n\
             X-Grimoire-Last-Modified: {}\r\n\
             Content-Length: 100000\r\n\r\n",
            base_real + 120_000,
            base_real + 61_000
        );
        let mut s = connect(port);
        assert!(send_all(&mut s, req.as_bytes()));

        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            httpd_poll();
            match s.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    out.extend_from_slice(&buf[..n]);
                    if out.windows(4).any(|w| w == b"\r\n\r\n") && out.windows(10).any(|w| w == b"no session") {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2));
                }
                Err(_) => break,
            }
        }
        let resp = String::from_utf8_lossy(&out);
        assert!(
            resp.starts_with("HTTP/1.0 409") && resp.contains("no session"),
            "expected immediate 409 before body, got {resp:?}"
        );
        assert!(!Path::new(&audio_part_path()).exists(), "409 before body must not create part file");
        assert_eq!(httpd_upload_state(), UploadState::None);

        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();
}

#[test]
fn audio_probe_waits_for_bg_job_instead_of_blocking_main_loop() {
    std::thread::spawn(move || {
        let root = temp_root("i2_bg_probe");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let base_real: i64 = 1_766_671_320_000;
        let (_nb, _ini) = make_session("BgProbeNB", "s-bgp", 10_000, base_real, 60_000, "b-bgp", None);
        test_clock_set(130_000, base_real + 120_000, "b-bgp");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let body = fs::read(fixture("speech60.m4a")).unwrap();
        let s = post_audio_request(port, &tok, "clip.m4a", base_real + 120_000, base_real + 61_000, &body);
        // Pump httpd_poll ONLY (without draining bg_poll_job).
        for _ in 0..50 {
            httpd_poll();
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            httpd_upload_state(),
            UploadState::Receiving,
            "upload must stay Receiving while background probe runs (not probe synchronously on UI loop)"
        );
        assert!(httpd_upload_question().is_none(), "question must not appear before bg probe finishes");

        // Now pump the bg job poll like app.rs::poll_jobs does -> transitions to Asking.
        assert!(poll_until(|| httpd_upload_state() == UploadState::Asking), "bg probe should finish and ask");
        let (serial, _, _, _) = httpd_upload_question().expect("upload question after bg probe");
        let (_, _, _, offer, _) = httpd_upload_audio_question().expect("audio offer after bg probe");
        assert_eq!(offer.nb_title, "BgProbeNB");
        assert_eq!(httpd_upload_answer(serial, false), None);
        let _ = read_until_eof(s);

        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();

    // Malformed m4a (valid ftyp magic so it reaches bg probe) -> child fails -> 415 + no part/probe files.
    std::thread::spawn(move || {
        let root = temp_root("i2_bg_probe_malformed");
        assert_eq!(store_init(root.to_str().unwrap()), 0);
        let base_real: i64 = 1_766_671_320_000;
        let (_nb, _ini) = make_session("BadM4aNB", "s-bad", 10_000, base_real, 60_000, "b-bad", None);
        test_clock_set(130_000, base_real + 120_000, "b-bad");
        let port = free_port();
        assert_eq!(httpd_acquire(HTTPD_SHARE, port, 300.0, true), 0);
        let (tok, _) = fetch_token(port);

        let mut malformed = vec![0x00, 0x00, 0x00, 0x18, b'f', b't', b'y', b'p', b'M', b'4', b'A', b' '];
        malformed.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF, 0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF]);
        let s = post_audio_request(port, &tok, "corrupt.m4a", base_real + 120_000, base_real + 61_000, &malformed);
        let (head, body) = read_until_eof(s);
        assert!(status_line(&head).starts_with("HTTP/1.0 415"), "expected 415 for corrupt m4a, got {head:?} {body:?}");
        assert!(body.contains("Not a supported recording"), "expected clear 415 message, got {body:?}");
        assert!(!Path::new(&audio_part_path()).exists(), "corrupt m4a must remove share-audio.part");
        let cache_dir = root.join(".cache");
        if let Ok(rd) = fs::read_dir(&cache_dir) {
            for ent in rd.flatten() {
                let name = ent.file_name().to_string_lossy().into_owned();
                assert!(!name.starts_with("share-audio-probe-"), "leaked probe sidecar {name}");
            }
        }
        assert_eq!(httpd_upload_state(), UploadState::None);

        httpd_stop();
        test_clock_clear();
    })
    .join()
    .unwrap();
}
