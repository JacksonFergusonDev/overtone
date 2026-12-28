//! Safe, pure-Rust extraction of audio files from ZIP and 7z archives.
//!
//! ZIP is read through `zip` and 7z through `sevenz-rust2` (single-threaded),
//! with no system C libraries so macOS, Linux, Windows, and Android behave
//! identically.
//!
//! Archive paths are never trusted as filesystem paths: each matched audio
//! entry is written under a private numbered subdirectory using only its
//! validated basename.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use overtone_model::is_audio_extension;
use sevenz_rust2::{ArchiveEntry, ArchiveReader, EntryDecision, Password};

/// Maximum number of archive entries inspected before refusing the archive.
const MAX_ENTRIES: usize = 10_000;
/// Maximum uncompressed size of a single extracted audio file (2 GiB).
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Maximum total uncompressed audio extracted from one archive (16 GiB).
const MAX_ARCHIVE_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// Archive container format detected from its leading magic bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArchiveFormat {
    Zip,
    SevenZip,
    Rar,
}

impl ArchiveFormat {
    pub fn from_header(head: &[u8]) -> Option<Self> {
        if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
            Some(Self::Zip)
        } else if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
            Some(Self::SevenZip)
        } else if head.starts_with(b"Rar!\x1a\x07") {
            Some(Self::Rar)
        } else {
            None
        }
    }
}

/// Returns `true` when `path` has a supported archive extension (`.zip` or `.7z`).
pub fn is_archive_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("zip") || ext.eq_ignore_ascii_case("7z"))
}

/// Returns `true` when `path` has a `.rar` extension.
pub fn is_rar_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rar"))
}

/// One audio file extracted from an archive into a temporary directory.
#[derive(Debug, Clone)]
pub struct ExtractedEntry {
    /// Normalized entry path inside the archive (forward slashes).
    pub entry_name: String,
    /// Extracted file path on disk (inside the caller's staging directory).
    pub path: PathBuf,
    /// Extracted size in bytes.
    pub file_size: u64,
}

/// What came out of an archive.
#[derive(Debug, Default)]
pub struct Extracted {
    /// The extracted files, in archive order.
    pub entries: Vec<ExtractedEntry>,
    /// Audio entries that couldn't be read, by name, with the reason. Only a
    /// ZIP gives these: a damaged 7z entry spoils the ones after it.
    pub failures: Vec<(String, String)>,
}

/// Extracts supported audio files from `archive_path` into subdirectories of
/// `dest_dir`.
pub fn extract_audio_entries(
    archive_path: &Path,
    dest_dir: &Path,
    cancel: Option<&AtomicBool>,
    on_entry: &mut dyn FnMut(&str),
) -> io::Result<Extracted> {
    if !fs::metadata(archive_path)?.is_file() {
        return Err(io::Error::other("Choose a ZIP or 7z archive."));
    }
    let mut source = BufReader::new(File::open(archive_path)?);
    let Some(format) = ArchiveFormat::from_header(source.fill_buf()?) else {
        return Err(io::Error::other(
            "This file isn't a valid ZIP or 7z archive.",
        ));
    };

    if format == ArchiveFormat::Rar {
        return Err(io::Error::other(
            "RAR archives aren't supported directly. Extract the archive first and check the folder.",
        ));
    }

    fs::create_dir_all(dest_dir)?;
    let mut staging = Staging {
        dest_dir,
        cancel,
        on_entry,
        extracted: Extracted::default(),
        slots: 0,
        bytes: 0,
    };
    match format {
        ArchiveFormat::Zip => extract_zip(source, &mut staging)?,
        ArchiveFormat::SevenZip => extract_sevenz(source, &mut staging)?,
        ArchiveFormat::Rar => unreachable!("handled above"),
    }
    Ok(staging.extracted)
}

fn is_cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
}

