//! Read directory entries only. Parsing and indexing wait for source selection.
use std::collections::VecDeque;
use std::fs;
use std::path::Path;

use serde::Serialize;
use ts_rs::TS;

#[derive(Serialize, TS, Debug)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CollectionCandidate {
    Folder {
        path: String,
        count: usize,
        limited: bool,
    },
    Serato {
        path: String,
        count: usize,
        limited: bool,
    },
    Rekordbox {
        path: String,
    },
}

impl CollectionCandidate {
    fn path(&self) -> &str {
        match self {
            Self::Folder { path, .. } | Self::Serato { path, .. } | Self::Rekordbox { path } => {
                path
            }
        }
    }
}

/// Folder levels searched for audio below a Music folder. Apple Music keeps
/// albums five levels down, in `Music/Media.localized/Music/Artist/Album`, and
/// may add one more for each disc.
const MAX_DEPTH: usize = 6;

/// Directory entries read while looking for Rekordbox exports.
const MAX_XML_ENTRIES: usize = 100_000;

fn directory(path: &Path) -> bool {
    path.symlink_metadata().is_ok_and(|m| m.is_dir())
}

#[cfg(feature = "dj-sync")]
fn probe(base: &Path, results: &mut Vec<CollectionCandidate>) {
    if !directory(base) {
        return;
    }
    let serato = base.join("_Serato_");
    let sub = serato.join("Subcrates");
    if directory(&serato)
        && directory(&sub)
        && let Ok(entries) = fs::read_dir(&sub)
    {
        let mut entries = entries.take(10_001);
        let crates = entries
            .by_ref()
            .take(10_000)
            .flatten()
            .filter(|e| {
                e.file_name()
                    .to_str()
                    .filter(|s| !s.starts_with('.'))
                    .and_then(overtone_sync_serato::parse_crate_filename)
                    // Crates Overtone synced are no reason to suggest an import.
                    .is_some_and(|labels| !super::dj_sources::is_export(&labels))
                    && e.file_type().is_ok_and(|t| t.is_file())
            })
            .count();
        if crates > 0
            && let Some(path) = sub.to_str()
        {
            results.push(CollectionCandidate::Serato {
                path: path.into(),
                count: crates,
                limited: entries.next().is_some(),
            });
        }
    }
}

fn hidden_or_serato(name: &str) -> bool {
    name.starts_with('.') || name == "_Serato_"
}

/// Look for Rekordbox exports in a Music folder and its immediate subfolders.
/// The audio sample stops early in a large collection, so it can't find them.
fn exports(root: &Path, results: &mut Vec<CollectionCandidate>) {
    if !directory(root) {
        return;
    }
    let mut remaining = MAX_XML_ENTRIES;
    let mut search = |dir: &Path| {
        let mut folders = Vec::new();
        let Ok(entries) = fs::read_dir(dir) else {
            return folders;
        };
        for entry in entries {
            if remaining == 0 {
                break;
            }
            remaining -= 1;
            let Ok(entry) = entry else { continue };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if hidden_or_serato(name) {
                continue;
            }
            if kind.is_dir() {
                folders.push(entry.path());
                continue;
            }
            let path = entry.path();
            if kind.is_file()
                && name.to_ascii_lowercase().contains("rekordbox")
                && path
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("xml"))
                && let Some(path) = path.to_str()
            {
                results.push(CollectionCandidate::Rekordbox { path: path.into() });
            }
        }
        folders
    };
    for folder in search(root) {
        search(&folder);
    }
}

fn music(root: &Path, results: &mut Vec<CollectionCandidate>) {
    if !directory(root) {
        return;
    }
    let mut queue = VecDeque::from([(root.to_owned(), 0)]);
    let mut audio_files = 0;
    let mut limited = false;
    let mut remaining = 12_000;
    'scan: while let Some((dir, depth)) = queue.pop_front() {
        let Ok(entries) = fs::read_dir(dir) else {
            limited = true;
            continue;
        };
        for entry in entries {
            if remaining == 0 {
                limited = true;
                break 'scan;
            }
            remaining -= 1;
            let Ok(entry) = entry else {
                limited = true;
                continue;
            };
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if hidden_or_serato(name) {
                continue;
            }
            let Ok(kind) = entry.file_type() else {
                limited = true;
                continue;
            };
            if kind.is_dir() {
                if depth < MAX_DEPTH && queue.len() < 512 {
                    queue.push_back((entry.path(), depth + 1));
                } else {
                    limited = true;
                }
            } else if kind.is_file()
                && entry
                    .path()
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(overtone_model::is_audio_extension)
            {
                audio_files += 1;
                if audio_files == 1000 {
                    limited = true;
                    break 'scan;
                }
            }
        }
    }
    if audio_files >= 10
        && let Some(path) = root.to_str()
    {
        results.push(CollectionCandidate::Folder {
            path: path.into(),
            count: audio_files,
            limited,
        });
    }
}

