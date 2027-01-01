//! What the verdict rules saw for one file, saved so that a change to the
//! rules can be measured on thousands of files without decoding them again.
//! `examples/detector_bench.rs` writes and reads these; nothing in the app
//! uses them.
//!
//! A record holds the spectral summaries, the frame-grid search's result, and
//! the model's opinion. [`SpectralRecord::rejudge`] runs today's rules over
//! them. It reproduces the analysis only while the change is in `verdict.rs`
//! or `second_opinion.rs`: a new measurement needs the audio again.

use std::io::{self, Read, Write};

use overtone_model::{AudioFormat, MaybeKnown, ModelOpinion, QualityReport, ReviewStatus};

use super::frame_grid::{FrameGrid, FrameGridCheck, LossyCodec};
use super::spectrum::Summary;
use super::{ANALYZER_VERSION, Analysis, second_opinion, verdict};

const MAGIC: &[u8; 4] = b"OTSR";
const FORMAT_VERSION: u8 = 3;

/// The inputs of the verdict rules for one file.
#[derive(Debug, Clone)]
pub struct SpectralRecord {
    format: AudioFormat,
    bitrate_kbps: Option<u32>,
    lame_lowpass_hz: Option<u32>,
    frame_grid: FrameGridCheck,
    summary: Summary,
    model: Option<ModelOpinion>,
}

impl SpectralRecord {
    pub fn new(analysis: &Analysis) -> Self {
        Self {
            format: analysis.stream.format,
            bitrate_kbps: analysis.features.bitrate_kbps,
            lame_lowpass_hz: analysis.features.lame_lowpass_hz,
            frame_grid: analysis.features.frame_grid.clone(),
            summary: analysis.summary.clone(),
            model: analysis.report.model.clone(),
        }
    }

    /// Today's verdict for the recorded measurements, without the note about
    /// zero-padded samples.
    pub fn rejudge(&self) -> QualityReport {
        let judgement = verdict::judge(
            &self.summary,
            &verdict::Context {
                format: self.format,
                sample_rate: self.summary.sample_rate,
                bitrate_kbps: self.bitrate_kbps,
                frame_grid: self.frame_grid.clone(),
                lame_lowpass_hz: self.lame_lowpass_hz,
            },
        );
        let mut report = QualityReport {
            verdict: judgement.verdict,
            cutoff_hz: judgement.cutoff_hz,
            confidence: judgement.confidence,
            reason: Some(judgement.reason),
            analyzer_version: ANALYZER_VERSION,
            analyzed_at: 0,
            review: ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: Some(judgement.verdict),
            spectral_confidence: judgement.confidence,
            model: None,
            bit_depth_padded: false,
        };
        if let Some(opinion) = self.model.clone() {
            second_opinion::combine(&mut report, opinion, self.summary.sample_rate);
        }
        report
    }

    /// Writes the record under `key`, which [`Self::read`] returns with it.
    pub fn write(&self, key: &str, out: &mut impl Write) -> io::Result<()> {
        out.write_all(MAGIC)?;
        out.write_all(&[FORMAT_VERSION, format_code(self.format)])?;
        write_text(out, key)?;
        write_u32(out, self.bitrate_kbps.unwrap_or(0))?;
        write_u32(out, self.lame_lowpass_hz.unwrap_or(0))?;
        match &self.frame_grid {
            FrameGridCheck::NotRun => out.write_all(&[0])?,
            FrameGridCheck::Searched {
                segments,
                strongest,
            } => {
                out.write_all(&[1])?;
                write_u32(out, *segments)?;
                match strongest {
                    None => out.write_all(&[0])?,
                    Some(grid) => {
                        out.write_all(&[1, u8::from(grid.codec == LossyCodec::Aac)])?;
                        write_u32(out, grid.phase)?;
                        write_u32(out, grid.hits)?;
                        write_f32(out, grid.zero_share)?;
                        write_f32(out, grid.control_share)?;
                        write_u32(out, grid.resampled_to_hz.unwrap_or(0))?;
                    }
                }
            }
        }
        write_u32(out, self.summary.sample_rate)?;
        write_f32(out, self.summary.bin_hz)?;
        write_f32(out, self.summary.band_hz)?;
        write_f32(out, self.summary.active_seconds)?;
        write_floats(out, &self.summary.mean_db)?;
        write_floats(out, &self.summary.hold_db)?;
        match &self.model {
            None => out.write_all(&[0]),
            Some(model) => {
                out.write_all(&[1])?;
                write_text(out, &model.model)?;
                write_f32(out, model.transcode_probability)?;
                write_text(out, model.encoder.as_ref().map_or("", MaybeKnown::as_str))?;
                write_f32(out, model.bitrate_kbps.unwrap_or(-1.0))
            }
        }
    }

