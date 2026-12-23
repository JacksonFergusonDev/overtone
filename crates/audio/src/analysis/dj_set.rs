//! Read-only chapters and signal measurements for long-form DJ recordings.

use std::path::Path;

use overtone_ffmpeg::Ffmpeg;
use overtone_model::{SetAnalysis, SetChapter, SetStereo};
use symphonia::core::meta::{ChapterGroup, ChapterGroupItem, RawValue, StandardTag, Tag};

use super::decode::{Decoder, StreamInfo, probe};
use super::source::Source;
use super::waveform::WaveformBuilder;
use crate::AudioError;
use crate::tags::read_metadata;

#[derive(Debug, Default)]
pub struct SetTags {
    pub chapters: Vec<SetChapter>,
    pub source_url: Option<String>,
    pub description: Option<String>,
}

pub fn read_set_tags(path: &Path) -> SetTags {
    let Ok(mut reader) = probe(path) else {
        return SetTags::default();
    };
    let mut tags = SetTags::default();
    if let Some(chapters) = reader.chapters() {
        collect_chapters(chapters, &mut tags.chapters);
    }
    if tags.chapters.is_empty() && reader.format_info().short_name == "isomp4" {
        tags.chapters = mp4::chapters(path).unwrap_or_default();
    }
    if let Some(revision) = reader.metadata().current() {
        let mut comment_url = None;
        for tag in revision.media.tags.iter().chain(
            revision
                .per_track
                .iter()
                .flat_map(|track| &track.metadata.tags),
        ) {
            let Some(value) = text(tag) else { continue };
            match tag_name(tag).to_ascii_lowercase().as_str() {
                "purl" if safe_source_url(value) => tags.source_url = Some(value.to_owned()),
                // `desc` is cut short in some M4A files that hold it all in `ldes`.
                "synopsis" | "description" | "desc" | "ldes"
                    if tags
                        .description
                        .as_ref()
                        .is_none_or(|known| known.len() < value.len()) =>
                {
                    tags.description = Some(value.to_owned());
                }
                _ if matches!(tag.std, Some(StandardTag::Comment(_))) && safe_source_url(value) => {
                    comment_url = Some(value.to_owned());
                }
                _ => {}
            }
        }
        // Downloaders put the page address in the comment too, and M4A files
        // often have only that copy.
        tags.source_url = tags.source_url.or(comment_url);
    }
    tags.chapters
        .retain(|chapter| chapter.start_sec.is_finite() && chapter.start_sec >= 0.0);
    tags.chapters
        .sort_by(|a, b| a.start_sec.total_cmp(&b.start_sec));
    tags.chapters
        .dedup_by(|a, b| a.start_sec.total_cmp(&b.start_sec).is_eq());
    tags
}

fn safe_source_url(url: &str) -> bool {
    url.starts_with("https://") && !url.contains(char::is_whitespace)
}

/// The field a tag holds. MP3 keeps custom names in the description of a
/// `TXXX` frame, and M4A puts a namespace before them.
fn tag_name(tag: &Tag) -> &str {
    if tag.raw.key.eq_ignore_ascii_case("TXXX") {
        return tag
            .raw
            .sub_fields
            .iter()
            .flatten()
            .find_map(|sub| match &sub.value {
                RawValue::String(name) if sub.field == "DESCRIPTION" => Some(name.trim()),
                _ => None,
            })
            .unwrap_or_default();
    }
    tag.raw
        .key
        .strip_prefix("com.apple.iTunes:")
        .unwrap_or(&tag.raw.key)
}

fn text(tag: &Tag) -> Option<&str> {
    if let RawValue::String(value) = &tag.raw.value {
        let value = value.trim();
        return (!value.is_empty()).then_some(value);
    }
    None
}

fn collect_chapters(group: &ChapterGroup, chapters: &mut Vec<SetChapter>) {
    for item in &group.items {
        match item {
            ChapterGroupItem::Group(group) => collect_chapters(group, chapters),
            ChapterGroupItem::Chapter(chapter) => {
                let title = chapter.tags.iter().find_map(|tag| {
                    (matches!(
                        tag.std,
                        Some(StandardTag::ChapterTitle(_) | StandardTag::TrackTitle(_))
                    ) || tag.raw.key.eq_ignore_ascii_case("title"))
                    .then(|| text(tag))
                    .flatten()
                });
                chapters.push(SetChapter {
                    start_sec: chapter.start_time.as_secs_f64(),
                    title: title.unwrap_or_default().to_owned(),
                });
            }
        }
    }
}

