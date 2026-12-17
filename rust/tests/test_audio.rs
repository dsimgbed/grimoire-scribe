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
