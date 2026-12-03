use super::*;
use crate::codec::{TAG_COLUMN_NAME, TAG_COLUMN_WIDTH, TAG_REVERSE, TAG_VERSION};

fn setting_record(tag: Tag, on: bool) -> Record {
    Record::container(tag, vec![Record::data(TAG_SETTING, vec![u8::from(on)])])
}

fn rule(comparison: &str, field: u32, value: Record) -> Record {
    Record::container(
        TAG_RULE,
        vec![
            Record::text(TAG_COMPARISON, comparison),
            Record::data(TAG_FIELD, field.to_be_bytes().to_vec()),
            value,
        ],
    )
}

fn sample() -> Vec<u8> {
    let file = CrateFile {
        records: vec![
            Record::text(TAG_VERSION, SMART_CRATE_VERSION),
            setting_record(TAG_MATCH_ALL, true),
            setting_record(TAG_LIVE_UPDATE, false),
            rule(
                "cond_aft_time",
                25,
                Record::text(TAG_VALUE_DATE, "5/13/2020"),
            ),
            rule("cond_con_str", 7, Record::text(TAG_VALUE_TEXT, "Aphex")),
            rule(
                "cond_greq_uint",
                15,
                Record::data(TAG_VALUE_INTEGER, 120u32.to_be_bytes().to_vec()),
            ),
            Record::container(
                TAG_SORT,
                vec![
                    Record::text(TAG_COLUMN_NAME, "bpm"),
                    Record::data(TAG_REVERSE, vec![1]),
                ],
            ),
            Record::container(
                TAG_COLUMN,
                vec![
                    Record::text(TAG_COLUMN_NAME, "artist"),
                    Record::text(TAG_COLUMN_WIDTH, "211"),
                ],
            ),
            Record::track("Users/dj/Music/a.mp3"),
            Record::track("Users/dj/Music/b.mp3"),
        ],
    };
    file.to_bytes().unwrap()
}

#[test]
fn parses_rules_settings_sort_columns_and_tracks() {
    let crate_file = SmartCrate::parse(&sample()).unwrap();
    assert!(crate_file.issues.is_empty(), "{:?}", crate_file.issues);
    assert_eq!(crate_file.version.as_deref(), Some(SMART_CRATE_VERSION));
    assert_eq!(crate_file.match_all, Some(true));
    assert_eq!(crate_file.live_update, Some(false));
    assert_eq!(
        crate_file.rules,
        [
            SmartRule {
                field: SmartField::Added,
                comparison: SmartComparison::After,
                value: Some(SmartValue::Date("5/13/2020".into())),
            },
            SmartRule {
                field: SmartField::Artist,
                comparison: SmartComparison::Contains,
                value: Some(SmartValue::Text("Aphex".into())),
            },
            SmartRule {
                field: SmartField::Bpm,
                comparison: SmartComparison::AtLeast,
                value: Some(SmartValue::Integer(120)),
            },
        ]
    );
    assert_eq!(crate_file.rules[2].describe(), "bpm is at least 120");
    assert_eq!(crate_file.rules[1].describe(), "artist contains \"Aphex\"");
    let sort = crate_file.sort.unwrap();
    assert_eq!((sort.column.as_str(), sort.reverse), ("bpm", true));
    assert_eq!(crate_file.columns.len(), 1);
    assert_eq!(
        crate_file.track_paths,
        ["Users/dj/Music/a.mp3", "Users/dj/Music/b.mp3"]
    );
}

#[test]
fn round_trips_byte_for_byte_including_unknown_records() {
    let mut bytes = sample();
    bytes.extend_from_slice(b"zzzz\0\0\0\x02\x01\x02");
    let parsed = SmartCrate::parse(&bytes).unwrap();
    assert_eq!(parsed.file.to_bytes().unwrap(), bytes);
}

