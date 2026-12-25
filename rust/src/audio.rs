// audio.rs: sound for Grimoire (fork). Anki review plays a card's sounds through it, and notebooks can later.
// This half decodes an mp3 file to the one format the player takes: 44.1 kHz, signed 16-bit, two channels,
// interleaved (a mono file fills both channels, any other rate is resampled by linear interpolation, which is
// plenty for speech). The decoder is nanomp3, a safe pure-Rust port of minimp3 (Cargo.toml says why). Nothing
// here is called from the UI thread: decoding a clip takes the thread that plays it.
//
// Every limit is checked before it can cost memory: a file over MAX_FILE_BYTES is not read at all, and audio
// that runs over MAX_SECONDS stops the decode as soon as it does, so a small file of a very low bitrate cannot
// grow into a huge buffer.
//
// The other half plays. The Kindle's Bluetooth sound goes through its own GStreamer `mixersink`, which takes a
// short stream badly (the earbuds' link wakes slowly and the start is lost, a killed player plays on to the end
// of its clip). So nothing is ever started or killed per sound: one player child runs for as long as audio is in
// use, and is fed 44.1 kHz stereo at real time, a little ahead of the clock, silence when nothing plays. A sound
// is the stream's samples switching from silence to the clip, and stopping one is switching back, at the next
// 40 ms chunk. `Engine` is that stream, with the clock and the output handed to it (so a test runs it faster than
// real time, without a child); the thread and the child around it come after.

use std::collections::VecDeque;
use std::io::Read;
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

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
pub(crate) struct Resampler {
    from: u64,
    /// The next output frame's number.
    k: u64,
    /// How many source frames have come in.
    seen: u64,
    prev: [i32; 2],
}

impl Resampler {
    pub(crate) fn new(from: u32) -> Self {
        Resampler { from: u64::from(from), k: 0, seen: 0, prev: [0; 2] }
    }

