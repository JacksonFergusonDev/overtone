//! Streaming, read-only decoding with symphonia.
//!
//! The decoder yields interleaved `f32` blocks as they come out of
//! symphonia, so analysis never holds a whole track in memory (a 10-minute
//! 96 kHz stereo file would be about 460 MB as `f32`). Files are opened
//! read-only; nothing here can modify audio.
//!
//! Known symphonia 0.6.1 gaps are turned into [`AudioError::UnsupportedCodec`]
//! up front instead of producing wrong samples:
//! - HE-AAC and HE-AACv2 (SBR, parametric stereo) aren't implemented, so
//!   such streams would decode as their half-rate core.
//! - 32-bit FLAC can decode wrongly (symphonia issue #585).

use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use overtone_model::AudioFormat;
use symphonia::core::codecs::audio::well_known::profiles::{
    CODEC_PROFILE_AAC_HE, CODEC_PROFILE_AAC_HE_V2, CODEC_PROFILE_AAC_USAC,
};
use symphonia::core::codecs::audio::well_known::{
    CODEC_ID_AAC, CODEC_ID_ALAC, CODEC_ID_FLAC, CODEC_ID_MP1, CODEC_ID_MP2, CODEC_ID_MP3,
    CODEC_ID_OPUS, CODEC_ID_VORBIS,
};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::codecs::registry::CodecRegistry;
use symphonia::core::common::Tier;
use symphonia::core::errors::{Error as SymphoniaError, SeekErrorKind};
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::{Time, TimeBase, Timestamp};
use symphonia_opus::OpusDecoder;

use crate::AudioError;

/// Shared Symphonia codec registry with all enabled built-in decoders plus
/// `symphonia-opus` registered at [`Tier::Fallback`] (so a future first-party
/// Symphonia Opus decoder supersedes it automatically).
pub(crate) fn codecs() -> &'static CodecRegistry {
    static REGISTRY: OnceLock<CodecRegistry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        let mut registry = CodecRegistry::new();
        symphonia::default::register_enabled_codecs(&mut registry);
        registry.register_audio_decoder_at_tier::<OpusDecoder>(Tier::Fallback);
        registry
    })
}

/// Read buffer for the media source. Larger than symphonia's default to cut
/// syscalls on big lossless files.
const READ_BUFFER_BYTES: usize = 1 << 20;

/// Consecutive undecodable packets tolerated before the file counts as
/// corrupt. Isolated bad packets (a damaged MP3 frame) are skipped.
const MAX_CONSECUTIVE_DECODE_ERRORS: u32 = 100_000;

/// Frames decoded and dropped before a lossy seek target. MDCT codecs
/// (AAC, MP3) build each frame from overlap with the previous one, so
/// the first packet after a seek is wrong until the decoder has warmed up; two
/// AAC frames cover it, like mpv's audio preroll.
const LOSSY_SEEK_PREROLL_FRAMES: u64 = 2_048;

/// Frames of Opus decoded before a seek target, 240 ms, so the decoder's
/// state converges on that of one that read from the start. RFC 7845 asks for
/// at least 80 ms, after which a steady tone is still up to 16% off; after
/// 240 ms no difference is left to hear (see `tests/ogg_timeline.rs`).
const OPUS_SEEK_PREROLL_FRAMES: u64 = 11_520;

/// Frames of Vorbis decoded before a seek target: the longest block. The
/// decoder emits nothing for the first packet after a reset.
const VORBIS_SEEK_PREROLL_FRAMES: u64 = 8_192;

/// Symphonia's Ogg reader works out a page's start from its end, which is
/// wrong for a stream's last page when it holds encoder padding, unless the
/// page before it was read too. Seeks this close to the end start this much
/// earlier, so that page is read.
const OGG_TAIL_SECONDS: u64 = 6;

