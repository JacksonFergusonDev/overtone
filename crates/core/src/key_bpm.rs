//! Importing key and BPM from DJ apps' libraries.
//!
//! Everything here only reads. Serato 4's `master.sqlite` and Rekordbox's
//! `master.db` are copied (with their `-wal`) to a temporary folder and
//! opened there, because SQLite can create files beside any database it
//! opens. `database V2` and `collection.nml` are read as bytes. None of
//! this needs the apps closed: a copy taken while an app runs is at worst
//! a little behind it.
//!
//! Each app's tracks are matched to library tracks by NFC-normalized
//! absolute path. An import replaces everything stored from that app; an
//! app whose library isn't found, or fails to read, keeps what was stored
//! before, so a busy file loses nothing. Older Serato versions keep one
//! library per drive, so only tracks on the drives read are replaced.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use overtone_fs::FsError;
use overtone_library::{DjKeyBpm, Library};
use overtone_model::{KeyBpmSource, MusicalKey, TrackId};
use overtone_sync_rekordbox::master_db::{self, MasterDb};
use overtone_sync_serato::library::{
    DATABASE_V2, MASTER_SQLITE_RELATIVE, SeratoKeyBpm, read_database_v2, read_master_sqlite,
};
use overtone_sync_serato::{SERATO_DIR_NAME, serato_dir_for};
use overtone_sync_traktor as traktor;
use serde::{Deserialize, Serialize};
use ts_rs::TS;
use unicode_normalization::UnicodeNormalization;

use crate::CoreError;
use crate::rekordbox_db::{MASTER_DB_RELATIVE, working_copy};

/// Where to look for each DJ app's library. `None` or empty skips an app.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KeyBpmSources {
    /// The home folder, for resolving Serato paths on the startup disk.
    pub home: PathBuf,
    /// Serato 4's `master.sqlite`. When present it is used instead of
    /// `serato_dirs`.
    pub serato_master: Option<PathBuf>,
    /// `_Serato_` folders holding `database V2`.
    pub serato_dirs: Vec<PathBuf>,
    pub traktor_collection: Option<PathBuf>,
    pub rekordbox_db: Option<PathBuf>,
}

impl KeyBpmSources {
    /// The apps' default locations: Serato 4's library, `~/Music/_Serato_`
    /// and `_Serato_` on each mounted drive, the newest Traktor
    /// `collection.nml`, and `~/Library/Pioneer/rekordbox/master.db`.
    pub fn default_locations() -> Result<Self, CoreError> {
        let home = overtone_fs::paths::home_dir().ok_or(CoreError::NoDataDir)?;
        let mut serato_dirs = vec![home.join("Music").join(SERATO_DIR_NAME)];
        if let Ok(volumes) = std::fs::read_dir("/Volumes") {
            let mut found: Vec<PathBuf> = volumes
                .filter_map(Result::ok)
                .map(|volume| volume.path().join(SERATO_DIR_NAME))
                .filter(|dir| dir.is_dir())
                .collect();
            found.sort();
            serato_dirs.extend(found);
        }
        let traktor_collection = overtone_fs::paths::documents_dir().and_then(|documents| {
            traktor::find_collections(&documents)
                .into_iter()
                .max_by_key(|path| std::fs::metadata(path).and_then(|m| m.modified()).ok())
        });
        Ok(Self {
            serato_master: Some(home.join(MASTER_SQLITE_RELATIVE)),
            serato_dirs,
            traktor_collection,
            rekordbox_db: Some(home.join(MASTER_DB_RELATIVE)),
            home,
        })
    }
}

/// What happened with one app.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum KeyBpmImportStatus {
    /// Its library was read and what it says about library tracks stored.
    Imported,
    /// No library was found; what was stored before is kept.
    NotFound,
    /// The library couldn't be read; what was stored before is kept.
    Failed,
}

/// One app's import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyBpmImport {
    pub source: KeyBpmSource,
    pub status: KeyBpmImportStatus,
    /// The library file or files read.
    pub paths: Vec<String>,
    /// Tracks the app's library lists.
    pub tracks_read: usize,
    /// Of those, tracks in Overtone's library with a key or BPM.
    pub matched: usize,
    /// Why the import failed.
    pub message: Option<String>,
}

/// Every app's import.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct KeyBpmImportReport {
    pub imports: Vec<KeyBpmImport>,
}

