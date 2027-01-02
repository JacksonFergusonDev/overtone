//! End-to-end checks of the CLI binary against a temporary library.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

fn cli(dir: &TempDir) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_overtone-cli"));
    command
        .env("OVERTONE_DATA_DIR", dir.path().join("data"))
        // So that nothing looks at the DJ software's real files.
        .env("HOME", dir.path().join("home"))
        .env_remove("OVERTONE_LIBRARY");
    command
}

#[test]
fn status_json_is_the_only_stdout() {
    let dir = TempDir::new().expect("tempdir");
    let library = dir.path().join("lib.sqlite");
    let output = cli(&dir)
        .args(["--json", "--library"])
        .arg(&library)
        .arg("status")
        .output()
        .expect("run cli");
    assert!(output.status.success(), "{output:?}");
    let json = parse_json_stdout(&output);
    assert_eq!(json["library"]["track_count"], 0);
    assert_eq!(json["library_path"], library.display().to_string());
    assert!(library.exists());
}

#[test]
fn default_library_lives_in_the_data_dir() {
    let dir = TempDir::new().expect("tempdir");
    let output = cli(&dir)
        .args(["--json", "status"])
        .output()
        .expect("run cli");
    assert!(output.status.success(), "{output:?}");
    assert!(dir.path().join("data/library.sqlite").exists());
}

#[test]
fn errors_are_json_in_json_mode() {
    let dir = TempDir::new().expect("tempdir");
    let blocker = dir.path().join("file");
    std::fs::write(&blocker, b"").expect("seed");
    let output = cli(&dir)
        .args(["--json", "--library"])
        .arg(blocker.join("lib.sqlite"))
        .arg("status")
        .output()
        .expect("run cli");
    assert!(!output.status.success());
    let json = parse_json_stdout(&output);
    assert!(json["error"]["code"].is_string());
}

fn parse_json_stdout(output: &std::process::Output) -> serde_json::Value {
    serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
        panic!(
            "stdout is not valid JSON ({err}); status: {}\nstdout: {}\nstderr: {}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        )
    })
}

fn run_json(dir: &TempDir, args: &[&str]) -> (bool, serde_json::Value) {
    let output = cli(dir).arg("--json").args(args).output().expect("run cli");
    let json = parse_json_stdout(&output);
    (output.status.success(), json)
}

#[test]
fn vibe_lifecycle_through_the_cli() {
    let dir = TempDir::new().expect("tempdir");
    let (ok, created) = run_json(&dir, &["vibe", "create", "Dubs/Deep"]);
    assert!(ok);
    assert_eq!(created["path"], "Dubs/Deep");

    let (ok, vibes) = run_json(&dir, &["vibe", "ls"]);
    assert!(ok);
    let names: Vec<&str> = vibes
        .as_array()
        .expect("array")
        .iter()
        .map(|v| v["path"].as_str().expect("path"))
        .collect();
    assert_eq!(names, ["Dubs", "Dubs/Deep"]);

    let (ok, renamed) = run_json(&dir, &["vibe", "rename", "dubs", "Bass/Dub"]);
    assert!(ok, "{renamed}");
    assert_eq!(renamed["path"], "Bass/Dub");

    let (ok, err) = run_json(&dir, &["vibe", "delete", "Nope"]);
    assert!(!ok);
    assert_eq!(err["error"]["code"], "not_found");

    let (ok, err) = run_json(&dir, &["vibe", "add", "Warmup", "999"]);
    assert!(!ok);
    assert_eq!(err["error"]["code"], "not_found");

    let (ok, err) = run_json(&dir, &["vibe", "create", "a%%b"]);
    assert!(!ok);
    assert_eq!(err["error"]["code"], "invalid_vibe");
}

#[test]
fn roots_and_ls_on_an_empty_library() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir(&music).expect("mkdir");
    let (ok, root) = run_json(&dir, &["roots", "add", music.to_str().expect("utf8")]);
    assert!(ok);
    assert!(Path::new(root["path"].as_str().expect("path")).ends_with("music"));
    let (ok, roots) = run_json(&dir, &["roots", "ls"]);
    assert!(ok);
    assert_eq!(roots.as_array().expect("array").len(), 1);
    let (ok, tracks) = run_json(&dir, &["ls"]);
    assert!(ok);
    assert_eq!(tracks, serde_json::json!([]));
}

#[test]
fn serato_dry_run_writes_nothing_and_sync_writes_crates() {
    let dir = TempDir::new().expect("tempdir");
    let serato = dir.path().join("_Serato_");
    let serato_arg = serato.to_str().expect("utf8");
    let (ok, _) = run_json(&dir, &["vibe", "create", "Dubs/Deep"]);
    assert!(ok);

    let (ok, plans) = run_json(
        &dir,
        &["sync", "serato", "--dry-run", "--serato-dir", serato_arg],
    );
    assert!(ok, "{plans}");
    assert_eq!(plans.as_array().expect("plans").len(), 1);
    assert!(!serato.exists());

    let (ok, report) = run_json(&dir, &["sync", "serato", "--serato-dir", serato_arg]);
    assert!(ok, "{report}");
    assert!(serato.join("Subcrates/Overtone%%Dubs%%Deep.crate").exists());
    assert!(serato.join("Subcrates/Overtone.crate").exists());
}

#[test]
fn an_order_changed_in_serato_is_reported_kept_or_taken() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("music dir");
    let (one, two) = (music.join("one.wav"), music.join("two.wav"));
    let signal = overtone_testkit::Signal {
        seconds: 0.2,
        ..overtone_testkit::Signal::cd(20_000.0)
    };
    for path in [&one, &two] {
        let fixture = overtone_testkit::Fixture::Wav { bits: 16 };
        overtone_testkit::write_fixture(path, &signal, fixture).expect("fixture");
    }
    let paths = [one.to_str().expect("utf8"), two.to_str().expect("utf8")];
    assert!(run_json(&dir, &["roots", "add", music.to_str().expect("utf8")]).0);
    assert!(run_json(&dir, &["scan"]).0);
    assert!(run_json(&dir, &["block", "create", "Peak", paths[0], paths[1]]).0);
    let serato_dir = dir.path().join("_Serato_");
    let serato = serato_dir.to_str().expect("utf8");
    let sync = ["sync", "serato", "--serato-dir", serato];
    let preview = || {
        let (ok, plan) = run_json(&dir, &[&sync[..], &["--dry-run"]].concat());
        assert!(ok, "{plan}");
        plan[0]["reorders"].clone()
    };
    assert!(run_json(&dir, &sync).0);
    assert_eq!(preview(), serde_json::json!([]));

    // Serato saves the crate with the two tracks the other way round.
    let file = serato_dir.join("Subcrates/Overtone%%Blocks%%Peak.crate");
    let reorder_in_serato = || {
        let bytes = std::fs::read(&file).expect("read");
        let mut saved = overtone_sync_serato::CrateFile::parse(&bytes).expect("parse");
        let mut order = saved.track_paths().expect("paths");
        order.reverse();
        saved.set_track_paths(&order);
        std::fs::write(&file, saved.to_bytes().expect("bytes")).expect("write");
    };
    reorder_in_serato();

    assert_eq!(preview()[0]["name"], "Peak");
    let shown = cli(&dir).args(sync).arg("--dry-run").output().expect("run");
    let text = String::from_utf8_lossy(&shown.stdout);
    let suggested = format!("serato-use-order 'Peak' --serato-dir '{serato}'");
    assert!(
        text.contains("Reordered in Serato: Peak") && text.contains(&suggested),
        "{text}"
    );
    let (ok, report) = run_json(&dir, &sync);
    assert!(ok, "{report}");
    assert_eq!(
        report["folders"][0]["report"]["held"],
        serde_json::json!(["Overtone%%Blocks%%Peak.crate"])
    );

    let take = ["sync", "serato-use-order", "peak", "--serato-dir", serato];
    let (ok, block) = run_json(&dir, &take);
    assert!(ok, "{block}");
    assert_eq!(preview(), serde_json::json!([]));
    assert!(!run_json(&dir, &take).0, "nothing left to take");

    reorder_in_serato();
    let keep = [&sync[..], &["--keep-overtone-order", "Peak"]].concat();
    let (ok, report) = run_json(&dir, &keep);
    assert!(ok, "{report}");
    assert_eq!(
        report["folders"][0]["report"]["held"],
        serde_json::json!([])
    );
    assert_eq!(preview(), serde_json::json!([]));
}