    /// Takes the next source frame, appends the output frames that lie up to it.
    pub(crate) fn push(&mut self, cur: [i16; 2], out: &mut Vec<i16>) {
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

/// The i16 samples (both channels) to reserve for a file that says it holds `total` frames at `hz`, once resampled
/// to RATE, with a little over for the resampler's tail. Saturating, so a nonsense header cannot overflow.
pub fn reserve_samples(total: u64, hz: u32) -> usize {
    let frames = (total.saturating_mul(u64::from(RATE)) / u64::from(hz.max(1))).saturating_add(2048);
    usize::try_from(frames).unwrap_or(usize::MAX).saturating_mul(CHANNELS)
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
    if let Some(total) = reader.total_samples() {
        // The length is known (and under the cap): one allocation of about the right size, not a Vec that
        // doubles its way there and briefly holds twice as much.
        // (the length is the file's own claim, a VBR header a damaged or crafted file can lie in: when that much
        // is not to be had it is not an abort, the Vec then grows as the frames really come)
        let _ = out.try_reserve_exact(reserve_samples(total, hz));
    }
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

// ---- the stream ----

/// How far ahead of the clock the stream is written: what the Kindle's mixer is given to play from.
pub const LEAD_MS: u64 = 300;
/// Silence before the first sound of a freshly opened stream: the time the earbuds' link takes to wake.
pub const WARMUP_MS: u64 = 3000;
/// A stream that has carried no sound for this long is closed (the next sound reopens it, with the warm-up).
pub const IDLE_CLOSE_MS: u64 = 60_000;
/// After the player's input is closed, how long it has to leave by itself before it is told to (SIGTERM).
pub const CLOSE_WAIT_MS: u64 = 2000;
/// Frames in one write: 40 ms. A sound starts and stops on these boundaries.
pub const CHUNK_FRAMES: usize = 1764;
/// How often `AudioEvent::Position` is reported while streaming, in milliseconds of audio played.
pub const POSITION_STEP_MS: u64 = 250;

/// How the engine tells the time: milliseconds from any fixed start.
pub trait AudioClock {
    fn now_ms(&self) -> u64;
}

/// The real clock: milliseconds since it was made.
pub struct RealClock(Instant);

impl RealClock {
    pub fn new() -> Self {
        RealClock(Instant::now())
    }
}

impl Default for RealClock {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioClock for RealClock {
    fn now_ms(&self) -> u64 {
        self.0.elapsed().as_millis() as u64
    }
}

/// Where the stream goes: the player's input. A `write` that fails means the player is gone.
pub trait PcmSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()>;
    /// Ends the stream and lets go of the player (waits for it to leave, in the real one).
    fn close(&mut self);
}

/// What the engine reports, in the order it happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEvent {
    /// `play` was taken: the sound with this tag is QUEUED, not yet heard (on a freshly opened stream it starts
    /// only after the warm-up, WARMUP_MS later). Show "playing" from this, not "audible".
    Started(u64),
    /// The sound's last frame was written, or it was replaced or stopped.
    Finished(u64),
    /// The sound could not be played (a skipped file: `Missing`, `Decode`, `TooBig`, `Refused`), or the player
    /// failed (`Output`: the stream is closed and is not reopened until the next `play`).
    Failed(u64, AudioFail),
    /// The stream was closed for being idle.
    Closed,
    /// Streaming playback position: `(tag, ms)` in the file's own time, sent every 250 ms of audio played.
    Position(u64, u64),
}

/// A pull-based stereo 44.1 kHz PCM source for streaming playback.
pub trait PcmSource: Send {
    /// Fills `out` with interleaved stereo samples at `RATE`; returns the number of `i16` samples written
    /// (always even; 0 means end of stream).
    fn fill(&mut self, out: &mut [i16]) -> usize;
}

struct ActiveStream {
    source: Box<dyn PcmSource>,
    from_ms: u64,
    played_frames: u64,
    next_pos_ms: u64,
    eof: bool,
    scratch: Vec<i16>,
}

type OpenSink = Box<dyn FnMut() -> std::io::Result<Box<dyn PcmSink>>>;

/// One continuous output stream, driven by calls to `pump` with the time. No threads, no clock of its own, no
/// child: `now` is whatever the caller says, and the stream goes to the `PcmSink` that `open` makes.
pub struct Engine {
    open: OpenSink,
    sink: Option<Box<dyn PcmSink>>,
    /// The time the stream was opened, and how many frames have been written to it since.
    t0: u64,
    written: u64,
    /// No sound starts before this frame of the stream (the warm-up).
    warm_until: u64,
    /// The sound playing: its clips, and where the front one has got to (a sample index).
    queue: VecDeque<Pcm>,
    at: usize,
    /// The streaming source playing, if any (mutually exclusive with `queue`).
    stream: Option<ActiveStream>,
    tag: Option<u64>,
    last_tag: u64,
    /// The player failed and nobody has asked for it again.
    dead: bool,
    /// When the stream last had something to do (opened, armed, a sound played or ended).
    idle_since: u64,
    last_now: u64,
    pending: Vec<AudioEvent>,
}

fn frames_of_ms(ms: u64) -> u64 {
    ms * u64::from(RATE) / 1000
}

impl Engine {
    pub fn new(open: OpenSink) -> Self {
        Engine {
            open,
            sink: None,
            t0: 0,
            written: 0,
            warm_until: 0,
            queue: VecDeque::new(),
            at: 0,
            stream: None,
            tag: None,
            last_tag: 0,
            dead: false,
            idle_since: 0,
            last_now: 0,
            pending: Vec::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.sink.is_some()
    }

    /// The tag of the sound that is playing (its frames are still being written), if any.
    pub fn playing(&self) -> Option<u64> {
        self.tag
    }

    /// Opens the stream so that the warm-up runs before the first sound is wanted. Does nothing while a failure
    /// stands (only `play` tries again).
    pub fn arm(&mut self, now: u64) {
        self.last_now = now;
        if self.dead {
            return;
        }
        if self.open_stream(now) {
            self.idle_since = now;
        }
    }

    /// Closes the stream. The next `arm` or `play` starts afresh, a standing failure forgotten.
    pub fn disarm(&mut self) {
        self.close_sink();
        self.queue.clear();
        self.stream = None;
        self.tag = None;
        self.dead = false;
    }

    /// Plays `clips` one after another as the sound `tag`, in place of whatever plays (that one is finished). An
    /// empty list is a play that has nothing to say: it only silences.
    pub fn play(&mut self, clips: Vec<Pcm>, tag: u64, now: u64) {
        self.last_now = now;
        self.drop_playing();
        self.last_tag = tag;
        let clips: VecDeque<Pcm> = clips.into_iter().filter(|c| c.frames() > 0).collect();
        if clips.is_empty() {
            self.pending.push(AudioEvent::Started(tag));
            self.pending.push(AudioEvent::Finished(tag));
            return;
        }
        self.dead = false;
        if !self.open_stream(now) {
            return;
        }
        self.queue = clips;
        self.at = 0;
        self.tag = Some(tag);
        self.pending.push(AudioEvent::Started(tag));
    }

    /// Plays a streaming source starting from `from_ms` as the sound `tag`, in place of whatever plays.
    pub fn play_stream(&mut self, source: Box<dyn PcmSource>, from_ms: u64, tag: u64, now: u64) {
        self.last_now = now;
        self.drop_playing();
        self.last_tag = tag;
        self.dead = false;
        if !self.open_stream(now) {
            return;
        }
        self.stream = Some(ActiveStream {
            source,
            from_ms,
            played_frames: 0,
            next_pos_ms: POSITION_STEP_MS,
            eof: false,
            scratch: vec![0i16; CHUNK_FRAMES * CHANNELS],
        });
        self.tag = Some(tag);
        self.pending.push(AudioEvent::Started(tag));
    }

    /// Silences the stream from the next chunk. The player is not touched.
    pub fn stop(&mut self) {
        self.drop_playing();
        self.idle_since = self.last_now;
    }

    /// A stream that could not be opened in place of what plays: what plays stops (its `Finished` first), as
    /// `play` and `play_stream` replace it, then `Failed` for the new tag. Both come out of the next `pump`.
    pub fn fail_stream(&mut self, tag: u64, why: AudioFail) {
        self.stop();
        self.pending.push(AudioEvent::Failed(tag, why));
    }

    /// Writes what brings the stream to `now + LEAD_MS`, and says what happened since the last call.
    pub fn pump(&mut self, now: u64) -> Vec<AudioEvent> {
        self.last_now = now;
        let mut events = std::mem::take(&mut self.pending);
        if self.sink.is_none() {
            return events;
        }
        if self.tag.is_none() && now.saturating_sub(self.idle_since) >= IDLE_CLOSE_MS {
            self.close_sink();
            events.push(AudioEvent::Closed);
            return events;
        }
        // Fallen behind real time (this thread was kept from pumping for longer than the lead: a decode, a slow
        // write, a busy system): the sink has run dry. Writing all that was missed at once would leave it holding
        // the stall's length instead of the lead, and every later stop or switch would be heard that late. So the
        // missed silence is dropped, by moving the stream's start forward (not `written`: the warm-up is counted
        // in written frames and still plays; and a clip that was playing goes on from where it was).
        let due = frames_of_ms(now.saturating_sub(self.t0));
        if self.written < due {
            self.t0 += (due - self.written) * 1000 / u64::from(RATE);
        }
        let target = frames_of_ms(now.saturating_sub(self.t0) + LEAD_MS);
        let mut chunk = vec![0u8; CHUNK_FRAMES * CHANNELS * 2];
        while self.written < target {
            self.fill(&mut chunk);
            let sent = match self.sink.as_mut() {
                Some(sink) => sink.write(&chunk),
                None => break,
            };
            if sent.is_err() {
                self.fail(&mut events);
                break;
            }
            self.written += CHUNK_FRAMES as u64;
            if let Some(active) = self.stream.as_mut() {
                let played_ms = active.played_frames * 1000 / u64::from(RATE);
                if played_ms >= active.next_pos_ms {
                    if let Some(tag) = self.tag {
                        events.push(AudioEvent::Position(tag, active.from_ms + played_ms));
                    }
                    while active.next_pos_ms <= played_ms {
                        active.next_pos_ms += POSITION_STEP_MS;
                    }
                }
                if active.eof {
                    self.stream = None;
                    events.extend(self.tag.take().map(AudioEvent::Finished));
                    self.idle_since = now;
                }
            } else if self.tag.is_some() && self.queue.is_empty() {
                events.extend(self.tag.take().map(AudioEvent::Finished));
                self.idle_since = now;
            }
        }
        events
    }

    /// The next chunk: silence, and the playing sound's samples where the warm-up is over.
    fn fill(&mut self, chunk: &mut [u8]) {
        chunk.fill(0);
        if self.tag.is_none() {
            return;
        }
        let first = self.warm_until.saturating_sub(self.written).min(CHUNK_FRAMES as u64) as usize;
        let mut at = first * CHANNELS * 2;
        if let Some(active) = self.stream.as_mut() {
            if first >= CHUNK_FRAMES {
                return;
            }
            let want = (CHUNK_FRAMES - first) * CHANNELS;
            let n = active.source.fill(&mut active.scratch[..want]);
            let n = n - (n % CHANNELS);
            for (i, s) in active.scratch[..n].iter().enumerate() {
                chunk[at + i * 2..at + i * 2 + 2].copy_from_slice(&s.to_le_bytes());
            }
            active.played_frames += (n / CHANNELS) as u64;
            if n < want {
                active.eof = true;
            }
            return;
        }
        while at < chunk.len() {
            let Some(clip) = self.queue.front() else { break };
            let room = (chunk.len() - at) / 2;
            let n = room.min(clip.0.len() - self.at);
            for (i, s) in clip.0[self.at..self.at + n].iter().enumerate() {
                chunk[at + i * 2..at + i * 2 + 2].copy_from_slice(&s.to_le_bytes());
            }
            at += n * 2;
            self.at += n;
            if self.at >= clip.0.len() {
                self.queue.pop_front();
                self.at = 0;
            }
        }
    }

    /// Ends the playing sound (if any) without a word to the sink: the stream carries silence from now on.
    fn drop_playing(&mut self) {
        self.queue.clear();
        self.at = 0;
        self.stream = None;
        if let Some(tag) = self.tag.take() {
            self.pending.push(AudioEvent::Finished(tag));
        }
    }

    fn open_stream(&mut self, now: u64) -> bool {
        if self.sink.is_some() {
            return true;
        }
        match (self.open)() {
            Ok(sink) => {
                self.sink = Some(sink);
                self.t0 = now;
                self.written = 0;
                self.warm_until = frames_of_ms(WARMUP_MS);
                self.idle_since = now;
                true
            }
            Err(e) => {
                crate::qlog!("audio: cannot start the player: %s", e.to_string().as_str());
                self.dead = true;
                self.pending.push(AudioEvent::Failed(self.last_tag, AudioFail::Output));
                false
            }
        }
    }

    fn close_sink(&mut self) {
        if let Some(mut sink) = self.sink.take() {
            sink.close();
        }
    }

    /// The player is gone: one `Failed(Output)` for the sound that was playing (or the last one), the stream
    /// closed, and nothing reopens it until `play`.
    fn fail(&mut self, events: &mut Vec<AudioEvent>) {
        crate::qlog!("audio: the player stopped taking data");
        let tag = self.tag.take().unwrap_or(self.last_tag);
        self.queue.clear();
        self.at = 0;
        self.stream = None;
        self.close_sink();
        self.dead = true;
        events.push(AudioEvent::Failed(tag, AudioFail::Output));
    }
}

// ---- the player child ----

/// The Kindle's player: raw stereo 44.1 kHz in on stdin, out through the audio manager's mixer sink.
const GST: &str = "/usr/bin/gst-launch-1.0";
const GST_ARGS: [&str; 6] = [
    "-q",
    "fdsrc",
    "fd=0",
    "!",
    "audio/x-raw,format=S16LE,layout=interleaved,rate=44100,channels=2",
    "!",
];
/// A write that makes no headway for this long means the player has hung.
const WRITE_STALL_MS: u64 = 3000;
/// After SIGTERM, how long before SIGKILL.
const TERM_WAIT_MS: u64 = 500;

fn env_nonempty(var: &str) -> Option<String> {
    std::env::var_os(var).map(|v| v.to_string_lossy().into_owned()).filter(|v| !v.is_empty())
}

/// The program and arguments of the player: `$GRIMOIRE_AUDIO_SINK` (a program, no arguments, tests and the
/// simulator) or the Kindle's.
fn sink_command() -> Vec<String> {
    if let Some(cmd) = env_nonempty("GRIMOIRE_AUDIO_SINK") {
        return vec![cmd];
    }
    let mut v = vec![GST.to_string()];
    v.extend(GST_ARGS.iter().map(|s| s.to_string()));
    v.extend(["queue", "!", "mixersink"].iter().map(|s| s.to_string()));
    v
}

fn process_running(names: &[&str]) -> bool {
    let Ok(dir) = std::fs::read_dir("/proc") else { return false };
    dir.flatten().any(|e| {
        e.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit())
            && std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| names.contains(&c.trim()))
    })
}

/// Whether this device can play: the Kindle's player and audio manager are there, or a test or the simulator
/// names a player in `$GRIMOIRE_AUDIO_SINK`. Reads /proc, so ask when a screen opens, not per frame.
pub fn audio_available() -> bool {
    if env_nonempty("GRIMOIRE_AUDIO_SINK").is_some() {
        return true;
    }
    cfg!(feature = "kindle") && Path::new(GST).exists() && process_running(&["audiomgrd", "audiomgrdv2"])
}

/// The player child with its input pipe. Never killed to stop a sound: `close` ends its input and waits for it
/// to leave, and only a child that does not leave is told to (SIGTERM, then SIGKILL).
struct ChildSink {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
}

impl ChildSink {
    fn spawn(cmd: &[String]) -> std::io::Result<ChildSink> {
        let (prog, args) = cmd.split_first().ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        let mut child = std::process::Command::new(prog)
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()?;
        let Some(stdin) = child.stdin.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe));
        };
        // Non-blocking: a player that has stopped reading must not hold the thread (and so Grimoire's exit).
        unsafe {
            let fd = stdin.as_raw_fd();
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        Ok(ChildSink { child, stdin: Some(stdin) })
    }

    fn wait_for(&mut self, ms: u64) -> bool {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) | Err(_) => return true,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
                Ok(None) => return false,
            }
        }
    }
}

