// test_audio.rs: audio.rs's decoding: an mp3 file to 44.1 kHz stereo PCM, the caps, and the path rules
// that keep a played file under the media folder. The fixtures are tests/fixtures/audio/*.mp3.
mod testlib;
use grimoire::audio::*;
use std::path::{Path, PathBuf};
use testlib::*;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures/audio").join(name)
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(tl_tmp()).join(format!("audio-{}-{}", std::process::id(), name));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn assert_half_second(pcm: &Pcm) {
    let want = (RATE as f64 * 0.5) as usize;
    let got = pcm.frames();
    assert!(got * 10 >= want * 9 && got * 10 <= want * 11, "frames {got}, want about {want}");
    assert_eq!(pcm.0.len(), got * CHANNELS);
}

#[test]
fn decodes_mono_22050() {
    let pcm = decode_file(&fixture("mono22050.mp3")).unwrap();
    assert_half_second(&pcm);
    assert!(pcm.0.chunks(CHANNELS).all(|f| f[0] == f[1]), "mono must fill both channels alike");
    assert!(pcm.0.iter().any(|&s| s.unsigned_abs() > 1000), "a 440 Hz tone is not silence");
}

#[test]
fn decodes_stereo_44100() {
    assert_half_second(&decode_file(&fixture("stereo44100.mp3")).unwrap());
}

#[test]
fn decodes_mono_48000() {
    let pcm = decode_file(&fixture("mono48000.mp3")).unwrap();
    assert_half_second(&pcm);
    assert!(pcm.0.chunks(CHANNELS).all(|f| f[0] == f[1]));
}

#[test]
fn corrupt_is_decode() {
    assert_eq!(decode_file(&fixture("corrupt.mp3")).unwrap_err(), AudioFail::Decode);
}

#[test]
fn not_mp3_is_decode() {
    assert_eq!(decode_file(&fixture("notmp3.mp3")).unwrap_err(), AudioFail::Decode);
}

#[test]
fn missing_file_is_missing() {
    assert_eq!(decode_file(&fixture("no-such-file.mp3")).unwrap_err(), AudioFail::Missing);
}

#[test]
fn oversize_is_too_big() {
    let dir = scratch("big");
    let p = dir.join("big.mp3");
    let f = std::fs::File::create(&p).unwrap();
    f.set_len(MAX_FILE_BYTES + 1024 * 1024).unwrap();
    drop(f);
    assert_eq!(decode_file(&p).unwrap_err(), AudioFail::TooBig);
}

#[test]
fn safe_path_refuses_escapes() {
    let root = scratch("root");
    let outside = scratch("outside");
    std::fs::write(outside.join("secret.mp3"), b"x").unwrap();
    std::fs::copy(fixture("mono22050.mp3"), root.join("word.mp3")).unwrap();
    std::os::unix::fs::symlink(outside.join("secret.mp3"), root.join("link.mp3")).unwrap();

    for bad in ["../x.mp3", "/etc/passwd", "a/b.mp3", "a\\b.mp3", "", "..", "."] {
        assert_eq!(safe_path(&root, bad), Err(AudioFail::Refused), "{bad:?}");
    }
    assert_eq!(safe_path(&root, "link.mp3"), Err(AudioFail::Refused));
    assert_eq!(safe_path(&root, "absent.mp3"), Err(AudioFail::Missing));
    let ok = safe_path(&root, "word.mp3").unwrap();
    assert!(ok.ends_with("word.mp3") && ok.is_file());
}

#[test]
fn resampling_keeps_the_pitch() {
    // 440 Hz for half a second crosses zero about 440 times, at any source rate.
    for name in ["mono22050.mp3", "mono48000.mp3", "stereo44100.mp3"] {
        let pcm = decode_file(&fixture(name)).unwrap();
        let left: Vec<i16> = pcm.0.chunks(CHANNELS).map(|f| f[0]).collect();
        let crossings = left.windows(2).filter(|w| (w[0] < 0) != (w[1] < 0)).count();
        assert!((396..=484).contains(&crossings), "{name}: {crossings} zero crossings");
    }
}