#[test]
fn a_sync_is_listed_and_restored_from_its_backup() {
    let dir = TempDir::new().expect("tempdir");
    let nml = dir.path().join("collection.nml");
    let original = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NML VERSION=\"20\"><COLLECTION ENTRIES=\"0\"></COLLECTION>\n<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"0\"></SUBNODES>\n</NODE>\n</PLAYLISTS>\n</NML>\n";
    std::fs::write(&nml, original).expect("write");
    let nml_arg = nml.to_str().expect("utf8");
    let (ok, _) = run_json(&dir, &["vibe", "create", "Dubs"]);
    assert!(ok);
    let (ok, report) = run_json(&dir, &["sync", "traktor", "--collection", nml_arg]);
    if report["error"]["code"] == "dj_app_running" {
        return;
    }
    assert!(ok, "{report}");
    let synced = std::fs::read_to_string(&nml).expect("read");
    assert_ne!(synced, original);

    let (ok, history) = run_json(&dir, &["sync", "history"]);
    assert!(ok, "{history}");
    let run = &history[0];
    assert_eq!(run["app"], "traktor");
    assert_eq!(run["backup"]["is_restore"], false);
    assert!(run["backup"]["size_bytes"].as_u64().expect("size") > 0);
    let id = run["id"].to_string();

    let (ok, plan) = run_json(&dir, &["sync", "restore", &id]);
    assert!(ok, "{plan}");
    assert_eq!(plan["changed"], true);
    assert_eq!(plan["changes"][0]["name"], "Dubs");
    assert_eq!(plan["changes"][0]["action"], "remove");
    assert_eq!(std::fs::read_to_string(&nml).expect("read"), synced);

    let (ok, report) = run_json(&dir, &["sync", "restore", &id, "--write"]);
    assert!(ok, "{report}");
    assert_eq!(std::fs::read_to_string(&nml).expect("read"), original);
    // The restore's backup folder puts the sync back.
    let backup = report["backup_path"].as_str().expect("backup");
    let (ok, report) = run_json(&dir, &["sync", "restore", backup, "--write"]);
    assert!(ok, "{report}");
    assert_eq!(std::fs::read_to_string(&nml).expect("read"), synced);

    let (ok, err) = run_json(&dir, &["sync", "restore", "999"]);
    assert!(!ok);
    assert_eq!(err["error"]["code"], "restore");
}

#[test]
fn an_interrupted_write_stays_listed_until_it_is_settled_or_kept() {
    let dir = TempDir::new().expect("tempdir");
    let (ok, found) = run_json(&dir, &["sync", "recover"]);
    assert!(ok);
    assert_eq!(found, serde_json::json!([]));

    let folder = dir.path().join("data/journal/1");
    std::fs::create_dir_all(&folder).expect("mkdir");
    std::fs::write(folder.join("journal.json"), b"{").expect("write");
    let (ok, found) = run_json(&dir, &["sync", "recover"]);
    assert!(ok, "{found}");
    assert_eq!(found[0]["state"], "needs_decision");
    let (ok, found) = run_json(&dir, &["sync", "recover", "--write"]);
    assert!(!ok, "it can't be settled");
    assert_eq!(found[0]["id"], "1");
    let (ok, _) = run_json(&dir, &["sync", "recover", "--keep", "1"]);
    assert!(ok);
    assert!(!folder.exists());
    let (ok, _) = run_json(&dir, &["sync", "recover", "--keep", "1"]);
    assert!(!ok, "there is no such write anymore");
}

#[test]
fn recovering_says_when_another_overtone_is_writing() {
    let dir = TempDir::new().expect("tempdir");
    let folder = dir.path().join("data/journal/1");
    std::fs::create_dir_all(&folder).expect("mkdir");
    std::fs::write(folder.join("journal.json"), b"{").expect("write");
    let lock = std::fs::File::create(dir.path().join("data/journal/lock")).expect("lock file");
    lock.lock().expect("lock");
    for args in [&["sync", "recover", "--write"][..], &["sync", "recover"]] {
        let (ok, found) = run_json(&dir, args);
        assert!(!ok, "{args:?}: {found}");
        assert_eq!(found["error"]["code"], "sync_busy", "{args:?}");
    }
    // A preview still works, and says why it may be out of date.
    let output = cli(&dir)
        .args(["sync", "rekordbox", "--dry-run"])
        .output()
        .expect("run cli");
    assert!(output.status.success(), "{output:?}");
    let notes = String::from_utf8_lossy(&output.stderr);
    assert!(notes.contains("another Overtone"), "{notes}");
    assert!(!notes.contains("stopped partway"), "{notes}");
    assert!(folder.exists());
}

/// Every command here runs with the temporary folder as its home.
#[test]
fn recovery_looks_for_rekordbox_in_the_tests_own_home() {
    let dir = TempDir::new().expect("tempdir");
    let rekordbox = dir.path().join("home/Library/Pioneer/rekordbox");
    std::fs::create_dir_all(&rekordbox).expect("mkdir");
    std::fs::write(rekordbox.join("master.db-wal.overtone-stale"), b"wal").expect("write");
    let (ok, found) = run_json(&dir, &["sync", "recover"]);
    assert!(ok, "{found}");
    let target = found[0]["target"].as_str().expect("one that was left");
    assert!(target.ends_with("rekordbox/master.db"), "{target}");
    assert_eq!(found.as_array().map(Vec::len), Some(1), "{found}");
}

#[test]
fn serato_smart_crates_are_listed_and_block_a_same_named_crate() {
    let dir = TempDir::new().expect("tempdir");
    let serato = dir.path().join("_Serato_");
    let smart = serato.join("SmartCrates");
    std::fs::create_dir_all(&smart).expect("mkdir");
    // `rurt` with a cond_greq_uint comparison on BPM (15), value 120.
    let comparison: Vec<u8> = "cond_greq_uint"
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    let mut rule = b"trft".to_vec();
    rule.extend_from_slice(&u32::try_from(comparison.len()).expect("len").to_be_bytes());
    rule.extend_from_slice(&comparison);
    rule.extend_from_slice(b"urkt\0\0\0\x04\0\0\0\x0f");
    rule.extend_from_slice(b"urpt\0\0\0\x04\0\0\0\x78");
    let mut bytes = b"rurt".to_vec();
    bytes.extend_from_slice(&u32::try_from(rule.len()).expect("len").to_be_bytes());
    bytes.extend_from_slice(&rule);
    let file = smart.join("Overtone.scrate");
    std::fs::write(&file, &bytes).expect("write");
    let serato_arg = serato.to_str().expect("utf8");

    let (ok, found) = run_json(
        &dir,
        &["sync", "serato-smart-crates", "--serato-dir", serato_arg],
    );
    assert!(ok, "{found}");
    assert_eq!(found[0]["name"], "Overtone");
    assert_eq!(found[0]["rules"][0]["field"]["kind"], "bpm");
    assert_eq!(found[0]["rules"][0]["value"]["value"], 120);

    let (ok, _) = run_json(&dir, &["vibe", "create", "Dubs"]);
    assert!(ok);
    let (ok, report) = run_json(&dir, &["sync", "serato", "--serato-dir", serato_arg]);
    assert!(ok, "{report}");
    assert!(!serato.join("Subcrates/Overtone.crate").exists());
    assert_eq!(std::fs::read(&file).expect("read"), bytes);
}