mod mp4;

/// Sample a small part of each bucket for a fast overview of an uncached set.
pub fn preview_waveform(path: &Path) -> Result<Option<Vec<[f32; 2]>>, AudioError> {
    const BUCKETS: u16 = 120;

    let mut decoder = match Decoder::open(path) {
        Ok(decoder) => decoder,
        // Needs ffmpeg, which only the full analysis uses.
        Err(AudioError::UnsupportedCodec { .. }) => return Ok(None),
        Err(err) => return Err(err),
    };
    let rate = decoder.info().sample_rate_hz;
    if rate < 20 {
        return Ok(None);
    }
    let Some(frames) = decoder
        .info()
        .frames_hint
        .filter(|&frames| frames > 60 * u64::from(rate))
    else {
        return Ok(None);
    };
    let sample_frames = rate / 20;
    let mut waveform = Vec::with_capacity(usize::from(BUCKETS));
    let half_bucket = frames / u64::from(2 * BUCKETS);
    for bucket in 0..BUCKETS {
        let middle = half_bucket * u64::from(2 * bucket + 1);
        if !decoder.seek_for_preview(middle.saturating_sub(u64::from(sample_frames / 2)))? {
            return Ok(None);
        }

        let mut remaining = sample_frames as usize;
        let mut low = 0.0_f32;
        let mut high = 0.0_f32;
        while remaining > 0 {
            let Some(block) = decoder.next_block()? else {
                return Ok(None);
            };
            let count = remaining.min(block.samples.len() / block.channels);
            for &sample in &block.samples[..count * block.channels] {
                low = low.min(sample);
                high = high.max(sample);
            }
            remaining -= count;
        }
        waveform.push([low.max(-1.0), high.min(1.0)]);
    }
    Ok(Some(waveform))
}

/// Decode once, keeping bounded waveform peaks and accumulated signal
/// measurements. These describe the recording, without assuming its origin.
pub fn analyze_set(path: &Path, fallback: Option<&Ffmpeg>) -> Result<SetAnalysis, AudioError> {
    let mut source = match Decoder::open(path) {
        Ok(decoder) => Source::Symphonia(decoder),
        Err(err) => Source::ffmpeg(fallback.ok_or(err)?, path)?,
    };
    let rate = f64::from(source.info().sample_rate_hz);
    let channels = usize::from(source.info().channels);
    let lowpass = 1.0 - (-std::f64::consts::TAU * 120.0 / rate).exp();
    let mut waveform = WaveformBuilder::with_bucket_limit(12_000);
    let mut low = vec![0.0; channels];
    let mut power = 0.0;
    let mut bass_power = 0.0;
    let mut side_power = 0.0;
    let mut full_scale = 0_u64;
    let full_scale_level = full_scale_level(path, source.info());
    while let Some(block) = source.next_block()? {
        for frame in block.samples.chunks_exact(channels) {
            let mut min = 0.0_f32;
            let mut max = 0.0_f32;
            for (sample, previous) in frame.iter().copied().zip(&mut low) {
                min = min.min(sample);
                max = max.max(sample);
                let s = f64::from(sample);
                *previous += lowpass * (s - *previous);
                power += s * s;
                bass_power += *previous * *previous;
                full_scale += u64::from(s.abs() >= full_scale_level);
            }
            if let [left, right] = frame {
                side_power += 0.5 * (f64::from(*left) - f64::from(*right)).powi(2);
            }
            waveform.push(min, max);
        }
    }
    let frames = source.decoded_frames();
    if frames == 0 {
        return Err(AudioError::Decode {
            path: path.to_path_buf(),
            message: "no audio samples".to_owned(),
        });
    }
    let stereo_difference_db =
        (channels == 2 && power > 0.0).then(|| 10.0 * (side_power / power).max(1e-12).log10());
    Ok(SetAnalysis {
        duration_sec: frames as f64 / rate,
        waveform: waveform.finish().buckets,
        stereo: stereo_class(channels, stereo_difference_db),
        full_scale_percent: 100.0 * full_scale as f64 / (frames as f64 * channels as f64),
        bass_percent: if power > 0.0 {
            100.0 * bass_power / power
        } else {
            0.0
        },
        stereo_difference_db,
        skipped_packets: source.skipped_packets(),
    })
}