#[test]
fn too_long_is_too_big() {
    // The half-second clip is over a cap of 0 s, while a cap of 1 s lets it through: a longer clip is refused the
    // same way (the length the stream gives, or failing that the samples as they decode).
    let bytes = std::fs::read(fixture("stereo44100.mp3")).unwrap();
    assert_eq!(decode_bytes(&bytes, 0).unwrap_err(), AudioFail::TooBig);
    assert!(decode_bytes(&bytes, 1).is_ok());
    let mono = std::fs::read(fixture("mono22050.mp3")).unwrap();
    assert_eq!(decode_bytes(&mono, 0).unwrap_err(), AudioFail::TooBig);
}

#[test]
fn the_reservation_follows_the_header_and_cannot_overflow() {
    // A file at the cap claims about 26 million frames: the reservation is those frames resampled, both channels,
    // plus the tail (and decode_bytes only asks for it with try_reserve_exact: a refusal is not an abort).
    assert_eq!(reserve_samples(44_100, 44_100), (44_100 + 2048) * 2);
    assert_eq!(reserve_samples(22_050, 22_050), (44_100 + 2048) * 2);
    assert_eq!(reserve_samples(600 * 44_100, 44_100), (600 * 44_100 + 2048) * 2);
    assert_eq!(reserve_samples(600 * 8_000, 8_000), (600 * 44_100 + 2048) * 2);
    // A nonsense header saturates instead of overflowing, and a zero rate is not a division by zero.
    assert!(reserve_samples(u64::MAX, 8_000) >= (u64::MAX / 8_000) as usize);
    assert_eq!(reserve_samples(u64::MAX, 1), usize::MAX);
    let _ = reserve_samples(1, 0);
    // The reservation the allocator cannot give is a refusal the decoder survives (the Vec just grows).
    let mut v: Vec<i16> = Vec::new();
    assert!(v.try_reserve_exact(reserve_samples(u64::MAX, 1)).is_err());
}

// ---- the engine: one continuous stream, driven by a fake clock and a fake sink ----

use std::io;
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Shared {
    data: Vec<u8>,
    opens: usize,
    closes: usize,
    fail_after: Option<usize>,
    refuse_open: bool,
}

struct FakeSink(Arc<Mutex<Shared>>);

impl PcmSink for FakeSink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.fail_after.is_some_and(|n| s.data.len() + bytes.len() > n) {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        s.data.extend_from_slice(bytes);
        Ok(())
    }
    fn close(&mut self) {
        self.0.lock().unwrap().closes += 1;
    }
}

fn engine() -> (Engine, Arc<Mutex<Shared>>) {
    let shared = Arc::new(Mutex::new(Shared::default()));
    let s2 = shared.clone();
    let e = Engine::new(Box::new(move || {
        let mut s = s2.lock().unwrap();
        if s.refuse_open {
            return Err(io::Error::from(io::ErrorKind::NotFound));
        }
        s.opens += 1;
        Ok(Box::new(FakeSink(s2.clone())) as Box<dyn PcmSink>)
    }));
    (e, shared)
}

const CHUNK_BYTES: usize = CHUNK_FRAMES * CHANNELS * 2;

fn chunks_for_ms(ms: u64) -> usize {
    (ms * RATE as u64 / 1000).div_ceil(CHUNK_FRAMES as u64) as usize
}

/// The written stream as left samples (both channels carry the same value in these tests).
fn stream(sh: &Arc<Mutex<Shared>>) -> Vec<i16> {
    let s = sh.lock().unwrap();
    s.data.chunks_exact(4).map(|f| {
        let (l, r) = (i16::from_le_bytes([f[0], f[1]]), i16::from_le_bytes([f[2], f[3]]));
        assert_eq!(l, r, "the test clips are the same in both channels");
        l
    }).collect()
}

fn tone(value: i16, ms: u64) -> Pcm {
    Pcm(vec![value; (ms * RATE as u64 / 1000) as usize * CHANNELS])
}