#[test]
fn rekordbox_dry_run_writes_nothing_and_sync_writes_xml() {
    let dir = TempDir::new().expect("tempdir");
    let xml = dir.path().join("out/rekordbox.xml");
    let xml_arg = xml.to_str().expect("utf8");
    let (ok, _) = run_json(&dir, &["vibe", "create", "Dubs/Deep"]);
    assert!(ok);

    let (ok, plan) = run_json(&dir, &["sync", "rekordbox", "--dry-run", "--out", xml_arg]);
    assert!(ok, "{plan}");
    assert_eq!(plan["changed"], true);
    assert_eq!(plan["exists"], false);
    assert_eq!(plan["playlist_count"], 1);
    assert!(!xml.exists());

    let (ok, report) = run_json(&dir, &["sync", "rekordbox", "--out", xml_arg]);
    assert!(ok, "{report}");
    assert_eq!(report["changed"], true);
    let text = std::fs::read_to_string(&xml).expect("xml written");
    assert!(text.contains("<NODE Type=\"0\" Name=\"Overtone\" Count=\"1\">"));
    assert!(text.contains("<NODE Type=\"1\" Name=\"Deep\" KeyType=\"0\" Entries=\"0\"/>"));

    let (ok, again) = run_json(&dir, &["sync", "rekordbox", "--out", xml_arg]);
    assert!(ok, "{again}");
    assert_eq!(again["changed"], false);
}

/// Traktor's `DIR` for a folder: every `/` becomes `/:`.
fn nml_dir(dir: &std::path::Path) -> String {
    let mut out = String::new();
    for component in dir.components() {
        if let std::path::Component::Normal(name) = component {
            out.push_str("/:");
            out.push_str(&name.to_str().expect("utf8").replace(':', "//"));
        }
    }
    out.push_str("/:");
    out
}

/// Traktor's `VOLUME` for a folder: the drive on Windows, otherwise the
/// startup volume's name.
fn nml_volume(dir: &Path) -> String {
    use std::path::{Component, Prefix};
    if let Some(Component::Prefix(prefix)) = dir.components().next()
        && let Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) = prefix.kind()
    {
        return format!("{}:", char::from(letter));
    }
    "Macintosh HD".to_string()
}

#[test]
fn traktor_dry_run_writes_nothing_and_sync_splices_the_collection() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("mkdir");
    let signal = overtone_testkit::Signal {
        seconds: 0.2,
        ..overtone_testkit::Signal::cd(20_000.0)
    };
    let fixture = overtone_testkit::Fixture::Wav { bits: 16 };
    for name in ["a.wav", "b.wav"] {
        overtone_testkit::write_fixture(&music.join(name), &signal, fixture).expect("fixture");
    }
    let (ok, _) = run_json(&dir, &["scan", music.to_str().expect("utf8")]);
    assert!(ok);
    for name in ["a.wav", "b.wav"] {
        let path = music.join(name);
        let (ok, _) = run_json(
            &dir,
            &["vibe", "add", "Dubs/Deep", path.to_str().expect("utf8")],
        );
        assert!(ok);
    }

    // Only a.wav is in Traktor's collection. Scans store resolved paths
    // (`/private/var/...` for a temp folder on macOS).
    let resolved = music.canonicalize().expect("canonical");
    let (volume, dir_attr) = (nml_volume(&resolved), nml_dir(&resolved));
    let nml = dir.path().join("collection.nml");
    let original = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"no\" ?>\n<NML VERSION=\"19\"><HEAD COMPANY=\"www.native-instruments.com\" PROGRAM=\"Traktor\"></HEAD>\n<COLLECTION ENTRIES=\"1\"><ENTRY TITLE=\"A\"><LOCATION DIR=\"{dir_attr}\" FILE=\"a.wav\" VOLUME=\"{volume}\" VOLUMEID=\"{volume}\"></LOCATION>\n</ENTRY>\n</COLLECTION>\n<PLAYLISTS><NODE TYPE=\"FOLDER\" NAME=\"$ROOT\"><SUBNODES COUNT=\"0\"></SUBNODES>\n</NODE>\n</PLAYLISTS>\n</NML>\n"
    );
    std::fs::write(&nml, &original).expect("write");
    let nml_arg = nml.to_str().expect("utf8");

    let (ok, plan) = run_json(
        &dir,
        &["sync", "traktor", "--dry-run", "--collection", nml_arg],
    );
    assert!(ok, "{plan}");
    assert_eq!(plan["changed"], true);
    assert_eq!(plan["traktor_version"], "19");
    assert_eq!(plan["track_count"], 1);
    assert_eq!(plan["skipped_tracks"].as_array().expect("skipped").len(), 1);
    assert_eq!(std::fs::read_to_string(&nml).expect("read"), original);

    let (ok, report) = run_json(&dir, &["sync", "traktor", "--collection", nml_arg]);
    assert!(ok, "{report}");
    assert_eq!(report["changed"], true);
    assert!(report["backup_path"].is_string());
    let text = std::fs::read_to_string(&nml).expect("read");
    assert!(text.contains("<SUBNODES COUNT=\"1\"><NODE TYPE=\"FOLDER\" NAME=\"Overtone\">"));
    assert!(text.contains(&format!(
        "<PRIMARYKEY TYPE=\"TRACK\" KEY=\"{volume}{dir_attr}a.wav\"></PRIMARYKEY>"
    )));

    let (ok, again) = run_json(&dir, &["sync", "traktor", "--collection", nml_arg]);
    assert!(ok, "{again}");
    assert_eq!(again["changed"], false);

    let missing = dir.path().join("none.nml");
    let (ok, err) = run_json(
        &dir,
        &[
            "sync",
            "traktor",
            "--collection",
            missing.to_str().expect("utf8"),
        ],
    );
    assert!(!ok);
    assert_eq!(err["error"]["code"], "io");
}

#[test]
fn scan_indexes_fixtures_and_rescans_incrementally() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(music.join("House")).expect("mkdir");
    let signal = overtone_testkit::Signal {
        seconds: 0.2,
        ..overtone_testkit::Signal::cd(20_000.0)
    };
    for (name, fixture) in [
        ("House/a.flac", overtone_testkit::Fixture::Flac { bits: 16 }),
        ("b.wav", overtone_testkit::Fixture::Wav { bits: 16 }),
    ] {
        overtone_testkit::write_fixture(&music.join(name), &signal, fixture).expect("fixture");
    }
    let music_arg = music.to_str().expect("utf8");
    let (ok, report) = run_json(&dir, &["scan", music_arg]);
    assert!(ok, "{report}");
    assert_eq!(report["added"], 2);
    let (ok, report) = run_json(&dir, &["scan"]);
    assert!(ok, "{report}");
    assert_eq!(report["unchanged"], 2);
    let (ok, tracks) = run_json(&dir, &["ls"]);
    assert!(ok);
    assert_eq!(tracks.as_array().expect("tracks").len(), 2);
}

