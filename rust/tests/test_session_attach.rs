// test_session_attach.rs: Task 6 — Send a recording from the Share page.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use grimoire::audio::AudioFail;
use grimoire::httpd::{
    httpd_acquire, httpd_poll, httpd_stop, httpd_upload_answer, httpd_upload_audio_cycle,
    httpd_upload_audio_question, httpd_upload_question, httpd_upload_state, UploadState,
    HTTPD_SHARE,
};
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
use grimoire::upload::audio_part_path;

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

fn send_all(s: &mut TcpStream, b: &[u8]) -> bool {
    let mut at = 0;
    let until = Instant::now() + Duration::from_secs(30);
    while at < b.len() {
        match s.write(&b[at..]) {
            Ok(n) => at += n,
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                httpd_poll();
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
        httpd_poll();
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
        httpd_poll();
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
        httpd_poll();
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
