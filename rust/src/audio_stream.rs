// audio_stream.rs: streaming m4a/mp3 audio source with seek for notebook audio sessions (fork: Sessions).
// Decodes incrementally with symphonia (isomp4, aac, mp3) to 44.1 kHz interleaved stereo i16, reusing
// audio.rs's linear Resampler so the file is never held whole in memory.

use std::fs::File;
use std::path::Path;

use symphonia::core::audio::sample::Sample;
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::{Error, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Duration, Time, TimeBase, Timestamp};

use crate::audio::{AudioFail, PcmSource, Resampler, CHANNELS, RATE};

/// Maximum audio file size accepted for streaming playback (128 MiB).
pub const MAX_STREAM_BYTES: u64 = 128 * 1024 * 1024;

fn open_checked(path: &Path) -> Result<File, AudioFail> {
    let meta = std::fs::metadata(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AudioFail::Missing,
        _ => AudioFail::Decode,
    })?;
    if !meta.is_file() {
        return Err(AudioFail::Decode);
    }
    if meta.len() > MAX_STREAM_BYTES {
        return Err(AudioFail::TooBig);
    }
    let file = File::open(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AudioFail::Missing,
        _ => AudioFail::Decode,
    })?;
    if file.metadata().is_ok_and(|m| m.len() > MAX_STREAM_BYTES) {
        return Err(AudioFail::TooBig);
    }
    Ok(file)
}

fn make_hint(path: &Path) -> Hint {
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|s| s.to_str()) {
        hint.with_extension(ext);
    }
    hint
}

/// Returns the audio duration in milliseconds from container headers, falling back to scanning
/// packets (without decoding) when the container omits duration/frame count, within `MAX_STREAM_BYTES`.
pub fn probe(path: &Path) -> Result<u64, AudioFail> {
    let file = open_checked(path)?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(&make_hint(path), mss, FormatOptions::default(), MetadataOptions::default())
        .map_err(|_| AudioFail::Decode)?;
    let (track_id, time_base, sample_rate, hdr_ms) = {
        let track = format.default_track(TrackType::Audio).ok_or(AudioFail::Decode)?;
        let params = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or(AudioFail::Decode)?;
        // Verify we actually have a decoder for the track's codec.
        symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|_| AudioFail::Decode)?;

        let mut hdr_ms = None;
        if let (Some(dur), Some(tb)) = (track.duration, track.time_base) {
            if let Some(time) = tb.calc_duration(dur) {
                let ms = time.as_millis();
                if ms > 0 {
                    hdr_ms = u64::try_from(ms).ok();
                }
            }
        }
        if hdr_ms.is_none() {
            if let (Some(frames), Some(rate)) = (track.num_frames, params.sample_rate) {
                if frames > 0 && rate > 0 {
                    let ms = (u128::from(frames) * 1000 / u128::from(rate)) as u64;
                    if ms > 0 {
                        hdr_ms = Some(ms);
                    }
                }
            }
        }
        (track.id, track.time_base, params.sample_rate, hdr_ms)
    };
    if let Some(ms) = hdr_ms {
        return Ok(ms);
    }

    // Container omitted duration: scan packet durations/timestamps without decoding, within MAX_STREAM_BYTES.
    let mut saw_packet = false;
    let mut scanned_bytes: u64 = 0;
    let mut total_dur: u64 = 0;
    let mut min_pts: Option<i64> = None;
    let mut max_end_pts: Option<i64> = None;
    loop {
        match format.next_packet() {
            Ok(Some(packet)) => {
                if packet.track_id != track_id {
                    continue;
                }
                scanned_bytes = scanned_bytes.saturating_add(packet.data.len() as u64);
                if scanned_bytes > MAX_STREAM_BYTES {
                    return Err(AudioFail::TooBig);
                }
                saw_packet = true;
                let dur = packet.dur.get();
                total_dur = total_dur.saturating_add(dur);
                let pts = packet.pts.get();
                min_pts = Some(min_pts.map_or(pts, |m| m.min(pts)));
                if let Some(end) = i64::try_from(dur).ok().and_then(|d| pts.checked_add(d)) {
                    max_end_pts = Some(max_end_pts.map_or(end, |m| m.max(end)));
                }
            }
            Ok(None) => break,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(_) => return Err(AudioFail::Decode),
        }
    }
    if !saw_packet {
        return Err(AudioFail::Decode);
    }
    let ticks = if total_dur > 0 {
        total_dur
    } else if let (Some(start), Some(end)) = (min_pts, max_end_pts) {
        u64::try_from(end.saturating_sub(start)).unwrap_or(0)
    } else {
        0
    };
    if let Some(tb) = time_base {
        if let Some(time) = tb.calc_duration(Duration::new(ticks)) {
            let ms = time.as_millis();
            if ms > 0 {
                return u64::try_from(ms).map_err(|_| AudioFail::Decode);
            }
        }
    }
    if let Some(rate) = sample_rate {
        if rate > 0 {
            let ms = (u128::from(ticks) * 1000 / u128::from(rate)) as u64;
            if ms > 0 {
                return Ok(ms);
            }
        }
    }
    Err(AudioFail::Decode)
}