#[test]
fn audit_review_spectrogram_and_comment_mirroring() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("mkdir");
    let full = overtone_testkit::Signal::noise(22_050.0);
    let walled = overtone_testkit::Signal::noise(16_000.0);
    let fixture = overtone_testkit::Fixture::Flac { bits: 16 };
    let good = music.join("good.flac");
    let bad = music.join("bad.flac");
    overtone_testkit::write_fixture(&good, &full, fixture).expect("good");
    overtone_testkit::write_fixture(&bad, &walled, fixture).expect("bad");
    let music_arg = music.to_str().expect("utf8");

    let (ok, _) = run_json(&dir, &["scan", music_arg]);
    assert!(ok);
    let (ok, report) = run_json(&dir, &["audit"]);
    assert!(ok, "{report}");
    assert_eq!(report["analyzed"], 2);
    assert_eq!(report["flagged"].as_array().expect("flagged").len(), 1);

    let bad_arg = bad.to_str().expect("utf8");
    let (ok, flagged) = run_json(&dir, &["ls", "--needs-review"]);
    assert!(ok, "{flagged}");
    assert_eq!(flagged.as_array().expect("tracks").len(), 1);
    let (ok, reviewed) = run_json(&dir, &["review", bad_arg, "ok"]);
    assert!(ok, "{reviewed}");
    let (ok, flagged) = run_json(&dir, &["ls", "--needs-review"]);
    assert!(ok);
    assert_eq!(flagged, serde_json::json!([]));

    let png = dir.path().join("bad.png");
    let (ok, spec) = run_json(
        &dir,
        &["spectrogram", bad_arg, "--out", png.to_str().expect("utf8")],
    );
    assert!(ok, "{spec}");
    assert!(png.exists());

    let good_arg = good.to_str().expect("utf8");
    let (ok, _) = run_json(&dir, &["vibe", "add", "Dubs/Deep", good_arg]);
    assert!(ok);
    let before = std::fs::read(&good).expect("read");
    let (ok, preview) = run_json(&dir, &["tag", "mirror"]);
    assert!(ok, "{preview}");
    assert_eq!(preview[0]["after"], "#dubs/deep");
    assert_eq!(
        std::fs::read(&good).expect("read"),
        before,
        "preview writes nothing"
    );

    let (ok, written) = run_json(&dir, &["tag", "mirror", "--write"]);
    assert!(ok, "{written}");
    assert_eq!(written["written"].as_array().expect("written").len(), 1);
    let (ok, rescan) = run_json(&dir, &["scan"]);
    assert!(ok);
    assert_eq!(rescan["updated"], 0, "written files don't look changed");

    let (ok, restored) = run_json(&dir, &["tag", "restore", "--write"]);
    assert!(ok, "{restored}");
    let (ok, show) = run_json(&dir, &["show", good_arg]);
    assert!(ok);
    assert_eq!(show["track"]["tags"]["comment"], serde_json::Value::Null);
}

#[test]
fn audit_takes_named_pending_or_all_present_tracks() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("mkdir");
    let signal = overtone_testkit::Signal::noise(22_050.0);
    let fixture = overtone_testkit::Fixture::Flac { bits: 16 };
    let first = music.join("first.flac");
    let second = music.join("second.flac");
    overtone_testkit::write_fixture(&first, &signal, fixture).expect("first");
    overtone_testkit::write_fixture(&second, &signal, fixture).expect("second");
    let (ok, _) = run_json(&dir, &["scan", music.to_str().expect("utf8")]);
    assert!(ok);

    let analyzed = |args: &[&str]| {
        let (ok, report) = run_json(&dir, args);
        assert!(ok, "{report}");
        report["analyzed"].clone()
    };
    assert_eq!(analyzed(&["audit", first.to_str().expect("utf8")]), 1);
    assert_eq!(analyzed(&["audit"]), 1, "only the other one is pending");
    assert_eq!(analyzed(&["audit"]), 0);
    assert_eq!(analyzed(&["audit", "--all"]), 2);

    std::fs::remove_file(&second).expect("remove");
    let (ok, _) = run_json(&dir, &["scan"]);
    assert!(ok);
    assert_eq!(
        analyzed(&["audit", "--all"]),
        1,
        "missing files are left out"
    );

    let (ok, err) = run_json(&dir, &["audit", "999"]);
    assert!(!ok);
    assert_eq!(err["error"]["code"], "not_found");
}

#[test]
fn rekordbox_tags_dry_run_then_sync_into_a_fixture_db() {
    use overtone_sync_rekordbox::master_db::{MasterDb, fixture};

    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("mkdir");
    let signal = overtone_testkit::Signal {
        seconds: 0.2,
        ..overtone_testkit::Signal::cd(20_000.0)
    };
    for name in ["a.flac", "b.flac"] {
        overtone_testkit::write_fixture(
            &music.join(name),
            &signal,
            overtone_testkit::Fixture::Flac { bits: 16 },
        )
        .expect("fixture");
    }
    let (ok, _) = run_json(&dir, &["scan", music.to_str().expect("utf8")]);
    assert!(ok);
    let (ok, tracks) = run_json(&dir, &["ls"]);
    assert!(ok);
    let paths: Vec<String> = tracks
        .as_array()
        .expect("tracks")
        .iter()
        .map(|t| t["path"].as_str().expect("path").to_string())
        .collect();
    assert_eq!(paths.len(), 2);
    // Rekordbox knows only the first track. The paths are what the scan
    // stored, so they match however the temporary folder resolves.
    let db = fixture::create_live(&dir.path().join("Pioneer"), &[("11", &paths[0])]).expect("db");
    let db_arg = db.to_str().expect("utf8");
    for path in &paths {
        let (ok, out) = run_json(&dir, &["vibe", "add", "Dubs/Deep", path]);
        assert!(ok, "{out}");
    }

    let (ok, plan) = run_json(
        &dir,
        &["sync", "rekordbox-tags", "--dry-run", "--db", db_arg],
    );
    assert!(ok, "{plan}");
    assert_eq!(plan["changed"], true);
    assert_eq!(plan["create_category"], true);
    assert_eq!(plan["added"], 1);
    assert_eq!(plan["skipped_tracks"].as_array().expect("skipped").len(), 1);
    assert!(
        db.with_file_name("master.db-wal").exists(),
        "a dry run only copies the database"
    );

    if overtone_sync_rekordbox::rekordbox_running()
        || overtone_sync_rekordbox::rekordbox_agent_running()
    {
        eprintln!("Rekordbox is running here; skipping the write half of this test");
        return;
    }
    let (ok, report) = run_json(&dir, &["sync", "rekordbox-tags", "--db", db_arg]);
    assert!(ok, "{report}");
    assert_eq!(report["changed"], true);
    assert_eq!(
        report["created_tags"],
        serde_json::json!(["Dubs", "Dubs/Deep"])
    );
    let backup = PathBuf::from(report["backup_dir"].as_str().expect("backup"));
    assert!(backup.starts_with(dir.path().join("data/backups/rekordbox-db")));
    assert!(backup.join("master.db-wal").exists());
    assert!(!db.with_file_name("master.db-wal").exists());

    let copy_dir = TempDir::new().expect("tempdir");
    let copy = copy_dir.path().join("master.db");
    std::fs::copy(&db, &copy).expect("copy");
    let opened = MasterDb::open(&copy).expect("open");
    let names: Vec<String> = opened
        .overtone_tags()
        .expect("tags")
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, ["Dubs", "Dubs/Deep"]);

    let (ok, again) = run_json(&dir, &["sync", "rekordbox-tags", "--db", db_arg]);
    assert!(ok, "{again}");
    assert_eq!(again["changed"], false);
}