/// Validates an archive entry name and returns `(normalized_name, basename)`
/// when it is a safe, non-hidden supported audio file.
fn audio_entry_name(name: &str) -> Option<(String, String)> {
    let parts = || name.split(['/', '\\']);
    if name.starts_with(['/', '\\'])
        || name.contains(':')
        || name.chars().any(char::is_control)
        || parts().any(|part| {
            part.is_empty()
                || part == ".."
                || (part.starts_with('.') && part != ".")
                || part.eq_ignore_ascii_case("__MACOSX")
        })
    {
        return None;
    }
    let base = parts().next_back()?;
    if base.len() > 255 {
        return None;
    }
    let ext = Path::new(base).extension().and_then(|e| e.to_str())?;
    if !is_audio_extension(ext) {
        return None;
    }
    let normalized = name.replace('\\', "/");
    Some((normalized, base.to_owned()))
}

fn extract_zip(source: BufReader<File>, staging: &mut Staging<'_>) -> io::Result<()> {
    let mut zip = zip::ZipArchive::new(source).map_err(io::Error::other)?;
    check_entry_count(zip.len())?;
    for i in 0..zip.len() {
        if is_cancelled(staging.cancel) {
            break;
        }
        let entry = zip.by_index_raw(i).map_err(io::Error::other)?;
        if entry.encrypted() {
            return Err(io::Error::other("Archive is password-protected."));
        }
        // Some ZIP writers store permissions without a Unix file type.
        if !entry.is_file() || !matches!(entry.unix_mode().unwrap_or(0) & 0o170_000, 0 | 0o100_000)
        {
            continue;
        }
        let name = entry.name().map_err(io::Error::other)?.into_owned();
        let declared_size = entry.size();
        drop(entry);
        if let Some((normalized, base)) = audio_entry_name(&name) {
            let result = staging.write_entry(&normalized, &base, declared_size, |out, limit| {
                let mut entry = zip.by_index(i).map_err(io::Error::other)?;
                let bytes = io::copy(&mut entry.by_ref().take(limit), out)?;
                // At the limit, check for EOF to verify the CRC and size.
                let extra = if bytes == limit {
                    entry.read(&mut [0])? as u64
                } else {
                    0
                };
                Ok(bytes + extra)
            });
            match result {
                Ok(()) => {}
                Err(EntryError::Entry(err)) => {
                    let failure = (normalized, err.to_string());
                    staging.extracted.failures.push(failure);
                }
                Err(EntryError::Archive(err)) => return Err(err),
            }
        }
    }
    Ok(())
}

fn extract_sevenz(source: BufReader<File>, staging: &mut Staging<'_>) -> io::Result<()> {
    let mut archive = ArchiveReader::new(source, Password::empty()).map_err(map_sevenz_error)?;
    check_entry_count(archive.archive().files.len())?;

    let mut stage_error: Option<io::Error> = None;
    let res = archive.for_each_entries_with_decision(|entry, reader| {
        if is_cancelled(staging.cancel) {
            return Ok(EntryDecision::Stop);
        }
        if !is_regular_sevenz_file(entry) {
            return Ok(EntryDecision::Continue);
        }
        if let Some((normalized, base)) = audio_entry_name(entry.name()) {
            let declared_size = entry.size();
            let result = staging.write_entry(&normalized, &base, declared_size, |out, limit| {
                let bytes = io::copy(&mut (&mut *reader).take(limit), out)?;
                let extra = if bytes == limit {
                    reader.read(&mut [0])? as u64
                } else {
                    0
                };
                Ok(bytes + extra)
            });
            if let Err(EntryError::Entry(err) | EntryError::Archive(err)) = result {
                stage_error = Some(err);
                return Ok(EntryDecision::Stop);
            }
        }
        Ok(EntryDecision::Continue)
    });

    if let Some(err) = stage_error {
        return Err(err);
    }
    res.map_err(map_sevenz_error)?;
    Ok(())
}

/// Whether `entry` is a regular file with data, not a directory or a symlink.
fn is_regular_sevenz_file(entry: &ArchiveEntry) -> bool {
    /// Marks attributes whose high 16 bits hold a Unix mode.
    const UNIX_EXTENSION: u32 = 0x8000;
    let attributes = entry.windows_attributes();
    let file_type = if entry.has_windows_attributes && attributes & UNIX_EXTENSION != 0 {
        (attributes >> 16) & 0o170_000
    } else {
        0
    };
    entry.has_stream() && !entry.is_directory() && matches!(file_type, 0 | 0o100_000)
}