/// Where an Ogg stream is on the file's timeline.
///
/// Ogg packets carry sample-exact timestamps, so what to drop (encoder
/// priming, seek preroll) follows from them. A chained file, such as recorded
/// internet radio, is several streams ("links") back to back, each with its
/// own timestamps and its own priming.
#[derive(Debug, Clone, Copy)]
struct OggPosition {
    /// Timestamp of the first sample to play in this link, after priming.
    origin_ts: i64,
    /// Timestamp of the link's first packet.
    start_ts: i64,
    /// Timestamp of the end of the link, if known.
    end_ts: Option<i64>,
    /// End of the last packet read from the link.
    read_ts: i64,
    /// Frame of the file's timeline at which this link starts.
    link_start: i64,
    /// Whether this is a link after the first.
    chained: bool,
    /// Samples before this frame of the timeline are dropped.
    target: i64,
}

impl OggPosition {
    fn new(track: &Track) -> Self {
        let start_ts = track.start_ts.get();
        let origin_ts = start_ts.saturating_add(i64::from(track.delay.unwrap_or(0)));
        Self {
            origin_ts,
            start_ts,
            end_ts: track.num_frames.and_then(|n| i64::try_from(n).ok()),
            read_ts: origin_ts,
            link_start: 0,
            chained: false,
            target: 0,
        }
    }

    /// The position at the start of `track`, the link after this one.
    fn next_link(&self, track: &Track) -> Self {
        Self {
            link_start: self.frame_at(self.read_ts).max(self.link_start),
            chained: true,
            target: self.target,
            ..Self::new(track)
        }
    }

    /// The frame of the file's timeline at timestamp `ts` of this link.
    fn frame_at(&self, ts: i64) -> i64 {
        ts.saturating_sub(self.origin_ts)
            .saturating_add(self.link_start)
    }

    /// Playable frames in this link, if known.
    fn frames(&self) -> Option<u64> {
        self.end_ts
            .map(|end| u64::try_from(end.saturating_sub(self.origin_ts)).unwrap_or(0))
    }
}

/// What the container and codec headers declare about a stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamInfo {
    /// Codec family, as decoded rather than as named by the file extension.
    pub format: AudioFormat,
    /// Container short name from symphonia, such as `flac`, `wave`, or `isomp4`.
    pub container: &'static str,
    pub sample_rate_hz: u32,
    pub channels: u16,
    /// Declared bits per sample for PCM-style codecs; `None` for lossy codecs.
    pub bits_per_sample: Option<u32>,
    /// Frame count from the container, when it declares one.
    pub frames_hint: Option<u64>,
}

/// A block of decoded audio.
#[derive(Debug)]
pub struct Block<'a> {
    /// Interleaved samples, nominally in -1.0..=1.0 (lossy decoders can overshoot).
    pub samples: &'a [f32],
    pub channels: usize,
    pub sample_rate: u32,
}

/// A streaming decoder over one file's default audio track.
pub struct Decoder {
    path: PathBuf,
    reader: Box<dyn FormatReader>,
    codec: Box<dyn AudioDecoder>,
    track_id: u32,
    time_base: Option<TimeBase>,
    info: StreamInfo,
    samples: Vec<f32>,
    /// Frames still to discard after a seek, so playback starts on the
    /// exact requested sample rather than the packet before it.
    skip_frames: u64,
    /// Set when a seek lands past the end of the stream.
    at_end: bool,
    /// Position in an Ogg file; `None` for every other container.
    ogg: Option<OggPosition>,
    packet_bytes: u64,
    decoded_frames: u64,
    skipped_packets: u64,
}

impl std::fmt::Debug for Decoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Decoder")
            .field("path", &self.path)
            .field("info", &self.info)
            .finish_non_exhaustive()
    }
}

