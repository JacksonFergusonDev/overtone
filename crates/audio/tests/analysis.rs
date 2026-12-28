//! Spectral analysis on deterministic synthetic fixtures and three small
//! real lossy encodes.
//!
//! Synthetic fixtures are written to temporary folders by overtone-testkit.
//! The checked-in files in `tests/fixtures/` (about 180 KB) were made once
//! from 2.5 s of ffmpeg pink noise (`anoisesrc=color=pink:amplitude=0.25:
//! seed=7`, stereo, 16-bit 44.1 kHz) with LAME 4.0 and macOS afconvert:
//!
//! - `noise-128k.mp3`: `lame -b 128 src.wav`
//! - `noise-320k-from-128k.mp3`: the 128 kbps file decoded with
//!   `lame --decode` and re-encoded with `lame -b 320`
//! - `noise-aac-128k.m4a`: `afconvert -f m4af -d aac -b 128000 src.wav`

use std::path::{Path, PathBuf};

use overtone_audio::AudioError;
use overtone_audio::analysis::dj_set::preview_waveform;
use overtone_audio::analysis::frame_grid::{FrameGridCheck, LossyCodec};
use overtone_audio::analysis::{
    ANALYZER_VERSION, Analysis, AnalysisOptions, Decoder, SpectrogramOptions, WAVEFORM_BUCKETS,
    analyze,
};
use overtone_model::{AudioFormat, QualityVerdict, ReviewStatus};
use overtone_testkit::{Fixture, Rolloff, Signal, SignalKind, TempLibrary, write_samples};

fn run(temp: &TempLibrary, name: &str, signal: &Signal, fixture: Fixture) -> Analysis {
    let path = temp.add_fixture(name, signal, fixture);
    analyze(&path, &AnalysisOptions::default()).expect("analyze")
}

fn flac(temp: &TempLibrary, name: &str, signal: &Signal) -> Analysis {
    run(temp, name, signal, Fixture::Flac { bits: 16 })
}

fn verdict(analysis: &Analysis) -> QualityVerdict {
    analysis.report.verdict
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn decode_all(path: &Path) -> (Vec<f32>, u32, u16) {
    let mut decoder = Decoder::open(path).expect("open");
    let mut samples = Vec::new();
    let mut channels = 0;
    while let Some(block) = decoder.next_block().expect("decode") {
        channels = block.channels;
        samples.extend_from_slice(block.samples);
    }
    (
        samples,
        decoder.info().sample_rate_hz,
        u16::try_from(channels).expect("channels"),
    )
}

/// Decodes a lossy fixture and rewraps it as 16-bit FLAC: a fake lossless file.
fn rewrap_as_flac(temp: &TempLibrary, source: &Path, name: &str) -> PathBuf {
    let (samples, sample_rate, channels) = decode_all(source);
    let signal = Signal {
        sample_rate,
        channels,
        ..Signal::noise(22_050.0)
    };
    let path = temp.music_dir().join(format!("{name}.flac"));
    write_samples(&path, &samples, &signal, Fixture::Flac { bits: 16 }).expect("write flac");
    path
}

#[test]
fn full_band_cd_flac_passes() {
    let temp = TempLibrary::new();
    let analysis = flac(&temp, "full", &Signal::noise(22_050.0));
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Pass,
        "{:?}",
        analysis.report
    );
    let report = &analysis.report;
    assert!(report.confidence.expect("confidence") > 0.8);
    assert_eq!(report.analyzer_version, ANALYZER_VERSION);
    assert_eq!(report.review, ReviewStatus::Unreviewed);
    assert!(report.analyzed_at > 0);
    assert_eq!(analysis.stream.format, AudioFormat::Flac);
    assert_eq!(analysis.sample_rate_hz, 44_100);
}

#[test]
fn hard_16_khz_wall_in_flac_is_suspect() {
    let temp = TempLibrary::new();
    let analysis = flac(&temp, "c16", &Signal::noise(16_000.0));
    assert_eq!(verdict(&analysis), QualityVerdict::Suspect);
    let cutoff = analysis.report.cutoff_hz.expect("cutoff");
    assert!((cutoff - 16_000.0).abs() <= 150.0, "cutoff {cutoff}");
    let reason = analysis.report.reason.expect("reason");
    assert!(
        reason.contains("16.0 kHz") && reason.contains("dB/oct"),
        "{reason}"
    );
    assert!(reason.contains("128 kbps"), "{reason}");
}

#[test]
fn hard_19_khz_wall_is_suspect_or_warning() {
    let temp = TempLibrary::new();
    let analysis = flac(&temp, "c19", &Signal::noise(19_000.0));
    assert!(
        matches!(
            verdict(&analysis),
            QualityVerdict::Suspect | QualityVerdict::Warning
        ),
        "{:?}",
        analysis.report
    );
}