/// One track as an app's library has it.
struct Found {
    path: PathBuf,
    bpm: Option<f64>,
    key: Option<String>,
}

/// What reading one app gave.
struct AppLibrary {
    /// The files read.
    paths: Vec<String>,
    tracks: Vec<Found>,
    /// The `_Serato_` folders read, when each covers only its own drive.
    /// `None` when the library covers every drive.
    serato_dirs: Option<HashSet<PathBuf>>,
}

/// `None` when no library was there.
type Read = Option<AppLibrary>;

type Reader = fn(&KeyBpmSources) -> Result<Read, CoreError>;

fn nfc(path: &Path) -> String {
    path.to_string_lossy().nfc().collect()
}

fn display(path: &Path) -> String {
    path.display().to_string()
}

fn from_serato(tracks: Vec<SeratoKeyBpm>) -> Vec<Found> {
    tracks
        .into_iter()
        .map(|t| Found {
            path: t.path,
            bpm: t.bpm,
            key: t.key,
        })
        .collect()
}

fn read_serato(sources: &KeyBpmSources) -> Result<Read, CoreError> {
    if let Some(master) = sources.serato_master.as_deref().filter(|p| p.is_file()) {
        let (_dir, copy) = working_copy(master)?;
        let tracks = read_master_sqlite(&copy)?;
        return Ok(Some(AppLibrary {
            paths: vec![display(master)],
            tracks: from_serato(tracks),
            serato_dirs: None,
        }));
    }
    let mut paths = Vec::new();
    let mut tracks = Vec::new();
    let mut read = HashSet::new();
    for dir in &sources.serato_dirs {
        let database = dir.join(DATABASE_V2);
        if !database.is_file() {
            continue;
        }
        let bytes = std::fs::read(&database).map_err(|err| FsError::io(&database, err))?;
        tracks.extend(from_serato(read_database_v2(&bytes, dir, &sources.home)?));
        paths.push(display(&database));
        read.insert(dir.clone());
    }
    Ok((!paths.is_empty()).then_some(AppLibrary {
        paths,
        tracks,
        serato_dirs: Some(read),
    }))
}

fn read_traktor(sources: &KeyBpmSources) -> Result<Read, CoreError> {
    let Some(path) = sources
        .traktor_collection
        .as_deref()
        .filter(|p| p.is_file())
    else {
        return Ok(None);
    };
    let bytes = std::fs::read(path).map_err(|err| FsError::io(path, err))?;
    let tracks = traktor::read_key_bpm(&bytes)?
        .into_iter()
        .map(|t| {
            // Traktor's own notation when it reads as a key, else the
            // numeric key it stores alongside.
            let key = t
                .key_text
                .clone()
                .filter(|text| MusicalKey::parse(text).is_some())
                .or_else(|| {
                    t.musical_key
                        .and_then(MusicalKey::from_traktor)
                        .map(|key| key.name().to_string())
                })
                .or(t.key_text);
            Found {
                path: t.path,
                bpm: t.bpm,
                key,
            }
        })
        .collect();
    Ok(Some(AppLibrary {
        paths: vec![display(path)],
        tracks,
        serato_dirs: None,
    }))
}

fn read_rekordbox(sources: &KeyBpmSources) -> Result<Read, CoreError> {
    let Some(live) = sources.rekordbox_db.as_deref().filter(|p| p.is_file()) else {
        return Ok(None);
    };
    let (_dir, copy) = working_copy(live)?;
    let db = MasterDb::open(&copy)?;
    let rows = db.key_bpm_by_path()?;
    db.close()?;
    let tracks = rows
        .into_iter()
        .map(|(path, (bpm, key))| Found {
            path: PathBuf::from(path),
            bpm,
            key,
        })
        .collect();
    Ok(Some(AppLibrary {
        paths: vec![display(live)],
        tracks,
        serato_dirs: None,
    }))
}

