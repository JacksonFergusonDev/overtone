//! Each fixture is half a second of a 440 Hz sine in a format that Overtone's
//! own decoder can't read, so ffmpeg has to. They guard the component list in
//! `scripts/build-ffmpeg.sh`, which starts from nothing.

use std::path::{Path, PathBuf};

use overtone_ffmpeg::Ffmpeg;

const FIXTURES: &[&str] = &[
    "ac3.m4a",
    "adpcm-ima.aifc",
    "adpcm-ima.wav",
    "adpcm-ms.wav",
    "he-aac.m4a",
    "layer2.mp3",
    "opus.ogg",
    "vorbis.ogg",
    "wma2.wma",
];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn decodes_every_format_symphonia_cannot() {
    let Ok(ffmpeg) = Ffmpeg::locate() else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    for name in FIXTURES {
        let path = fixture(name);
        assert!(path.is_file(), "{name} is missing");
        let report = ffmpeg
            .check_integrity(&path)
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        assert!(report.is_clean(), "{name}: {report:?}");
    }
}

#[test]
fn encodes_what_exports_need() {
    let Ok(ffmpeg) = Ffmpeg::locate() else {
        eprintln!("skipping: needs ffmpeg");
        return;
    };
    let dir = tempfile::TempDir::new().expect("tempdir");
    let mut outputs = vec![
        ("out.flac", "flac", vec!["-af", "aresample=48000"]),
        ("out.aiff", "pcm_s16be", vec![]),
    ];
    if ffmpeg.has_encoder("libmp3lame").expect("encoders") {
        outputs.push(("out.mp3", "libmp3lame", vec!["-b:a", "320k"]));
    }
    if ffmpeg.has_encoder("libopus").expect("encoders") {
        outputs.push((
            "out.opus",
            "libopus",
            vec!["-b:a", "160k", "-ar", "48000", "-f", "opus"],
        ));
    }
    if ffmpeg.has_encoder("aac_at").expect("encoders") {
        outputs.push(("out.m4a", "aac_at", vec!["-b:a", "256k"]));
    }
    if ffmpeg.has_soxr().expect("buildconf") {
        outputs.push((
            "soxr.wav",
            "pcm_s16le",
            vec![
                "-af",
                "aresample=resampler=soxr:precision=28:dither_method=triangular_hp:osr=48000",
            ],
        ));
    }
    for (name, codec, extra) in outputs {
        let out = dir.path().join(name);
        let result = ffmpeg
            .command()
            .arg("-i")
            .arg(fixture("adpcm-ms.wav"))
            .args(["-c:a", codec])
            .args(extra)
            .arg(&out)
            .output()
            .expect("run ffmpeg");
        assert!(
            result.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let report = ffmpeg.check_integrity(&out).expect("check");
        assert!(report.is_clean(), "{name}: {report:?}");
    }
}
