//! Phase 1 listening and WAV rendering harness for Quick Double.
//!
//! Aligns two audio files at their first detected drop, matches Deck B's tempo
//! (octave-folded) with `signalsmith-stretch`, runs `±35 ms` `< 150 Hz` kick
//! transient micro-alignment, levels both drops to `-12.0 LUFS`, mixes through
//! the 3-band LR4 isolator and soft-knee limiter, and writes a preview WAV
//! (or plays live via `PlaybackEngine` when `--play` is passed).
//!
//! Usage:
//!   cargo run --release -p overtone-audio --example quick_double -- <track_a> <track_b> [--out /tmp/double.wav] [--play]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use overtone_audio::PlaybackEngine;
use overtone_audio::analysis::beats::analyze_beat_structure;
use overtone_audio::double::{
    CANONICAL_SAMPLE_RATE, DoubleDeckAudio, DoubleMixer, DoubleSession, db_to_linear,
    decode_deck_window, measure_window_lufs, micro_align_offset_ms, stretch_window,
    trim_db_for_lufs,
};
use overtone_model::{
    BeatStructure, DeckSide, DoubleLiveControls, DoubleStretchMode, DoubleTransitionConfig,
    SectionKind,
};

fn first_drop_sec(structure: &BeatStructure) -> f64 {
    let raw = structure
        .sections
        .iter()
        .find(|s| s.kind == SectionKind::Drop)
        .map_or_else(
            || {
                structure
                    .downbeats
                    .get(16)
                    .or_else(|| structure.downbeats.first())
                    .copied()
                    .unwrap_or(structure.duration_sec * 0.25)
            },
            |s| s.start_sec,
        );
    // Snap to nearest downbeat.
    structure
        .downbeats
        .iter()
        .copied()
        .min_by(|a, b| (a - raw).abs().total_cmp(&(b - raw).abs()))
        .map_or(f64::from(raw), f64::from)
}

fn fold_bpm(bpm_a: f64, bpm_b: f64) -> (f64, f64) {
    let mut best_factor = 1.0_f64;
    let mut best_diff = f64::INFINITY;
    for factor in [1.0, 2.0, 0.5] {
        let folded = bpm_b * factor;
        let diff = (bpm_a / folded - 1.0).abs();
        if diff < best_diff {
            best_diff = diff;
            best_factor = factor;
        }
    }
    (bpm_b * best_factor, best_factor)
}