#[test]
fn show_summarizes_serato_cues_loops_and_beatgrid() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("mkdir");

    // A tag-only fixture of Serato's GEOB frames, followed by MPEG frames.
    let mut bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/tags/geob_serato.id3"),
    )
    .expect("geob_serato fixture");
    for i in 0..60u8 {
        let mut frame = vec![0u8; 417];
        frame[..4].copy_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
        frame[200] = i;
        bytes.extend_from_slice(&frame);
    }
    let serato = music.join("serato.mp3");
    std::fs::write(&serato, bytes).expect("write");
    let plain = music.join("plain.flac");
    overtone_testkit::write_fixture(
        &plain,
        &overtone_testkit::Signal::noise(22_050.0),
        overtone_testkit::Fixture::Flac { bits: 16 },
    )
    .expect("plain");

    let (ok, _) = run_json(&dir, &["scan", music.to_str().expect("utf8")]);
    assert!(ok);

    let (ok, show) = run_json(&dir, &["show", serato.to_str().expect("utf8")]);
    assert!(ok, "{show}");
    assert_eq!(show["serato"]["container"], "mp3");
    assert!(show["serato"]["markers2"].is_object(), "{show}");
    assert!(show["serato"]["beatgrid"]["terminal"]["bpm"].is_number());
    assert_eq!(show["serato"]["issues"], serde_json::json!([]));

    let output = cli(&dir)
        .args(["show", serato.to_str().expect("utf8")])
        .output()
        .expect("run cli");
    assert!(
        output.status.success(),
        "show failed ({})\nstdout: {}\nstderr: {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("Serato"), "{text}");
    assert!(text.contains("beatgrid"), "{text}");

    let (ok, show) = run_json(&dir, &["show", plain.to_str().expect("utf8")]);
    assert!(ok);
    assert_eq!(show["serato"], serde_json::Value::Null);
}

#[test]
fn check_command_analyzes_files_and_zip_without_creating_library() {
    use overtone_testkit::{Fixture, Signal, write_fixture};
    use std::io::Write;

    let dir = TempDir::new().expect("tempdir");
    let wav = dir.path().join("fullband.wav");
    write_fixture(&wav, &Signal::noise(21_000.0), Fixture::Wav { bits: 16 }).expect("wav");

    let zip_path = dir.path().join("pack.zip");
    {
        let file = std::fs::File::create(&zip_path).expect("zip file");
        let mut zip = zip::ZipWriter::new(file);
        zip.start_file("01 Fullband.wav", zip::write::SimpleFileOptions::default())
            .expect("start entry");
        zip.write_all(&std::fs::read(&wav).expect("read wav"))
            .expect("write entry");
        zip.finish().expect("finish zip");
    }

    let output = cli(&dir)
        .args(["--json", "check"])
        .arg(&wav)
        .arg(&zip_path)
        .output()
        .expect("run check");
    assert!(output.status.success(), "{output:?}");
    assert!(
        !dir.path().join("data/library.sqlite").exists(),
        "check must not open or create a library database"
    );

    let json = parse_json_stdout(&output);
    assert_eq!(json["analyzed"], 2);
    assert_eq!(json["items"].as_array().unwrap().len(), 2);
    assert_eq!(json["items"][0]["display_path"], "fullband.wav");
    assert_eq!(
        json["items"][1]["display_path"],
        "pack.zip › 01 Fullband.wav"
    );
}

/// A batch exits nonzero only when it tried something and nothing worked,
/// and prints its one report either way.
#[test]
fn a_batch_fails_only_when_nothing_succeeded() {
    let dir = TempDir::new().expect("tempdir");
    let music = dir.path().join("music");
    std::fs::create_dir_all(&music).expect("mkdir");
    let signal = overtone_testkit::Signal {
        seconds: 0.2,
        ..overtone_testkit::Signal::cd(20_000.0)
    };
    let paths: Vec<String> = ["a.flac", "b.flac"]
        .iter()
        .map(|name| {
            let path = music.join(name);
            overtone_testkit::write_fixture(
                &path,
                &signal,
                overtone_testkit::Fixture::Flac { bits: 16 },
            )
            .expect("fixture");
            path.display().to_string()
        })
        .collect();
    let (a, b) = (paths[0].as_str(), paths[1].as_str());
    let (ok, report) = run_json(&dir, &["scan", music.to_str().expect("utf8")]);
    assert!(ok, "{report}");
    let (ok, _) = run_json(&dir, &["vibe", "add", "Dubs", a, b]);
    assert!(ok);
    for track in [a, b] {
        let (ok, set) = run_json(&dir, &["meta", "set", track, "label", "Hospital"]);
        assert!(ok, "{set}");
    }
    let count = |report: &serde_json::Value, key: &str| report[key].as_array().map(Vec::len);
    let out = dir.path().join("usb");
    let export = |tracks: &[&str]| {
        let mut args = vec!["export", "--to", out.to_str().expect("utf8")];
        args.extend(tracks);
        run_json(&dir, &args)
    };
    let has_ffmpeg = overtone_core::ffmpeg::Ffmpeg::locate().is_ok();

    // One damaged file: the other still counts.
    let intact = std::fs::read(a).expect("read");
    std::fs::write(a, b"not audio").expect("damage");
    let (ok, report) = run_json(&dir, &["tag", "mirror", a, "--write"]);
    assert!(!ok, "{report}");
    assert_eq!(count(&report, "failed"), Some(1));
    let (ok, report) = run_json(&dir, &["tag", "mirror", "--write"]);
    assert!(ok, "{report}");
    assert_eq!(count(&report, "written"), Some(1));
    assert_eq!(count(&report, "failed"), Some(1));
    let (ok, report) = run_json(&dir, &["check", a, b]);
    assert!(ok, "{report}");
    let (ok, report) = run_json(&dir, &["check", a]);
    assert!(!ok, "{report}");
    assert_eq!(report["analyzed"], 1);
    if has_ffmpeg {
        let (ok, report) = export(&[a, b]);
        assert!(ok, "{report}");
        assert_eq!(count(&report, "exported"), Some(1));
        let (ok, report) = export(&[a]);
        assert!(!ok, "{report}");
        assert_eq!(count(&report, "failures"), Some(1));
    }
    // Fingerprinting fails before anything is sent.
    let (ok, config) = run_json(&dir, &["meta", "config", "--acoustid-key", "test"]);
    assert!(ok, "{config}");
    let (ok, report) = run_json(&dir, &["meta", "lookup", a, "--provider", "acoustid"]);
    assert!(!ok, "{report}");
    assert_eq!(report["looked_up"], 1);
    assert_eq!(count(&report, "failures"), Some(1));
    std::fs::write(a, intact).expect("repair");

    // Both files are read when the preview is made, but can't be replaced.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let lock = |mode| {
            std::fs::set_permissions(&music, std::fs::Permissions::from_mode(mode)).expect("chmod");
        };
        lock(0o555);
        // Root writes anyway, so there is nothing to see.
        let locked = std::fs::write(music.join("probe"), b"").is_err();
        if locked {
            let preview = run_json(&dir, &["meta", "apply"]);
            let written = run_json(&dir, &["meta", "apply", "--write"]);
            let restored = run_json(&dir, &["tag", "restore", b, "--write"]);
            lock(0o755);
            assert!(preview.0, "a preview attempts nothing: {}", preview.1);
            assert!(!written.0, "{}", written.1);
            assert_eq!(count(&written.1, "failed"), Some(2));
            assert!(!restored.0, "{}", restored.1);
            assert_eq!(count(&restored.1, "failed"), Some(1));
        }
        lock(0o755);
        let _ = std::fs::remove_file(music.join("probe"));
    }

    let (ok, report) = run_json(&dir, &["meta", "apply", "--write"]);
    assert!(ok, "{report}");
    let (ok, report) = run_json(&dir, &["meta", "apply", "--write"]);
    assert!(ok, "nothing left to do isn't a failure: {report}");
    // FLACs can't be converted to FLAC: skipped, not failed.
    let (ok, report) = run_json(&dir, &["convert", a, b, "--write"]);
    assert!(ok, "{report}");
    assert_eq!(count(&report, "skipped"), Some(2));
    let (ok, report) = run_json(&dir, &["repair", "--write"]);
    assert!(ok, "{report}");
}