#[test]
fn wall_at_20_5_khz_is_only_a_warning() {
    let temp = TempLibrary::new();
    let analysis = flac(&temp, "c205", &Signal::noise(20_500.0));
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Warning,
        "{:?}",
        analysis.report
    );
}

#[test]
fn gentle_roll_off_is_never_suspect() {
    let temp = TempLibrary::new();
    for (name, start_hz, db_per_octave) in [
        ("gentle", 15_000.0, 12.0),
        // A steep analog-style filter: 60 dB down by 20 kHz, but no cliff.
        ("dull", 10_000.0, 60.0),
    ] {
        let signal = Signal {
            rolloff: Some(Rolloff {
                start_hz,
                db_per_octave,
            }),
            ..Signal::noise(22_050.0)
        };
        let analysis = flac(&temp, name, &signal);
        assert_ne!(
            verdict(&analysis),
            QualityVerdict::Suspect,
            "{name}: {:?}",
            analysis.report
        );
    }
}

#[test]
fn hires_container_with_cd_band_content_is_suspect() {
    let temp = TempLibrary::new();
    let analysis = run(
        &temp,
        "fake-hires",
        &Signal::hires(20_000.0),
        Fixture::Flac { bits: 24 },
    );
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
    assert!(
        analysis
            .report
            .reason
            .expect("reason")
            .contains("upsampled")
    );
}

#[test]
fn genuine_hires_passes() {
    let temp = TempLibrary::new();
    let analysis = run(
        &temp,
        "hires",
        &Signal::hires(48_000.0),
        Fixture::Flac { bits: 24 },
    );
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Pass,
        "{:?}",
        analysis.report
    );
    assert_eq!(analysis.sample_rate_hz, 96_000);
}

#[test]
fn near_silent_and_bass_only_tracks_are_inconclusive() {
    let temp = TempLibrary::new();
    let quiet = Signal {
        amplitude: 0.0003,
        ..Signal::noise(22_050.0)
    };
    assert_eq!(
        verdict(&flac(&temp, "quiet", &quiet)),
        QualityVerdict::Inconclusive
    );
    let bass = flac(&temp, "bass", &Signal::noise(9_000.0));
    assert_eq!(
        verdict(&bass),
        QualityVerdict::Inconclusive,
        "{:?}",
        bass.report
    );
    assert!(bass.report.confidence.is_none());
}

#[test]
fn sparse_treble_is_not_suspect() {
    let temp = TempLibrary::new();
    let sparse = Signal {
        seconds: 4.0,
        kind: SignalKind::Tones,
        ..Signal::cd(21_000.0)
    };
    assert_ne!(
        verdict(&flac(&temp, "sparse", &sparse)),
        QualityVerdict::Suspect
    );
}

#[test]
fn wav_aiff_and_24_bit_variants_decode() {
    let temp = TempLibrary::new();
    let signal = Signal {
        seconds: 2.5,
        ..Signal::noise(22_050.0)
    };
    for (name, fixture, format, bits) in [
        ("w16", Fixture::Wav { bits: 16 }, AudioFormat::Wav, Some(16)),
        ("w24", Fixture::Wav { bits: 24 }, AudioFormat::Wav, Some(24)),
        (
            "wf32",
            Fixture::Wav { bits: 32 },
            AudioFormat::Wav,
            Some(32),
        ),
        (
            "a16",
            Fixture::Aiff { bits: 16 },
            AudioFormat::Aiff,
            Some(16),
        ),
        (
            "a24",
            Fixture::Aiff { bits: 24 },
            AudioFormat::Aiff,
            Some(24),
        ),
        (
            "f24",
            Fixture::Flac { bits: 24 },
            AudioFormat::Flac,
            Some(24),
        ),
    ] {
        let analysis = run(&temp, name, &signal, fixture);
        assert_eq!(analysis.stream.format, format, "{name}");
        assert_eq!(analysis.stream.bits_per_sample, bits, "{name}");
        assert_eq!(analysis.stream.channels, 2, "{name}");
        assert_eq!(analysis.duration_ms, 2500, "{name}");
        assert_eq!(
            verdict(&analysis),
            QualityVerdict::Pass,
            "{name}: {:?}",
            analysis.report
        );
    }
}

