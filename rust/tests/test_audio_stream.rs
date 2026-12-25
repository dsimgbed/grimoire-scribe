// test_audio_stream.rs: streaming m4a/mp3 probing, seeking, stereo 44.1 kHz decoding, and size cap.

use std::path::{Path, PathBuf};

use grimoire::audio::{AudioFail, CHANNELS, RATE};
use grimoire::audio_stream::{probe, StreamSource, MAX_STREAM_BYTES};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/audio").join(name)
}

fn anki_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/audio").join(name)
}

#[test]
fn probe_m4a_is_60s() {
    let ms = probe(&fixture("speech60.m4a")).expect("probe speech60.m4a");
    assert!((59_950..=60_050).contains(&ms), "m4a duration {ms} ms, expected 60000 ± 50 ms");
}

#[test]
fn probe_mp3_is_60s() {
    let ms = probe(&fixture("speech60.mp3")).expect("probe speech60.mp3");
    assert!((59_950..=60_050).contains(&ms), "mp3 duration {ms} ms, expected 60000 ± 50 ms");
}

#[test]
fn probe_cbr_mp3_without_xing_is_60s() {
    let ms = probe(&fixture("cbr_noxing60.mp3")).expect("probe cbr_noxing60.mp3");
    assert!((59_900..=60_100).contains(&ms), "cbr no-xing mp3 duration {ms} ms, expected 60000 ± 100 ms");
}