/// Two sets a week apart, with one track in both.
fn serato_history(path: &Path) {
    use overtone_sync_serato::history::fixture::write_database;
    use overtone_sync_serato::history::{HistoryEntry, HistorySession};
    let sessions: Vec<HistorySession> =
        [["hook", "a", "b", "c", "d"], ["hook", "e", "f", "g", "h"]]
            .iter()
            .zip([1_704_484_800, 1_704_484_800 + 7 * 86_400])
            .map(|(names, start)| HistorySession {
                started_at: start,
                ended_at: Some(start + 1000),
                entries: names
                    .iter()
                    .zip(0..)
                    .map(|(name, at)| HistoryEntry {
                        loaded_at: start + at * 200,
                        released_at: Some(start + at * 200 + 300),
                        deck: Some(at % 2 + 1),
                        marked_played: true,
                        path: Some(format!("/Old/{name}.mp3")),
                        file_name: Some(format!("{name}.mp3")),
                        title: Some((*name).to_owned()),
                        ..HistoryEntry::default()
                    })
                    .collect(),
                ..HistorySession::default()
            })
            .collect();
    drop(write_database(path, &sessions).expect("serato database"));
}

#[test]
fn play_history_is_imported_counted_and_exported() {
    let dir = TempDir::new().expect("tempdir");
    let master = dir.path().join("master.sqlite");
    serato_history(&master);
    let master = master.to_str().expect("utf-8");

    // Nothing is read until the DJ asks.
    let (ok, before) = run_json(&dir, &["history", "summary"]);
    assert!(ok);
    assert_eq!(before["record"]["entries"], 0);

    let (ok, done) = run_json(&dir, &["history", "import", "--serato-master", master]);
    assert!(ok, "{done}");
    assert_eq!(
        (&done["sessions_added"], &done["entries_added"]),
        (&2.into(), &10.into())
    );
    let (_, again) = run_json(&dir, &["history", "import", "--serato-master", master]);
    assert_eq!(again["entries_added"], 0);

    let (_, summary) = run_json(&dir, &["history", "summary"]);
    assert_eq!(summary["totals"]["plays"], 10);
    assert_eq!(summary["totals"]["sets"], 2);
    let (_, sets) = run_json(&dir, &["history", "sets"]);
    let id = sets[0]["id"].to_string();

    // Ignoring a set takes it out of every command alike.
    let (ok, _) = run_json(&dir, &["history", "label", &id, "ignored"]);
    assert!(ok);
    let (_, summary) = run_json(&dir, &["history", "summary"]);
    assert_eq!(summary["totals"]["plays"], 5);
    let output = cli(&dir)
        .args(["history", "export", "--table", "plays"])
        .output()
        .expect("run cli");
    assert!(output.status.success(), "{output:?}");
    let csv = String::from_utf8(output.stdout).expect("utf-8");
    assert_eq!(csv.lines().count(), 6, "{csv}");

    let (ok, error) = run_json(&dir, &["history", "tracks", "--since", "yesterday"]);
    assert!(!ok);
    assert_eq!(error["error"]["code"], "play_history");
}

#[test]
fn a_damaged_history_is_reported_and_changes_nothing() {
    let dir = TempDir::new().expect("tempdir");
    let master = dir.path().join("master.sqlite");
    std::fs::write(&master, b"not a database").expect("write");
    let (_, done) = run_json(
        &dir,
        &[
            "history",
            "import",
            "--serato-master",
            master.to_str().expect("utf-8"),
        ],
    );
    assert_eq!(done["sources"][0]["status"], "failed", "{done}");
    assert_eq!(done["entries_added"], 0);
    assert_eq!(std::fs::read(&master).expect("read"), b"not a database");
}

#[test]
fn library_health_filters_reviews_and_keeps_trend_points_as_json() {
    let dir = TempDir::new().expect("tempdir");
    let (ok, value) = run_json(&dir, &["vibe", "create", "Dubs"]);
    assert!(ok, "{value}");
    let (ok, first) = run_json(
        &dir,
        &[
            "health",
            "--category",
            "organization",
            "--severity",
            "notice",
            "--search",
            "DUBS",
        ],
    );
    assert!(ok, "{first}");
    let findings = first["findings"].as_array().expect("findings");
    assert_eq!(findings.len(), 1, "{first}");
    assert_eq!(findings[0]["title"], "Empty vibe");
    let id = findings[0]["id"].as_str().expect("finding ID");
    assert_eq!(first["snapshots"].as_array().expect("snapshots").len(), 1);

    let (ok, dismissed) = run_json(&dir, &["health", "dismiss", id]);
    assert!(ok, "{dismissed}");
    assert_eq!(dismissed["updated"], 1);
    let (ok, filtered) = run_json(&dir, &["health"]);
    assert!(ok, "{filtered}");
    assert_eq!(filtered["findings"], serde_json::json!([]));
    let (ok, second) = run_json(&dir, &["health", "--refresh", "--status", "dismissed"]);
    assert!(ok, "{second}");
    assert_eq!(second["findings"][0]["id"], id);
    assert_eq!(second["snapshots"].as_array().expect("snapshots").len(), 2);

    let (ok, restored) = run_json(&dir, &["health", "restore", id]);
    assert!(ok, "{restored}");
    assert_eq!(restored["updated"], 1);
}

#[test]
fn history_reconciles_and_saves_decisions_in_json_mode() {
    use overtone_core::library::Library;
    use overtone_sync_serato::history::fixture::write_database;
    use overtone_sync_serato::history::{HistoryEntry, HistorySession};
    use overtone_testkit::{Fixture, Signal, write_fixture};

    let dir = TempDir::new().expect("tempdir");
    let sources = dir.path().join("master.sqlite");
    let music = dir.path().join("Music/Deep");
    std::fs::create_dir_all(&music).expect("music");
    let library_path = dir.path().join("data/library.sqlite");
    let at = 1_704_484_800;
    drop(
        write_database(
            &sources,
            &[HistorySession {
                started_at: at,
                ended_at: Some(at + 180),
                entries: vec![HistoryEntry {
                    loaded_at: at,
                    released_at: Some(at + 180),
                    marked_played: true,
                    path: Some("/Volumes/Old/Music/Deep/found.wav".to_owned()),
                    file_name: Some("found.wav".to_owned()),
                    title: Some("Found".to_owned()),
                    duration_ms: Some(1_000),
                    ..HistoryEntry::default()
                }],
                ..HistorySession::default()
            }],
        )
        .expect("history fixture"),
    );

    let (ok, imported) = run_json(
        &dir,
        &[
            "history",
            "import",
            "--serato-master",
            sources.to_str().expect("path"),
        ],
    );
    assert!(ok, "{imported}");
    let (ok, unresolved) = run_json(&dir, &["history", "reconcile"]);
    assert!(ok, "{unresolved}");
    let row = &unresolved["rows"][0];
    assert_eq!(row["method"], "none");
    let entry = row["entry_id"].to_string();

    write_fixture(
        &music.join("found.wav"),
        &Signal {
            seconds: 1.0,
            ..Signal::cd(18_000.0)
        },
        Fixture::Wav { bits: 16 },
    )
    .expect("audio fixture");
    let (ok, scan) = run_json(&dir, &["scan", music.to_str().expect("path")]);
    assert!(ok, "{scan}");
    let library = Library::open(&library_path).expect("library");
    let track = library.tracks().expect("tracks")[0].id.0.to_string();
    drop(library);

    let (ok, matched) = run_json(&dir, &["history", "reconcile", "--all"]);
    assert!(ok, "{matched}");
    assert_eq!(matched["rows"][0]["method"], "relocated");

    for (command, decision, method) in [
        ("reject", "reject", "rejected"),
        ("associate", "associate", "manual"),
        ("clear-decision", "clear", "relocated"),
    ] {
        let (ok, saved) = run_json(&dir, &["history", command, &entry, &track]);
        assert!(ok, "{saved}");
        assert_eq!(saved["decision"], decision);
        let (ok, result) = run_json(&dir, &["history", "reconcile", "--all"]);
        assert!(ok, "{result}");
        assert_eq!(result["rows"][0]["method"], method);
    }
}

