//! End-to-end tests for native Symphonia Opus and Vorbis decoding, seeking,
//! metadata reading, content hashing, and companion transcoding without ffmpeg
//! fallback (the exact decode path used on Android).

use std::path::{Path, PathBuf};

use overtone_audio::analysis::{AnalysisOptions, Decoder, analyze};
use overtone_audio::hash::hash_payload;
use overtone_audio::tags::read_metadata;
use overtone_model::AudioFormat;

fn ffmpeg_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../ffmpeg/tests/fixtures")
        .join(name)
}

#[test]
fn decodes_and_seeks_opus_natively_without_ffmpeg() {
    let path = ffmpeg_fixture("opus.ogg");
    assert!(path.is_file(), "missing fixture {}", path.display());

    let mut decoder = Decoder::open(&path).expect("native symphonia-opus decode");
    let info = decoder.info().clone();
    assert_eq!(info.format, AudioFormat::Opus);
    assert_eq!(info.sample_rate_hz, 48_000);
    assert!(info.channels >= 1);

    let mut total_frames = 0_u64;
    let mut peak = 0.0_f32;
    while let Some(block) = decoder.next_block().expect("decode block") {
        total_frames += (block.samples.len() / block.channels) as u64;
        for &s in block.samples {
            assert!(s.is_finite(), "non-finite sample from opus decoder");
            peak = peak.max(s.abs());
        }
    }
    assert!(total_frames > 10_000, "decoded only {total_frames} frames");
    assert!(peak > 0.05, "decoded opus audio was silent (peak={peak})");

    // Seek to 250 ms (12,000 frames at 48 kHz) and verify remaining audio decodes cleanly.
    decoder.seek_to_frame(12_000).expect("seek opus");
    let mut after_seek = 0_u64;
    while let Some(block) = decoder.next_block().expect("decode after seek") {
        after_seek += (block.samples.len() / block.channels) as u64;
    }
    assert!(
        after_seek > 4_000 && after_seek < total_frames,
        "unexpected post-seek frame count: {after_seek} (total {total_frames})"
    );
}

#[test]
fn decodes_and_seeks_vorbis_natively_without_ffmpeg() {
    let path = ffmpeg_fixture("vorbis.ogg");
    assert!(path.is_file(), "missing fixture {}", path.display());

    let mut decoder = Decoder::open(&path).expect("native symphonia vorbis decode");
    let info = decoder.info().clone();
    assert_eq!(info.format, AudioFormat::Vorbis);
    assert!(info.sample_rate_hz >= 44_100);
    assert!(info.channels >= 1);

    let mut total_frames = 0_u64;
    let mut peak = 0.0_f32;
    while let Some(block) = decoder.next_block().expect("decode block") {
        total_frames += (block.samples.len() / block.channels) as u64;
        for &s in block.samples {
            assert!(s.is_finite(), "non-finite sample from vorbis decoder");
            peak = peak.max(s.abs());
        }
    }
    assert!(total_frames > 10_000, "decoded only {total_frames} frames");
    assert!(peak > 0.05, "decoded vorbis audio was silent (peak={peak})");

    decoder.seek_to_frame(10_000).expect("seek vorbis");
    let mut after_seek = 0_u64;
    while let Some(block) = decoder.next_block().expect("decode after seek") {
        after_seek += (block.samples.len() / block.channels) as u64;
    }
    assert!(
        after_seek > 4_000 && after_seek < total_frames,
        "unexpected post-seek frame count: {after_seek} (total {total_frames})"
    );
}

#[test]
fn reads_metadata_hashes_and_analyzes_opus_and_vorbis_without_ffmpeg() {
    for (name, expected_format) in [
        ("opus.ogg", AudioFormat::Opus),
        ("vorbis.ogg", AudioFormat::Vorbis),
    ] {
        let path = ffmpeg_fixture(name);

        let meta = read_metadata(&path).unwrap_or_else(|e| panic!("{name} metadata: {e}"));
        assert_eq!(meta.properties.format, Some(expected_format), "{name}");
        assert!(meta.properties.duration_ms.is_some_and(|d| d > 0), "{name}");

        let hashed = hash_payload(&path).unwrap_or_else(|e| panic!("{name} hash: {e}"));
        assert_eq!(hashed.format, Some(expected_format), "{name}");
        assert!(hashed.payload_len > 0, "{name}");

        let outcome = analyze(
            &path,
            &AnalysisOptions {
                fallback: None,
                ..AnalysisOptions::default()
            },
        )
        .unwrap_or_else(|e| panic!("{name} analyze: {e}"));
        assert_eq!(outcome.stream.format, expected_format, "{name}");
        assert!(!outcome.decoded_by_ffmpeg, "{name} should not need ffmpeg");
    }
}