    /// The next record and its key, or `None` at the end of `input`.
    pub fn read(input: &mut impl Read) -> io::Result<Option<(String, Self)>> {
        let mut magic = [0; 4];
        match input.read_exact(&mut magic) {
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
            other => other?,
        }
        if &magic != MAGIC || read_u8(input)? != FORMAT_VERSION {
            return Err(invalid("not a spectral record"));
        }
        let format = format_from(read_u8(input)?)?;
        let key = read_text(input)?;
        let bitrate_kbps = Some(read_u32(input)?).filter(|&kbps| kbps > 0);
        let lame_lowpass_hz = Some(read_u32(input)?).filter(|&hz| hz > 0);
        let frame_grid = if read_u8(input)? == 0 {
            FrameGridCheck::NotRun
        } else {
            let segments = read_u32(input)?;
            let strongest = if read_u8(input)? == 0 {
                None
            } else {
                let codec = if read_u8(input)? == 0 {
                    LossyCodec::Mp3
                } else {
                    LossyCodec::Aac
                };
                Some(FrameGrid {
                    codec,
                    phase: read_u32(input)?,
                    hits: read_u32(input)?,
                    hit_times_sec: Vec::new(),
                    zero_share: read_f32(input)?,
                    control_share: read_f32(input)?,
                    resampled_to_hz: Some(read_u32(input)?).filter(|&hz| hz > 0),
                })
            };
            FrameGridCheck::Searched {
                segments,
                strongest,
            }
        };
        let summary = Summary {
            sample_rate: read_u32(input)?,
            bin_hz: read_f32(input)?,
            band_hz: read_f32(input)?,
            active_seconds: read_f32(input)?,
            mean_db: read_floats(input)?,
            hold_db: read_floats(input)?,
        };
        let model = if read_u8(input)? == 0 {
            None
        } else {
            let model = read_text(input)?;
            let transcode_probability = read_f32(input)?;
            let encoder = Some(read_text(input)?)
                .filter(|text| !text.is_empty())
                .map(MaybeKnown::from_name);
            let bitrate = read_f32(input)?;
            Some(ModelOpinion {
                model,
                transcode_probability,
                encoder,
                bitrate_kbps: (bitrate >= 0.0).then_some(bitrate),
            })
        };
        Ok(Some((
            key,
            Self {
                format,
                bitrate_kbps,
                lame_lowpass_hz,
                frame_grid,
                summary,
                model,
            },
        )))
    }
}

const FORMATS: [AudioFormat; 9] = [
    AudioFormat::Mp3,
    AudioFormat::Flac,
    AudioFormat::Wav,
    AudioFormat::Aiff,
    AudioFormat::Aac,
    AudioFormat::Alac,
    AudioFormat::Opus,
    AudioFormat::Vorbis,
    AudioFormat::Other,
];

fn format_code(format: AudioFormat) -> u8 {
    FORMATS
        .iter()
        .position(|&other| other == format)
        .and_then(|index| u8::try_from(index).ok())
        .unwrap_or(u8::MAX)
}