/// Reads each DJ app's library and stores what it says about tracks in
/// Overtone's library. One app failing doesn't stop the others.
pub fn import_key_bpm(
    library: &mut Library,
    sources: &KeyBpmSources,
) -> Result<KeyBpmImportReport, CoreError> {
    let all_tracks = library.track_paths_under("")?;
    let by_path: HashMap<String, TrackId> = all_tracks
        .iter()
        .map(|(id, path)| (master_db::normalize_path(path), *id))
        .collect();
    let readers: [(KeyBpmSource, Reader); 3] = [
        (KeyBpmSource::Serato, read_serato),
        (KeyBpmSource::Traktor, read_traktor),
        (KeyBpmSource::Rekordbox, read_rekordbox),
    ];
    let mut imports = Vec::new();
    for (source, read) in readers {
        let import = match read(sources) {
            Ok(None) => KeyBpmImport {
                source,
                status: KeyBpmImportStatus::NotFound,
                paths: Vec::new(),
                tracks_read: 0,
                matched: 0,
                message: None,
            },
            Err(err) => KeyBpmImport {
                source,
                status: KeyBpmImportStatus::Failed,
                paths: Vec::new(),
                tracks_read: 0,
                matched: 0,
                message: Some(err.to_string()),
            },
            Ok(Some(AppLibrary {
                paths,
                tracks,
                serato_dirs,
            })) => {
                let tracks_read = tracks.len();
                let rows: Vec<DjKeyBpm> = tracks
                    .into_iter()
                    .filter_map(|f| {
                        Some(DjKeyBpm {
                            track_id: *by_path.get(&nfc(&f.path))?,
                            bpm: f.bpm,
                            key: f.key,
                        })
                    })
                    .collect();
                // Tracks on drives whose library wasn't there to read.
                let keep: HashSet<TrackId> = serato_dirs.map_or_else(HashSet::new, |read| {
                    all_tracks
                        .iter()
                        .filter(|(_, path)| {
                            !read.contains(&serato_dir_for(Path::new(path), &sources.home).0)
                        })
                        .map(|(id, _)| *id)
                        .collect()
                });
                let matched = library.replace_dj_key_bpm_except(source, &rows, &keep)?;
                KeyBpmImport {
                    source,
                    status: KeyBpmImportStatus::Imported,
                    paths,
                    tracks_read,
                    matched,
                    message: None,
                }
            }
        };
        imports.push(import);
    }
    Ok(KeyBpmImportReport { imports })
}

#[cfg(test)]
mod tests {
    use overtone_library::ScannedTrack;
    use overtone_model::TrackTags;
    use overtone_sync_serato::codec::{CrateFile, Record};
    use tempfile::TempDir;

    use super::*;

    fn add(library: &mut Library, path: &Path) -> TrackId {
        library
            .upsert_scanned(&ScannedTrack {
                path: path.to_string_lossy().into_owned(),
                file_size: 1,
                modified_at: 1,
                tags: TrackTags::default(),
                ..ScannedTrack::default()
            })
            .expect("upsert")
            .0
    }

    fn database_v2(pfils: &[(&str, &str, &str)]) -> Vec<u8> {
        let mut file = CrateFile { records: vec![] };
        for (pfil, bpm, key) in pfils {
            file.records.push(Record::container(
                *b"otrk",
                vec![
                    Record::text(*b"pfil", pfil),
                    Record::text(*b"tbpm", bpm),
                    Record::text(*b"tkey", key),
                ],
            ));
        }
        file.to_bytes().expect("bytes")
    }

    #[test]
    fn imports_each_app_and_keeps_missing_ones() {
        let dir = TempDir::new().expect("dir");
        let home = dir.path().join("home");
        let music = home.join("Music");
        let a = music.join("a.mp3");
        // Overtone stores the NFC form; the apps may store NFD.
        let b = music.join("Caf\u{e9}.flac");
        let mut library = Library::open_in_memory().expect("open");
        let a_id = add(&mut library, &a);
        let b_id = add(&mut library, &b);

        let serato = music.join(SERATO_DIR_NAME);
        std::fs::create_dir_all(&serato).expect("serato dir");
        let relative = |p: &Path| p.to_string_lossy().trim_start_matches('/').to_string();
        std::fs::write(
            serato.join(DATABASE_V2),
            database_v2(&[
                (&relative(&a), "128.00", "Fm"),
                (&relative(&music.join("not in library.mp3")), "1", "Am"),
            ]),
        )
        .expect("database V2");

        let nml = dir.path().join("collection.nml");
        // The startup volume's name, or the drive on Windows.
        let (volume, _) = traktor::volume_for(&music, "Macintosh HD");
        let dir_attr: String = music
            .components()
            .filter_map(|c| match c {
                std::path::Component::Normal(name) => Some(format!("{}/:", name.to_string_lossy())),
                _ => None,
            })
            .collect();
        std::fs::write(
            &nml,
            format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>
<NML VERSION="20"><COLLECTION ENTRIES="1">
<ENTRY><LOCATION DIR="/:{dir_attr}" FILE="Cafe&#x301;.flac" VOLUME="{volume}"></LOCATION><INFO KEY=""/><TEMPO BPM="174.000000"/><MUSICAL_KEY VALUE="21"/></ENTRY>
</COLLECTION><PLAYLISTS><NODE TYPE="FOLDER" NAME="$ROOT"><SUBNODES COUNT="0"></SUBNODES></NODE></PLAYLISTS></NML>
"#
            ),
        )
        .expect("nml");