#[test]
fn corrupt_missing_and_empty_files_are_errors_not_panics() {
    let temp = TempLibrary::new();
    let dir = temp.music_dir();
    let garbage = dir.join("garbage.flac");
    std::fs::write(&garbage, b"fLaC\0\0\0\x22 this is not audio").expect("write");
    let empty = dir.join("empty.mp3");
    std::fs::write(&empty, b"").expect("write");
    let options = AnalysisOptions::default();
    assert!(analyze(&garbage, &options).is_err());
    assert!(analyze(&empty, &options).is_err());
    assert!(matches!(
        analyze(&dir.join("missing.wav"), &options),
        Err(AudioError::Io { .. })
    ));

    // A valid file cut off halfway still analyzes what it holds.
    let good = temp.add_fixture("cut", &Signal::noise(22_050.0), Fixture::Wav { bits: 16 });
    let bytes = std::fs::read(&good).expect("read");
    let truncated = dir.join("truncated.wav");
    std::fs::write(&truncated, &bytes[..bytes.len() / 2]).expect("write");
    let analysis = analyze(&truncated, &options).expect("truncated file analyzes");
    assert!(analysis.duration_ms < 2100, "{}", analysis.duration_ms);
}

#[test]
fn analysis_never_modifies_the_audio_file() {
    let temp = TempLibrary::new();
    let path = temp.add_fixture("ro", &Signal::noise(16_000.0), Fixture::Flac { bits: 16 });
    let before = std::fs::read(&path).expect("read");
    let modified = std::fs::metadata(&path)
        .expect("stat")
        .modified()
        .expect("mtime");
    analyze(&path, &AnalysisOptions::default()).expect("analyze");
    assert_eq!(std::fs::read(&path).expect("read"), before);
    assert_eq!(
        std::fs::metadata(&path)
            .expect("stat")
            .modified()
            .expect("mtime"),
        modified
    );
}

#[test]
fn waveform_has_expected_length_and_range() {
    let temp = TempLibrary::new();
    let signal = Signal {
        amplitude: 0.8,
        ..Signal::noise(22_050.0)
    };
    let analysis = flac(&temp, "wave", &signal);
    let buckets = &analysis.waveform.buckets;
    assert_eq!(buckets.len(), WAVEFORM_BUCKETS);
    assert!(
        buckets
            .iter()
            .all(|[min, max]| -1.0 <= *min && min <= max && *max <= 1.0)
    );
    let peak = buckets.iter().map(|[_, max]| *max).fold(0.0_f32, f32::max);
    assert!((peak - 0.8).abs() < 0.01, "peak {peak}");
    assert!(
        analysis
            .channel_peaks
            .iter()
            .all(|p| (p - 0.8).abs() < 0.01)
    );
    assert_eq!(analysis.clipped_runs, 0);
    assert_eq!(analysis.spectrum_summary.len(), 512);
}

#[test]
fn counts_clipped_runs() {
    let temp = TempLibrary::new();
    let signal = Signal {
        seconds: 2.5,
        ..Signal::noise(22_050.0)
    };
    // Drive the noise 4x into the rails; write_samples clamps to full scale.
    let loud: Vec<f32> = signal.samples().iter().map(|s| s * 4.0).collect();
    let path = temp.music_dir().join("clipped.wav");
    write_samples(&path, &loud, &signal, Fixture::Wav { bits: 16 }).expect("write");
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("analyze");
    assert!(analysis.clipped_runs > 10, "{}", analysis.clipped_runs);
}

#[test]
fn writes_spectrogram_png_with_requested_size() {
    let temp = TempLibrary::new();
    let path = temp.add_fixture("spec", &Signal::noise(16_000.0), Fixture::Flac { bits: 16 });
    for log_frequency in [false, true] {
        let png_path = temp.dir.path().join(format!("spec-{log_frequency}.png"));
        let options = AnalysisOptions {
            spectrogram: Some(SpectrogramOptions {
                path: png_path.clone(),
                width: 400,
                height: 256,
                log_frequency,
            }),
            ..AnalysisOptions::default()
        };
        analyze(&path, &options).expect("analyze");
        let decoder = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(&png_path).expect("open png"),
        ));
        let mut reader = decoder.read_info().expect("png header");
        let info = reader.info();
        assert_eq!((info.width, info.height), (400, 256));
        assert_eq!(info.color_type, png::ColorType::Indexed);
        let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
        reader.next_frame(&mut pixels).expect("pixels");
        if !log_frequency {
            // Linear axis: the top rows (above 16 kHz) are dark, the bottom bright.
            let top = pixels[..400].iter().map(|&p| u32::from(p)).sum::<u32>() / 400;
            let bottom = pixels[255 * 400..]
                .iter()
                .map(|&p| u32::from(p))
                .sum::<u32>()
                / 400;
            assert!(top < 20 && bottom > 100, "top {top} bottom {bottom}");
        }
    }
}

#[test]
fn real_128k_mp3_passes_as_what_it_is() {
    let analysis = analyze(&fixture("noise-128k.mp3"), &AnalysisOptions::default()).expect("mp3");
    assert_eq!(analysis.stream.format, AudioFormat::Mp3);
    let kbps = analysis.features.bitrate_kbps.expect("bitrate");
    assert!((120..=136).contains(&kbps), "{kbps} kbps");
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Pass,
        "{:?}",
        analysis.report
    );
}

