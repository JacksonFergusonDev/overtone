//! The native Opus and Vorbis decoders against ffmpeg's: the same number of
//! frames, at the same positions, from the start and after a seek, in plain
//! files and in chained ones (several streams back to back).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

use overtone_audio::analysis::Decoder;
use overtone_ffmpeg::{DecodeOptions, Ffmpeg};
use tempfile::TempDir;

const SECONDS: u32 = 20;

/// A sweep and a second tone, so that no two moments sound alike.
fn write_wav(path: &Path, rate: u32, seconds: u32, start_hz: f64, same_channels: bool) {
    let frames = rate * seconds;
    let mut wav = Vec::new();
    wav.extend(b"RIFF");
    wav.extend((36 + frames * 4).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16_u32.to_le_bytes());
    wav.extend(1_u16.to_le_bytes());
    wav.extend(2_u16.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend((rate * 4).to_le_bytes());
    wav.extend(4_u16.to_le_bytes());
    wav.extend(16_u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend((frames * 4).to_le_bytes());
    for i in 0..frames {
        let t = f64::from(i) / f64::from(rate);
        let sweep = (std::f64::consts::TAU * (start_hz + 60.0 * t) * t).sin();
        let tone = (std::f64::consts::TAU * 1_250.0 * t).sin();
        let left = 0.4 * sweep + 0.05 * tone;
        let right = if same_channels {
            left
        } else {
            0.3 * sweep + 0.1 * tone
        };
        for sample in [left, right] {
            #[allow(clippy::cast_possible_truncation, reason = "within -1..1")]
            wav.extend(((sample * 32_000.0) as i16).to_le_bytes());
        }
    }
    std::fs::write(path, wav).expect("write wav");
}

fn run(ffmpeg: &Ffmpeg, args: &[OsString]) {
    let output = Command::new(ffmpeg.path())
        .args(["-nostdin", "-v", "error"])
        .args(args)
        .output()
        .expect("run ffmpeg");
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Encodes a test signal, or `None` when this ffmpeg can't.
fn encode(
    dir: &TempDir,
    ffmpeg: &Ffmpeg,
    codec: &str,
    name: &str,
    seconds: u32,
    start_hz: f64,
) -> Option<PathBuf> {
    if !ffmpeg.has_encoder(codec).expect("encoders") {
        eprintln!("skipping: this ffmpeg has no {codec}");
        return None;
    }
    let rate = if codec == "libopus" { 48_000 } else { 44_100 };
    let wav = dir.path().join(format!("{name}.wav"));
    // ffmpeg's own Vorbis encoder is experimental: its stereo coupling codes
    // values that decoders read differently from each other, and that none
    // turns back into the original. Equal channels leave nothing to couple.
    write_wav(&wav, rate, seconds, start_hz, codec == "vorbis");
    let path = dir.path().join(format!("{name}.ogg"));
    let mut args: Vec<OsString> = vec!["-i".into(), wav.into()];
    args.extend(["-c:a", codec, "-strict", "-2", "-b:a", "128k"].map(OsString::from));
    args.push(path.clone().into());
    run(ffmpeg, &args);
    Some(path)
}

/// Goes through the app's own reader, so it only needs what the bundled
/// ffmpeg has.
fn decode_ffmpeg(ffmpeg: &Ffmpeg, path: &Path) -> Vec<f32> {
    let mut reader = ffmpeg
        .decode(path, &DecodeOptions::default())
        .expect("start ffmpeg");
    let samples = reader.read_to_end().expect("read from ffmpeg");
    reader.finish().expect("ffmpeg decode");
    samples
}

fn read_all(decoder: &mut Decoder) -> Vec<f32> {
    let mut samples = Vec::new();
    while let Some(block) = decoder.next_block().expect("decode") {
        assert!(!block.samples.is_empty());
        samples.extend_from_slice(block.samples);
    }
    samples
}

/// Asserts that a decode after a seek is the end of a decode from the start.
/// An Opus decoder that starts partway predicts from what it has heard, so it
/// takes a moment to converge on the samples of one that read everything.
/// Being off by even one sample's position would differ by far more: the test
/// signal moves by up to 0.1 and more between samples.
fn assert_same_ending(after_seek: &[f32], full: &[f32], rate: u32, what: &str) {
    assert_eq!(after_seek.len(), full.len(), "{what}");
    let settled = (rate as usize * 2).min(full.len());
    let start = difference(&after_seek[..settled], &full[..settled]);
    let rest = difference(&after_seek[settled..], &full[settled..]);
    assert!(start < 0.005, "{what} starts off by {start}");
    assert!(rest < 0.001, "{what} stays off by {rest}");
}

/// The loudest difference between two decodes.
fn difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

fn codecs() -> [&'static str; 2] {
    ["libopus", "vorbis"]
}

#[test]
fn plain_files_match_ffmpeg_from_the_start_and_after_any_seek() {
    let Ok(ffmpeg) = Ffmpeg::locate() else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    let dir = TempDir::new().expect("dir");
    for codec in codecs() {
        let Some(path) = encode(&dir, &ffmpeg, codec, codec, SECONDS, 200.0) else {
            continue;
        };
        let expected = decode_ffmpeg(&ffmpeg, &path);
        let mut decoder = Decoder::open(&path).expect("open");
        let samples = read_all(&mut decoder);
        assert_eq!(samples.len(), expected.len(), "{codec} length");
        let off = difference(&samples, &expected);
        assert!(off < 0.01, "{codec} is off by {off}");
        let frames = expected.len() as u64 / 2;
        assert_eq!(decoder.decoded_frames(), frames, "{codec}");
        if codec == "libopus" {
            assert_eq!(frames, u64::from(48_000 * SECONDS));
        }

        for frame in [
            1,
            500,
            100_003,
            frames / 2,
            frames - 200_000,
            frames - 30_000,
            frames - 700,
            100_003,
            0,
        ] {
            decoder.seek_to_frame(frame).expect("seek");
            let samples = read_all(&mut decoder);
            let rest = &expected[usize::try_from(frame).expect("frame") * 2..];
            assert_same_ending(
                &samples,
                rest,
                decoder.info().sample_rate_hz,
                &format!("{codec} from {frame}"),
            );
        }
        for frame in [frames, frames + 100_000] {
            decoder.seek_to_frame(frame).expect("seek past the end");
            assert_eq!(read_all(&mut decoder).len(), 0, "{codec} from {frame}");
        }
    }
}

#[test]
fn chained_files_play_every_part_and_seek_across_the_join() {
    let Ok(ffmpeg) = Ffmpeg::locate() else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    let dir = TempDir::new().expect("dir");
    for codec in codecs() {
        let parts: Option<Vec<PathBuf>> = [("a", 9, 200.0), ("b", 8, 900.0), ("c", 7, 2_000.0)]
            .into_iter()
            .map(|(name, seconds, hz)| {
                let name = format!("{codec}-{name}");
                encode(&dir, &ffmpeg, codec, &name, seconds, hz)
            })
            .collect();
        let Some(parts) = parts else { continue };
        // The parts on their own are the reference: ffmpeg's handling of the
        // priming at a join differs between versions.
        let mut expected = Vec::new();
        let mut chained = Vec::new();
        for part in &parts {
            expected.extend(decode_ffmpeg(&ffmpeg, part));
            chained.extend(std::fs::read(part).expect("read"));
        }
        let path = dir.path().join(format!("{codec}-chained.ogg"));
        std::fs::write(&path, chained).expect("write");

        let mut decoder = Decoder::open(&path).expect("open");
        let samples = read_all(&mut decoder);
        assert_eq!(samples.len(), expected.len(), "{codec} length");
        let off = difference(&samples, &expected);
        assert!(off < 0.01, "{codec} is off by {off}");

        let rate = u64::from(decoder.info().sample_rate_hz);
        // Inside each part, near both joins, and back again.
        for frame in [
            rate * 3,
            rate * 9 - 50,
            rate * 9 + 50,
            rate * 12,
            rate * 17 + 5,
            rate * 20,
            rate * 2,
        ] {
            decoder.seek_to_frame(frame).expect("seek");
            let samples = read_all(&mut decoder);
            let rest = &expected[usize::try_from(frame).expect("frame") * 2..];
            assert_same_ending(
                &samples,
                rest,
                decoder.info().sample_rate_hz,
                &format!("{codec} from {frame}"),
            );
        }
    }
}