/// The level of a full-scale sample. The largest positive integer sample
/// decodes to just under 1.0, by one step of the file's bit depth.
fn full_scale_level(path: &Path, info: &StreamInfo) -> f64 {
    if !info.format.is_lossless() {
        return 1.0;
    }
    info.bits_per_sample
        .or_else(|| {
            // The decoder doesn't report a depth for Apple Lossless.
            read_metadata(path)
                .ok()?
                .properties
                .bit_depth
                .map(u32::from)
        })
        .filter(|bits| (2..=64).contains(bits))
        .map_or(1.0, |bits| 1.0 - (-(f64::from(bits) - 1.0)).exp2())
}

fn stereo_class(channels: usize, side_db: Option<f64>) -> SetStereo {
    if channels == 1 {
        return SetStereo::Mono;
    }
    match side_db {
        Some(db) if db <= -45.0 => SetStereo::NearMono,
        Some(db) if db < -24.0 => SetStereo::Narrow,
        Some(_) => SetStereo::Stereo,
        None => SetStereo::Unclassified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::meta::Chapter;
    use symphonia::core::units::Time;

    #[test]
    fn preserves_standard_chapter_titles_and_times() {
        let title = "Producer – Unreleased ID";
        let mut out = Vec::new();
        collect_chapters(
            &ChapterGroup {
                tags: vec![],
                visuals: vec![],
                items: vec![ChapterGroupItem::Chapter(Chapter {
                    start_time: Time::try_new(3923, 250_000_000).unwrap(),
                    end_time: None,
                    start_byte: None,
                    end_byte: None,
                    tags: vec![Tag::new_from_parts(
                        "NAME",
                        title,
                        Some(StandardTag::ChapterTitle(title.to_owned().into())),
                    )],
                    visuals: vec![],
                })],
            },
            &mut out,
        );
        assert_eq!(
            out,
            [SetChapter {
                start_sec: 3923.25,
                title: title.to_owned()
            }]
        );
    }

    #[test]
    fn samples_peaks_across_a_long_recording() {
        use overtone_testkit::{Fixture, Signal, write_samples};

        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("long.wav");
        let signal = Signal {
            sample_rate: 8000,
            channels: 1,
            seconds: 61.0,
            ..Signal::cd(3000.0)
        };
        let samples: Vec<f32> = (0..8000 * 61)
            .map(|frame| {
                let amplitude = if frame < 8000 * 30 { 0.125 } else { 0.5 };
                if frame % 32 < 16 {
                    amplitude
                } else {
                    -amplitude
                }
            })
            .collect();
        write_samples(&path, &samples, &signal, Fixture::Wav { bits: 16 }).unwrap();
        let preview = preview_waveform(&path).unwrap().unwrap();
        assert_eq!(preview.len(), 120);
        assert!(
            preview[..55]
                .iter()
                .all(|[low, high]| *low > -0.15 && *high < 0.15)
        );
        assert!(
            preview[65..]
                .iter()
                .all(|[low, high]| *low < -0.45 && *high > 0.45)
        );
    }

    #[test]
    fn counts_the_largest_integer_samples_as_full_scale() {
        use overtone_testkit::{Fixture, Signal, write_samples};

        let temp = tempfile::tempdir().unwrap();
        let signal = Signal {
            channels: 1,
            seconds: 1.0,
            ..Signal::cd(3000.0)
        };
        // A quarter of the samples sit at each peak, the rest just below.
        let samples: Vec<f32> = [1.0, 0.99, -1.0, -0.99]
            .into_iter()
            .cycle()
            .take(44_100)
            .collect();
        for (name, fixture) in [
            ("16.wav", Fixture::Wav { bits: 16 }),
            ("24.wav", Fixture::Wav { bits: 24 }),
            ("float.wav", Fixture::Wav { bits: 32 }),
            ("16.flac", Fixture::Flac { bits: 16 }),
        ] {
            let path = temp.path().join(name);
            write_samples(&path, &samples, &signal, fixture).unwrap();
            let report = analyze_set(&path, None).unwrap();
            assert!(
                (report.full_scale_percent - 50.0).abs() < 0.01,
                "{name}: {}",
                report.full_scale_percent
            );
        }
    }

    #[test]
    fn identifies_channel_layout_and_dual_mono_separately() {
        assert_eq!(stereo_class(1, None), SetStereo::Mono);
        assert_eq!(stereo_class(2, Some(-64.0)), SetStereo::NearMono);
        assert_eq!(stereo_class(2, Some(-30.0)), SetStereo::Narrow);
        assert_eq!(stereo_class(2, Some(-11.0)), SetStereo::Stereo);
    }
}