#[test]
fn library_backup_preview_recovery_and_portable_restore_are_json() {
    let dir = TempDir::new().expect("tempdir");
    assert!(run_json(&dir, &["vibe", "create", "Deep"]).0);
    let (ok, saved) = run_json(&dir, &["backup", "create"]);
    assert!(ok, "{saved}");
    let id = saved["id"].as_str().expect("snapshot ID");
    assert!(run_json(&dir, &["vibe", "rename", "Deep", "Late"]).0);
    let (ok, preview) = run_json(&dir, &["backup", "preview", id]);
    assert!(ok, "{preview}");
    let change = &preview[0];
    assert_eq!(change["snapshot"], "Deep");
    assert_eq!(change["current"], "Late");
    let selected = change["id"].as_str().expect("change ID");
    let (ok, recovered) = run_json(&dir, &["backup", "recover", id, "--select", selected]);
    assert!(ok, "{recovered}");
    assert_eq!(recovered["applied"], 1);
    let (ok, events) = run_json(
        &dir,
        &["backup", "history", "--kind", "vibe", "--limit", "1"],
    );
    assert!(ok, "{events}");
    assert_eq!(events[0]["current"], "Deep");
    let archive = dir.path().join("copy.overtone-backup");
    let archive = archive.to_str().unwrap();
    assert!(run_json(&dir, &["backup", "export", archive]).0);
    assert!(run_json(&dir, &["backup", "verify-archive", archive]).0);
    let target = dir.path().join("new.sqlite");
    let target = target.to_str().unwrap();
    let (ok, result) = run_json(&dir, &["--library", target, "backup", "restore", archive]);
    assert!(ok, "{result}");
    assert!(!run_json(&dir, &["--library", target, "backup", "restore", archive]).0);
    let (ok, vibes) = run_json(&dir, &["--library", target, "vibe", "ls"]);
    assert!(ok, "{vibes}");
    assert_eq!(vibes[0]["path"], "Deep");
}

#[test]
fn cli_edits_on_a_mirrored_library_enqueue_companion_outbox_ops() {
    use std::collections::{BTreeMap, HashMap, HashSet};

    use overtone_companion::CompanionOp;
    use overtone_core::library::{Library, MirrorConfig, MirrorState, ScannedTrack};
    use overtone_core::model::{
        AudioProperties, EmbeddedKeyBpm, HostId, MetadataField, NewSuggestion, Provider,
        QualityReport, QualityVerdict, RemoteTrackId, RemoteVibeId, ReviewStatus, Secret,
        TrackTags,
    };

    let dir = TempDir::new().expect("tempdir");
    let library_path = dir.path().join("data/library.sqlite");
    std::fs::create_dir_all(library_path.parent().expect("parent")).expect("mkdir");
    let mirror_root = dir.path().join("mirror");
    std::fs::create_dir(&mirror_root).expect("mkdir mirror");

    let (mirrored_id, local_id, suggestion_id) = {
        let library = Library::open(&library_path).expect("open");
        library
            .companion_client()
            .upsert_companion_host(
                &HostId::new("home"),
                "Home Server",
                "http://home:4242",
                &Secret::new("tok-home"),
            )
            .expect("mirror host");
        library
            .set_mirror_config(&MirrorConfig {
                host_id: HostId::new("home"),
                root: mirror_root.display().to_string(),
                all_tracks: true,
                vibe_slugs: Vec::new(),
                vibe_ids: BTreeMap::new(),
            })
            .expect("mirror config");

        let scanned = |path: &str, hash: &str| ScannedTrack {
            path: path.to_owned(),
            file_size: 100,
            modified_at: 1000,
            audio_hash: Some(hash.to_owned()),
            properties: AudioProperties::default(),
            tags: TrackTags::default(),
            embedded: EmbeddedKeyBpm::default(),
        };
        let (mirrored_id, _) = library
            .upsert_scanned(&scanned(
                &mirror_root.join("track.flac").display().to_string(),
                "hash-m",
            ))
            .expect("mirrored track");
        let (local_id, _) = library
            .upsert_scanned(&scanned("/local/unmirrored.flac", "hash-l"))
            .expect("local track");
        library
            .link_mirror_track(
                &HostId::new("home"),
                mirrored_id,
                RemoteTrackId(42),
                Some("hash-m"),
                MirrorState::Linked,
            )
            .expect("link mirror");

        let report = QualityReport {
            verdict: QualityVerdict::Warning,
            cutoff_hz: Some(16_000.0),
            confidence: Some(0.8),
            reason: Some("low cutoff".to_owned()),
            analyzer_version: 1,
            analyzed_at: 1000,
            review: ReviewStatus::Unreviewed,
            reviewed_at: None,
            spectral_verdict: None,
            spectral_confidence: None,
            model: None,
            bit_depth_padded: false,
        };
        library
            .save_quality_report(mirrored_id, &report)
            .expect("quality mirrored");
        library
            .save_quality_report(local_id, &report)
            .expect("quality local");

        library
            .add_suggestions(
                mirrored_id,
                &[NewSuggestion {
                    field: MetadataField::Label,
                    value: "Hyperdub".to_owned(),
                    provider: Provider::Discogs,
                    provider_ref: None,
                    confidence: Some(0.95),
                }],
            )
            .expect("suggestion");
        let suggestion_id = library.suggestions(Some(mirrored_id), None).expect("list")[0].id;

        (mirrored_id, local_id, suggestion_id)
    };

    let mirrored_arg = mirrored_id.0.to_string();
    let local_arg = local_id.0.to_string();
    let suggestion_arg = suggestion_id.0.to_string();

    let must_ok = |args: &[&str]| {
        let (ok, val) = run_json(&dir, args);
        assert!(ok, "{args:?} failed: {val}");
    };

    // Vibe create, rename (with remote_vibe_id mapped), add, rm, and delete.
    must_ok(&["vibe", "create", "Dubs"]);
    {
        let library = Library::open(&library_path).expect("open");
        let dubs = library
            .vibe_by_path(&"Dubs".parse().expect("path"))
            .expect("query")
            .expect("dubs");
        library
            .companion_client()
            .replace_companion_vibe_map(
                &HostId::new("home"),
                &HashMap::from([(RemoteVibeId(7), dubs.id)]),
            )
            .expect("map vibe");
    }
    must_ok(&["vibe", "rename", "Dubs", "Rollers"]);
    must_ok(&["vibe", "add", "Rollers", &mirrored_arg, &local_arg]);
    must_ok(&["vibe", "rm", "Rollers", &mirrored_arg, &local_arg]);
    // Deleting a vibe on a mirrored library must NOT enqueue VibeDelete to the mirror host.
    must_ok(&["vibe", "delete", "Rollers"]);
    // Adding to a brand-new vibe queues VibeCreate followed by VibeAssign.
    must_ok(&["vibe", "add", "Late Night", &mirrored_arg]);

    // Metadata set, reset, accept suggestion, and quality review.
    must_ok(&["meta", "set", &mirrored_arg, "genre", "Dubstep"]);
    must_ok(&["meta", "set", &local_arg, "genre", "Techno"]);
    must_ok(&["meta", "reset", &mirrored_arg, "genre"]);
    must_ok(&["meta", "accept", &suggestion_arg]);
    must_ok(&["review", &mirrored_arg, "ok"]);
    must_ok(&["review", &local_arg, "ok"]);

    let library = Library::open(&library_path).expect("open");
    let entries = library
        .companion_client()
        .list_companion_outbox(&HostId::new("home"))
        .expect("outbox");
    let ops: Vec<CompanionOp> = entries
        .iter()
        .map(|entry| serde_json::from_str(&entry.payload).expect("json"))
        .collect();

    assert_eq!(
        ops,
        vec![
            CompanionOp::VibeCreate {
                path: "Dubs".to_owned(),
            },
            CompanionOp::VibeRename {
                old_slug: "dubs".to_owned(),
                new_path: "Rollers".to_owned(),
                vibe_id: Some(RemoteVibeId(7)),
            },
            CompanionOp::VibeAssign {
                remote_track_id: RemoteTrackId(42),
                vibe_slug: "rollers".to_owned(),
                vibe_id: Some(RemoteVibeId(7)),
            },
            CompanionOp::VibeUnassign {
                remote_track_id: RemoteTrackId(42),
                vibe_slug: "rollers".to_owned(),
                vibe_id: Some(RemoteVibeId(7)),
            },
            CompanionOp::VibeCreate {
                path: "Late Night".to_owned(),
            },
            CompanionOp::VibeAssign {
                remote_track_id: RemoteTrackId(42),
                vibe_slug: "late-night".to_owned(),
                vibe_id: None,
            },
            CompanionOp::SetFieldOverride {
                remote_track_id: RemoteTrackId(42),
                field: MetadataField::Genre,
                value: Some("Dubstep".to_owned()),
            },
            CompanionOp::ClearFieldOverride {
                remote_track_id: RemoteTrackId(42),
                field: MetadataField::Genre,
            },
            CompanionOp::SetFieldOverride {
                remote_track_id: RemoteTrackId(42),
                field: MetadataField::Label,
                value: Some("Hyperdub".to_owned()),
            },
            CompanionOp::SetReview {
                remote_track_id: RemoteTrackId(42),
                review: ReviewStatus::VerifiedOk,
            },
        ]
    );
    assert_eq!(
        library
            .companion_client()
            .companion_pending_track_ids(&HostId::new("home"))
            .expect("pending"),
        HashSet::from([RemoteTrackId(42)])
    );
}

