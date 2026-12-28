use std::path::{Path, PathBuf};

use proptest::prelude::*;

use super::{
    AnlzTrackInput, CueEntry, CueKind, PWAV_COLUMNS, PWV2_COLUMNS, PWV4_COLUMNS, anlz_paths_for,
    beatgrid_from_beats, build_anlz, constant_bpm_beatgrid, validate_anlz,
};

#[test]
fn dat_and_ext_round_trip_with_beats_waveforms_and_cues() {
    let beats = constant_bpm_beatgrid(128.0, 180_000, 50);
    assert!(!beats.is_empty());
    let input = AnlzTrackInput {
        file_path: "/Vibes/Deep/Café Track.aiff".into(),
        duration_ms: 180_000,
        beats: beats.clone(),
        waveform_buckets: (0..1200)
            .map(|i| {
                let amp = (i as f32 / 1200.0).sin().abs();
                [-amp, amp]
            })
            .collect(),
        cues: vec![
            CueEntry {
                hot_cue_slot: Some(1),
                position_ms: 15_000,
                kind: CueKind::Single,
                color_rgb: Some([0xE6, 0x28, 0x28]),
                comment: "Drop 1".into(),
            },
            CueEntry {
                hot_cue_slot: Some(2),
                position_ms: 60_000,
                kind: CueKind::Loop { end_ms: 67_500 },
                color_rgb: Some([0x30, 0xD2, 0x6E]),
                comment: "Vocal Loop".into(),
            },
            CueEntry {
                hot_cue_slot: None,
                position_ms: 120_000,
                kind: CueKind::Single,
                color_rgb: Some([0x30, 0x5A, 0xFF]),
                comment: "Mix Out".into(),
            },
        ],
    };

    let files = build_anlz(&input).unwrap();
    let dat = validate_anlz(&files.dat).unwrap();
    let ext = validate_anlz(&files.ext).unwrap();

    assert_eq!(dat.path.as_deref(), Some("/Vibes/Deep/Café Track.aiff"));
    assert_eq!(ext.path, dat.path);
    assert_eq!(dat.beats.len(), beats.len());
    assert_eq!(dat.beats[0].beat_number, 1);
    assert_eq!(dat.beats[0].tempo_hundredths, 12_800);
    assert_eq!(dat.beats[0].time_ms, 50);
    assert_eq!(dat.pwav_len, Some(PWAV_COLUMNS));
    assert_eq!(dat.pwv2_len, Some(PWV2_COLUMNS));
    assert_eq!(dat.pcob_cues.len(), 3);

    assert_eq!(ext.pwv3_len, Some(180 * 150));
    assert_eq!(ext.pwv5_entries, Some(180 * 150));
    assert_eq!(ext.pwv4_entries, Some(PWV4_COLUMNS));
    assert_eq!(ext.pco2_cues.len(), 3);
    assert_eq!(ext.pco2_cues[0].comment.as_deref(), Some("Drop 1"));
    assert_eq!(ext.pco2_cues[0].color_rgb, Some([0xE6, 0x28, 0x28]));
    assert_eq!(ext.pco2_cues[1].cue_type, 2);
    assert_eq!(ext.pco2_cues[1].loop_time_ms, 67_500);
    assert!(!ext.pco2_cues[2].is_hot_cue_list);
}

#[test]
fn beatgrid_from_fused_beats_marks_downbeats() {
    let beats: Vec<f32> = (0..16).map(|i| 0.1 + i as f32 * 0.5).collect();
    let downbeats: Vec<f32> = beats.iter().copied().step_by(4).collect();
    let grid = beatgrid_from_beats(&beats, &downbeats, Some(120.0));
    assert_eq!(grid.len(), 16);
    assert_eq!(grid[0].beat_number, 1);
    assert_eq!(grid[1].beat_number, 2);
    assert_eq!(grid[2].beat_number, 3);
    assert_eq!(grid[3].beat_number, 4);
    assert_eq!(grid[4].beat_number, 1);
    assert_eq!(grid[0].tempo_hundredths, 12_000);
    assert_eq!(grid[0].time_ms, 100);
}

#[test]
fn anlz_paths_are_deterministic_and_fat_safe() {
    let a = anlz_paths_for("/Dubs/Track.aiff");
    let b = anlz_paths_for("/Dubs/Track.aiff");
    let c = anlz_paths_for("/Dubs/Other.aiff");
    assert_eq!(a, b);
    assert_ne!(a.dat_relative, c.dat_relative);
    assert!(a.dat_relative.starts_with("PIONEER/USBANLZ/P"));
    assert!(a.dat_relative.ends_with("/ANLZ0000.DAT"));
    assert!(a.ext_relative.ends_with("/ANLZ0000.EXT"));
    assert_eq!(a.pdb_analyze_path, format!("/{}", a.dat_relative));
}

fn find_local_usbanlz() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("OVERTONE_REKORDBOX_DIR") {
        let dir = PathBuf::from(dir);
        let nested = dir.join("share/PIONEER/USBANLZ");
        if nested.is_dir() {
            return Some(nested);
        }
        if dir.is_dir() {
            return Some(dir);
        }
    }
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    for rel in [
        "../../local/rekordbox/share/PIONEER/USBANLZ",
        "../../../../../local/rekordbox/share/PIONEER/USBANLZ",
    ] {
        let candidate = manifest_dir.join(rel);
        if candidate.is_dir() {
            return Some(candidate);
        }
    }
    None
}