fn format_from(code: u8) -> io::Result<AudioFormat> {
    FORMATS
        .get(usize::from(code))
        .copied()
        .ok_or_else(|| invalid("unknown audio format"))
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn write_u32(out: &mut impl Write, value: u32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn write_f32(out: &mut impl Write, value: f32) -> io::Result<()> {
    out.write_all(&value.to_le_bytes())
}

fn write_floats(out: &mut impl Write, values: &[f32]) -> io::Result<()> {
    write_u32(
        out,
        u32::try_from(values.len()).map_err(|_| invalid("too long"))?,
    )?;
    values.iter().try_for_each(|&value| write_f32(out, value))
}

fn write_text(out: &mut impl Write, text: &str) -> io::Result<()> {
    write_u32(
        out,
        u32::try_from(text.len()).map_err(|_| invalid("too long"))?,
    )?;
    out.write_all(text.as_bytes())
}

fn read_u8(input: &mut impl Read) -> io::Result<u8> {
    let mut byte = [0];
    input.read_exact(&mut byte)?;
    Ok(byte[0])
}

fn read_u32(input: &mut impl Read) -> io::Result<u32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(u32::from_le_bytes(bytes))
}

fn read_f32(input: &mut impl Read) -> io::Result<f32> {
    let mut bytes = [0; 4];
    input.read_exact(&mut bytes)?;
    Ok(f32::from_le_bytes(bytes))
}

/// Largest list or string a record may declare, well above the 16,385 bins of
/// a 192 kHz spectrum, so a damaged file can't ask for gigabytes.
const MAX_LEN: u32 = 1 << 20;

fn read_len(input: &mut impl Read) -> io::Result<usize> {
    let len = read_u32(input)?;
    if len > MAX_LEN {
        return Err(invalid("record too long"));
    }
    usize::try_from(len).map_err(|_| invalid("record too long"))
}

fn read_floats(input: &mut impl Read) -> io::Result<Vec<f32>> {
    let len = read_len(input)?;
    (0..len).map(|_| read_f32(input)).collect()
}

fn read_text(input: &mut impl Read) -> io::Result<String> {
    let len = read_len(input)?;
    let mut bytes = vec![0; len];
    input.read_exact(&mut bytes)?;
    String::from_utf8(bytes).map_err(|_| invalid("not UTF-8"))
}

#[cfg(test)]
mod tests {
    use overtone_model::SourceCodec;

    use super::*;

    fn record() -> SpectralRecord {
        SpectralRecord {
            format: AudioFormat::Flac,
            bitrate_kbps: None,
            lame_lowpass_hz: None,
            frame_grid: FrameGridCheck::Searched {
                segments: 12,
                strongest: Some(FrameGrid {
                    codec: LossyCodec::Aac,
                    phase: 961,
                    hits: 11,
                    hit_times_sec: Vec::new(),
                    zero_share: 0.4,
                    control_share: 0.01,
                    resampled_to_hz: Some(48_000),
                }),
            },
            summary: Summary {
                sample_rate: 44_100,
                bin_hz: 22_050.0 / 1024.0,
                mean_db: (0..=1024).map(|b| -(b as f32) / 20.0).collect(),
                band_hz: 250.0,
                hold_db: (0..88).map(|b| -(b as f32) / 4.0).collect(),
                active_seconds: 60.0,
            },
            model: Some(ModelOpinion {
                model: "lossprint 1.0".into(),
                transcode_probability: 0.93,
                encoder: Some(SourceCodec::Aac.into()),
                bitrate_kbps: Some(256.0),
            }),
        }
    }

    #[test]
    fn a_record_read_back_judges_the_same() {
        let original = record();
        let mut bytes = Vec::new();
        original.write("one", &mut bytes).expect("write");
        original.write("two", &mut bytes).expect("write");
        let mut input = bytes.as_slice();
        let (key, read) = SpectralRecord::read(&mut input)
            .expect("read")
            .expect("one");
        assert_eq!(key, "one");
        assert_eq!(read.rejudge(), original.rejudge());
        assert_eq!(read.frame_grid, original.frame_grid);
        let (key, _) = SpectralRecord::read(&mut input)
            .expect("read")
            .expect("two");
        assert_eq!(key, "two");
        assert!(SpectralRecord::read(&mut input).expect("end").is_none());
    }

    #[test]
    fn a_damaged_record_is_an_error() {
        let mut bytes = Vec::new();
        record().write("one", &mut bytes).expect("write");
        let truncated = &bytes[..bytes.len() / 2];
        assert!(SpectralRecord::read(&mut &truncated[..]).is_err());
        assert!(SpectralRecord::read(&mut &b"not a record"[..]).is_err());
    }
}
