use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{TrackId, UnixMillis};

/// Something about a file's structure that a strict reader, such as a DJ
/// app's importer, may refuse even though tolerant players play the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ImportIssue {
    /// The contents are a different format from the one the extension
    /// names, such as AAC in a `.mp3` file.
    WrongExtension,
    /// No supported audio structure was found, or the container's own
    /// sizes don't add up.
    Unreadable,
    /// The file is shorter than its headers say: the end of the audio is
    /// missing, usually from an interrupted download.
    Truncated,
    /// An ID3v2 tag sits in front of the FLAC stream marker. Some readers
    /// look for `fLaC` at byte 0 only.
    TagBeforeFlac,
    /// More than one ID3v2 tag at the start of the file.
    RepeatedTags,
    /// Unexplained bytes between the tags and the first audio frame.
    JunkBeforeAudio,
    /// The MPEG version, layer, or sample rate changes partway through.
    StreamChanges,
    /// The length the header states disagrees with the audio present,
    /// beyond what truncation explains, so the app shows the wrong length
    /// and seeks to the wrong place.
    LengthMismatch,
    /// The header doesn't say how long the audio is.
    UnknownLength,
    /// The checksum the encoder stored in the LAME header no longer matches
    /// the MP3 frames, because something rewrote them after encoding.
    AudioChecksum,
    /// The FLAC seek table points past the end of the audio or is out of
    /// order.
    BadSeekTable,
    /// Valid, but outside what DJ apps commonly read: unusual bit depth,
    /// sample rate, or channel count, floating-point or compressed WAV,
    /// MPEG Layer I or II, MPEG 2.5, or free-format bitrate.
    UnusualFormat,
    /// Embedded artwork large enough that importers have been reported to
    /// fail or stall on it.
    LargeArtwork,
    /// An APEv2 tag at the end of an MP3. On the maintainer's library it is
    /// the strongest predictor of Serato's corrupt flag, though most files
    /// with one import fine.
    ApeTag,
    /// The ID3v2 tag's frames don't add up: a frame runs past the end of
    /// the tag, or an invalid frame ID appears before the padding.
    DamagedTag,
    /// The ID3v2 tag uses unsynchronisation, extended headers, or
    /// compressed frames, which many tag readers mishandle.
    UnusualTag,
    /// Serato's own data in the file (cue points, beatgrid, overview)
    /// doesn't parse. Serato is known to fail on these.
    DamagedSeratoData,
}

impl ImportIssue {
    pub const ALL: [Self; 17] = [
        Self::WrongExtension,
        Self::Unreadable,
        Self::Truncated,
        Self::TagBeforeFlac,
        Self::RepeatedTags,
        Self::JunkBeforeAudio,
        Self::StreamChanges,
        Self::LengthMismatch,
        Self::UnknownLength,
        Self::AudioChecksum,
        Self::BadSeekTable,
        Self::UnusualFormat,
        Self::LargeArtwork,
        Self::ApeTag,
        Self::DamagedTag,
        Self::UnusualTag,
        Self::DamagedSeratoData,
    ];

    /// How likely the issue is to stop an import.
    pub fn severity(self) -> ImportSeverity {
        match self {
            Self::WrongExtension
            | Self::Unreadable
            | Self::Truncated
            | Self::TagBeforeFlac
            | Self::RepeatedTags
            | Self::JunkBeforeAudio
            | Self::StreamChanges
            | Self::DamagedTag
            | Self::DamagedSeratoData => ImportSeverity::Problem,
            Self::LengthMismatch
            | Self::UnknownLength
            | Self::AudioChecksum
            | Self::BadSeekTable
            | Self::UnusualFormat
            | Self::LargeArtwork
            | Self::ApeTag
            | Self::UnusualTag => ImportSeverity::Caution,
        }
    }

    /// Short label for lists and filters.
    pub fn label(self) -> &'static str {
        match self {
            Self::WrongExtension => "Wrong extension",
            Self::Unreadable => "Unreadable structure",
            Self::Truncated => "Truncated",
            Self::TagBeforeFlac => "Tag before FLAC stream",
            Self::RepeatedTags => "Repeated tags",
            Self::JunkBeforeAudio => "Junk before audio",
            Self::StreamChanges => "Stream changes format",
            Self::LengthMismatch => "Wrong length in header",
            Self::UnknownLength => "No length in header",
            Self::AudioChecksum => "Audio checksum mismatch",
            Self::BadSeekTable => "Bad seek table",
            Self::UnusualFormat => "Unusual format",
            Self::LargeArtwork => "Large artwork",
            Self::ApeTag => "APE tag",
            Self::DamagedTag => "Damaged ID3 tag",
            Self::UnusualTag => "Unusual ID3 tag",
            Self::DamagedSeratoData => "Damaged Serato data",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::WrongExtension => "wrong_extension",
            Self::Unreadable => "unreadable",
            Self::Truncated => "truncated",
            Self::TagBeforeFlac => "tag_before_flac",
            Self::RepeatedTags => "repeated_tags",
            Self::JunkBeforeAudio => "junk_before_audio",
            Self::StreamChanges => "stream_changes",
            Self::LengthMismatch => "length_mismatch",
            Self::UnknownLength => "unknown_length",
            Self::AudioChecksum => "audio_checksum",
            Self::BadSeekTable => "bad_seek_table",
            Self::UnusualFormat => "unusual_format",
            Self::LargeArtwork => "large_artwork",
            Self::ApeTag => "ape_tag",
            Self::DamagedTag => "damaged_tag",
            Self::UnusualTag => "unusual_tag",
            Self::DamagedSeratoData => "damaged_serato_data",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|issue| issue.as_str() == value)
    }
}

/// How much an issue matters for importing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum ImportSeverity {
    /// Valid but unusual; some apps may refuse it.
    Caution,
    /// The structure is wrong; strict importers are likely to refuse it.
    Problem,
}

/// One issue found in one file, with the specifics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ImportFinding {
    pub issue: ImportIssue,
    /// What exactly was found, in plain words ("contents are AAC (M4A),
    /// not MP3").
    pub detail: String,
    /// Whether Overtone can write a repaired copy without changing the
    /// audio.
    pub repairable: bool,
}

/// The stored result of checking one track's structure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct ImportCheck {
    pub track_id: TrackId,
    pub findings: Vec<ImportFinding>,
    /// The file's modification time when it was checked.
    pub file_modified_at: UnixMillis,
    /// Which version of the checker ran, so new rules recheck old files.
    pub checker_version: u32,
    pub checked_at: UnixMillis,
}

impl ImportCheck {
    /// The most serious finding's severity, if any.
    pub fn worst(&self) -> Option<ImportSeverity> {
        self.findings.iter().map(|f| f.issue.severity()).max()
    }

    /// Whether any finding is likely to stop an import.
    pub fn has_problems(&self) -> bool {
        self.worst() == Some(ImportSeverity::Problem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_issue_round_trips_through_its_name() {
        for issue in ImportIssue::ALL {
            assert_eq!(ImportIssue::parse(issue.as_str()), Some(issue));
            let json = serde_json::to_string(&issue).expect("serialize");
            assert_eq!(json, format!("\"{}\"", issue.as_str()));
        }
    }
}