pub(crate) fn probe(path: &Path) -> Result<Box<dyn FormatReader>, AudioError> {
    let file = File::open(path).map_err(|source| AudioError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let stream = MediaSourceStream::new(
        Box::new(file),
        MediaSourceStreamOptions {
            buffer_len: READ_BUFFER_BYTES,
        },
    );
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    symphonia::default::get_probe()
        .probe(
            &hint,
            stream,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|err| decode_error(path, &err))
}

impl Decoder {
    /// Opens `path` read-only and prepares a decoder for its default audio track.
    pub fn open(path: &Path) -> Result<Self, AudioError> {
        let reader = probe(path)?;

        let container = reader.format_info().short_name;
        let track = reader
            .default_track(TrackType::Audio)
            .ok_or_else(|| AudioError::Decode {
                path: path.to_path_buf(),
                message: "no audio track".into(),
            })?;
        let track_id = track.id;
        let time_base = track.time_base;
        let ogg = (container == "ogg").then(|| OggPosition::new(track));
        let frames_hint = ogg.map_or(track.num_frames, |ogg| ogg.frames());
        let params = track
            .codec_params
            .as_ref()
            .and_then(|params| params.audio())
            .ok_or_else(|| AudioError::UnsupportedCodec {
                path: path.to_path_buf(),
                reason: "the audio track has no codec parameters".into(),
            })?
            .clone();

        let format = classify(params.codec, container);
        if params.codec == CODEC_ID_AAC {
            if let Some(profile) = params.profile
                && [
                    CODEC_PROFILE_AAC_HE,
                    CODEC_PROFILE_AAC_HE_V2,
                    CODEC_PROFILE_AAC_USAC,
                ]
                .contains(&profile)
            {
                return Err(AudioError::UnsupportedCodec {
                    path: path.to_path_buf(),
                    reason: "HE-AAC isn't supported by the decoder yet".into(),
                });
            }
            // Implicitly signalled HE-AAC declares only its half-rate core.
            if params.sample_rate.is_some_and(|rate| rate <= 24_000) {
                return Err(AudioError::UnsupportedCodec {
                    path: path.to_path_buf(),
                    reason: "a low-rate AAC stream is probably HE-AAC, which the decoder can't \
                             reproduce yet"
                        .into(),
                });
            }
        }
        if params.codec == CODEC_ID_FLAC && params.bits_per_sample == Some(32) {
            return Err(AudioError::UnsupportedCodec {
                path: path.to_path_buf(),
                reason: "32-bit FLAC decodes unreliably in this decoder version".into(),
            });
        }

        let decoder = codecs()
            .make_audio_decoder(&params, &AudioDecoderOptions::default())
            .map_err(|err| AudioError::UnsupportedCodec {
                path: path.to_path_buf(),
                reason: err.to_string(),
            })?;

        // Apple's HE-AAC declares the full rate beside an AAC-LC core at half
        // of it. The decoder outputs only that core, which would play at
        // twice the speed.
        if params.codec == CODEC_ID_AAC
            && let (Some(declared), Some(core)) =
                (params.sample_rate, decoder.codec_params().sample_rate)
            && core.saturating_mul(2) == declared
        {
            return Err(AudioError::UnsupportedCodec {
                path: path.to_path_buf(),
                reason: "HE-AAC isn't supported by the decoder yet".into(),
            });
        }

        let info = StreamInfo {
            format,
            container,
            sample_rate_hz: params.sample_rate.unwrap_or(0),
            channels: params
                .channels
                .as_ref()
                .and_then(|c| u16::try_from(c.count()).ok())
                .unwrap_or(0),
            bits_per_sample: if format.is_lossless() {
                params.bits_per_sample
            } else {
                None
            },
            frames_hint,
        };
        Ok(Self {
            path: path.to_path_buf(),
            reader,
            codec: decoder,
            track_id,
            time_base,
            info,
            samples: Vec::new(),
            skip_frames: 0,
            at_end: false,
            ogg,
            packet_bytes: 0,
            decoded_frames: 0,
            skipped_packets: 0,
        })
    }

    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    /// Compressed bytes read so far for this track, for the true average bitrate.
    pub fn packet_bytes(&self) -> u64 {
        self.packet_bytes
    }

    /// Frames decoded so far.
    pub fn decoded_frames(&self) -> u64 {
        self.decoded_frames
    }

    /// Damaged packets skipped so far.
    pub fn skipped_packets(&self) -> u64 {
        self.skipped_packets
    }

    /// Moves so the next block starts exactly at `frame` (counted at the
    /// stream's sample rate from the start of the track).
    ///
    /// The container seeks to the packet at or before `frame`, and the frames
    /// in between are decoded and dropped, like mpv's precise seeks. A
    /// stream that can't seek is reopened and decoded forward from the start.
    pub fn seek_to_frame(&mut self, frame: u64) -> Result<(), AudioError> {
        if self.ogg.is_some() {
            return self.seek_ogg(frame, true).map(|_| ());
        }
        self.at_end = false;
        let preroll = if self.info.format.is_lossless() {
            0
        } else {
            LOSSY_SEEK_PREROLL_FRAMES.min(frame)
        };
        let Some((seek, rest)) = self.seek_target(frame - preroll) else {
            return self.reopen_and_skip(frame);
        };
        match self.reader.seek(SeekMode::Accurate, seek) {
            Ok(seeked) => {
                self.codec.reset();
                let gap = seeked
                    .required_ts
                    .get()
                    .saturating_sub(seeked.actual_ts.get())
                    .max(0);
                self.skip_frames = self.ts_to_frames(gap) + rest + preroll;
                Ok(())
            }
            Err(SymphoniaError::SeekError(SeekErrorKind::OutOfRange)) => {
                self.at_end = true;
                Ok(())
            }
            Err(_) => self.reopen_and_skip(frame),
        }
    }

    /// Positions a short waveform sample without falling back to a linear decode.
    pub(super) fn seek_for_preview(&mut self, frame: u64) -> Result<bool, AudioError> {
        if self.ogg.is_some() {
            return self.seek_ogg(frame, false);
        }
        let Some((seek, _)) = self.seek_target(frame) else {
            return Ok(false);
        };
        if self.reader.seek(SeekMode::Coarse, seek).is_err() {
            return Ok(false);
        }
        self.codec.reset();
        Ok(true)
    }

    /// Frames to decode and drop before a seek target in an Ogg file.
    fn ogg_preroll(&self) -> u64 {
        match self.info.format {
            AudioFormat::Opus => OPUS_SEEK_PREROLL_FRAMES,
            AudioFormat::Vorbis => VORBIS_SEEK_PREROLL_FRAMES,
            _ => 0,
        }
    }

    /// [`Self::seek_to_frame`] for Ogg. Seeks inside the first link use the
    /// container's own seek. The reader can't seek to a later link, so those
    /// walk the packets from the start, which only reads them.
    fn seek_ogg(&mut self, frame: u64, allow_linear: bool) -> Result<bool, AudioError> {
        if self.ogg.is_some_and(|ogg| ogg.chained) {
            if !allow_linear {
                return Ok(false);
            }
            *self = Self::open(&self.path)?;
        }
        let Some(ogg) = self.ogg else {
            return self.reopen_and_skip(frame).map(|()| true);
        };
        let target = i64::try_from(frame).unwrap_or(i64::MAX);
        let mut preroll = self.ogg_preroll();
        if let Some(frames) = ogg.frames() {
            if frame >= frames {
                if !allow_linear {
                    return Ok(false);
                }
                *self = Self::open(&self.path)?;
                self.set_ogg_target(target);
                return Ok(true);
            }
            let tail = OGG_TAIL_SECONDS * u64::from(self.info.sample_rate_hz);
            if frames - frame < tail {
                preroll = preroll.max(tail);
            }
        }
        let ts = ogg
            .origin_ts
            .saturating_add(target)
            .saturating_sub_unsigned(preroll)
            .max(ogg.start_ts);
        let to = SeekTo::Timestamp {
            ts: Timestamp::new(ts),
            track_id: self.track_id,
        };
        if self.reader.seek(SeekMode::Accurate, to).is_ok() {
            self.codec.reset();
        } else if allow_linear {
            *self = Self::open(&self.path)?;
        } else {
            return Ok(false);
        }
        self.set_ogg_target(target);
        Ok(true)
    }

    fn set_ogg_target(&mut self, target: i64) {
        if let Some(ogg) = &mut self.ogg {
            ogg.target = target;
        }
    }

    /// Continues with the next link of a chained Ogg file, which the reader
    /// has already moved to.
    fn start_next_link(&mut self) -> Result<(), AudioError> {
        let Some(track) = self.reader.default_track(TrackType::Audio) else {
            return Err(self.corrupt("a later part of the file has no audio track"));
        };
        let params = track.codec_params.as_ref().and_then(|p| p.audio());
        let Some(params) = params else {
            return Err(self.corrupt("a later part of the file has no codec parameters"));
        };
        let channels = params
            .channels
            .as_ref()
            .and_then(|c| u16::try_from(c.count()).ok());
        // Callers read the rate and channels once, at the start.
        if params.sample_rate != Some(self.info.sample_rate_hz)
            || channels != Some(self.info.channels)
        {
            return Err(self.corrupt("the sample rate or channels change partway through"));
        }
        self.codec = codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .map_err(|err| decode_error(&self.path, &err))?;
        self.track_id = track.id;
        self.ogg = self.ogg.map(|ogg| ogg.next_link(track));
        Ok(())
    }

    /// `frame` as a seek target in the track's own timebase, rounded down,
    /// plus the frames from that target to `frame`. Without a timebase, as a
    /// time in nanoseconds.
    fn seek_target(&self, frame: u64) -> Option<(SeekTo, u64)> {
        let rate = u128::from(self.info.sample_rate_hz);
        if rate == 0 {
            return None;
        }
        let frame = u128::from(frame);
        let track_id = self.track_id;
        if let Some(tb) = self.time_base {
            // One tick is numer / denom seconds, or numer * rate / denom frames.
            let (numer, denom) = (u128::from(tb.numer.get()), u128::from(tb.denom.get()));
            let ts = frame * denom / (numer * rate);
            let rest = frame - ts * numer * rate / denom;
            let to = SeekTo::Timestamp {
                ts: Timestamp::new(i64::try_from(ts).ok()?),
                track_id,
            };
            return Some((to, u64::try_from(rest).ok()?));
        }
        let nanos = frame * 1_000_000_000 / rate;
        let rest = frame - nanos * rate / 1_000_000_000;
        let to = SeekTo::Time {
            time: Time::try_from_nanos_u128(nanos)?,
            track_id: Some(track_id),
        };
        Some((to, u64::try_from(rest).ok()?))
    }

    fn reopen_and_skip(&mut self, frame: u64) -> Result<(), AudioError> {
        *self = Self::open(&self.path)?;
        self.skip_frames = frame;
        Ok(())
    }

    /// Converts a span in the track's timebase to frames at its sample rate.
    fn ts_to_frames(&self, ts: i64) -> u64 {
        let rate = self.info.sample_rate_hz;
        let Some(time_base) = self.time_base else {
            return u64::try_from(ts).unwrap_or(0);
        };
        let time = time_base.calc_time_saturating(Timestamp::new(ts));
        let nanos = time.as_nanos();
        u64::try_from((nanos * i128::from(rate) + 500_000_000) / 1_000_000_000).unwrap_or(0)
    }

    /// Decodes the next block, or returns `None` at the end of the stream.
    ///
    /// A truncated file ends the stream early rather than failing, so a file
    /// cut short still gets analyzed on what it holds.
    pub fn next_block(&mut self) -> Result<Option<Block<'_>>, AudioError> {
        let mut consecutive_errors = 0;
        if self.at_end {
            return Ok(None);
        }
        loop {
            let packet = match self.reader.next_packet() {
                Ok(Some(packet)) => packet,
                Ok(None) => return Ok(None),
                Err(SymphoniaError::IoError(err))
                    if err.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    return Ok(None);
                }
                Err(SymphoniaError::ResetRequired) if self.ogg.is_some() => {
                    self.start_next_link()?;
                    continue;
                }
                Err(SymphoniaError::DecodeError(_)) => {
                    consecutive_errors += 1;
                    self.skipped_packets += 1;
                    if consecutive_errors > MAX_CONSECUTIVE_DECODE_ERRORS {
                        return Err(self.corrupt("too many unreadable packets"));
                    }
                    continue;
                }
                Err(err) => return Err(decode_error(&self.path, &err)),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            let ogg_preroll = i64::try_from(self.ogg_preroll()).unwrap_or(0);
            if let Some(ogg) = &mut self.ogg {
                ogg.read_ts = packet
                    .pts
                    .saturating_add(packet.trim_start)
                    .saturating_add(packet.dur)
                    .get();
                // Far before a seek target: read past it without decoding.
                if ogg.frame_at(ogg.read_ts).saturating_add(ogg_preroll) < ogg.target {
                    continue;
                }
            }
            self.packet_bytes += packet.data.len() as u64;
            match self.codec.decode(&packet) {
                Ok(buffer) => {
                    let channels = buffer.spec().channels().count();
                    if buffer.frames() == 0 || channels == 0 {
                        continue;
                    }
                    if self.info.sample_rate_hz == 0 {
                        self.info.sample_rate_hz = buffer.spec().rate();
                    }
                    if self.info.channels == 0 {
                        self.info.channels = u16::try_from(channels).unwrap_or(u16::MAX);
                    }
                    buffer.copy_to_vec_interleaved(&mut self.samples);
                    if let Some(ogg) = self.ogg {
                        // The Vorbis decoder trims its padding; Opus leaves it.
                        if self.info.format == AudioFormat::Opus {
                            let padding = usize::try_from(packet.trim_end.get())
                                .unwrap_or(usize::MAX)
                                .min(buffer.frames());
                            self.samples
                                .truncate((buffer.frames() - padding) * channels);
                        }
                        let frames = self.samples.len() / channels;
                        let end = ogg.frame_at(ogg.read_ts);
                        let start = end.saturating_sub_unsigned(frames as u64);
                        let before = |frame: i64| {
                            usize::try_from(frame.saturating_sub(start))
                                .unwrap_or(0)
                                .min(frames)
                        };
                        let priming = before(ogg.link_start);
                        self.decoded_frames += (frames - priming) as u64;
                        self.samples
                            .drain(..priming.max(before(ogg.target)) * channels);
                        if self.samples.is_empty() {
                            continue;
                        }
                        return Ok(Some(Block {
                            samples: &self.samples,
                            channels,
                            sample_rate: self.info.sample_rate_hz,
                        }));
                    }
                    let frames = buffer.frames() as u64;
                    self.decoded_frames += frames;
                    if self.skip_frames > 0 {
                        let drop = self.skip_frames.min(frames);
                        self.skip_frames -= drop;
                        #[allow(clippy::cast_possible_truncation, reason = "at most one block")]
                        self.samples.drain(..drop as usize * channels);
                        if self.samples.is_empty() {
                            continue;
                        }
                    }
                    return Ok(Some(Block {
                        samples: &self.samples,
                        channels,
                        sample_rate: self.info.sample_rate_hz,
                    }));
                }
                Err(SymphoniaError::DecodeError(_) | SymphoniaError::IoError(_)) => {
                    consecutive_errors += 1;
                    self.skipped_packets += 1;
                    if consecutive_errors > MAX_CONSECUTIVE_DECODE_ERRORS {
                        return Err(self.corrupt("too many undecodable packets"));
                    }
                }
                Err(err) => return Err(decode_error(&self.path, &err)),
            }
        }
    }

    fn corrupt(&self, message: &str) -> AudioError {
        AudioError::Decode {
            path: self.path.clone(),
            message: message.into(),
        }
    }
}