/// Check standard music and Serato locations without walking entire volumes.
pub fn discover_collection(music_dir: &Path, volumes: &Path) -> Vec<CollectionCandidate> {
    let mut results = Vec::new();
    #[cfg(feature = "dj-sync")]
    probe(music_dir, &mut results);
    exports(music_dir, &mut results);
    music(music_dir, &mut results);
    if let Ok(entries) = fs::read_dir(volumes) {
        for entry in entries.take(32).flatten() {
            let root = entry.path();
            if directory(&root) && !entry.file_name().to_string_lossy().starts_with('.') {
                #[cfg(feature = "dj-sync")]
                probe(&root, &mut results);
                let folder = root.join("Music");
                #[cfg(feature = "dj-sync")]
                probe(&folder, &mut results);
                exports(&folder, &mut results);
                music(&folder, &mut results);
            }
        }
    }
    results.sort_by(|a, b| a.path().cmp(b.path()));
    results
}

#[cfg(all(test, feature = "dj-sync"))]
mod tests {
    use super::*;

    #[test]
    fn suggests_only_likely_sources() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("Music");
        let drives = tmp.path().join("Volumes");
        for root in [&home, &drives.join("USB")] {
            let crates = root.join("_Serato_/Subcrates");
            fs::create_dir_all(&crates).unwrap();
            fs::write(crates.join("Set.crate"), []).unwrap();
            fs::write(crates.join("Overtone%%Dubs.crate"), []).unwrap();
            fs::write(crates.join("other.txt"), []).unwrap();
        }
        fs::write(home.join("rekordbox.xml"), []).unwrap();
        fs::write(home.join("other.xml"), []).unwrap();
        fs::create_dir(home.join("House")).unwrap();
        for n in 0..9 {
            fs::write(home.join(format!("House/{n}.flac")), []).unwrap();
        }
        let found = discover_collection(&home, &drives);
        assert_eq!(found.len(), 3);
        assert_eq!(
            found
                .iter()
                .filter(|c| matches!(c, CollectionCandidate::Serato { count: 1, .. }))
                .count(),
            2
        );
        assert!(found.iter().any(|c| c.path().ends_with("rekordbox.xml")));
        fs::write(home.join("Set.mp3"), []).unwrap();
        assert!(
            discover_collection(&home, &drives)
                .iter()
                .any(|c| matches!(c, CollectionCandidate::Folder { count: 10, .. }))
        );
    }

    #[test]
    fn suggests_an_apple_music_library() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("Music");
        let artist = home.join("Music/Media.localized/Music/Artist");
        for (folder, tracks) in [("Album", 0..6), ("Box Set/Disc 1", 6..12)] {
            fs::create_dir_all(artist.join(folder)).unwrap();
            for n in tracks {
                fs::write(artist.join(format!("{folder}/{n}.m4a")), []).unwrap();
            }
        }
        let found = discover_collection(&home, &tmp.path().join("Volumes"));
        assert!(
            matches!(
                found.as_slice(),
                [CollectionCandidate::Folder {
                    count: 12,
                    limited: false,
                    ..
                }]
            ),
            "{found:?}"
        );
    }

    #[test]
    fn finds_exports_beside_a_large_collection() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("Music");
        fs::create_dir_all(home.join("Exports/Old")).unwrap();
        for n in 0..1_100 {
            fs::write(home.join(format!("{n}.mp3")), []).unwrap();
        }
        fs::write(home.join("Exports/My Rekordbox.XML"), []).unwrap();
        fs::write(home.join("Exports/._My Rekordbox.XML"), []).unwrap();
        fs::write(home.join("Exports/Old/rekordbox.xml"), []).unwrap();
        let found = discover_collection(&home, &tmp.path().join("Volumes"));
        let exports: Vec<_> = found
            .iter()
            .filter(|c| matches!(c, CollectionCandidate::Rekordbox { .. }))
            .collect();
        assert_eq!(exports.len(), 1, "{found:?}");
        assert!(exports[0].path().ends_with("Exports/My Rekordbox.XML"));
        assert!(found.iter().any(|c| matches!(
            c,
            CollectionCandidate::Folder {
                count: 1_000,
                limited: true,
                ..
            }
        )));
    }
}
