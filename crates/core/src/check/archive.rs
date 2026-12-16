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

/// Extracts supported audio files from `archive_path` into subdirectories of
/// `dest_dir`. Returns the extracted entries in archive order.
pub fn extract_audio_entries(
    archive_path: &Path,
    dest_dir: &Path,
    cancel: Option<&AtomicBool>,
    on_entry: &mut dyn FnMut(&str),
) -> io::Result<Vec<ExtractedEntry>> {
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
        entries: Vec::new(),
        bytes: 0,
    };
    match format {
        ArchiveFormat::Zip => extract_zip(source, &mut staging)?,
        ArchiveFormat::SevenZip => extract_sevenz(source, &mut staging)?,
        ArchiveFormat::Rar => unreachable!("handled above"),
    }
    Ok(staging.entries)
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
            staging.write_entry(&normalized, &base, declared_size, |out, limit| {
                let mut entry = zip.by_index(i).map_err(io::Error::other)?;
                let bytes = io::copy(&mut entry.by_ref().take(limit), out)?;
                // At the limit, check for EOF to verify the CRC and size.
                let extra = if bytes == limit {
                    entry.read(&mut [0])? as u64
                } else {
                    0
                };
                Ok(bytes + extra)
            })?;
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
            if let Err(err) = result {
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

struct Staging<'a> {
    dest_dir: &'a Path,
    cancel: Option<&'a AtomicBool>,
    on_entry: &'a mut dyn FnMut(&str),
    entries: Vec<ExtractedEntry>,
    bytes: u64,
}

impl Staging<'_> {
    fn write_entry(
        &mut self,
        entry_name: &str,
        base: &str,
        declared_size: u64,
        extract: impl FnOnce(&mut File, u64) -> io::Result<u64>,
    ) -> io::Result<()> {
        check_expansion(
            base,
            declared_size,
            self.bytes.saturating_add(declared_size),
        )?;
        (self.on_entry)(entry_name);

        let slot = self.dest_dir.join(format!("{:06}", self.entries.len()));
        fs::create_dir(&slot)?;
        let staged = slot.join(base);
        let mut out = File::create_new(&staged)?;
        let limit = MAX_FILE_BYTES.min(MAX_ARCHIVE_BYTES.saturating_sub(self.bytes));
        let bytes = extract(&mut out, limit)
            .map_err(|error| io::Error::other(format!("Couldn't extract {entry_name}: {error}")))?;
        check_expansion(base, bytes, self.bytes.saturating_add(bytes))?;
        drop(out);

        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.push(ExtractedEntry {
            entry_name: entry_name.to_owned(),
            path: staged,
            file_size: bytes,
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

fn check_expansion(name: &str, file_bytes: u64, total_bytes: u64) -> io::Result<()> {
    if file_bytes > MAX_FILE_BYTES {
        return Err(io::Error::other(format!("{name} expands beyond 2 GiB.")));
    }
    if total_bytes > MAX_ARCHIVE_BYTES {
        return Err(io::Error::other(
            "Audio files in this archive expand beyond 16 GiB.",
        ));
    }
    Ok(())
}