#[test]
fn real_mp3_rewrapped_as_flac_is_suspect() {
    let temp = TempLibrary::new();
    let path = rewrap_as_flac(&temp, &fixture("noise-128k.mp3"), "fake-lossless");
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("flac");
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
}

#[test]
fn real_128k_upscaled_to_320k_is_suspect() {
    let analysis = analyze(
        &fixture("noise-320k-from-128k.mp3"),
        &AnalysisOptions::default(),
    )
    .expect("mp3");
    assert!(analysis.features.bitrate_kbps.expect("bitrate") >= 300);
    assert_eq!(analysis.features.lame_lowpass_hz, Some(20_500));
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
}

#[test]
fn real_aac_decodes_and_its_flac_rewrap_is_flagged() {
    let source = fixture("noise-aac-128k.m4a");
    let analysis = analyze(&source, &AnalysisOptions::default()).expect("m4a");
    assert_eq!(analysis.stream.format, AudioFormat::Aac);
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Pass,
        "{:?}",
        analysis.report
    );

    let temp = TempLibrary::new();
    let path = rewrap_as_flac(&temp, &source, "fake-aac-lossless");
    let rewrapped = analyze(&path, &AnalysisOptions::default()).expect("flac");
    assert!(
        rewrapped.report.verdict.needs_review(),
        "{:?}",
        rewrapped.report
    );
}

/// An HE-AAC file made by Apple's encoder through ffmpeg, or `None` when
/// ffmpeg (with AudioToolbox) isn't installed.
fn he_aac(temp: &TempLibrary) -> Option<(overtone_ffmpeg::Ffmpeg, PathBuf)> {
    let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().ok()?;
    if !ffmpeg.has_encoder("aac_at").ok()? {
        return None;
    }
    let wav = temp.add_fixture(
        "he-source",
        &Signal::noise(16_000.0),
        Fixture::Wav { bits: 16 },
    );
    let out = temp.dir.path().join("he.m4a");
    let status = ffmpeg
        .command()
        .arg("-i")
        .arg(&wav)
        .args(["-c:a", "aac_at", "-profile:a", "4", "-b:a", "48k"])
        .arg(&out)
        .status()
        .ok()?;
    status.success().then_some((ffmpeg, out))
}

/// Apple's encoder declares the full rate, so without this check the decoder
/// plays the half-rate core at twice the speed.
#[test]
fn he_aac_declaring_its_full_rate_is_refused_on_open() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../ffmpeg/tests/fixtures/he-aac.m4a");
    match Decoder::open(&path) {
        Err(AudioError::UnsupportedCodec { .. }) => {}
        Err(err) => panic!("{err}"),
        Ok(mut decoder) => {
            while decoder.next_block().expect("block").is_some() {}
            panic!(
                "opened: {} frames at {} Hz, {:?} declared",
                decoder.decoded_frames(),
                decoder.info().sample_rate_hz,
                decoder.info().frames_hint
            );
        }
    }
    // The sets preview has no ffmpeg fallback, so it waits for the analysis.
    assert_eq!(preview_waveform(&path).expect("preview"), None);
}

#[test]
fn he_aac_falls_back_to_ffmpeg() {
    let temp = TempLibrary::new();
    let Some((ffmpeg, path)) = he_aac(&temp) else {
        eprintln!("skipping: needs ffmpeg with aac_at");
        return;
    };
    // Without a fallback this is the Unchecked case from PROGRESS.md.
    assert!(analyze(&path, &AnalysisOptions::default()).is_err());

    let analysis = analyze(
        &path,
        &AnalysisOptions {
            fallback: Some(ffmpeg),
            ..AnalysisOptions::default()
        },
    )
    .expect("ffmpeg fallback");
    assert!(analysis.decoded_by_ffmpeg);
    assert_eq!(analysis.stream.format, AudioFormat::Aac);
    assert_ne!(verdict(&analysis), QualityVerdict::Unchecked);
    assert!(
        analysis
            .report
            .reason
            .as_deref()
            .is_some_and(|r| r.contains("Decoded with ffmpeg")),
        "{:?}",
        analysis.report
    );
    assert!(analysis.duration_ms > 1_000);
}

#[test]
fn files_symphonia_reads_never_use_the_fallback() {
    let temp = TempLibrary::new();
    let path = temp.add_fixture("plain", &Signal::cd(16_000.0), Fixture::Flac { bits: 16 });
    let Ok(ffmpeg) = overtone_ffmpeg::Ffmpeg::locate() else {
        return;
    };
    let analysis = analyze(
        &path,
        &AnalysisOptions {
            fallback: Some(ffmpeg),
            ..AnalysisOptions::default()
        },
    )
    .expect("analyze");
    assert!(!analysis.decoded_by_ffmpeg);
}