        let rekordbox = dir.path().join("rekordbox/master.db");
        std::fs::create_dir_all(rekordbox.parent().expect("parent")).expect("rb dir");
        master_db::fixture::create(&rekordbox, &[("1", a.to_str().expect("utf8"))])
            .expect("master.db");

        let sources = KeyBpmSources {
            home: home.clone(),
            serato_master: Some(dir.path().join("no master.sqlite")),
            serato_dirs: vec![serato],
            traktor_collection: Some(nml),
            rekordbox_db: Some(rekordbox.clone()),
        };
        let report = import_key_bpm(&mut library, &sources).expect("import");
        let summary: Vec<_> = report
            .imports
            .iter()
            .map(|i| (i.source, i.status, i.tracks_read, i.matched))
            .collect();
        assert_eq!(
            summary,
            [
                (KeyBpmSource::Serato, KeyBpmImportStatus::Imported, 2, 1),
                (KeyBpmSource::Traktor, KeyBpmImportStatus::Imported, 1, 1),
                (KeyBpmSource::Rekordbox, KeyBpmImportStatus::Imported, 1, 1),
            ]
        );

        let a_track = library.track(a_id).expect("a");
        assert_eq!(a_track.key_bpm.bpm, Some(128.0));
        assert_eq!(a_track.key_bpm.bpm_source, Some(KeyBpmSource::Serato));
        assert_eq!(
            a_track
                .key_bpm
                .key
                .as_ref()
                .and_then(|k| k.camelot.as_deref()),
            Some("4A")
        );
        assert!(a_track.key_bpm.key_disagrees, "Rekordbox says 8A");
        let b_track = library.track(b_id).expect("b");
        assert_eq!(b_track.key_bpm.bpm_source, Some(KeyBpmSource::Traktor));
        assert_eq!(
            b_track.key_bpm.key.as_ref().and_then(|k| k.name.as_deref()),
            Some("Am")
        );

        // With Rekordbox gone, its values stay.
        std::fs::remove_file(&rekordbox).expect("remove");
        let report = import_key_bpm(&mut library, &sources).expect("import again");
        assert_eq!(report.imports[2].status, KeyBpmImportStatus::NotFound);
        let a_track = library.track(a_id).expect("a");
        assert!(
            a_track
                .key_bpm
                .readings
                .iter()
                .any(|r| r.source == KeyBpmSource::Rekordbox)
        );
    }

    #[test]
    fn an_unplugged_drive_keeps_its_serato_values() {
        let dir = TempDir::new().expect("dir");
        let home = dir.path().join("home");
        let serato = home.join("Music").join(SERATO_DIR_NAME);
        std::fs::create_dir_all(&serato).expect("serato dir");
        std::fs::write(serato.join(DATABASE_V2), database_v2(&[])).expect("database V2");
        let mut library = Library::open_in_memory().expect("open");
        let on_drive = add(
            &mut library,
            Path::new("/Volumes/Overtone Unplugged Test/a.mp3"),
        );
        let at_home = add(&mut library, &home.join("Music/b.mp3"));
        let earlier = [on_drive, at_home].map(|track_id| DjKeyBpm {
            track_id,
            bpm: Some(128.0),
            key: None,
        });
        library
            .replace_dj_key_bpm(KeyBpmSource::Serato, &earlier)
            .expect("earlier import");

        let sources = KeyBpmSources {
            home,
            serato_dirs: vec![serato],
            ..KeyBpmSources::default()
        };
        import_key_bpm(&mut library, &sources).expect("import");
        let bpm = |id| library.track(id).expect("track").key_bpm.bpm;
        assert_eq!(bpm(on_drive), Some(128.0));
        assert_eq!(bpm(at_home), None, "Serato no longer lists it");
    }
}
