//! Pioneer / AlphaTheta Rekordbox DeviceSQL `export.pdb` encoder and
//! structural validator.
//!
//! Writes `PIONEER/rekordbox/export.pdb` for CDJ-2000NXS, CDJ-2000NXS2,
//! CDJ-3000, XDJ-1000MK2, and XDJ-RX hardware players in clean-room safe Rust.

pub mod page;
pub mod string;
pub mod tables;
pub mod validate;

#[cfg(test)]
mod tests;

use overtone_model::AudioFormat;
use thiserror::Error;

pub use page::{PAGE_SIZE, TablePointer, TableType};
pub use string::{decode_string, encode_string};
pub use tables::write_pdb;
pub use validate::{
    ParsedAlbumRow, ParsedPdb, ParsedPlaylistEntry, ParsedPlaylistNode, ParsedTrackRow,
    validate_pdb,
};

/// Relative path of the DeviceSQL database on a Rekordbox USB stick.
pub const EXPORT_PDB_RELATIVE_PATH: &str = "PIONEER/rekordbox/export.pdb";

/// Errors produced when encoding or validating an `export.pdb` file.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PdbError {
    #[error("DeviceSQL string is too long ({0} bytes)")]
    StringTooLong(usize),
    #[error("row of {0} bytes exceeds a 4096-byte page")]
    RowTooLarge(usize),
    #[error("invalid export.pdb input: {0}")]
    InvalidInput(String),
    #[error("invalid export.pdb binary format: {0}")]
    InvalidFormat(String),
}

/// Pioneer `file_type` enum stored in `TrackRow` bytes `0x5A..0x5C`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum PdbFileType {
    Unknown = 0x00,
    Mp3 = 0x01,
    M4a = 0x04,
    Flac = 0x05,
    Wav = 0x0B,
    Aiff = 0x0C,
}

impl PdbFileType {
    /// Maps an Overtone [`AudioFormat`] to its Pioneer DeviceSQL file type code.
    pub const fn from_audio_format(format: AudioFormat) -> Self {
        match format {
            AudioFormat::Mp3 => Self::Mp3,
            AudioFormat::Aac | AudioFormat::Alac => Self::M4a,
            AudioFormat::Flac => Self::Flac,
            AudioFormat::Wav => Self::Wav,
            AudioFormat::Aiff => Self::Aiff,
            AudioFormat::Opus | AudioFormat::Vorbis | AudioFormat::Other => Self::Unknown,
        }
    }

    /// Maps a lowercase file extension (without dot) to its file type code.
    pub fn from_extension(ext: &str) -> Self {
        match ext.to_ascii_lowercase().as_str() {
            "mp3" => Self::Mp3,
            "m4a" | "mp4" | "aac" => Self::M4a,
            "flac" => Self::Flac,
            "wav" | "wave" => Self::Wav,
            "aif" | "aiff" | "aifc" => Self::Aiff,
            _ => Self::Unknown,
        }
    }
}

/// Metadata for a single exported track in `export.pdb`.
#[derive(Debug, Clone, PartialEq)]
pub struct PdbTrack {
    pub title: String,
    pub artist: Option<String>,
    pub remixer: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub label: Option<String>,
    pub key: Option<String>,
    pub comment: Option<String>,
    pub mix_name: Option<String>,
    pub isrc: Option<String>,
    pub bpm: Option<f64>,
    pub duration_secs: u32,
    pub bitrate_kbps: u32,
    pub sample_rate: u32,
    pub sample_depth: u16,
    pub file_size: u64,
    pub file_type: PdbFileType,
    pub year: u16,
    pub track_number: u32,
    pub disc_number: u16,
    pub rating: u8,
    pub color_id: u8,
    pub artwork_path: Option<String>,
    /// Leading `/`, forward slashes, matching the audio file relative to USB root.
    pub file_path: String,
    /// Leading `/`, e.g. `/PIONEER/USBANLZ/P001/1A2B3C4D/ANLZ0000.DAT`.
    pub analyze_path: String,
    /// `YYYY-MM-DD`.
    pub analyze_date: String,
    /// `YYYY-MM-DD`.
    pub date_added: String,
    /// Optional `YYYY-MM-DD` release date.
    pub release_date: Option<String>,
    /// Whether CDJs should auto-load hot cues for this track.
    pub autoload_hotcues: bool,
}

impl PdbTrack {
    /// Tempo encoded as `round(bpm * 100)`, or `0` when absent/invalid.
    pub fn tempo_hundredths(&self) -> u32 {
        let Some(bpm) = self.bpm else {
            return 0;
        };
        if !bpm.is_finite() || bpm <= 0.0 {
            return 0;
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let rounded = (bpm * 100.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
        rounded
    }
}

/// One node in the `PlaylistTree` hierarchy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdbPlaylistNode {
    Folder {
        name: String,
        children: Vec<Self>,
    },
    Playlist {
        name: String,
        /// 0-based indices into [`DeviceLibrary::tracks`].
        track_indices: Vec<usize>,
    },
}

/// Complete high-level input for generating `PIONEER/rekordbox/export.pdb`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DeviceLibrary {
    pub tracks: Vec<PdbTrack>,
    pub playlists: Vec<PdbPlaylistNode>,
}