/// Pumps the engine every 100 ms from `from` (exclusive) to `to`: a thread that keeps up, as the real one does
/// (a pump later than the 300 ms lead is a stall, which has its own tests), and all the events on the way.
fn run(e: &mut Engine, from: u64, to: u64) -> Vec<AudioEvent> {
    let mut events = Vec::new();
    let mut t = from;
    while t + 100 < to {
        t += 100;
        events.extend(e.pump(t));
    }
    events.extend(e.pump(to));
    events
}

#[test]
fn arm_writes_warmup_silence() {
    let (mut e, sh) = engine();
    e.arm(0);
    assert!(e.is_open());
    assert!(e.pump(0).is_empty());
    assert_eq!(sh.lock().unwrap().data.len(), chunks_for_ms(LEAD_MS) * CHUNK_BYTES);
    assert_eq!(chunks_for_ms(LEAD_MS), 8);
    run(&mut e, 0, 1000);
    assert_eq!(sh.lock().unwrap().data.len(), chunks_for_ms(1000 + LEAD_MS) * CHUNK_BYTES);
    assert!(sh.lock().unwrap().data.iter().all(|&b| b == 0));
}

#[test]
fn clip_follows_warmup() {
    let (mut e, sh) = engine();
    e.play(vec![tone(1000, 500)], 7, 0);
    assert_eq!(e.playing(), Some(7));
    let mut events = e.pump(0);
    events.extend(run(&mut e, 0, 5000));
    assert_eq!(events, vec![AudioEvent::Started(7), AudioEvent::Finished(7)]);
    assert_eq!(e.playing(), None);
    let s = stream(&sh);
    let warm = (WARMUP_MS * RATE as u64 / 1000) as usize;
    let len = (500 * RATE as u64 / 1000) as usize;
    assert!(s[..warm].iter().all(|&v| v == 0), "warm-up silence first");
    assert!(s[warm..warm + len].iter().all(|&v| v == 1000), "then the clip, whole");
    assert!(s[warm + len..].iter().all(|&v| v == 0), "then silence again");
}

#[test]
fn finished_comes_when_the_last_frame_is_written() {
    let (mut e, _sh) = engine();
    e.play(vec![tone(1000, 500)], 7, 0);
    // The clip ends at 3500 ms of stream; the stream is written up to now + LEAD_MS.
    let mut events = e.pump(0);
    events.extend(run(&mut e, 0, 3100));
    assert_eq!(events, vec![AudioEvent::Started(7)]);
    assert_eq!(e.playing(), Some(7));
    assert_eq!(run(&mut e, 3100, 3300), vec![AudioEvent::Finished(7)]);
}

#[test]
fn several_clips_play_in_order_with_one_start_and_one_finish() {
    let (mut e, sh) = engine();
    e.play(vec![tone(1000, 100), tone(2000, 100)], 3, 0);
    let mut events = e.pump(0);
    events.extend(run(&mut e, 0, 4000));
    assert_eq!(events, vec![AudioEvent::Started(3), AudioEvent::Finished(3)]);
    let s = stream(&sh);
    let first = s.iter().position(|&v| v == 1000).unwrap();
    let n = (100 * RATE as u64 / 1000) as usize;
    assert!(s[first..first + n].iter().all(|&v| v == 1000));
    assert!(s[first + n..first + 2 * n].iter().all(|&v| v == 2000), "the second clip follows at once");
}

#[test]
fn play_replaces_mid_clip() {
    let (mut e, sh) = engine();
    e.play(vec![tone(1000, 2000)], 7, 0);
    assert_eq!(e.pump(0), vec![AudioEvent::Started(7)]);
    assert!(run(&mut e, 0, 4000).is_empty());
    let before = sh.lock().unwrap().data.len();
    e.play(vec![tone(2000, 500)], 8, 4000);
    assert_eq!(e.playing(), Some(8));
    let events = e.pump(4040);
    assert_eq!(events, vec![AudioEvent::Finished(7), AudioEvent::Started(8)]);
    let events = run(&mut e, 4040, 5000);
    assert_eq!(events, vec![AudioEvent::Finished(8)]);
    let s = stream(&sh);
    let at = before / 4;
    assert!(s[..at].iter().filter(|&&v| v == 1000).count() < (2000 * RATE as u64 / 1000) as usize, "A was cut");
    assert!(s[at..].iter().all(|&v| v == 2000 || v == 0), "after the switch only B and silence");
    assert_eq!(s[at..].iter().filter(|&&v| v == 2000).count(), (500 * RATE as u64 / 1000) as usize);
    assert!(s.iter().all(|&v| v == 0 || v == 1000 || v == 2000), "nothing was summed");
}