fn write_wav_f32(path: &Path, interleaved: &[f32], sample_rate: u32) -> std::io::Result<()> {
    use std::io::{BufWriter, Write};
    let file = std::fs::File::create(path)?;
    let mut w = BufWriter::new(file);
    let data_bytes = u32::try_from(interleaved.len() * 4).unwrap_or(u32::MAX);
    let riff_size = 36_u32.saturating_add(data_bytes);
    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVEfmt ")?;
    w.write_all(&16_u32.to_le_bytes())?;
    w.write_all(&3_u16.to_le_bytes())?; // IEEE float
    w.write_all(&2_u16.to_le_bytes())?;
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&(sample_rate * 8).to_le_bytes())?;
    w.write_all(&8_u16.to_le_bytes())?;
    w.write_all(&32_u16.to_le_bytes())?;
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;
    for &s in interleaved {
        w.write_all(&s.to_le_bytes())?;
    }
    w.flush()
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        anyhow::bail!("usage: quick_double <track_a> <track_b> [--out /tmp/double.wav] [--play]");
    }
    let path_a = PathBuf::from(&args[0]);
    let path_b = PathBuf::from(&args[1]);
    let mut out_wav: Option<PathBuf> = None;
    let mut play_live = false;
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--out" => {
                if let Some(p) = args.get(i + 1) {
                    out_wav = Some(PathBuf::from(p));
                    i += 1;
                }
            }
            "--play" => play_live = true,
            _ => {}
        }
        i += 1;
    }

    let model_dir = PathBuf::from("/tmp/overtone-models");
    println!("Analyzing beat grids and drops...");
    let t0 = Instant::now();
    let struct_a = analyze_beat_structure(&path_a, &model_dir)?;
    let struct_b = analyze_beat_structure(&path_b, &model_dir)?;
    let bpm_a = f64::from(struct_a.bpm.max(60.0));
    let bpm_b = f64::from(struct_b.bpm.max(60.0));
    let (folded_b, octave) = fold_bpm(bpm_a, bpm_b);
    let tempo_ratio = bpm_a / folded_b;
    let drop_a = first_drop_sec(&struct_a);
    let drop_b = first_drop_sec(&struct_b);

    println!(
        "Deck A: {:.2} BPM, drop @ {:.2}s ({}) | Deck B: {:.2} BPM (folded {:.2} BPM, {:.1}x, {:+.2}%), drop @ {:.2}s ({}) [analyzed in {:.2}s]",
        bpm_a,
        drop_a,
        struct_a.model_used,
        bpm_b,
        folded_b,
        octave,
        (tempo_ratio - 1.0) * 100.0,
        drop_b,
        struct_b.model_used,
        t0.elapsed().as_secs_f64()
    );

    let pre_bars = 16_u32;
    let post_bars = 32_u32;
    let bar_a_sec = 4.0 * 60.0 / bpm_a;
    let bar_b_sec = 4.0 * 60.0 / folded_b;

    let t_prep = Instant::now();
    let win_a = decode_deck_window(
        &path_a,
        drop_a,
        f64::from(pre_bars) * bar_a_sec,
        f64::from(post_bars) * bar_a_sec,
        CANONICAL_SAMPLE_RATE,
    )?;
    let raw_b = decode_deck_window(
        &path_b,
        drop_b,
        f64::from(pre_bars + 4) * bar_b_sec,
        f64::from(post_bars + 4) * bar_b_sec,
        CANONICAL_SAMPLE_RATE,
    )?;
    let stretched_b = stretch_window(
        &raw_b.samples,
        CANONICAL_SAMPLE_RATE,
        tempo_ratio,
        DoubleStretchMode::MasterTempo,
    );
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let anchor_b_frame = ((raw_b.anchor_frame as f64) / tempo_ratio).round() as usize;

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let align_frames = ((8.0 * bar_a_sec) * f64::from(CANONICAL_SAMPLE_RATE)).round() as usize;
    let slice_a_end = (win_a.anchor_frame + align_frames).min(win_a.total_frames());
    let slice_b_end = (anchor_b_frame + align_frames).min(stretched_b.len() / 2);
    let nudge_ms = micro_align_offset_ms(
        &win_a.samples[win_a.anchor_frame * 2..slice_a_end * 2],
        &stretched_b[anchor_b_frame * 2..slice_b_end * 2],
        CANONICAL_SAMPLE_RATE,
    );

    let lufs_a = measure_window_lufs(
        &win_a.samples[win_a.anchor_frame * 2..slice_a_end * 2],
        CANONICAL_SAMPLE_RATE,
    )
    .unwrap_or(-12.0);
    let lufs_b = measure_window_lufs(
        &stretched_b[anchor_b_frame * 2..slice_b_end * 2],
        CANONICAL_SAMPLE_RATE,
    )
    .unwrap_or(-12.0);
    let trim_a = trim_db_for_lufs(lufs_a);
    let trim_b = trim_db_for_lufs(lufs_b);

    println!(
        "Prepared 48-bar windows in {:.0} ms | Kick micro-align: {:+.1} ms | Drop LUFS: A {:.1} ({:+.1} dB), B {:.1} ({:+.1} dB)",
        t_prep.elapsed().as_secs_f64() * 1000.0,
        nudge_ms,
        lufs_a,
        trim_a,
        lufs_b,
        trim_b
    );

    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let bar_frames = (bar_a_sec * f64::from(CANONICAL_SAMPLE_RATE)).round() as usize;
    let session = DoubleSession {
        sample_rate: CANONICAL_SAMPLE_RATE,
        timeline_frames: win_a.total_frames(),
        drop_frame: win_a.anchor_frame,
        bar_frames,
        curve_step_frames: 4_800,
        tempo_ratio_b: 1.0,
        deck_a: DoubleDeckAudio {
            samples: Arc::new(win_a.samples),
            anchor_frame: win_a.anchor_frame,
            trim_gain: db_to_linear(trim_a),
            vocal_curve: Arc::new(Vec::new()),
        },
        deck_b: DoubleDeckAudio {
            samples: Arc::new(stretched_b),
            anchor_frame: anchor_b_frame,
            trim_gain: db_to_linear(trim_b),
            vocal_curve: Arc::new(Vec::new()),
        },
        initial_controls: DoubleLiveControls {
            transition: DoubleTransitionConfig::default(),
            bass_owner: DeckSide::A,
            solo: None,
            nudge_ms,
            bar_offset_b: 0,
            without: None,
        },
    };

    if let Some(wav_path) = out_wav {
        let mut mixer = DoubleMixer::new(session.clone(), CANONICAL_SAMPLE_RATE);
        let mut mixed = Vec::with_capacity(session.timeline_frames * 2);
        mixer.render_frames(session.timeline_frames, &mut mixed);
        write_wav_f32(&wav_path, &mixed, CANONICAL_SAMPLE_RATE)?;
        println!(
            "Wrote {:.1}s preview WAV to {}",
            session.duration_sec(),
            wav_path.display()
        );
    }

    if play_live {
        let engine = PlaybackEngine::new();
        let st = engine.load_double(session, 0.0, true);
        println!(
            "Playing live ({:.1}s, drop @ {:.1}s)...",
            st.duration_sec, st.drop_sec
        );
        while engine.double_state().playing {
            thread::sleep(Duration::from_millis(200));
        }
    }

    Ok(())
}