/// Writes all of `data` to the non-blocking pipe `fd`, waiting for room, and gives up when no byte goes for
/// WRITE_STALL_MS. The app's SIGPIPE is the default action, so it is held off for the write: a dead player is an
/// error here, not a signal that ends Grimoire.
fn write_pipe(fd: i32, data: &[u8]) -> std::io::Result<()> {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        let mut old: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGPIPE);
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, &mut old);
        let mut at = 0usize;
        let mut result = Ok(());
        let mut last_progress = Instant::now();
        while at < data.len() {
            let n = libc::write(fd, data[at..].as_ptr() as *const libc::c_void, data.len() - at);
            if n > 0 {
                at += n as usize;
                last_progress = Instant::now();
                continue;
            }
            let err = std::io::Error::last_os_error();
            match err.raw_os_error() {
                _ if n == 0 => result = Err(std::io::Error::from(std::io::ErrorKind::WriteZero)),
                Some(libc::EINTR) => continue,
                Some(libc::EAGAIN) => {
                    if last_progress.elapsed() >= Duration::from_millis(WRITE_STALL_MS) {
                        result = Err(std::io::Error::from(std::io::ErrorKind::TimedOut));
                    } else {
                        let mut p = libc::pollfd { fd, events: libc::POLLOUT, revents: 0 };
                        libc::poll(&mut p, 1, 50);
                        continue;
                    }
                }
                _ => result = Err(err),
            }
            break;
        }
        if result.is_err() {
            // A SIGPIPE raised by the write waits, blocked: take it before the mask comes back.
            let ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
            libc::sigtimedwait(&set, std::ptr::null_mut(), &ts);
        }
        libc::pthread_sigmask(libc::SIG_SETMASK, &old, std::ptr::null_mut());
        result
    }
}