#[test]
fn ls_padded_filters_to_zero_padded_bit_depth_tracks() {
    use overtone_core::library::{Library, ScannedTrack};
    use overtone_core::model::{
        AudioProperties, EmbeddedKeyBpm, QualityReport, QualityVerdict, ReviewStatus, TrackTags,
    };

    let dir = tempfile::TempDir::new().expect("tempdir");
    let db = dir.path().join("data/library.sqlite");
    let library = Library::open(&db).expect("open");

    let scan = |path: &str, title: &str| ScannedTrack {
        path: path.to_owned(),
        file_size: 1000,
        modified_at: 1,
        audio_hash: None,
        properties: AudioProperties {
            bit_depth: Some(24),
            ..AudioProperties::default()
        },
        tags: TrackTags {
            title: Some(title.to_owned()),
            ..TrackTags::default()
        },
        embedded: EmbeddedKeyBpm::default(),
    };
    let (padded_id, _) = library
        .upsert_scanned(&scan("/m/padded.flac", "Padded"))
        .expect("padded");
    let (clean_id, _) = library
        .upsert_scanned(&scan("/m/clean.flac", "Clean"))
        .expect("clean");
    let (_unchecked_id, _) = library
        .upsert_scanned(&scan("/m/unchecked.flac", "Unchecked"))
        .expect("unchecked");

    let report = |bit_depth_padded: bool| QualityReport {
        verdict: QualityVerdict::Pass,
        cutoff_hz: Some(21_000.0),
        confidence: Some(0.95),
        reason: Some("Full-band spectrum".to_owned()),
        analyzer_version: 8,
        analyzed_at: 1000,
        review: ReviewStatus::Unreviewed,
        reviewed_at: None,
        spectral_verdict: Some(QualityVerdict::Pass),
        spectral_confidence: Some(0.95),
        model: None,
        bit_depth_padded,
    };
    library
        .save_quality_report(padded_id, &report(true))
        .expect("save padded");
    library
        .save_quality_report(clean_id, &report(false))
        .expect("save clean");
    drop(library);

    let (ok, rows) = run_json(&dir, &["ls", "--padded"]);
    assert!(ok, "ls --padded failed: {rows}");
    let items = rows.as_array().expect("json array");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["id"], padded_id.0);
    assert_eq!(items[0]["quality"]["bit_depth_padded"], true);
}

#[test]
fn block_names_and_missing_blocks_have_their_own_errors() {
    let dir = TempDir::new().expect("tempdir");
    let (ok, blocks) = run_json(&dir, &["block", "ls"]);
    assert!(ok, "{blocks}");
    assert_eq!(blocks, serde_json::json!([]));
    for (args, code) in [
        (&["block", "delete", "Nope"][..], "not_found"),
        (&["block", "delete", "a/b"][..], "invalid_block"),
        (&["block", "create", "Peak", "999"][..], "not_found"),
    ] {
        let (ok, err) = run_json(&dir, args);
        assert!(!ok);
        assert_eq!(err["error"]["code"], code, "{args:?}: {err}");
    }
}

#[test]
fn planned_sets_hold_blocks_by_name() {
    let dir = TempDir::new().expect("tempdir");
    let (ok, plans) = run_json(&dir, &["plan", "ls"]);
    assert!(ok, "{plans}");
    assert_eq!(plans, serde_json::json!([]));
    for (args, code) in [
        (&["plan", "create", "Friday", "Nope"][..], "not_found"),
        (&["plan", "delete", "Friday"][..], "not_found"),
        (&["plan", "delete", "a/b"][..], "invalid_block"),
    ] {
        let (ok, err) = run_json(&dir, args);
        assert!(!ok);
        assert_eq!(err["error"]["code"], code, "{args:?}: {err}");
    }
}

#[test]
fn energy_levels_go_from_one_to_five() {
    let dir = TempDir::new().expect("tempdir");
    let (ok, levels) = run_json(&dir, &["energy", "ls"]);
    assert!(ok, "{levels}");
    assert_eq!(levels, serde_json::json!([]));
    let (ok, err) = run_json(&dir, &["energy", "set", "4", "999"]);
    assert!(!ok);
    assert_eq!(err["error"]["code"], "not_found", "{err}");
}