#[test]
fn unknown_codes_are_kept_not_refused() {
    let bytes = CrateFile {
        records: vec![rule(
            "cond_new_thing",
            9999,
            Record::data(TAG_VALUE_INTEGER, 1u32.to_be_bytes().to_vec()),
        )],
    }
    .to_bytes()
    .unwrap();
    let parsed = SmartCrate::parse(&bytes).unwrap();
    assert_eq!(parsed.rules[0].field, SmartField::Unknown(9999));
    assert_eq!(
        parsed.rules[0].comparison,
        SmartComparison::Unknown("cond_new_thing".into())
    );
    assert_eq!(parsed.rules[0].field.code(), 9999);
    assert!(parsed.issues.is_empty());
}

#[test]
fn field_codes_round_trip() {
    for code in 0..200 {
        assert_eq!(SmartField::from_code(code).code(), code);
    }
}

#[test]
fn broken_rules_become_issues_and_the_rest_still_reads() {
    let bytes = CrateFile {
        records: vec![
            Record::container(TAG_RULE, vec![Record::text(TAG_COMPARISON, "cond_is_str")]),
            Record::container(
                TAG_RULE,
                vec![
                    Record::text(TAG_COMPARISON, "cond_is_str"),
                    Record::data(TAG_FIELD, vec![1, 2]),
                ],
            ),
            Record::container(TAG_MATCH_ALL, vec![]),
            rule(
                "cond_is_str",
                6,
                Record::data(TAG_VALUE_TEXT, vec![0, 0x41, 0]),
            ),
            rule("cond_is_str", 6, Record::text(TAG_VALUE_TEXT, "ok")),
        ],
    }
    .to_bytes()
    .unwrap();
    let parsed = SmartCrate::parse(&bytes).unwrap();
    assert_eq!(parsed.rules.len(), 1);
    assert_eq!(parsed.issues.len(), 4, "{:?}", parsed.issues);
}

#[test]
fn malformed_bytes_error_without_panicking() {
    let good = sample();
    assert!(SmartCrate::parse(&good[..good.len() - 3]).is_err());
    assert!(SmartCrate::parse(&[1, 2, 3]).is_err());
    assert!(SmartCrate::parse(b"rurt\xff\xff\xff\xffxx").is_err());
    for end in 0..good.len() {
        let _ = SmartCrate::parse(&good[..end]);
    }
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0xFF;
        let _ = SmartCrate::parse(&bad);
    }
    assert_eq!(SmartCrate::parse(&[]).unwrap().rules.len(), 0);
}

#[test]
fn reads_a_folder_and_names_unreadable_files_too() {
    let dir = tempfile::TempDir::new().unwrap();
    let smart = dir.path().join(SMART_CRATES_DIR);
    assert!(read_smart_crates(dir.path()).unwrap().is_empty());
    std::fs::create_dir_all(&smart).unwrap();
    std::fs::write(smart.join("Fast.scrate"), sample()).unwrap();
    std::fs::write(smart.join("Bad.scrate"), b"rurt\0\0\0\x50").unwrap();
    std::fs::write(smart.join("Parent\u{226b}\u{226b}Child.scrate"), sample()).unwrap();
    std::fs::write(smart.join("notes.txt"), b"x").unwrap();
    std::fs::write(smart.join(".hidden.scrate"), b"x").unwrap();
    let found = read_smart_crates(dir.path()).unwrap();
    let names: Vec<_> = found.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Bad", "Fast", "Parent/Child"]);
    assert!(!found[0].is_clean());
    assert_eq!(found[1].rules.len(), 3);
    assert_eq!(found[1].track_count, 2);
    assert_eq!(found[2].key, name_key("Parent%%Child"));
}

/// Opt-in: set `OVERTONE_SERATO_DIR` to a copy of a `_Serato_` folder to
/// parse every smart crate in it and print how many parse cleanly.
#[test]
fn parses_every_smart_crate_in_a_local_copy() {
    let Some(dir) = std::env::var_os("OVERTONE_SERATO_DIR") else {
        return;
    };
    let found = read_smart_crates(Path::new(&dir)).unwrap();
    let clean = found.iter().filter(|s| s.is_clean()).count();
    eprintln!("{clean} of {} smart crates parse cleanly", found.len());
    for crate_file in found.iter().filter(|s| !s.is_clean()) {
        eprintln!("  {}: {:?}", crate_file.filename, crate_file.issues);
    }
    assert_eq!(clean, found.len());
}