#[test]
fn a_stall_is_not_written_back_as_a_burst() {
    let (mut e, sh) = engine();
    e.arm(0);
    e.pump(4000);
    let before = sh.lock().unwrap().data.len();
    e.pump(10_000); // the thread did not pump for 6 s
    let added = (sh.lock().unwrap().data.len() - before) / CHUNK_BYTES;
    assert!((chunks_for_ms(LEAD_MS) - 1..=chunks_for_ms(LEAD_MS) + 1).contains(&added), "{added} chunks written after a stall");
    // and the stream goes on in step with the clock from there
    let before = sh.lock().unwrap().data.len();
    e.pump(10_040);
    assert!(sh.lock().unwrap().data.len() - before <= 2 * CHUNK_BYTES);
}

#[test]
fn a_clip_playing_through_a_stall_resumes_where_it_was() {
    let (mut e, sh) = engine();
    e.play(vec![tone(1000, 2000)], 7, 0);
    run(&mut e, 0, 3500);
    e.pump(20_000); // a stall of 16 s in the middle of the clip
    let events = run(&mut e, 20_000, 23_000);
    assert!(events.contains(&AudioEvent::Finished(7)), "{events:?}");
    let s = stream(&sh);
    assert_eq!(s.iter().filter(|&&v| v == 1000).count(), (2000 * RATE as u64 / 1000) as usize, "no clip frame skipped");
    let first = s.iter().position(|&v| v == 1000).unwrap();
    let last = s.iter().rposition(|&v| v == 1000).unwrap();
    assert_eq!(last - first + 1, (2000 * RATE as u64 / 1000) as usize, "and the clip is in one piece");
}

#[test]
fn stop_gives_silence_next_chunk() {
    let (mut e, sh) = engine();
    e.play(vec![tone(1000, 2000)], 7, 0);
    run(&mut e, 0, 3500);
    let before = sh.lock().unwrap().data.len();
    e.stop();
    assert_eq!(e.playing(), None);
    let events = e.pump(3540);
    assert_eq!(events, vec![AudioEvent::Finished(7)]);
    let s = sh.lock().unwrap();
    assert!(s.data.len() > before);
    assert!(s.data[before..].iter().all(|&b| b == 0));
    assert!(e.is_open(), "stopping a sound does not close the stream");
}

#[test]
fn idle_closes_after_60s() {
    let (mut e, sh) = engine();
    e.play(vec![tone(1000, 500)], 1, 0);
    e.pump(0);
    assert!(run(&mut e, 0, 3100).is_empty());
    // The clip ends at 3500 ms of stream; it is written by the pump at 3200 ms (the stream runs 300 ms ahead).
    assert_eq!(e.pump(3200), vec![AudioEvent::Finished(1)]);
    let t = 3200;
    assert!(run(&mut e, t, t + 59_999).is_empty());
    assert!(e.is_open());
    assert_eq!(e.pump(t + 60_000), vec![AudioEvent::Closed]);
    assert!(!e.is_open());
    assert_eq!(sh.lock().unwrap().closes, 1);
    assert!(e.pump(t + 61_000).is_empty());
    let len = sh.lock().unwrap().data.len();
    e.play(vec![tone(1000, 100)], 2, 70_000);
    e.pump(70_000);
    assert_eq!(sh.lock().unwrap().opens, 2);
    run(&mut e, 70_000, 75_000);
    let s = stream(&sh);
    let new = &s[len / 4..];
    let warm = (WARMUP_MS * RATE as u64 / 1000) as usize;
    assert!(new[..warm].iter().all(|&v| v == 0), "a reopened stream warms up again");
    assert!(new[warm..].iter().any(|&v| v == 1000));
}

