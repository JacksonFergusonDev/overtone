//! Safe extraction of audio files from ZIP, RAR, and 7z archives.
//!
//! ZIP is read in pure Rust through `zip`. RAR (RAR4/RAR5) and 7z are read
//! through `compress-tools` (macOS's system `libarchive` on Darwin, system
//! `libarchive` via `pkg-config` on Linux). Android has no `libarchive` to link,
//! so it reads only ZIP.
//!
//! Archive paths are never trusted as filesystem paths: each matched audio
//! entry is written under a private numbered subdirectory using only its
//! validated basename.

use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read};
#[cfg(not(target_os = "android"))]
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[cfg(not(target_os = "android"))]
use compress_tools::{ArchiveContents, ArchiveIterator, ArchiveIteratorBuilder};
use overtone_model::is_audio_extension;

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
    Rar,
    SevenZip,
}

impl ArchiveFormat {
    pub fn from_header(head: &[u8]) -> Option<Self> {
        if head.starts_with(b"PK\x03\x04") || head.starts_with(b"PK\x05\x06") {
            Some(Self::Zip)
        } else if head.starts_with(b"Rar!\x1a\x07") {
            Some(Self::Rar)
        } else if head.starts_with(b"7z\xbc\xaf\x27\x1c") {
            Some(Self::SevenZip)
        } else {
            None
        }
    }
}

/// Returns `true` when `path` has a `.zip`, `.rar`, or `.7z` extension.
pub fn is_archive_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            ext.eq_ignore_ascii_case("zip")
                || ext.eq_ignore_ascii_case("rar")
                || ext.eq_ignore_ascii_case("7z")
        })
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
        return Err(io::Error::other("Choose a ZIP, RAR, or 7z file."));
    }
    let mut source = BufReader::new(File::open(archive_path)?);
    let Some(format) = ArchiveFormat::from_header(source.fill_buf()?) else {
        return Err(io::Error::other(
            "This file isn't a valid ZIP, RAR, or 7z archive.",
        ));
    };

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
        #[cfg(target_os = "android")]
        ArchiveFormat::Rar | ArchiveFormat::SevenZip => {
            return Err(io::Error::other(
                "Overtone can't open RAR and 7z archives on Android. Use a ZIP file.",
            ));
        }
        #[cfg(not(target_os = "android"))]
        ArchiveFormat::Rar | ArchiveFormat::SevenZip => {
            extract_native(NativeSource { source, format }, &mut staging)?;
        }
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

#[cfg(not(target_os = "android"))]
fn extract_native(source: NativeSource, staging: &mut Staging<'_>) -> io::Result<()> {
    let mut entries = ArchiveIteratorBuilder::new(source)
        .mtree_format(false)
        .build()
        .map_err(io::Error::other)?;
    let mut count = 0;
    while let Some(header) = entries.next_header() {
        if is_cancelled(staging.cancel) {
            break;
        }
        count += 1;
        check_entry_count(count)?;
        let (name, stat) = match header {
            ArchiveContents::StartOfEntry(name, stat) => (name, stat),
            ArchiveContents::Err(error) => return Err(io::Error::other(error)),
            _ => unreachable!("next_header only yields headers and errors"),
        };
        // Advance by header to skip unrelated entries without reading their
        // data into Rust, including directories, symlinks, and nested archives.
        if u64::from(stat.st_mode) & 0o170_000 != 0o100_000 {
            continue;
        }
        if let Some((normalized, base)) = audio_entry_name(&name) {
            staging.write_entry(
                &normalized,
                &base,
                u64::try_from(stat.st_size).unwrap_or_default(),
                |out, limit| copy_native_entry(&mut entries, out, limit),
            )?;
        }
    }
    let _ = entries.close();
    Ok(())
}

#[cfg(not(target_os = "android"))]
fn copy_native_entry(
    entries: &mut ArchiveIterator<NativeSource>,
    out: &mut File,
    limit: u64,
) -> io::Result<u64> {
    let mut bytes = 0;
    for item in entries {
        match item {
            ArchiveContents::DataChunk(chunk) => {
                bytes += chunk.len() as u64;
                if bytes > limit {
                    return Ok(bytes);
                }
                out.write_all(&chunk)?;
            }
            ArchiveContents::EndOfEntry => return Ok(bytes),
            ArchiveContents::Err(error) => return Err(io::Error::other(error)),
            ArchiveContents::StartOfEntry(..) => break,
        }
    }
    Err(io::Error::other("Incomplete archive entry."))
}

#[cfg(not(target_os = "android"))]
struct NativeSource {
    source: BufReader<File>,
    format: ArchiveFormat,
}

#[cfg(not(target_os = "android"))]
impl Read for NativeSource {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.source.read(buffer)
    }
}

#[cfg(not(target_os = "android"))]
impl Seek for NativeSource {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        // RAR streams forward. A tail probe would let libarchive mistake an
        // uncompressed nested archive near the end for the outer archive.
        if self.format == ArchiveFormat::Rar && matches!(position, SeekFrom::End(_)) {
            return Err(io::ErrorKind::Unsupported.into());
        }
        self.source.seek(position)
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