/// Streaming m4a/mp3 decoder that yields interleaved stereo `i16` samples at `audio::RATE`.
pub struct StreamSource {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    resampler: Option<(u32, Resampler)>,
    raw: Vec<i16>,
    pending: Vec<i16>,
    pending_at: usize,
    skip_until_ts: Option<Timestamp>,
    skip_ms_fallback: Option<u64>,
    discarded_frames: u64,
    eof: bool,
}

impl StreamSource {
    /// Opens `path` and positions the stream at `from_ms`. Refuses files over `MAX_STREAM_BYTES` (`TooBig`).
    pub fn open(path: &Path, from_ms: u64) -> Result<StreamSource, AudioFail> {
        let file = open_checked(path)?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut format = symphonia::default::get_probe()
            .probe(&make_hint(path), mss, FormatOptions::default(), MetadataOptions::default())
            .map_err(|_| AudioFail::Decode)?;
        let (track_id, time_base, params) = {
            let track = format.default_track(TrackType::Audio).ok_or(AudioFail::Decode)?;
            let params = track.codec_params.as_ref().and_then(|c| c.audio()).ok_or(AudioFail::Decode)?.clone();
            (track.id, track.time_base, params)
        };
        let mut decoder = symphonia::default::get_codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|_| AudioFail::Decode)?;

        let mut skip_until_ts = None;
        let mut skip_ms_fallback = None;
        let mut eof = false;

        if from_ms > 0 {
            let to = SeekTo::Time { time: Time::from_millis_u64(from_ms), track_id: Some(track_id) };
            match format.seek(SeekMode::Accurate, to) {
                Ok(seeked) => {
                    decoder.reset();
                    if time_base.is_some() && seeked.required_ts > seeked.actual_ts {
                        skip_until_ts = Some(seeked.required_ts);
                    }
                }
                Err(Error::SeekError(SeekErrorKind::OutOfRange)) => {
                    eof = true;
                }
                Err(Error::SeekError(_)) | Err(Error::Unsupported(_)) => {
                    skip_ms_fallback = Some(from_ms);
                }
                Err(_) => return Err(AudioFail::Decode),
            }
        }