#[test]
fn measures_loudness_peaks_and_leading_silence() {
    let temp = TempLibrary::new();
    let signal = Signal::cd(16_000.0);
    let mut samples =
        vec![
            0.0f32;
            usize::try_from(signal.sample_rate).expect("rate") * usize::from(signal.channels) * 3
                / 2
        ];
    samples.extend(signal.samples());
    let path = temp.dir.path().join("late-start.wav");
    write_samples(&path, &samples, &signal, Fixture::Wav { bits: 24 }).expect("write");

    let loudness = analyze(&path, &AnalysisOptions::default())
        .expect("analyze")
        .loudness;
    assert!(
        (1_450..=1_550).contains(&loudness.leading_silence_ms),
        "{loudness:?}"
    );
    let lufs = loudness.integrated_lufs.expect("integrated");
    assert!((-40.0..0.0).contains(&lufs), "{loudness:?}");
    let sample_peak = loudness.sample_peak_dbfs.expect("sample peak");
    let true_peak = loudness.true_peak_dbtp.expect("true peak");
    let max = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let expected = 20.0 * f64::from(max).log10();
    assert!((sample_peak - expected).abs() < 0.05, "{loudness:?}");
    assert!(true_peak >= sample_peak - 0.01, "{loudness:?}");
}

#[test]
fn silence_has_no_loudness() {
    let temp = TempLibrary::new();
    let signal = Signal::cd(16_000.0);
    let path = temp.dir.path().join("silent.wav");
    let samples = vec![0.0f32; 44_100 * 2 * 2];
    write_samples(&path, &samples, &signal, Fixture::Wav { bits: 16 }).expect("write");
    let loudness = analyze(&path, &AnalysisOptions::default())
        .expect("analyze")
        .loudness;
    assert_eq!(loudness.integrated_lufs, None);
    assert_eq!(loudness.sample_peak_dbfs, None);
    assert_eq!(loudness.leading_silence_ms, 2_000);
}

/// Twelve seconds of noise: long enough for the frame-grid search, which
/// needs at least four audible segments.
fn long_noise(cutoff_hz: f32) -> Signal {
    Signal {
        seconds: 12.0,
        ..Signal::noise(cutoff_hz)
    }
}

/// Encodes a full-band WAV with ffmpeg's `encoder` and `codec_args`, then
/// decodes it and rewraps it as 16-bit FLAC. `None` when ffmpeg or the
/// encoder is missing.
fn high_bitrate_transcode(
    temp: &TempLibrary,
    name: &str,
    encoder: &str,
    codec_args: &[&str],
) -> Option<PathBuf> {
    let ffmpeg = overtone_ffmpeg::Ffmpeg::locate().ok()?;
    if !ffmpeg.has_encoder(encoder).ok()? {
        return None;
    }
    let wav = temp.add_fixture(
        &format!("{name}-source"),
        &long_noise(22_050.0),
        Fixture::Wav { bits: 16 },
    );
    let extension = if encoder == "libmp3lame" {
        "mp3"
    } else {
        "m4a"
    };
    let lossy = temp.dir.path().join(format!("{name}.{extension}"));
    let status = ffmpeg
        .command()
        .arg("-i")
        .arg(&wav)
        .args(["-c:a", encoder])
        .args(codec_args)
        .arg(&lossy)
        .status()
        .ok()?;
    status.success().then(|| rewrap_as_flac(temp, &lossy, name))
}

#[test]
fn lame_v0_rewrapped_as_flac_shows_an_mp3_frame_grid() {
    let temp = TempLibrary::new();
    let Some(path) = high_bitrate_transcode(&temp, "v0", "libmp3lame", &["-q:a", "0"]) else {
        eprintln!("skipping: needs ffmpeg with libmp3lame");
        return;
    };
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("analyze");
    let grid = analysis.features.frame_grid.found().expect("frame grid");
    assert_eq!(grid.codec, LossyCodec::Mp3);
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
    let reason = analysis.report.reason.expect("reason");
    assert!(reason.contains("MP3 frame grid"), "{reason}");
}

#[test]
fn aac_256k_rewrapped_as_flac_shows_an_aac_frame_grid() {
    let temp = TempLibrary::new();
    let Some(path) = high_bitrate_transcode(&temp, "aac256", "aac", &["-b:a", "256k"]) else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("analyze");
    let grid = analysis.features.frame_grid.found().expect("frame grid");
    assert_eq!(grid.codec, LossyCodec::Aac);
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
}