#[test]
fn an_armed_stream_with_no_sound_closes_too() {
    let (mut e, _sh) = engine();
    e.arm(0);
    e.pump(0);
    assert!(run(&mut e, 0, 59_999).is_empty());
    assert_eq!(e.pump(60_000), vec![AudioEvent::Closed]);
}

#[test]
fn sink_death_reports_output_once() {
    let (mut e, sh) = engine();
    sh.lock().unwrap().fail_after = Some(3 * CHUNK_BYTES);
    e.play(vec![tone(1000, 500)], 9, 0);
    let events = e.pump(0);
    assert_eq!(events, vec![AudioEvent::Started(9), AudioEvent::Failed(9, AudioFail::Output)]);
    assert!(!e.is_open());
    assert_eq!(e.playing(), None);
    for t in [40, 100, 5000, 100_000] {
        assert!(e.pump(t).is_empty(), "nothing more at {t}");
    }
    e.arm(200_000);
    assert!(!e.is_open(), "arm does not reopen a dead stream");
    assert_eq!(sh.lock().unwrap().opens, 1, "no reopen by itself");
    sh.lock().unwrap().fail_after = None;
    e.play(vec![tone(1000, 100)], 10, 200_000);
    let mut events = e.pump(200_000);
    events.extend(run(&mut e, 200_000, 210_000));
    assert_eq!(events, vec![AudioEvent::Started(10), AudioEvent::Finished(10)]);
    assert_eq!(sh.lock().unwrap().opens, 2);
}

#[test]
fn a_player_that_cannot_open_is_an_output_failure() {
    let (mut e, sh) = engine();
    sh.lock().unwrap().refuse_open = true;
    e.play(vec![tone(1000, 100)], 4, 0);
    assert_eq!(e.pump(0), vec![AudioEvent::Failed(4, AudioFail::Output)]);
    assert!(!e.is_open());
    assert!(e.pump(100).is_empty());
}

#[test]
fn disarm_closes() {
    let (mut e, sh) = engine();
    e.arm(0);
    e.pump(0);
    e.disarm();
    assert!(!e.is_open());
    assert_eq!(sh.lock().unwrap().closes, 1);
    assert!(e.pump(100).is_empty());
    assert_eq!(sh.lock().unwrap().opens, 1);
}

#[test]
fn a_play_with_no_clips_only_silences() {
    let (mut e, sh) = engine();
    e.play(Vec::new(), 5, 0);
    assert_eq!(e.pump(0), vec![AudioEvent::Started(5), AudioEvent::Finished(5)]);
    assert_eq!(sh.lock().unwrap().opens, 0, "nothing to play opens nothing");
}

// ---- the process: the audio thread and its child (GRIMOIRE_AUDIO_SINK names a fake player) ----

// The tests below set environment variables and use the one global player: one at a time.
static PROCESS: Mutex<()> = Mutex::new(());

fn process_guard() -> std::sync::MutexGuard<'static, ()> {
    PROCESS.lock().unwrap_or_else(|e| e.into_inner())
}

fn fake_sink(dir: &Path) -> PathBuf {
    let out = dir.join("out.pcm");
    std::env::set_var("GRIMOIRE_AUDIO_SINK", fixture("fake-sink.sh"));
    std::env::set_var("GRIMOIRE_AUDIO_OUT", &out);
    std::env::remove_var("GRIMOIRE_AUDIO_DIE_AFTER");
    std::env::remove_var("GRIMOIRE_AUDIO_EXIT_DELAY");
    out
}

fn media_dir(dir: &Path) -> PathBuf {
    let m = dir.join("media");
    std::fs::create_dir_all(&m).unwrap();
    for f in ["mono22050.mp3", "stereo44100.mp3"] {
        std::fs::copy(fixture(f), m.join(f)).unwrap();
    }
    m
}