fn map_sevenz_error(err: sevenz_rust2::Error) -> io::Error {
    match err {
        sevenz_rust2::Error::PasswordRequired | sevenz_rust2::Error::MaybeBadPassword(_) => {
            io::Error::other("Archive is password-protected.")
        }
        other => io::Error::other(other),
    }
}

/// Why an entry wasn't extracted.
enum EntryError {
    /// This entry is damaged or too large; others may be fine.
    Entry(io::Error),
    /// Nothing more can be extracted.
    Archive(io::Error),
}

struct Staging<'a> {
    dest_dir: &'a Path,
    cancel: Option<&'a AtomicBool>,
    on_entry: &'a mut dyn FnMut(&str),
    extracted: Extracted,
    /// Numbered folders used so far.
    slots: u32,
    /// Bytes written, including those of entries that failed.
    bytes: u64,
}

impl Staging<'_> {
    fn write_entry(
        &mut self,
        entry_name: &str,
        base: &str,
        declared_size: u64,
        extract: impl FnOnce(&mut File, u64) -> io::Result<u64>,
    ) -> Result<(), EntryError> {
        check_expansion(
            base,
            declared_size,
            self.bytes.saturating_add(declared_size),
        )?;
        (self.on_entry)(entry_name);

        let slot = self.dest_dir.join(format!("{:06}", self.slots));
        self.slots += 1;
        fs::create_dir(&slot).map_err(EntryError::Archive)?;
        let staged = slot.join(base);
        let mut out = File::create_new(&staged).map_err(EntryError::Archive)?;
        let limit = MAX_FILE_BYTES.min(MAX_ARCHIVE_BYTES.saturating_sub(self.bytes));
        let result = extract(&mut out, limit);
        let written = match &result {
            Ok(bytes) => *bytes,
            Err(_) => out.metadata().map_or(limit, |file| file.len()),
        };
        drop(out);
        self.bytes = self.bytes.saturating_add(written);
        let checked = match result {
            Ok(bytes) => check_expansion(base, bytes, self.bytes),
            Err(error) => {
                let full = error.kind() == io::ErrorKind::StorageFull;
                let error = io::Error::other(format!("Couldn't extract {entry_name}: {error}"));
                Err(if full {
                    EntryError::Archive(error)
                } else {
                    EntryError::Entry(error)
                })
            }
        };
        if let Err(error) = checked {
            let _ = fs::remove_dir_all(&slot);
            return Err(error);
        }

        self.extracted.entries.push(ExtractedEntry {
            entry_name: entry_name.to_owned(),
            path: staged,
            file_size: written,
        });
        Ok(())
    }
}

fn check_entry_count(count: usize) -> io::Result<()> {
    if count > MAX_ENTRIES {
        return Err(io::Error::other(format!(
            "The archive has more than {MAX_ENTRIES} entries."
        )));
    }
    Ok(())
}