/// `path` converted to `rate` and saved as 16-bit FLAC, or `None` when
/// ffmpeg fails.
fn resampled(temp: &TempLibrary, path: &Path, rate: u32, name: &str) -> Option<PathBuf> {
    let out = temp.dir.path().join(format!("{name}.flac"));
    let status = overtone_ffmpeg::Ffmpeg::locate()
        .ok()?
        .command()
        .arg("-i")
        .arg(path)
        .args(["-af", &format!("aresample={rate}")])
        .args(["-sample_fmt", "s16"])
        .arg(&out)
        .status()
        .ok()?;
    status.success().then_some(out)
}

#[test]
fn an_mp3_decode_resampled_to_48_khz_shows_its_grid_at_44_1() {
    let temp = TempLibrary::new();
    let Some(path) = high_bitrate_transcode(&temp, "v0-48k", "libmp3lame", &["-q:a", "0"])
        .and_then(|path| resampled(&temp, &path, 48_000, "v0-resampled"))
    else {
        eprintln!("skipping: needs ffmpeg with libmp3lame");
        return;
    };
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("analyze");
    let grid = analysis.features.frame_grid.found().expect("frame grid");
    assert_eq!(
        (grid.codec, grid.resampled_to_hz),
        (LossyCodec::Mp3, Some(44_100))
    );
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
    let reason = analysis.report.reason.expect("reason");
    assert!(reason.contains("resampled to 48"), "{reason}");
}

#[test]
fn an_mp3_made_at_48_khz_and_saved_at_44_1_shows_its_grid_at_48() {
    let temp = TempLibrary::new();
    let args = ["-q:a", "0", "-ar", "48000"];
    let Some(path) = high_bitrate_transcode(&temp, "v0-at48", "libmp3lame", &args)
        .and_then(|path| resampled(&temp, &path, 44_100, "v0-back"))
    else {
        eprintln!("skipping: needs ffmpeg with libmp3lame");
        return;
    };
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("analyze");
    let grid = analysis.features.frame_grid.found().expect("frame grid");
    assert_eq!(
        (grid.codec, grid.resampled_to_hz),
        (LossyCodec::Mp3, Some(48_000))
    );
    assert_eq!(verdict(&analysis), QualityVerdict::Suspect);
}

#[test]
fn genuine_audio_resampled_to_48_khz_has_no_grid() {
    let temp = TempLibrary::new();
    let source = temp.add_fixture(
        "genuine-source",
        &long_noise(22_050.0),
        Fixture::Flac { bits: 16 },
    );
    let Some(path) = resampled(&temp, &source, 48_000, "genuine-resampled") else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    let analysis = analyze(&path, &AnalysisOptions::default()).expect("analyze");
    assert!(
        analysis.features.frame_grid.clean(),
        "{:?}",
        analysis.features.frame_grid
    );
}

#[test]
fn genuine_full_band_flac_has_no_frame_grid() {
    let temp = TempLibrary::new();
    let analysis = flac(&temp, "genuine", &long_noise(22_050.0));
    assert!(
        analysis.features.frame_grid.clean(),
        "{:?}",
        analysis.features.frame_grid
    );
    assert_eq!(verdict(&analysis), QualityVerdict::Pass);
}

#[test]
fn steep_20_5_khz_wall_without_a_frame_grid_stays_a_warning() {
    let temp = TempLibrary::new();
    let analysis = flac(&temp, "master-lowpass", &long_noise(20_500.0));
    assert!(analysis.features.frame_grid.clean());
    // A clean search can't rule out an Opus, Vorbis, or resampled source,
    // so the file stays up for review.
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Warning,
        "{:?}",
        analysis.report
    );
    let reason = analysis.report.reason.expect("reason");
    assert!(reason.contains("no MP3 or AAC frame"), "{reason}");
}

#[test]
fn mp3_files_are_not_searched_for_a_frame_grid() {
    let analysis =
        analyze(&fixture("noise-128k.mp3"), &AnalysisOptions::default()).expect("analyze");
    assert_eq!(analysis.features.frame_grid, FrameGridCheck::NotRun);
}

/// The trained model scores lossless files and its opinion is kept beside
/// the spectral verdict. Synthetic noise isn't music, so only the plumbing
/// is checked here; the model's accuracy is measured on real files (see
/// "Analyzer version 6" in `engineering/decisions/audio-quality-analysis.md`).
#[test]
fn model_scores_lossless_files_beside_the_spectral_rules() {
    let temp = TempLibrary::new();
    let signal = Signal {
        seconds: 4.0,
        ..Signal::noise(22_050.0)
    };
    let path = temp.add_fixture("model.flac", &signal, Fixture::Flac { bits: 16 });
    let options = AnalysisOptions {
        model: true,
        ..AnalysisOptions::default()
    };
    let analysis = analyze(&path, &options).expect("analyze");
    let report = analysis.report;
    let opinion = report.model.as_ref().expect("the model ran");
    assert_eq!(opinion.model, "lossprint 1.0");
    assert!((0.0..=1.0).contains(&opinion.transcode_probability));
    assert!(report.spectral_verdict.is_some());
    assert_eq!(opinion.encoder.is_some(), opinion.says_transcode());

    // Lossy files are left to the spectral rules and the frame grid.
    let mp3 = analyze(&fixture("noise-128k.mp3"), &options).expect("mp3");
    assert!(mp3.report.model.is_none());
}