        Ok(StreamSource {
            format,
            decoder,
            track_id,
            time_base,
            resampler: None,
            raw: Vec::new(),
            pending: Vec::new(),
            pending_at: 0,
            skip_until_ts,
            skip_ms_fallback,
            discarded_frames: 0,
            eof,
        })
    }

    /// Fills `out` with interleaved stereo `i16` samples at `audio::RATE` (mono doubled, resampled with
    /// `audio::Resampler`). Returns the number of `i16` samples written (always even; `0` = end of stream).
    pub fn fill(&mut self, out: &mut [i16]) -> usize {
        let cap = out.len() - (out.len() % CHANNELS);
        if cap == 0 {
            return 0;
        }
        let mut written = 0usize;
        while written < cap {
            let avail = self.pending.len() - self.pending_at;
            if avail > 0 {
                let n = avail.min(cap - written);
                out[written..written + n].copy_from_slice(&self.pending[self.pending_at..self.pending_at + n]);
                written += n;
                self.pending_at += n;
                if self.pending_at >= self.pending.len() {
                    self.pending.clear();
                    self.pending_at = 0;
                }
                continue;
            }
            if self.eof {
                break;
            }
            self.decode_next();
        }
        written
    }

    fn decode_next(&mut self) {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => {
                    self.eof = true;
                    return;
                }
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    self.eof = true;
                    return;
                }
                Err(_) => {
                    self.eof = true;
                    return;
                }
            };
            if packet.track_id != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
                Ok(ab) => {
                    let rate = ab.spec().rate();
                    let ch = ab.spec().channels().count();
                    let frames = ab.frames();
                    if rate == 0 || ch == 0 || frames == 0 {
                        continue;
                    }

                    let mut skip_frames = 0usize;
                    if let Some(req_ts) = self.skip_until_ts {
                        if packet.pts >= req_ts {
                            self.skip_until_ts = None;
                        } else {
                            let delta_ticks = (req_ts.get() - packet.pts.get()) as u64;
                            if packet.dur.get() > 0 && delta_ticks >= packet.dur.get() {
                                continue;
                            }
                            if let Some(tb) = self.time_base {
                                let skip = tb
                                    .calc_duration(Duration::new(delta_ticks))
                                    .map(|t| (t.as_nanos().max(0) as u128 * u128::from(rate) / 1_000_000_000) as usize)
                                    .unwrap_or(0);
                                if skip >= frames {
                                    continue;
                                }
                                skip_frames = skip;
                            }
                            self.skip_until_ts = None;
                        }
                    } else if let Some(target_ms) = self.skip_ms_fallback {
                        let target_frames = (u128::from(target_ms) * u128::from(rate) / 1000) as u64;
                        if self.discarded_frames + frames as u64 <= target_frames {
                            self.discarded_frames += frames as u64;
                            continue;
                        }
                        skip_frames = target_frames.saturating_sub(self.discarded_frames) as usize;
                        self.discarded_frames += frames as u64;
                        self.skip_ms_fallback = None;
                    }

                    let total = ab.samples_interleaved();
                    self.raw.resize(total, i16::MID);
                    ab.copy_to_slice_interleaved(&mut self.raw);

                    let start_sample = skip_frames.saturating_mul(ch).min(self.raw.len());
                    let slice = &self.raw[start_sample..];
                    if rate == RATE {
                        self.pending.reserve((frames - skip_frames) * CHANNELS);
                        for f in slice.chunks_exact(ch) {
                            let pair = if ch == 1 { [f[0], f[0]] } else { [f[0], f[1]] };
                            self.pending.extend(pair);
                        }
                    } else {
                        let rs = match self.resampler.as_mut() {
                            Some((r, rs)) if *r == rate => rs,
                            _ => {
                                self.resampler = Some((rate, Resampler::new(rate)));
                                &mut self.resampler.as_mut().unwrap().1
                            }
                        };
                        for f in slice.chunks_exact(ch) {
                            let pair = if ch == 1 { [f[0], f[0]] } else { [f[0], f[1]] };
                            rs.push(pair, &mut self.pending);
                        }
                    }
                    if !self.pending.is_empty() {
                        return;
                    }
                }
                Err(Error::DecodeError(_)) => continue,
                Err(Error::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(_) => {
                    self.eof = true;
                    return;
                }
            }
        }
    }
}

impl PcmSource for StreamSource {
    fn fill(&mut self, out: &mut [i16]) -> usize {
        StreamSource::fill(self, out)
    }
}