impl PcmSink for ChildSink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        match &self.stdin {
            Some(stdin) => write_pipe(stdin.as_raw_fd(), bytes),
            None => Err(std::io::Error::from(std::io::ErrorKind::BrokenPipe)),
        }
    }

    fn close(&mut self) {
        if self.stdin.take().is_none() && matches!(self.child.try_wait(), Ok(Some(_))) {
            return;
        }
        if self.wait_for(CLOSE_WAIT_MS) {
            return;
        }
        crate::qlog!("audio: the player did not leave; ending it");
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        if !self.wait_for(TERM_WAIT_MS) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

impl Drop for ChildSink {
    fn drop(&mut self) {
        self.close();
    }
}

// ---- the audio thread ----

enum Cmd {
    Arm,
    Disarm,
    Play { root: PathBuf, names: Vec<String>, tag: u64 },
    PlayStream { path: PathBuf, from_ms: u64, tag: u64 },
    Stop,
    Headphones,
    Quit,
}

/// What the audio thread hands to the UI thread; one set for the process, so that a disarm does not lose
/// what was reported just before it.
struct Shared {
    events: Mutex<Vec<AudioEvent>>,
    headphones: Mutex<Option<bool>>,
}

static SHARED: Shared = Shared { events: Mutex::new(Vec::new()), headphones: Mutex::new(None) };

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// How often the stream is topped up while it is open.
const PUMP_MS: u64 = 20;
/// `lipc-get-prop` is given this long.
const LIPC_WAIT_MS: u64 = 3000;

/// Whether earbuds are connected: `$GRIMOIRE_AUDIO_HEADPHONES` (0/1) where set; on the Kindle the Bluetooth
/// service's connected-device name, non-empty when there is one; elsewhere yes.
fn headphones_now() -> bool {
    if let Some(v) = env_nonempty("GRIMOIRE_AUDIO_HEADPHONES") {
        return v != "0";
    }
    if !cfg!(feature = "kindle") {
        return true;
    }
    let Ok(mut child) = std::process::Command::new("lipc-get-prop")
        .args(["com.lab126.btfd", "BTconnectedDevName"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
    else {
        return false;
    };
    let Some(mut out) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return false;
    };
    // The name is short, so it waits in the pipe until the program has left.
    let deadline = Instant::now() + Duration::from_millis(LIPC_WAIT_MS);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
    let mut name = String::new();
    let _ = (&mut out).take(512).read_to_string(&mut name);
    !name.trim().is_empty()
}

fn run_thread(rx: mpsc::Receiver<Cmd>, done: mpsc::Sender<()>) {
    let mut engine = Engine::new(Box::new(|| ChildSink::spawn(&sink_command()).map(|s| Box::new(s) as Box<dyn PcmSink>)));
    let clock = RealClock::new();
    loop {
        let cmd = if engine.is_open() {
            match rx.recv_timeout(Duration::from_millis(PUMP_MS)) {
                Ok(c) => Some(c),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => Some(c),
                Err(_) => break,
            }
        };
        match cmd {
            None => {}
            Some(Cmd::Quit) => break,
            Some(Cmd::Arm) => engine.arm(clock.now_ms()),
            // The stream is closed here, on this thread (the wait for the player to leave is this thread's, not
            // the UI's); anything sent meanwhile waits in the channel, so no second player starts before this
            // one is reaped. The thread then waits for the next command.
            Some(Cmd::Disarm) => engine.disarm(),
            Some(Cmd::Stop) => engine.stop(),
            Some(Cmd::Headphones) => *lock(&SHARED.headphones) = Some(headphones_now()),
            Some(Cmd::Play { root, names, tag }) => {
                let mut clips = Vec::new();
                let mut skipped = Vec::new();
                for name in &names {
                    match safe_path(&root, name).and_then(|p| decode_file(&p)) {
                        Ok(pcm) => clips.push(pcm),
                        Err(why) => {
                            crate::qlog!("audio: %s not played: %s", name.as_str(), format!("{why:?}").as_str());
                            skipped.push(AudioEvent::Failed(tag, why));
                        }
                    }
                }
                lock(&SHARED.events).extend(skipped);
                // later: a long clip (up to MAX_SECONDS) is decoded here while the stream is not being topped up;
                // past the 300 ms lead the sound would stutter. Anki's clips are about a second; notebook audio
                // wants a decode thread of its own.
                engine.play(clips, tag, clock.now_ms());
            }
            Some(Cmd::PlayStream { path, from_ms, tag }) => {
                match crate::audio_stream::StreamSource::open(&path, from_ms) {
                    Ok(src) => engine.play_stream(Box::new(src), from_ms, tag, clock.now_ms()),
                    Err(why) => {
                        crate::qlog!("audio: %s not played: %s", path.to_string_lossy().as_ref(), format!("{why:?}").as_str());
                        engine.fail_stream(tag, why);
                    }
                }
            }
        }
        let events = engine.pump(clock.now_ms());
        if !events.is_empty() {
            lock(&SHARED.events).extend(events);
        }
    }
    engine.disarm();
    let _ = done.send(());
}

/// The audio thread and its way in. One lives for as long as audio is in use; dropping it closes the stream,
/// reaps the player and joins the thread.
pub struct AudioPlayer {
    tx: Option<mpsc::Sender<Cmd>>,
    handle: Option<std::thread::JoinHandle<()>>,
    /// The thread says so here when it is about to end.
    done: mpsc::Receiver<()>,
}

impl AudioPlayer {
    pub fn start() -> std::io::Result<AudioPlayer> {
        let (tx, rx) = mpsc::channel();
        let (done_tx, done) = mpsc::channel();
        let handle = std::thread::Builder::new().name("audio".to_string()).spawn(move || run_thread(rx, done_tx))?;
        Ok(AudioPlayer { tx: Some(tx), handle: Some(handle), done })
    }

    fn send(&self, cmd: Cmd) -> bool {
        self.tx.as_ref().is_some_and(|tx| tx.send(cmd).is_ok())
    }

    pub fn arm(&self) {
        self.send(Cmd::Arm);
    }

    pub fn play(&self, root: &Path, names: &[String], tag: u64) {
        if !self.send(Cmd::Play { root: root.to_path_buf(), names: names.to_vec(), tag }) {
            lock(&SHARED.events).push(AudioEvent::Failed(tag, AudioFail::Output));
        }
    }

    pub fn play_stream(&self, path: &Path, from_ms: u64, tag: u64) {
        if !self.send(Cmd::PlayStream { path: path.to_path_buf(), from_ms, tag }) {
            lock(&SHARED.events).push(AudioEvent::Failed(tag, AudioFail::Output));
        }
    }

    pub fn stop(&self) {
        self.send(Cmd::Stop);
    }

    pub fn headphones_query(&self) {
        self.send(Cmd::Headphones);
    }

    /// Closes the stream and reaps the player, on the audio thread; returns at once. The thread stays for the
    /// next `arm` or `play`, which wait their turn behind it.
    pub fn disarm(&self) {
        self.send(Cmd::Disarm);
    }

    /// Closes the stream, waits for the player to leave and for the thread to end, for at most `ms` (a thread
    /// that is still closing then ends by itself, a moment later). True when it had ended.
    pub fn shutdown(mut self, ms: u64) -> bool {
        self.finish(Some(ms))
    }

    fn finish(&mut self, ms: Option<u64>) -> bool {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Cmd::Quit);
        }
        let Some(h) = self.handle.take() else { return true };
        match ms {
            None => {
                let _ = h.join();
                true
            }
            Some(ms) => {
                let ended = self.done.recv_timeout(Duration::from_millis(ms)).is_ok();
                if ended {
                    let _ = h.join();
                }
                ended // (else the handle is dropped: the thread is detached and finishes by itself)
            }
        }
    }
}