/// The model hears every lossy file as lossy and was never evaluated on one,
/// so it has no say on MP3 or AAC, whatever bitrate the file declares.
#[test]
fn the_model_leaves_high_bitrate_lossy_files_alone() {
    let options = AnalysisOptions {
        model: true,
        ..AnalysisOptions::default()
    };
    let path = fixture("noise-320k-from-128k.mp3");
    let with_model = analyze(&path, &options).expect("analyze").report;
    let without = analyze(&path, &AnalysisOptions::default())
        .expect("analyze")
        .report;
    assert!(with_model.model.is_none(), "{with_model:?}");
    assert_eq!(with_model.verdict, without.verdict);
    assert_eq!(with_model.reason, without.reason);
}

#[test]
fn cd_flac_upsampled_to_96_khz_is_suspect() {
    let temp = TempLibrary::new();
    let cd = temp.add_fixture("cd-src", &long_noise(22_050.0), Fixture::Flac { bits: 16 });
    let Some(up96) = resampled(&temp, &cd, 96_000, "cd-up96") else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    let analysis = analyze(&up96, &AnalysisOptions::default()).expect("analyze");
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
}

#[test]
fn mp3_upsampled_to_96_khz_recovers_downsampled_frame_grid() {
    let temp = TempLibrary::new();
    // Use V0 (`-q:a 0`), matching the other resampled-grid tests: LAME 3.100
    // (bundled in CI) quantizes synthetic pink noise too finely at 320 kbps
    // CBR to leave enough zeros above the downsampled noise floor.
    let Some(up96) = high_bitrate_transcode(&temp, "mp3-for-96", "libmp3lame", &["-q:a", "0"])
        .and_then(|path| resampled(&temp, &path, 96_000, "mp3-up96"))
    else {
        eprintln!("skipping: needs ffmpeg with libmp3lame");
        return;
    };
    let analysis = analyze(&up96, &AnalysisOptions::default()).expect("analyze");
    let grid = analysis.features.frame_grid.found().expect("frame grid");
    assert_eq!(
        (grid.codec, grid.resampled_to_hz),
        (LossyCodec::Mp3, Some(44_100))
    );
    assert_eq!(
        verdict(&analysis),
        QualityVerdict::Suspect,
        "{:?}",
        analysis.report
    );
}

#[test]
fn cross_codec_fake_bitrate_detects_inner_frame_grid_while_honest_encodes_pass() {
    let temp = TempLibrary::new();
    let Ok(ffmpeg) = overtone_ffmpeg::Ffmpeg::locate() else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    if !ffmpeg.has_encoder("libmp3lame").unwrap_or(false) {
        eprintln!("skipping: needs libmp3lame");
        return;
    }
    let wav = temp.add_fixture(
        "cross-src",
        &long_noise(22_050.0),
        Fixture::Wav { bits: 16 },
    );

    // Honest 320 kbps MP3 and 256 kbps AAC must pass with clean cross-codec grids.
    let honest_mp3 = temp.dir.path().join("honest-320.mp3");
    let honest_aac = temp.dir.path().join("honest-256.m4a");
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&wav)
            .args(["-c:a", "libmp3lame", "-b:a", "320k"])
            .arg(&honest_mp3)
            .status()
            .expect("ffmpeg")
            .success()
    );
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&wav)
            .args(["-c:a", "aac", "-b:a", "256k"])
            .arg(&honest_aac)
            .status()
            .expect("ffmpeg")
            .success()
    );
    let a_mp3 = analyze(&honest_mp3, &AnalysisOptions::default()).expect("analyze honest mp3");
    assert_eq!(verdict(&a_mp3), QualityVerdict::Pass, "{:?}", a_mp3.report);
    assert!(
        a_mp3.features.frame_grid.clean(),
        "{:?}",
        a_mp3.features.frame_grid
    );
    let a_aac = analyze(&honest_aac, &AnalysisOptions::default()).expect("analyze honest aac");
    assert_eq!(verdict(&a_aac), QualityVerdict::Pass, "{:?}", a_aac.report);
    assert!(
        a_aac.features.frame_grid.clean(),
        "{:?}",
        a_aac.features.frame_grid
    );

    // MP3 128k -> AAC 256k recovers the inner MP3 frame grid.
    let mp3_128 = temp.dir.path().join("src-128.mp3");
    let mp3_to_aac = temp.dir.path().join("mp3-128-to-aac-256.m4a");
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&wav)
            .args(["-c:a", "libmp3lame", "-b:a", "128k"])
            .arg(&mp3_128)
            .status()
            .expect("ffmpeg")
            .success()
    );
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&mp3_128)
            .args(["-c:a", "aac", "-b:a", "256k"])
            .arg(&mp3_to_aac)
            .status()
            .expect("ffmpeg")
            .success()
    );
    let a_m2a = analyze(&mp3_to_aac, &AnalysisOptions::default()).expect("analyze mp3->aac");
    assert_eq!(
        verdict(&a_m2a),
        QualityVerdict::Suspect,
        "{:?}",
        a_m2a.report
    );
    let grid = a_m2a.features.frame_grid.found().expect("inner MP3 grid");
    assert_eq!(grid.codec, LossyCodec::Mp3);

    // AAC 128k -> MP3 320k recovers the inner AAC frame grid.
    let aac_128 = temp.dir.path().join("src-128.m4a");
    let aac_to_mp3 = temp.dir.path().join("aac-128-to-mp3-320.mp3");
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&wav)
            .args(["-c:a", "aac", "-b:a", "128k"])
            .arg(&aac_128)
            .status()
            .expect("ffmpeg")
            .success()
    );
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&aac_128)
            .args(["-c:a", "libmp3lame", "-b:a", "320k"])
            .arg(&aac_to_mp3)
            .status()
            .expect("ffmpeg")
            .success()
    );
    let a_a2m = analyze(&aac_to_mp3, &AnalysisOptions::default()).expect("analyze aac->mp3");
    assert_eq!(
        verdict(&a_a2m),
        QualityVerdict::Suspect,
        "{:?}",
        a_a2m.report
    );
    let grid = a_a2m.features.frame_grid.found().expect("inner AAC grid");
    assert_eq!(grid.codec, LossyCodec::Aac);
}

