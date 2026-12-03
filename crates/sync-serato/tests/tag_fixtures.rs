//! The tag parsers against real Serato tag bytes from Holzhaus/serato-tags
//! (`tests/fixtures/serato-tags`, MIT). Each folder holds the raw `GEOB`
//! data of one track as Serato wrote it.

use std::path::Path;

use overtone_sync_serato::tags::{
    LegacyLayout, Rgb, parse_beatgrid, parse_legacy_markers, parse_markers2,
};

fn fixture(folder: &str, file: &str) -> Vec<u8> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/serato-tags")
        .join(folder)
        .join(file);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn every_fixture_parses_in_all_three_tags() {
    for folder in [
        "hotcue-positions",
        "saved-loops",
        "bpmlock-enabled",
        "hotcues-with-names",
        "flips",
        "analyzed",
    ] {
        parse_markers2(&fixture(folder, "markers2.bin"))
            .unwrap_or_else(|e| panic!("{folder}: {e}"));
        parse_legacy_markers(&fixture(folder, "markers_.bin"), LegacyLayout::Id3)
            .unwrap_or_else(|e| panic!("{folder}: {e}"));
        parse_beatgrid(&fixture(folder, "beatgrid.bin"))
            .unwrap_or_else(|e| panic!("{folder}: {e}"));
    }
}

#[test]
fn hot_cue_positions_match_the_documented_values() {
    let m2 = parse_markers2(&fixture("hotcue-positions", "markers2.bin")).unwrap();
    let positions: Vec<u32> = m2.cues.iter().map(|c| c.position_ms).collect();
    assert_eq!(positions, [0, 218_456, 60_004, 108, 1_015]);
    assert_eq!(m2.cues[0].color, Rgb(0xcc, 0, 0));
    let legacy = parse_legacy_markers(
        &fixture("hotcue-positions", "markers_.bin"),
        LegacyLayout::Id3,
    )
    .unwrap();
    let legacy_positions: Vec<u32> = legacy.cues.iter().map(|c| c.position_ms).collect();
    assert_eq!(legacy_positions, positions);
}

#[test]
fn saved_loops_and_names() {
    let loops = parse_markers2(&fixture("saved-loops", "markers2.bin")).unwrap();
    assert_eq!(loops.loops.len(), 4);
    assert_eq!(loops.loops[0].end_ms, 2086);
    assert!(loops.loops[1].locked);
    let named = parse_markers2(&fixture("hotcues-with-names", "markers2.bin")).unwrap();
    assert_eq!(named.cues[0].name, "Hello, World!");
    assert_eq!(named.cues[1].name, "äöüß");
}

#[test]
fn bpm_lock_flip_and_the_documented_beatgrid() {
    let locked = parse_markers2(&fixture("bpmlock-enabled", "markers2.bin")).unwrap();
    assert_eq!(locked.bpm_locked, Some(true));
    let flips = parse_markers2(&fixture("flips", "markers2.bin")).unwrap();
    assert_eq!(flips.flips.len(), 3);
    let grid = parse_beatgrid(&fixture("hotcue-positions", "beatgrid.bin")).unwrap();
    assert_eq!(grid.first_bpm(), Some(115.0));
    assert_eq!(grid.footer, Some(55));
}

#[test]
fn damaged_real_data_is_an_error_not_a_panic() {
    let good = fixture("hotcue-positions", "markers2.bin");
    for cut in (0..good.len()).step_by(3) {
        let _ = parse_markers2(&good[..cut]);
    }
    let mut flipped = good.clone();
    for i in (2..flipped.len()).step_by(11) {
        flipped[i] ^= 0x55;
        let _ = parse_markers2(&flipped);
    }
    let legacy = fixture("hotcue-positions", "markers_.bin");
    for cut in 0..legacy.len() {
        let _ = parse_legacy_markers(&legacy[..cut], LegacyLayout::Id3);
    }
}