impl Drop for AudioPlayer {
    fn drop(&mut self) {
        self.finish(None);
    }
}

static PLAYER: Mutex<Option<AudioPlayer>> = Mutex::new(None);

/// Runs `f` on the process's player, starting it when there is none. False when no thread could be made.
fn with_player(f: impl FnOnce(&AudioPlayer)) -> bool {
    let mut g = lock(&PLAYER);
    if g.is_none() {
        match AudioPlayer::start() {
            Ok(p) => *g = Some(p),
            Err(e) => {
                crate::qlog!("audio: cannot start the audio thread: %s", e.to_string().as_str());
                return false;
            }
        }
    }
    if let Some(p) = g.as_ref() {
        f(p);
    }
    true
}

/// Opens the stream (its warm-up begins) so that the first sound is not lost. Never blocks.
pub fn audio_arm() {
    with_player(|p| p.arm());
}

/// Closes the stream and reaps the player, on the audio thread: returns at once, whatever the player takes to
/// leave (up to CLOSE_WAIT_MS and a little more). An `audio_arm` or `audio_play` right after waits behind it on
/// that thread, so a second player never runs beside the first. Called when audio is done with (leaving review).
pub fn audio_disarm() {
    if let Some(p) = lock(&PLAYER).as_ref() {
        p.disarm();
    }
}