fn classify(codec: symphonia::core::codecs::audio::AudioCodecId, container: &str) -> AudioFormat {
    if codec == CODEC_ID_FLAC {
        AudioFormat::Flac
    } else if codec == CODEC_ID_ALAC {
        AudioFormat::Alac
    } else if [CODEC_ID_MP3, CODEC_ID_MP2, CODEC_ID_MP1].contains(&codec) {
        AudioFormat::Mp3
    } else if codec == CODEC_ID_AAC {
        AudioFormat::Aac
    } else if codec == CODEC_ID_OPUS {
        AudioFormat::Opus
    } else if codec == CODEC_ID_VORBIS {
        AudioFormat::Vorbis
    } else {
        // Every other codec symphonia is built with here is PCM, so the
        // container decides.
        match container {
            "wave" => AudioFormat::Wav,
            "aiff" => AudioFormat::Aiff,
            _ => AudioFormat::Other,
        }
    }
}

fn decode_error(path: &Path, err: &SymphoniaError) -> AudioError {
    match err {
        SymphoniaError::Unsupported(what) => AudioError::UnsupportedCodec {
            path: path.to_path_buf(),
            reason: format!("unsupported {what}"),
        },
        other => AudioError::Decode {
            path: path.to_path_buf(),
            message: other.to_string(),
        },
    }
}