#[test]
fn probe_mp3_without_header_duration_scans_packets() {
    let mut data = std::fs::read(fixture("speech60.mp3")).expect("read speech60.mp3");
    let pos = data.windows(4).position(|w| w == b"Info" || w == b"Xing").expect("Info/Xing tag");
    // Clear Xing/Info flags so container exposes no frame count or duration.
    data[pos + 4..pos + 8].copy_from_slice(&[0, 0, 0, 0]);
    let dir = std::env::temp_dir().join(format!("grimoire-probe-scan-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("no_duration_header.mp3");
    std::fs::write(&path, &data).expect("write temp mp3");
    let res = probe(&path);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
    let ms = res.expect("probe mp3 with no header duration should scan packets");
    assert!((59_900..=60_100).contains(&ms), "packet-scanned mp3 duration {ms} ms, expected 60000 ± 100 ms");
}

#[test]
fn broken_m4a_is_decode_error() {
    assert_eq!(probe(&fixture("broken.m4a")), Err(AudioFail::Decode));
    assert!(matches!(StreamSource::open(&fixture("broken.m4a"), 0), Err(AudioFail::Decode)));
}

#[test]
fn open_at_30s_starts_there() {
    let mut src = StreamSource::open(&fixture("speech60.m4a"), 30_000).expect("open m4a at 30s");
    let mut buf = [0i16; 4096 * CHANNELS];
    let mut total_samples: usize = 0;
    loop {
        let n = src.fill(&mut buf);
        if n == 0 {
            break;
        }
        assert_eq!(n % CHANNELS, 0, "fill must return whole stereo frames");
        total_samples += n;
    }
    let frames = (total_samples / CHANNELS) as u64;
    let ms = frames * 1000 / u64::from(RATE);
    assert!((29_950..=30_050).contains(&ms), "remaining m4a after 30s seek: {ms} ms ({frames} frames)");
}

#[test]
fn open_mp3_at_30s_starts_there() {
    let mut src = StreamSource::open(&fixture("speech60.mp3"), 30_000).expect("open mp3 at 30s");
    let mut buf = [0i16; 4096 * CHANNELS];
    let mut total_samples: usize = 0;
    loop {
        let n = src.fill(&mut buf);
        if n == 0 {
            break;
        }
        assert_eq!(n % CHANNELS, 0, "fill must return whole stereo frames");
        total_samples += n;
    }
    let frames = (total_samples / CHANNELS) as u64;
    let ms = frames * 1000 / u64::from(RATE);
    assert!((29_950..=30_050).contains(&ms), "remaining mp3 after 30s seek: {ms} ms ({frames} frames)");
}

#[test]
fn fill_gives_stereo_44100() {
    let mut src = StreamSource::open(&fixture("speech60.m4a"), 0).expect("open m4a");
    let skip_frames = RATE as usize / 10; // skip 100 ms AAC priming lead-in
    let measure_frames = RATE as usize; // 1.0 s steady-state stereo 44.1 kHz
    let want_samples = (skip_frames + measure_frames) * CHANNELS;
    let mut collected = Vec::with_capacity(want_samples);
    let mut buf = [0i16; 1764 * CHANNELS];
    while collected.len() < want_samples {
        let n = src.fill(&mut buf);
        assert!(n > 0, "unexpected EOF before 1.1 s");
        assert_eq!(n % CHANNELS, 0);
        let take = n.min(want_samples - collected.len());
        collected.extend_from_slice(&buf[..take]);
    }
    assert!(
        collected.chunks_exact(CHANNELS).all(|f| f[0] == f[1]),
        "mono source must be doubled to identical L/R channels"
    );
    let peak = collected.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
    assert!(peak > 1000, "decoded audio should not be silent (peak={peak})");
    // 440 Hz sine wave over 1.0 s at 44.1 kHz crosses zero ~880 times.
    let left: Vec<i16> = collected.chunks_exact(CHANNELS).skip(skip_frames).map(|f| f[0]).collect();
    let crossings = left.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
    assert!((792..=968).contains(&crossings), "expected ~880 zero crossings for 440 Hz over 1 s, got {crossings}");
}

#[test]
fn fill_resamples_non_44100() {
    for name in ["mono22050.mp3", "mono48000.mp3"] {
        let mut src = StreamSource::open(&anki_fixture(name), 0).expect(name);
        let mut all = Vec::new();
        let mut buf = [0i16; 1764 * CHANNELS];
        loop {
            let n = src.fill(&mut buf);
            if n == 0 {
                break;
            }
            assert_eq!(n % CHANNELS, 0);
            all.extend_from_slice(&buf[..n]);
        }
        let frames = all.len() / CHANNELS;
        let want = (RATE as usize) / 2; // 0.5 s
        assert!(
            frames * 10 >= want * 9 && frames * 10 <= want * 11,
            "{name}: got {frames} frames, want ~{want}"
        );
        assert!(all.chunks_exact(CHANNELS).all(|f| f[0] == f[1]), "{name}: mono must fill L==R");
        let left: Vec<i16> = all.chunks_exact(CHANNELS).map(|f| f[0]).collect();
        let crossings = left.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
        assert!((396..=484).contains(&crossings), "{name}: {crossings} zero crossings");
    }
}

#[test]
fn oversize_is_toobig() {
    let dir = std::env::temp_dir().join(format!("grimoire-audio-stream-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("oversize.m4a");
    let file = std::fs::File::create(&path).expect("create sparse temp file");
    let size = MAX_STREAM_BYTES + 1024 * 1024; // 129 MiB
    file.set_len(size).expect("set_len 129 MiB sparse");
    drop(file);

    let probe_res = probe(&path);
    let open_res = StreamSource::open(&path, 0);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);

    assert_eq!(probe_res, Err(AudioFail::TooBig));
    assert!(matches!(open_res, Err(AudioFail::TooBig)));
}

#[test]
fn missing_file_is_missing() {
    let p = fixture("does_not_exist.m4a");
    assert_eq!(probe(&p), Err(AudioFail::Missing));
    assert!(matches!(StreamSource::open(&p, 0), Err(AudioFail::Missing)));
}

#[test]
fn open_past_end_returns_zero_frames() {
    let mut src = StreamSource::open(&fixture("speech60.m4a"), 120_000).expect("open past end");
    let mut buf = [0i16; 1764 * CHANNELS];
    assert_eq!(src.fill(&mut buf), 0);
}

fn patch_mp4_zero_duration(bytes: &mut [u8]) {
    fn walk(buf: &mut [u8], mut off: usize, end: usize) {
        while off + 8 <= end {
            let sz = u32::from_be_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
            let sz = if sz == 0 { end - off } else { sz };
            if sz < 8 || off + sz > end {
                break;
            }
            let typ = &buf[off + 4..off + 8];
            match typ {
                b"moov" | b"trak" | b"mdia" | b"minf" | b"stbl" => {
                    walk(buf, off + 8, off + sz);
                }
                b"mvhd" | b"mdhd" if sz >= 28 && buf[off + 8] == 0 => {
                    buf[off + 24..off + 28].fill(0);
                }
                b"tkhd" if sz >= 32 && buf[off + 8] == 0 => {
                    buf[off + 28..off + 32].fill(0);
                }
                b"stts" if sz >= 16 => {
                    let n = u32::from_be_bytes(buf[off + 12..off + 16].try_into().unwrap()) as usize;
                    for i in 0..n {
                        let delta_off = off + 16 + i * 8 + 4;
                        if delta_off + 4 <= off + sz {
                            buf[delta_off..delta_off + 4].fill(0);
                        }
                    }
                }
                _ => {}
            }
            off += sz;
        }
    }
    let len = bytes.len();
    walk(bytes, 0, len);
}

#[test]
fn zero_duration_packets_is_decode() {
    let mut data = std::fs::read(fixture("speech60.m4a")).expect("read speech60.m4a");
    patch_mp4_zero_duration(&mut data);
    let dir = std::env::temp_dir().join(format!("grimoire-audio-zero-dur-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("zero_dur.m4a");
    std::fs::write(&path, &data).expect("write zero_dur.m4a");

    let res = probe(&path);

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);

    assert_eq!(res, Err(AudioFail::Decode));
}
