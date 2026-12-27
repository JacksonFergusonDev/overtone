//! Tag and stream property reading, and safe Comment writes.
//!
//! - [`read_metadata`]: fast scan read with lofty's concrete file types
//!   (no artwork, best-attempt parsing).
//! - [`vibes`]: pure hashtag logic for mirroring vibes into Comment.
//! - [`write_comment`]: rebuilds only the Comment frame, field, or item
//!   byte by byte, guarded by [`raw`]'s independent walkers. See
//!   `engineering/decisions/tag-writing.md`.
//! - [`write_fields`]: the same splice and checks for the other text
//!   fields the scanner reads (title, artist, label, year, ...).
//! - [`capture_fields`], [`Original`], and [`restore_originals`]: what a
//!   write changed, byte for byte, and undoing it.

mod embedded;
mod fields;
#[cfg(test)]
#[path = "../../tests/common/m4a.rs"]
mod m4a_files;
mod meta;
mod mp4;
mod original;
pub mod raw;
pub(crate) mod read;
mod splice;
mod verify;
pub mod vibes;
pub(crate) mod write;

use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use overtone_model::{AudioProperties, EmbeddedKeyBpm, TrackTags};

use crate::AudioError;

pub use fields::{
    FieldEdit, WRITABLE_FIELDS, accepts_value, reads_as, restore_values, rounded_tempo,
    stored_value, write_fields,
};
pub use original::{
    FieldState, Original, Restored, capture_fields, restore_originals, shown_value,
};
pub use read::parse_bpm;
pub use vibes::{apply_vibes_to_comment, hashtags_in};
pub use write::write_comment;

/// Version of the metadata reader. Bump it when [`read_metadata`] starts
/// reading more or reading better, so the next scan rereads every file.
/// Version 5 adds tag and property reading for Ogg Opus and Ogg Vorbis.
pub const READER_VERSION: u32 = 5;

/// Everything the scanner needs from a file's headers and tags.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FileMetadata {
    pub properties: AudioProperties,
    pub tags: TrackTags,
    /// Key and BPM found outside the standard tags (Mixed In Key, Serato).
    pub embedded: EmbeddedKeyBpm,
}

/// What [`write_comment`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteOutcome {
    /// The Comment already had the requested value; the file wasn't touched.
    Unchanged,
    /// The verified copy replaced the original.
    Written(WriteReport),
}

/// Details of a verified write, for diagnostics and spikes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WriteReport {
    /// Text frames whose bytes changed while their decoded text stayed the
    /// same. The splicer copies frames verbatim, so this is normally empty;
    /// a change to a binary frame (GEOB, PRIV, APIC) aborts the write.
    pub reencoded_frames: Vec<String>,
    /// Whether frames, chunks, or FLAC blocks changed order.
    pub reordered: bool,
    /// Size of the tag region (ID3v2 tag, or FLAC metadata) before and after.
    pub tag_bytes_before: u64,
    pub tag_bytes_after: u64,
    /// Anything unusual about how the write was done.
    pub notes: Vec<String>,
}

/// Reads stream properties and tags from `path` without decoding audio or
/// loading artwork.
///
/// Damaged tags fall back step by step (relaxed parsing, then, for MP3,
/// the ID3v2 tag alone without trailing ID3v1/APE tags, then stream
/// properties without tags) so one broken frame doesn't hide a track.
pub fn read_metadata(path: &Path) -> Result<FileMetadata, AudioError> {
    read::read_tolerant(path)
}

/// Read stream properties without tags, artwork or decoding audio.
pub fn read_audio_properties(path: &Path) -> Result<overtone_model::AudioProperties, AudioError> {
    Ok(read::read_with(path, read::scan_options().read_tags(false))?.properties)
}

/// Checks whether `write_comment` would accept `path`, without writing:
/// supported format, a structure the walkers fully account for, and tags
/// the scanner can read. Returns the reason it would refuse.
pub fn check_writable(path: &Path) -> Result<(), AudioError> {
    write::prepare(path).map(|_| ())
}

/// Returns the encoded bytes (JPEG, PNG, ...) of `path`'s embedded cover,
/// preferring the front cover, or `None` if there is none or the tags can't
/// be read. Only the tags are parsed, so it is cheap enough to call when a
/// track starts playing.
pub fn read_cover_art(path: &Path) -> Option<Vec<u8>> {
    read_cover_art_from_file(File::open(path).ok()?, path)
        .ok()
        .flatten()
        .filter(|data| !data.is_empty())
}

/// Reads the preferred embedded cover from an already-open file at its
/// beginning. The path supplies the extension hint and error context.
pub fn read_cover_art_from_file(file: File, path: &Path) -> Result<Option<Vec<u8>>, AudioError> {
    use lofty::file::{FileType, TaggedFileExt};
    use lofty::picture::PictureType;
    use lofty::probe::Probe;

    let options = read::scan_options()
        .read_properties(false)
        .read_cover_art(true);
    let mut probe = Probe::new(BufReader::new(file)).options(options);
    if let Some(file_type) = FileType::from_path(path) {
        probe = probe.set_file_type(file_type);
    }
    let tagged = probe
        .guess_file_type()
        .map_err(|err| AudioError::io(path, err))?
        .read()
        .map_err(|err| read::tag_error(path, err))?;
    let pictures = || tagged.tags().iter().flat_map(lofty::tag::Tag::pictures);
    Ok(pictures()
        .find(|picture| picture.pic_type() == PictureType::CoverFront)
        .or_else(|| pictures().next())
        .map(|picture| picture.data().to_vec()))
}

#[cfg(test)]
mod cover_art_tests {
    use super::read_cover_art;

    #[test]
    fn missing_or_untagged_files_have_no_cover() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        assert_eq!(read_cover_art(&dir.path().join("absent.flac")), None);
        let junk = dir.path().join("junk.mp3");
        std::fs::write(&junk, b"not audio").expect("write");
        assert_eq!(read_cover_art(&junk), None);
    }

    #[test]
    fn prefers_the_front_cover() {
        use lofty::config::WriteOptions;
        use lofty::file::TaggedFileExt;
        use lofty::picture::{MimeType, Picture, PictureType};
        use lofty::tag::{Tag, TagExt, TagType};
        use overtone_testkit::{Fixture, Signal, write_fixture};

        let dir = tempfile::TempDir::new().expect("tempdir");
        let path = dir.path().join("cover.flac");
        write_fixture(&path, &Signal::cd(16_000.0), Fixture::Flac { bits: 16 }).expect("fixture");
        assert_eq!(read_cover_art(&path), None);

        let picture = |kind, byte| {
            Picture::unchecked(vec![byte; 64])
                .pic_type(kind)
                .mime_type(MimeType::Png)
                .build()
        };
        let mut tag = Tag::new(TagType::VorbisComments);
        tag.push_picture(picture(PictureType::Artist, 1));
        tag.push_picture(picture(PictureType::CoverFront, 2));
        tag.save_to_path(&path, WriteOptions::default())
            .expect("save");
        assert_eq!(lofty::read_from_path(&path).expect("read").tags().len(), 1);

        assert_eq!(read_cover_art(&path), Some(vec![2; 64]));
    }
}