/// Applies a second-order Butterworth low-pass filter to interleaved stereo
/// samples in place. Used instead of ffmpeg's `lowpass` filter because the
/// bundled LGPL ffmpeg omits it.
#[allow(clippy::cast_possible_truncation)]
fn butterworth_lowpass_stereo(samples: &mut [f32], sample_rate: f64, cutoff_hz: f64) {
    let w0 = std::f64::consts::TAU * cutoff_hz / sample_rate;
    let cos_w0 = w0.cos();
    let alpha = w0.sin() / std::f64::consts::SQRT_2;
    let a0 = 1.0 + alpha;
    let b0 = ((1.0 - cos_w0) * 0.5) / a0;
    let b1 = (1.0 - cos_w0) / a0;
    let b2 = b0;
    let a1 = (-2.0 * cos_w0) / a0;
    let a2 = (1.0 - alpha) / a0;
    let mut state = [(0.0_f64, 0.0_f64, 0.0_f64, 0.0_f64); 2];
    for frame in samples.as_chunks_mut::<2>().0 {
        for (ch, sample) in frame.iter_mut().enumerate() {
            let (x1, x2, y1, y2) = state[ch];
            let x = f64::from(*sample);
            let y = b0 * x + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2;
            state[ch] = (x, x1, y, y1);
            *sample = y as f32;
        }
    }
}

#[test]
fn honest_12_khz_lowpassed_mp3_320_is_not_flagged() {
    let temp = TempLibrary::new();
    let Ok(ffmpeg) = overtone_ffmpeg::Ffmpeg::locate() else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    if !ffmpeg.has_encoder("libmp3lame").unwrap_or(false) {
        eprintln!("skipping: needs libmp3lame");
        return;
    }
    let signal = long_noise(22_050.0);
    let mut samples = signal.samples();
    // Two cascaded 2-pole stages match `lowpass=f=12000:poles=2` twice.
    for _ in 0..2 {
        butterworth_lowpass_stereo(&mut samples, f64::from(signal.sample_rate), 12_000.0);
    }
    let wav = temp.dir.path().join("lp12-src.wav");
    write_samples(&wav, &samples, &signal, Fixture::Wav { bits: 16 }).expect("write wav");
    let mp3 = temp.dir.path().join("lp12-320.mp3");
    assert!(
        ffmpeg
            .command()
            .arg("-i")
            .arg(&wav)
            .args(["-c:a", "libmp3lame", "-b:a", "320k"])
            .arg(&mp3)
            .status()
            .expect("ffmpeg")
            .success()
    );
    let analysis = analyze(&mp3, &AnalysisOptions::default()).expect("analyze");
    assert!(
        !verdict(&analysis).needs_review(),
        "low-passed honest 320 kbps MP3 should not be flagged: {:?}",
        analysis.report
    );
}