/// `audio_disarm` and then the end of the audio thread, waiting for the player to be reaped for at most `ms`
/// (the exit hook: Grimoire must not leave a player behind, nor wait on one for long). True when it was reaped.
pub fn audio_shutdown(ms: u64) -> bool {
    let p = lock(&PLAYER).take();
    p.is_none_or(|p| p.shutdown(ms))
}

/// Plays the files `names` of the folder `root` one after another as the sound `tag`, in place of what plays.
/// Decoding is on the audio thread; a file that cannot be played is skipped (`Failed(tag, why)`) and the rest
/// play. Never blocks.
pub fn audio_play(root: &Path, names: &[String], tag: u64) {
    if !with_player(|p| p.play(root, names, tag)) {
        lock(&SHARED.events).push(AudioEvent::Failed(tag, AudioFail::Output));
    }
}

/// Plays the m4a/mp3 file `path` from `from_ms` as the sound `tag`, in place of what plays.
/// Opened and decoded incrementally on the audio thread; `AudioEvent::Position(tag, ms)` reports
/// the file's own position every 250 ms of audio played. Never blocks.
pub fn audio_play_stream(path: &Path, from_ms: u64, tag: u64) {
    if !with_player(|p| p.play_stream(path, from_ms, tag)) {
        lock(&SHARED.events).push(AudioEvent::Failed(tag, AudioFail::Output));
    }
}