fn check_expansion(name: &str, file_bytes: u64, total_bytes: u64) -> Result<(), EntryError> {
    if total_bytes > MAX_ARCHIVE_BYTES {
        return Err(EntryError::Archive(io::Error::other(
            "Audio files in this archive expand beyond 16 GiB.",
        )));
    }
    if file_bytes > MAX_FILE_BYTES {
        return Err(EntryError::Entry(io::Error::other(format!(
            "{name} expands beyond 2 GiB."
        ))));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use proptest::prelude::*;
    use proptest::test_runner::FileFailurePersistence;
    use tempfile::TempDir;
    use zip::write::SimpleFileOptions;

    use super::*;

    fn config(default: u32) -> ProptestConfig {
        let mut config = ProptestConfig::default();
        if std::env::var_os("PROPTEST_CASES").is_none() {
            config.cases = default;
        }
        config.failure_persistence = Some(Box::new(FileFailurePersistence::WithSource(
            "proptest-regressions",
        )));
        config
    }

    fn write_zip(path: &Path, entries: &[(&str, &[u8])], symlinks: &[(&str, &str)]) {
        let file = File::create(path).expect("create zip");
        let mut zip = zip::ZipWriter::new(file);
        for &(name, data) in entries {
            zip.start_file(name, SimpleFileOptions::default())
                .expect("start_file");
            zip.write_all(data).expect("write_all");
        }
        for &(name, target) in symlinks {
            zip.add_symlink(name, target, SimpleFileOptions::default())
                .expect("add_symlink");
        }
        zip.finish().expect("finish zip");
    }

    #[test]
    fn refuses_path_traversal_symlinks_hidden_and_special_zip_entries() {
        let dir = TempDir::new().unwrap();
        let archive = dir.path().join("evil.zip");
        let long_name = format!("{}.mp3", "a".repeat(260));
        write_zip(
            &archive,
            &[
                ("../escape.mp3", b"bad"),
                ("sub/../../escape.flac", b"bad"),
                ("/abs/escape.wav", b"bad"),
                ("C:\\drive\\escape.mp3", b"bad"),
                ("sub\\..\\back.mp3", b"bad"),
                (".hidden.mp3", b"bad"),
                ("__MACOSX/._ghost.mp3", b"bad"),
                ("ctrl\x07name.mp3", b"bad"),
                (long_name.as_str(), b"bad"),
                ("safe/good.mp3", b"audio-bytes"),
            ],
            &[("link.mp3", "/etc/passwd")],
        );

        let dest = dir.path().join("staged");
        let extracted = extract_audio_entries(&archive, &dest, None, &mut |_| {}).unwrap();
        assert_eq!(
            extracted.entries.len(),
            1,
            "unexpected entries: {:?}",
            extracted.entries
        );
        assert_eq!(extracted.entries[0].entry_name, "safe/good.mp3");
        assert!(extracted.entries[0].path.starts_with(&dest));
        assert_eq!(
            fs::read(&extracted.entries[0].path).unwrap(),
            b"audio-bytes"
        );
        assert!(!dir.path().join("escape.mp3").exists());
        assert!(!dir.path().join("escape.flac").exists());
    }

    proptest! {
        #![proptest_config(config(128))]

        /// Arbitrary mutated or truncated ZIP archives never panic and never
        /// extract any file outside `dest`.
        #[test]
        fn mutated_or_truncated_zip_never_panics_or_escapes(
            flips in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..8),
            cut in prop::option::of(any::<prop::sample::Index>()),
        ) {
            let dir = TempDir::new().unwrap();
            let archive = dir.path().join("test.zip");
            write_zip(
                &archive,
                &[
                    ("track1.mp3", b"fake-mpeg-frame-data-1234567890"),
                    ("nested/track2.flac", b"fLaC-fake-payload"),
                ],
                &[],
            );
            let mut bytes = fs::read(&archive).unwrap();
            for (idx, val) in flips {
                let at = idx.index(bytes.len());
                bytes[at] ^= val | 1;
            }
            if let Some(cut) = cut {
                bytes.truncate(cut.index(bytes.len()));
            }
            fs::write(&archive, &bytes).unwrap();

            let dest = dir.path().join("out");
            if let Ok(extracted) = extract_audio_entries(&archive, &dest, None, &mut |_| {}) {
                for entry in &extracted.entries {
                    prop_assert!(entry.path.starts_with(&dest), "escaped dest: {:?}", entry.path);
                }
            }
        }

        /// Arbitrary entry names passed to `audio_entry_name` never panic and
        /// never accept traversal, absolute paths, colons, or control chars.
        #[test]
        fn audio_entry_name_rejects_all_unsafe_paths(name in ".*") {
            if let Some((normalized, base)) = audio_entry_name(&name) {
                prop_assert!(!normalized.starts_with('/'));
                prop_assert!(!normalized.contains('\\'));
                prop_assert!(!normalized.contains(':'));
                prop_assert!(!normalized.chars().any(char::is_control));
                prop_assert!(!normalized.split('/').any(|p| p.is_empty() || p == ".."));
                prop_assert!(base.len() <= 255);
            }
        }
    }
}