fn pid_of(out: &Path) -> i32 {
    let pidfile = PathBuf::from(format!("{}.pid", out.display()));
    for _ in 0..500 {
        if let Ok(s) = std::fs::read_to_string(&pidfile) {
            if let Ok(pid) = s.trim().parse() {
                return pid;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    panic!("the fake player never wrote its pid");
}

/// `kill -0`: whether the process is there (a zombie still is).
fn alive(pid: i32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

fn wait_gone(pid: i32, secs: u64) {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while alive(pid) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

fn wait_events(want: impl Fn(&[AudioEvent]) -> bool, secs: u64) -> Vec<AudioEvent> {
    let mut all = Vec::new();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while std::time::Instant::now() < end {
        all.extend(audio_events());
        if want(&all) {
            return all;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    panic!("no such events in time: {all:?}");
}

#[test]
fn fake_sink_receives_two_files_in_order() {
    let _g = process_guard();
    let dir = scratch("proc-two");
    let out = fake_sink(&dir);
    let media = media_dir(&dir);
    let a = decode_file(&media.join("mono22050.mp3")).unwrap();
    let b = decode_file(&media.join("stereo44100.mp3")).unwrap();
    let _ = audio_events();
    audio_play(&media, &["mono22050.mp3".into(), "stereo44100.mp3".into()], 5);
    wait_events(|e| e.contains(&AudioEvent::Finished(5)), 10);
    assert!(audio_shutdown(10_000));
    let bytes = std::fs::read(&out).unwrap();
    let samples: Vec<i16> = bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let warm = (WARMUP_MS * RATE as u64 / 1000) as usize * CHANNELS;
    assert!(samples.len() >= warm + a.0.len() + b.0.len());
    assert!(samples[..warm].iter().all(|&s| s == 0), "the warm-up is silence");
    assert_eq!(&samples[warm..warm + a.0.len()], &a.0[..], "file 1");
    assert_eq!(&samples[warm + a.0.len()..warm + a.0.len() + b.0.len()], &b.0[..], "then file 2");
}

#[test]
fn a_skipped_file_is_reported_and_the_rest_plays() {
    let _g = process_guard();
    let dir = scratch("proc-skip");
    let out = fake_sink(&dir);
    let media = media_dir(&dir);
    let _ = audio_events();
    audio_play(&media, &["absent.mp3".into(), "../x.mp3".into(), "mono22050.mp3".into()], 6);
    let ev = wait_events(|e| e.contains(&AudioEvent::Finished(6)), 10);
    assert!(audio_shutdown(10_000));
    assert!(ev.contains(&AudioEvent::Failed(6, AudioFail::Missing)));
    assert!(ev.contains(&AudioEvent::Failed(6, AudioFail::Refused)));
    assert!(ev.contains(&AudioEvent::Started(6)));
    assert!(!ev.iter().any(|e| matches!(e, AudioEvent::Failed(_, AudioFail::Output))));
    assert!(std::fs::metadata(&out).unwrap().len() > 0);
}

#[test]
fn disarm_closes_and_reaps() {
    let _g = process_guard();
    let dir = scratch("proc-disarm");
    let out = fake_sink(&dir);
    audio_arm();
    let pid = pid_of(&out);
    assert!(alive(pid));
    audio_disarm();
    wait_gone(pid, 5);
    assert!(!alive(pid), "the player is reaped, not a zombie");
    // The stream the player got was silence, and it ended with the input closed.
    assert!(std::fs::read(&out).unwrap().iter().all(|&b| b == 0));
}

#[test]
fn drop_closes_and_reaps() {
    let _g = process_guard();
    let dir = scratch("proc-drop");
    let out = fake_sink(&dir);
    let p = AudioPlayer::start().unwrap();
    p.arm();
    let pid = pid_of(&out);
    assert!(alive(pid));
    drop(p);
    assert!(!alive(pid));
}

#[test]
fn a_player_that_dies_is_one_output_failure() {
    let _g = process_guard();
    let dir = scratch("proc-die");
    let _out = fake_sink(&dir);
    std::env::set_var("GRIMOIRE_AUDIO_DIE_AFTER", "20000");
    let media = media_dir(&dir);
    let _ = audio_events();
    audio_play(&media, &["mono22050.mp3".into()], 9);
    let ev = wait_events(|e| e.iter().any(|x| matches!(x, AudioEvent::Failed(9, AudioFail::Output))), 10);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let more = audio_events();
    assert!(audio_shutdown(10_000));
    std::env::remove_var("GRIMOIRE_AUDIO_DIE_AFTER");
    let n = ev.iter().chain(more.iter()).filter(|e| matches!(e, AudioEvent::Failed(_, AudioFail::Output))).count();
    assert_eq!(n, 1, "{ev:?} {more:?}");
}

#[test]
fn headphones_come_from_the_environment_in_the_simulator() {
    let _g = process_guard();
    std::env::set_var("GRIMOIRE_AUDIO_HEADPHONES", "0");
    audio_headphones_query();
    for _ in 0..500 {
        if audio_headphones().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(audio_headphones(), Some(false));
    std::env::set_var("GRIMOIRE_AUDIO_HEADPHONES", "1");
    audio_headphones_query();
    for _ in 0..500 {
        if audio_headphones().is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(audio_headphones(), Some(true));
    std::env::remove_var("GRIMOIRE_AUDIO_HEADPHONES");
    assert!(audio_shutdown(10_000));
}

#[test]
fn available_only_with_a_player() {
    let _g = process_guard();
    std::env::remove_var("GRIMOIRE_AUDIO_SINK");
    assert!(!audio_available(), "the simulator has no player of its own");
    std::env::set_var("GRIMOIRE_AUDIO_SINK", fixture("fake-sink.sh"));
    assert!(audio_available());
    std::env::remove_var("GRIMOIRE_AUDIO_SINK");
}

#[test]
fn disarm_returns_immediately() {
    let _g = process_guard();
    let dir = scratch("proc-slow");
    let out = fake_sink(&dir);
    std::env::set_var("GRIMOIRE_AUDIO_EXIT_DELAY", "2");
    audio_arm();
    let pid = pid_of(&out);
    let t = std::time::Instant::now();
    audio_disarm();
    let took = t.elapsed();
    assert!(took < std::time::Duration::from_millis(50), "disarm took {took:?}");
    assert!(alive(pid), "the slow player is still leaving");
    wait_gone(pid, 8);
    assert!(!alive(pid), "and then it is reaped, by the audio thread");
    assert!(audio_shutdown(10_000));
    std::env::remove_var("GRIMOIRE_AUDIO_EXIT_DELAY");
}

#[test]
fn a_new_arm_waits_for_the_old_player_to_be_reaped() {
    let _g = process_guard();
    let dir = scratch("proc-rearm");
    let out = fake_sink(&dir);
    std::env::set_var("GRIMOIRE_AUDIO_EXIT_DELAY", "1");
    audio_arm();
    let old = pid_of(&out);
    audio_disarm();
    let _ = std::fs::remove_file(format!("{}.pid", out.display()));
    audio_arm();
    let new = pid_of(&out);
    assert_ne!(old, new);
    assert!(!alive(old), "the second player started only after the first was reaped");
    assert!(audio_shutdown(10_000));
    std::env::remove_var("GRIMOIRE_AUDIO_EXIT_DELAY");
}

#[test]
fn shutdown_is_bounded() {
    let _g = process_guard();
    let dir = scratch("proc-bound");
    let out = fake_sink(&dir);
    std::env::set_var("GRIMOIRE_AUDIO_EXIT_DELAY", "1");
    audio_arm();
    let pid = pid_of(&out);
    let t = std::time::Instant::now();
    assert!(!audio_shutdown(100), "a player that takes a second is not reaped within 100 ms");
    assert!(t.elapsed() < std::time::Duration::from_millis(500));
    wait_gone(pid, 8);
    assert!(!alive(pid), "it is reaped anyway, by the thread that was left");
    std::env::remove_var("GRIMOIRE_AUDIO_EXIT_DELAY");
}
