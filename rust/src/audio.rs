// audio.rs: sound for Grimoire (fork). Anki review plays a card's sounds through it, and notebooks can later.
// This half decodes an mp3 file to the one format the player takes: 44.1 kHz, signed 16-bit, two channels,
// interleaved (a mono file fills both channels, any other rate is resampled by linear interpolation, which is
// plenty for speech). The decoder is nanomp3, a safe pure-Rust port of minimp3 (Cargo.toml says why). Nothing
// here is called from the UI thread: decoding a clip takes the thread that plays it.
//
// Every limit is checked before it can cost memory: a file over MAX_FILE_BYTES is not read at all, and audio
// that runs over MAX_SECONDS stops the decode as soon as it does, so a small file of a very low bitrate cannot
// grow into a huge buffer.

use std::io::Read;
use std::path::{Path, PathBuf};

/// The player's sample rate, whatever the file's.
pub const RATE: u32 = 44_100;
/// The player's channel count: every sound is stereo (a mono one is doubled).
pub const CHANNELS: usize = 2;
/// A file bigger than this is refused unread.
pub const MAX_FILE_BYTES: u64 = 10 * 1024 * 1024;
/// Audio longer than this (of the file's own time) is refused.
pub const MAX_SECONDS: u32 = 600;

/// Why a sound did not play. Only `Output` is about the player; the others skip that one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioFail {
    /// The file is not there (a card's media that the media sync has not brought yet).
    Missing,
    /// The file is not an mp3, or is damaged, or changes format half way.
    Decode,
    /// The file is over MAX_FILE_BYTES, or its audio over MAX_SECONDS.
    TooBig,
    /// The name is not a plain file name under the allowed folder (a path out of it, a symlink out of it).
    Refused,
    /// The player (the Kindle's own sound path) is not there, died, or took no more data.
    Output,
}

/// Decoded sound: interleaved stereo samples at RATE.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcm(pub Vec<i16>);

impl Pcm {
    /// How many stereo frames (a left and a right sample each) there are.
    pub fn frames(&self) -> usize {
        self.0.len() / CHANNELS
    }
}

/// The file `name` of the folder `root`, if it is one that may be played: a plain name (no directory part, no
/// `..`, not absolute), and the file it names, with every symlink followed, lies inside `root`. `Refused` for a name
/// or a link that is not allowed, `Missing` when there is no such file. The path handed back is the resolved one, so
/// a link swapped in after this call changes nothing.
pub fn safe_path(root: &Path, name: &str) -> Result<PathBuf, AudioFail> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', '\0']) {
        return Err(AudioFail::Refused);
    }
    let root = root.canonicalize().map_err(|_| AudioFail::Missing)?;
    let path = root.join(name).canonicalize().map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AudioFail::Missing,
        _ => AudioFail::Refused,
    })?;
    if !path.starts_with(&root) {
        return Err(AudioFail::Refused);
    }
    if !path.is_file() {
        return Err(AudioFail::Missing);
    }
    Ok(path)
}

/// Linear resampling from `from` Hz to RATE, frame by frame, so the source never has to be held whole. Output
/// frame k lies at source position k * from / RATE; the arithmetic is in whole numbers, so nothing drifts.
struct Resampler {
    from: u64,
    /// The next output frame's number.
    k: u64,
    /// How many source frames have come in.
    seen: u64,
    prev: [i32; 2],
}

impl Resampler {
    fn new(from: u32) -> Self {
        Resampler { from: u64::from(from), k: 0, seen: 0, prev: [0; 2] }
    }

    /// Takes the next source frame, appends the output frames that lie up to it.
    fn push(&mut self, cur: [i16; 2], out: &mut Vec<i16>) {
        let cur = [i32::from(cur[0]), i32::from(cur[1])];
        let rate = u64::from(RATE);
        let i = self.seen;
        self.seen += 1;
        if i == 0 {
            self.prev = cur;
            self.k = 1; // output frame 0 is source frame 0
            out.extend([cur[0] as i16, cur[1] as i16]);
            return;
        }
        // Output frames at or before source position i, past the position of frame i - 1.
        while self.k * self.from <= i * rate {
            let t = (self.k * self.from - (i - 1) * rate) as i64; // 0 ..= RATE, the share of the way to `cur`
            for c in 0..2 {
                let a = i64::from(self.prev[c]);
                let b = i64::from(cur[c]);
                out.push((a + (b - a) * t / i64::from(RATE)) as i16);
            }
            self.k += 1;
        }
        self.prev = cur;
    }
}

/// Decodes the mp3 file `path` to RATE stereo. `Missing` when it is not there, `TooBig` over the file or time cap,
/// `Decode` for anything that is not decodable as mp3 (also for a file that is not a plain file). The caller checks
/// where the file lies (`safe_path`).
pub fn decode_file(path: &Path) -> Result<Pcm, AudioFail> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AudioFail::Missing,
        _ => AudioFail::Decode,
    })?;
    if !meta.is_file() {
        return Err(AudioFail::Decode); // a pipe or device would block the read
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(AudioFail::TooBig);
    }
    let mut data = Vec::with_capacity(meta.len() as usize);
    let file = std::fs::File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AudioFail::Missing,
        _ => AudioFail::Decode,
    })?;
    // One byte past the cap: a file that grew since the metadata was read is still caught.
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut data).map_err(|_| AudioFail::Decode)?;
    if data.len() as u64 > MAX_FILE_BYTES {
        return Err(AudioFail::TooBig);
    }
    decode_bytes(&data, MAX_SECONDS)
}

/// `decode_file`'s decoding, for the bytes of a whole mp3, with the time cap given (`decode_file` gives
/// MAX_SECONDS; it is a parameter so that the cap can be tried on a short clip).
pub fn decode_bytes(data: &[u8], max_seconds: u32) -> Result<Pcm, AudioFail> {
    let mut reader = nanomp3::SliceReader::<i16>::new(data);
    let channels = match reader.channels() {
        Some(nanomp3::Channels::Mono) => 1usize,
        Some(nanomp3::Channels::Stereo) => 2,
        None => return Err(AudioFail::Decode),
    };
    let hz = reader.sample_rate();
    if hz == 0 {
        return Err(AudioFail::Decode);
    }
    let max_frames = u64::from(max_seconds) * u64::from(hz);
    if reader.total_samples().is_some_and(|t| t > max_frames) {
        return Err(AudioFail::TooBig);
    }
    let direct = hz == RATE;
    let mut rs = Resampler::new(hz);
    let mut out: Vec<i16> = Vec::new();
    let mut frames_in: u64 = 0;
    let mut buf = vec![0i16; 4096 * channels];
    loop {
        let n = reader.read(&mut buf).map_err(|_| AudioFail::Decode)?;
        if n == 0 {
            break;
        }
        frames_in += (n / channels) as u64;
        if frames_in > max_frames {
            return Err(AudioFail::TooBig);
        }
        for f in buf[..n - n % channels].chunks_exact(channels) {
            let frame = if channels == 1 { [f[0], f[0]] } else { [f[0], f[1]] };
            if direct {
                out.extend(frame);
            } else {
                rs.push(frame, &mut out);
            }
        }
    }
    if out.is_empty() {
        return Err(AudioFail::Decode);
    }
    Ok(Pcm(out))
}