#[test]
fn validator_parses_real_pioneer_anlz_files_when_present() {
    let Some(base) = find_local_usbanlz() else {
        return;
    };
    let mut checked = 0usize;
    for bucket in std::fs::read_dir(base).unwrap().flatten() {
        if !bucket.path().is_dir() {
            continue;
        }
        for sub in std::fs::read_dir(bucket.path()).unwrap().flatten() {
            for name in ["ANLZ0000.DAT", "ANLZ0000.EXT"] {
                let file = sub.path().join(name);
                if file.is_file() {
                    let bytes = std::fs::read(&file).unwrap();
                    let parsed = validate_anlz(&bytes)
                        .unwrap_or_else(|e| panic!("failed to validate {}: {e}", file.display()));
                    assert!(!parsed.tags.is_empty());
                    checked += 1;
                }
            }
            if checked >= 10 {
                return;
            }
        }
    }
    assert!(checked > 0);
}

#[test]
fn memory_cues_are_sorted_chronologically_and_mapped_to_color_ids() {
    let input = AnlzTrackInput {
        file_path: "/Dubs/Loop\0Track.aiff".into(),
        duration_ms: 180_000,
        beats: constant_bpm_beatgrid(128.0, 180_000, 0),
        waveform_buckets: vec![[-0.5, 0.5]],
        cues: vec![
            CueEntry {
                hot_cue_slot: None,
                position_ms: 90_000,
                kind: CueKind::Loop { end_ms: 98_000 },
                color_rgb: Some([0x30, 0x5A, 0xFF]), // Blue -> color_id 7
                comment: "Late\0Loop".into(),
            },
            CueEntry {
                hot_cue_slot: None,
                position_ms: 15_000,
                kind: CueKind::Loop { end_ms: 23_000 },
                color_rgb: Some([0xE6, 0x28, 0x28]), // Red -> color_id 2
                comment: "Early Loop".into(),
            },
            CueEntry {
                hot_cue_slot: None,
                position_ms: 45_000,
                kind: CueKind::Single,
                color_rgb: Some([0x30, 0xD2, 0x6E]), // Green -> color_id 5
                comment: "Mid\0Cue".into(),
            },
        ],
    };

    let files = build_anlz(&input).unwrap();
    let dat = validate_anlz(&files.dat).unwrap();
    let ext = validate_anlz(&files.ext).unwrap();

    assert_eq!(dat.path.as_deref(), Some("/Dubs/LoopTrack.aiff"));
    let dat_times: Vec<u32> = dat.pcob_cues.iter().map(|c| c.time_ms).collect();
    assert_eq!(dat_times, vec![15_000, 45_000, 90_000]);

    let ext_times: Vec<u32> = ext.pco2_cues.iter().map(|c| c.time_ms).collect();
    assert_eq!(ext_times, vec![15_000, 45_000, 90_000]);
    let color_ids: Vec<u8> = ext.pco2_cues.iter().map(|c| c.color_id).collect();
    assert_eq!(color_ids, vec![2, 5, 7]);
    assert_eq!(ext.pco2_cues[1].comment.as_deref(), Some("MidCue"));
    assert_eq!(ext.pco2_cues[2].comment.as_deref(), Some("LateLoop"));
}

proptest! {
    #[test]
    fn anlz_round_trips_arbitrary_paths_and_cues(
        segment in "[A-Za-z0-9 éöü_-]{1,32}",
        bpm in 60.0f64..195.0,
        duration_ms in 1_000u64..300_000,
        cue_label in "[A-Za-z0-9 é日本_-]{0,24}",
    ) {
        let file_path = format!("/{segment}.aiff");
        let input = AnlzTrackInput {
            file_path: file_path.clone(),
            duration_ms,
            beats: constant_bpm_beatgrid(bpm, duration_ms, 0),
            waveform_buckets: vec![[-0.5, 0.5], [-1.0, 1.0], [0.0, 0.2]],
            cues: vec![CueEntry {
                hot_cue_slot: Some(1),
                position_ms: 500,
                kind: CueKind::Single,
                color_rgb: Some([0xFF, 0x00, 0x80]),
                comment: cue_label.clone(),
            }],
        };
        let files = build_anlz(&input).unwrap();
        let dat = validate_anlz(&files.dat).unwrap();
        let ext = validate_anlz(&files.ext).unwrap();
        prop_assert_eq!(dat.path.as_deref(), Some(file_path.as_str()));
        prop_assert_eq!(ext.path.as_deref(), Some(file_path.as_str()));
        prop_assert_eq!(dat.pwav_len, Some(PWAV_COLUMNS));
        prop_assert_eq!(dat.pwv2_len, Some(PWV2_COLUMNS));
        prop_assert_eq!(ext.pwv4_entries, Some(PWV4_COLUMNS));
        prop_assert_eq!(ext.pco2_cues.len(), 1);
        prop_assert_eq!(ext.pco2_cues[0].comment.as_deref(), Some(cue_label.as_str()));
    }
}