/// Silences the stream from the next chunk (the player keeps running).
pub fn audio_stop() {
    if let Some(p) = lock(&PLAYER).as_ref() {
        p.stop();
    }
}

/// What has happened since the last call, in order. Never blocks.
pub fn audio_events() -> Vec<AudioEvent> {
    std::mem::take(&mut *lock(&SHARED.events))
}

#[cfg(test)]
pub(crate) fn push_event_for_test(ev: AudioEvent) {
    lock(&SHARED.events).push(ev);
}

/// Asks the audio thread whether earbuds are connected; the answer comes from `audio_headphones`.
pub fn audio_headphones_query() {
    *lock(&SHARED.headphones) = None;
    with_player(|p| p.headphones_query());
}

/// The answer to the last `audio_headphones_query`: `None` while it is out, then `Some(connected)`.
pub fn audio_headphones() -> Option<bool> {
    *lock(&SHARED.headphones)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    struct FakeSink {
        bytes: Arc<Mutex<Vec<u8>>>,
    }

    impl PcmSink for FakeSink {
        fn write(&mut self, data: &[u8]) -> std::io::Result<()> {
            lock(&self.bytes).extend_from_slice(data);
            Ok(())
        }
        fn close(&mut self) {}
    }

    struct FakeSource {
        remaining_frames: usize,
        sample: i16,
    }

    impl PcmSource for FakeSource {
        fn fill(&mut self, out: &mut [i16]) -> usize {
            let cap_frames = out.len() / CHANNELS;
            let n_frames = cap_frames.min(self.remaining_frames);
            for i in 0..n_frames {
                out[i * CHANNELS] = self.sample;
                out[i * CHANNELS + 1] = self.sample;
            }
            self.remaining_frames -= n_frames;
            n_frames * CHANNELS
        }
    }

    fn make_engine() -> (Engine, Arc<Mutex<Vec<u8>>>) {
        let bytes = Arc::new(Mutex::new(Vec::new()));
        let b2 = bytes.clone();
        let e = Engine::new(Box::new(move || Ok(Box::new(FakeSink { bytes: b2.clone() }) as Box<dyn PcmSink>)));
        (e, bytes)
    }

    #[test]
    fn failed_stream_open_stops_what_plays() {
        let (mut e, _bytes) = make_engine();
        let frames = (5_000 * u64::from(RATE) / 1000) as usize;
        e.play_stream(Box::new(FakeSource { remaining_frames: frames, sample: 1234 }), 0, 42, 0);
        let mut t = 0u64;
        while t < WARMUP_MS + 1_000 {
            t += 20;
            e.pump(t);
        }
        e.fail_stream(43, AudioFail::Decode);
        let mut events = Vec::new();
        for _ in 0..50 {
            t += 20;
            events.extend(e.pump(t));
        }
        assert_eq!(&events[..2], &[AudioEvent::Finished(42), AudioEvent::Failed(43, AudioFail::Decode)], "{events:?}");
        assert!(!events.iter().any(|ev| matches!(ev, AudioEvent::Position(42, _))), "old stream went on: {events:?}");
        assert_eq!(e.playing(), None);
    }

    #[test]
    fn stream_reports_positions_every_250ms() {
        let (mut e, _bytes) = make_engine();
        let from_ms = 10_000u64;
        let dur_ms = 1_000u64;
        let frames = (dur_ms * u64::from(RATE) / 1000) as usize;
        e.play_stream(Box::new(FakeSource { remaining_frames: frames, sample: 1234 }), from_ms, 42, 0);

        let mut warmup_events = e.pump(0);
        let mut t = 0u64;
        while t < WARMUP_MS - LEAD_MS {
            t += 20;
            warmup_events.extend(e.pump(t));
        }
        assert_eq!(warmup_events, vec![AudioEvent::Started(42)], "no positions during warm-up: {warmup_events:?}");

        let mut events = Vec::new();
        while t < WARMUP_MS + dur_ms + 500 {
            t += 20;
            events.extend(e.pump(t));
        }

        let positions: Vec<u64> = events
            .iter()
            .filter_map(|ev| match *ev {
                AudioEvent::Position(tag, ms) => {
                    assert_eq!(tag, 42);
                    Some(ms)
                }
                _ => None,
            })
            .collect();

        assert_eq!(positions.len(), 4, "expected 4 position events for 1000 ms at 250 ms step, got {positions:?}");
        assert!(
            (from_ms + 250..=from_ms + 290).contains(&positions[0]),
            "first position should be near from_ms + 250, got {}",
            positions[0]
        );
        for w in positions.windows(2) {
            let delta = w[1].saturating_sub(w[0]);
            assert!((200..=290).contains(&delta), "position step should be ~250 ms, got {delta} ({w:?})");
        }
        assert_eq!(*positions.last().unwrap(), from_ms + 1_000, "final 1000 ms tick: {positions:?}");
        assert_eq!(events.last(), Some(&AudioEvent::Finished(42)), "Finished must come last: {events:?}");
    }

    #[test]
    fn stream_stop_silences_and_finishes() {
        let (mut e, bytes) = make_engine();
        let frames = (5_000 * u64::from(RATE) / 1000) as usize;
        e.play_stream(Box::new(FakeSource { remaining_frames: frames, sample: 999 }), 1_000, 7, 0);
        let mut t = 0u64;
        while t < WARMUP_MS + 600 {
            t += 20;
            let _ = e.pump(t);
        }
        e.stop();
        let after_stop = e.pump(t + 20);
        assert_eq!(after_stop, vec![AudioEvent::Finished(7)]);
        let len_at_stop = lock(&bytes).len();
        let mut more = Vec::new();
        for _ in 0..20 {
            t += 20;
            more.extend(e.pump(t));
        }
        assert!(more.is_empty(), "no events after stop: {more:?}");
        let tail = &lock(&bytes)[len_at_stop..];
        assert!(!tail.is_empty() && tail.iter().all(|&b| b == 0), "silence after stop");
    }
}
