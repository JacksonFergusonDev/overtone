//! DJ players and what they read from a USB stick, and the check that
//! decides, for each track, whether the players you'll play on read it as
//! it is.
//!
//! Each profile comes from the player's operating instructions; the pages
//! are linked from `engineering/decisions/player-compatibility.md`. Where a
//! manual is unclear, the profile assumes less, so a track Overtone calls
//! playable is one the manual says plays.

use std::path::{Path, PathBuf};

use overtone_library::Library;
use overtone_model::{AudioFormat, Track, TrackId};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::export::{ExportFormat, ExportSettings};

/// A player Overtone has a profile for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, TS, Deserialize)]
#[ts(export)]
pub enum Player {
    #[serde(rename = "cdj-2000")]
    Cdj2000,
    #[serde(rename = "cdj-2000nxs")]
    Cdj2000Nxs,
    #[serde(rename = "cdj-900nxs")]
    Cdj900Nxs,
    #[serde(rename = "cdj-2000nxs2")]
    Cdj2000Nxs2,
    #[serde(rename = "cdj-3000")]
    Cdj3000,
    #[serde(rename = "xdj-1000mk2")]
    Xdj1000Mk2,
    #[serde(rename = "xdj-rx")]
    XdjRx,
}

/// What one player reads from USB.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayerProfile {
    pub player: Player,
    /// The id used on the command line, such as `cdj-2000nxs`.
    pub id: String,
    pub name: String,
    /// FLAC and Apple Lossless, besides MP3, AAC, WAV, and AIFF.
    pub flac_alac: bool,
    /// WAV, AIFF, FLAC, and ALAC at 88.2 and 96 kHz, besides 44.1 and 48.
    pub hi_res: bool,
    /// Mac OS Extended (HFS+) drives, besides FAT16 and FAT32.
    pub hfs_plus: bool,
    /// The manual page the profile comes from.
    pub manual: String,
}

impl Player {
    pub const ALL: [Self; 7] = [
        Self::Cdj3000,
        Self::Cdj2000Nxs2,
        Self::Cdj2000Nxs,
        Self::Cdj2000,
        Self::Cdj900Nxs,
        Self::Xdj1000Mk2,
        Self::XdjRx,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Cdj2000 => "cdj-2000",
            Self::Cdj2000Nxs => "cdj-2000nxs",
            Self::Cdj900Nxs => "cdj-900nxs",
            Self::Cdj2000Nxs2 => "cdj-2000nxs2",
            Self::Cdj3000 => "cdj-3000",
            Self::Xdj1000Mk2 => "xdj-1000mk2",
            Self::XdjRx => "xdj-rx",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|p| p.id().eq_ignore_ascii_case(id.trim()))
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cdj2000 => "CDJ-2000",
            Self::Cdj2000Nxs => "CDJ-2000NXS",
            Self::Cdj900Nxs => "CDJ-900NXS",
            Self::Cdj2000Nxs2 => "CDJ-2000NXS2",
            Self::Cdj3000 => "CDJ-3000",
            Self::Xdj1000Mk2 => "XDJ-1000MK2",
            Self::XdjRx => "XDJ-RX",
        }
    }

    /// (FLAC and ALAC, 88.2 and 96 kHz, HFS+ drives, manual page)
    fn spec(self) -> (bool, bool, bool, &'static str) {
        match self {
            Self::Cdj2000 => (
                false,
                false,
                true,
                "https://www.manualslib.com/manual/711831/Pioneer-Cdj-2000.html?page=7",
            ),
            Self::Cdj2000Nxs => (
                false,
                false,
                true,
                "https://www.manualslib.com/manual/712075/Pioneer-Cdj-2000nxs.html?page=7",
            ),
            Self::Cdj900Nxs => (
                false,
                false,
                true,
                "https://www.manualslib.com/manual/906825/Pioneer-Cdj-900nxs.html?page=6",
            ),
            Self::Cdj2000Nxs2 => (
                true,
                true,
                true,
                "https://www.manualslib.com/manual/1196325/Pioneer-Cdj-2000nxs2.html?page=7",
            ),
            Self::Cdj3000 => (
                true,
                true,
                true,
                "https://www.manualslib.com/manual/1909473/Pioneer-Dj-Cdj-3000.html?page=13",
            ),
            Self::Xdj1000Mk2 => (
                true,
                false,
                true,
                "https://www.manualslib.com/manual/1203907/Pioneer-Xdj-1000mk2.html?page=6",
            ),
            Self::XdjRx => (
                false,
                false,
                false,
                "https://www.manualslib.com/manual/966425/Pioneer-Xdj-Rx.html?page=4",
            ),
        }
    }

    pub fn profile(self) -> PlayerProfile {
        let (flac_alac, hi_res, hfs_plus, manual) = self.spec();
        PlayerProfile {
            player: self,
            id: self.id().into(),
            name: self.name().into(),
            flac_alac,
            hi_res,
            hfs_plus,
            manual: manual.into(),
        }
    }
}

/// Every player profile, newest first.
pub fn player_profiles() -> Vec<PlayerProfile> {
    Player::ALL.into_iter().map(Player::profile).collect()
}

/// What every one of the chosen players reads: a track must play on all of
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Reads {
    flac_alac: bool,
    hi_res: bool,
    hfs_plus: bool,
}

impl Reads {
    fn of(players: &[Player]) -> Self {
        let mut reads = Self {
            flac_alac: true,
            hi_res: true,
            hfs_plus: true,
        };
        for player in players {
            let (flac_alac, hi_res, hfs_plus, _) = player.spec();
            reads.flac_alac &= flac_alac;
            reads.hi_res &= hi_res;
            reads.hfs_plus &= hfs_plus;
        }
        reads
    }

    fn lossless_rates(self) -> &'static [u32] {
        if self.hi_res {
            &[44_100, 48_000, 88_200, 96_000]
        } else {
            &[44_100, 48_000]
        }
    }
}

/// MP3 and AAC sample rates every profiled player's manual lists.
const LOSSY_RATES: [u32; 2] = [44_100, 48_000];
/// The MPEG-1 Layer 3 bitrate range in every manual.
const MP3_KBPS: std::ops::RangeInclusive<u32> = 32..=320;
/// The AAC LC bitrate range in every manual.
const AAC_KBPS: std::ops::RangeInclusive<u32> = 16..=320;
/// Players don't show files beyond the 10,000th in one folder.
pub const MAX_FILES_PER_FOLDER: usize = 10_000;
/// Players don't play files in folders beyond the 8th layer. Counting the
/// top of the drive as the first layer, a folder may be 7 levels down.
pub const MAX_FOLDER_DEPTH: usize = 7;
/// FAT32's largest file is 4 GiB minus one byte.
const FAT_MAX_FILE: u64 = u32::MAX as u64;

/// A drive's format, as macOS reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(rename_all = "snake_case")]
pub enum FileSystem {
    /// FAT16 or FAT32 (macOS calls both "MS-DOS").
    Fat,
    Exfat,
    /// Mac OS Extended.
    HfsPlus,
    Apfs,
    Ntfs,
    Other,
}

impl FileSystem {
    fn from_mac_name(name: &str) -> Self {
        match name {
            "msdos" | "vfat" => Self::Fat,
            "exfat" => Self::Exfat,
            "hfs" | "hfsplus" => Self::HfsPlus,
            "apfs" => Self::Apfs,
            "ntfs" | "ufsd_NTFS" => Self::Ntfs,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fat => "FAT32",
            Self::Exfat => "exFAT",
            Self::HfsPlus => "Mac OS Extended (HFS+)",
            Self::Apfs => "APFS",
            Self::Ntfs => "NTFS",
            Self::Other => "a format players don't read",
        }
    }
}

/// The drive an export folder is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct Volume {
    pub mount_point: String,
    pub file_system: FileSystem,
    #[ts(type = "number")]
    pub available_bytes: u64,
    /// Mounted under `/Volumes`: a stick or other external drive rather than
    /// the Mac's own disk.
    pub external: bool,
    /// How many folders down from the top of the drive the export folder is.
    pub depth: usize,
    /// Files already in the export folder.
    pub existing_files: usize,
}

/// Finds the drive `dir` is on (or will be on, if it doesn't exist yet).
pub fn probe_volume(dir: &Path) -> Option<Volume> {
    // Resolve the nearest folder that exists, then add back the rest.
    let mut existing = dir.to_path_buf();
    let mut rest = Vec::new();
    while !existing.exists() {
        rest.push(existing.file_name()?.to_os_string());
        existing = existing.parent()?.to_path_buf();
    }
    let mut full = existing.canonicalize().ok()?;
    for part in rest.into_iter().rev() {
        full.push(part);
    }
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    let disk = disks
        .iter()
        .filter(|d| full.starts_with(d.mount_point()))
        .max_by_key(|d| d.mount_point().components().count())?;
    let mount = disk.mount_point().to_path_buf();
    let depth = full
        .strip_prefix(&mount)
        .map_or(0, |p| p.components().count());
    let existing_files = std::fs::read_dir(&full).map_or(0, |entries| {
        entries
            .filter_map(Result::ok)
            .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
            .count()
    });
    Some(Volume {
        mount_point: mount.display().to_string(),
        file_system: FileSystem::from_mac_name(&disk.file_system().to_string_lossy()),
        available_bytes: disk.available_space(),
        external: mount.starts_with("/Volumes"),
        depth,
        existing_files,
    })
}

pub(crate) fn external_mount_path(path: &Path) -> bool {
    (cfg!(target_os = "macos") && path.starts_with("/Volumes"))
        || (cfg!(target_os = "linux")
            && ["/media", "/run/media", "/mnt"]
                .iter()
                .any(|prefix| path.starts_with(prefix)))
}

pub(crate) fn probe_managed_volume(dir: &Path) -> Option<Volume> {
    let mut volume = probe_volume(dir)?;
    volume.external = external_mount_path(Path::new(&volume.mount_point));
    Some(volume)
}

/// What happens to one track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlayerAction {
    /// The players read the file as it is: the audio is copied bit for bit
    /// and only the tags are updated.
    Copy,
    /// Converted to a format all the players read.
    Convert { settings: ExportSettings },
    /// Not exported.
    Skip,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlannedTrack {
    pub track_id: TrackId,
    pub path: String,
    pub action: PlayerAction,
    /// Why the track is converted or skipped.
    pub reasons: Vec<String>,
    /// Exported anyway, but worth a look first.
    pub warnings: Vec<String>,
    #[ts(type = "number")]
    pub estimated_bytes: u64,
}

/// The check before a player export. Writes nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct PlayerExportPlan {
    pub players: Vec<Player>,
    pub folder: String,
    pub volume: Option<Volume>,
    /// Problems with the drive or folder. The export is refused while there
    /// are any.
    pub problems: Vec<String>,
    /// Things to know that don't stop the export.
    pub notes: Vec<String>,
    pub tracks: Vec<PlannedTrack>,
    pub copy_count: u32,
    pub convert_count: u32,
    pub skip_count: u32,
    #[ts(type = "number")]
    pub estimated_bytes: u64,
}

impl PlayerExportPlan {
    pub fn can_export(&self) -> bool {
        self.problems.is_empty()
    }
}

fn khz(hz: u32) -> String {
    let khz = f64::from(hz) / 1000.0;
    if hz.is_multiple_of(1000) {
        format!("{khz:.0} kHz")
    } else {
        format!("{khz} kHz")
    }
}

fn rate_list(rates: &[u32]) -> String {
    let names: Vec<String> = rates.iter().map(|&r| khz(r)).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} or {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// The rate to convert to: the source's when the players read it, else the
/// highest rate they read in the same family (44.1 or 48 kHz multiples) that
/// isn't above the source, else 44.1 kHz.
fn target_rate(source: u32, supported: &[u32]) -> u32 {
    if supported.contains(&source) {
        return source;
    }
    let family = |r: u32| r.is_multiple_of(44_100);
    supported
        .iter()
        .copied()
        .filter(|&r| r <= source && family(r) == family(source))
        .max()
        .unwrap_or(44_100)
}

fn format_name(format: Option<AudioFormat>) -> &'static str {
    match format {
        Some(AudioFormat::Flac) => "FLAC",
        Some(AudioFormat::Wav) => "WAV",
        Some(AudioFormat::Aiff) => "AIFF",
        Some(AudioFormat::Alac) => "Apple Lossless",
        Some(AudioFormat::Mp3) => "MP3",
        Some(AudioFormat::Aac) => "AAC",
        Some(AudioFormat::Opus) => "Opus",
        Some(AudioFormat::Vorbis) => "Vorbis",
        Some(AudioFormat::Other) | None => "this format",
    }
}

/// Decides copy, convert, or skip for one track. `fat` is whether the
/// target drive is FAT, for the 4 GB limit.
fn plan_track(track: &Track, reads: Reads, damaged: bool, fat: bool) -> PlannedTrack {
    let props = &track.properties;
    let mut reasons = Vec::new();
    let mut warnings = Vec::new();
    let name = format_name(props.format);
    let lossless = matches!(
        props.format,
        Some(AudioFormat::Flac | AudioFormat::Wav | AudioFormat::Aiff | AudioFormat::Alac)
    );
    let rates: &[u32] = if lossless {
        reads.lossless_rates()
    } else {
        &LOSSY_RATES
    };

    if track.missing_since.is_some() {
        return PlannedTrack {
            track_id: track.id,
            path: track.path.clone(),
            action: PlayerAction::Skip,
            reasons: vec!["The file is missing.".into()],
            warnings,
            estimated_bytes: 0,
        };
    }

    match props.format {
        Some(AudioFormat::Flac | AudioFormat::Alac) if !reads.flac_alac => {
            reasons.push(format!("These players don't read {name}."));
        }
        Some(AudioFormat::Opus | AudioFormat::Vorbis) => {
            reasons.push(format!("These players don't read {name}."));
        }
        Some(AudioFormat::Other) | None => {
            reasons.push("These players don't read this format.".into());
        }
        _ => {}
    }
    match props.sample_rate_hz {
        Some(rate) if !rates.contains(&rate) => reasons.push(format!(
            "{name} at {}: these players read it at {}.",
            khz(rate),
            rate_list(rates)
        )),
        None if props.format != Some(AudioFormat::Other) && props.format.is_some() => {
            reasons.push("Overtone doesn't know the sample rate.".into());
        }
        _ => {}
    }
    if lossless && let Some(bits) = props.bit_depth.filter(|b| !matches!(b, 16 | 24)) {
        reasons.push(format!(
            "{bits}-bit audio: these players read 16 or 24-bit."
        ));
    }
    let kbps_range = match props.format {
        Some(AudioFormat::Mp3) => Some(MP3_KBPS),
        Some(AudioFormat::Aac) => Some(AAC_KBPS),
        _ => None,
    };
    if let (Some(range), Some(kbps)) = (kbps_range, props.bitrate_kbps)
        && !range.contains(&kbps)
    {
        reasons.push(format!(
            "{name} at {kbps} kbps: these players read {} to {} kbps.",
            range.start(),
            range.end()
        ));
    }
    if damaged {
        warnings.push(
            "The integrity check found errors in the music. Listen through it before you play it out."
                .into(),
        );
    }

    let (mut action, mut estimated_bytes) = if reasons.is_empty() {
        (PlayerAction::Copy, track.file_size)
    } else {
        let source_rate = props.sample_rate_hz.unwrap_or(44_100);
        let rate = target_rate(source_rate, reads.lossless_rates());
        let bits: u8 = if lossless && props.bit_depth.unwrap_or(16) > 16 {
            24
        } else {
            16
        };
        let channels = u64::from(props.channels.unwrap_or(2).max(1));
        let bytes =
            props.duration_ms.unwrap_or(0) * u64::from(rate) * u64::from(bits / 8) * channels
                / 1000
                + 64 * 1024;
        (
            PlayerAction::Convert {
                settings: ExportSettings {
                    format: ExportFormat::Aiff,
                    bitrate_kbps: None,
                    sample_rate_hz: Some(rate),
                    bit_depth: Some(bits),
                },
            },
            bytes,
        )
    };
    if fat && estimated_bytes > FAT_MAX_FILE {
        reasons.push("Over 4 GB, the largest file a FAT32 drive holds.".into());
        action = PlayerAction::Skip;
        estimated_bytes = 0;
    }
    PlannedTrack {
        track_id: track.id,
        path: track.path.clone(),
        action,
        reasons,
        warnings,
        estimated_bytes,
    }
}

fn player_names(players: &[Player]) -> String {
    let names: Vec<&str> = players.iter().map(|p| p.name()).collect();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// Builds the plan from tracks and a probed drive. Separate from the drive
/// probe so tests don't depend on what's plugged in.
fn build_plan(
    tracks: &[Track],
    damaged: &[TrackId],
    players: &[Player],
    dir: &Path,
    volume: Option<Volume>,
) -> PlayerExportPlan {
    build_plan_with_layout(tracks, damaged, players, dir, volume, true)
}

fn build_plan_with_layout(
    tracks: &[Track],
    damaged: &[TrackId],
    players: &[Player],
    dir: &Path,
    volume: Option<Volume>,
    one_off: bool,
) -> PlayerExportPlan {
    let reads = Reads::of(players);
    let fat = volume
        .as_ref()
        .is_some_and(|v| v.file_system == FileSystem::Fat);
    let planned: Vec<PlannedTrack> = tracks
        .iter()
        .map(|t| plan_track(t, reads, damaged.contains(&t.id), fat))
        .collect();
    let count = |f: fn(&PlayerAction) -> bool| {
        u32::try_from(planned.iter().filter(|t| f(&t.action)).count()).unwrap_or(u32::MAX)
    };
    let copy_count = count(|a| matches!(a, PlayerAction::Copy));
    let convert_count = count(|a| matches!(a, PlayerAction::Convert { .. }));
    let skip_count = count(|a| matches!(a, PlayerAction::Skip));
    let estimated_bytes = planned.iter().map(|t| t.estimated_bytes).sum();
    let exporting = (copy_count + convert_count) as usize;

    let mut problems = Vec::new();
    let mut notes = Vec::new();
    if players.is_empty() {
        problems.push("Choose at least one player.".into());
    }
    let formats = if reads.hfs_plus {
        "FAT32 or Mac OS Extended (HFS+)"
    } else {
        "FAT32"
    };
    match &volume {
        None => notes.push(format!(
            "Overtone couldn't tell what drive this folder is on. Check it's formatted as {formats}."
        )),
        Some(v) if !v.external => notes.push(format!(
            "This folder is on your Mac's own disk. Copy it to a stick formatted as {formats}, at most {MAX_FOLDER_DEPTH} folders down, or export straight to the stick so Overtone can check the drive."
        )),
        Some(v) => {
            let readable = v.file_system == FileSystem::Fat
                || (reads.hfs_plus && v.file_system == FileSystem::HfsPlus);
            if !readable {
                problems.push(format!(
                    "This drive is formatted as {}. {} read {formats}. Reformat it in Disk Utility (this erases it).",
                    v.file_system.label(),
                    player_names(players),
                ));
            }
            if v.depth > MAX_FOLDER_DEPTH {
                problems.push(format!(
                    "This folder is {} folders down; players don't play files more than 8 levels deep. Pick a folder nearer the top of the drive.",
                    v.depth
                ));
            }
            if one_off && v.existing_files + exporting > MAX_FILES_PER_FOLDER {
                problems.push(format!(
                    "Players show at most {MAX_FILES_PER_FOLDER} files in one folder, and this export would make {}. Split it across folders.",
                    v.existing_files + exporting
                ));
            }
            if one_off && estimated_bytes > v.available_bytes {
                problems.push(format!(
                    "This export needs about {}, and the drive has {} free.",
                    human_bytes(estimated_bytes, f64::ceil),
                    human_bytes(v.available_bytes, f64::floor)
                ));
            }
        }
    }
    if convert_count > 0 {
        notes.push(
            "Converted tracks become AIFF, which every player reads. Lossy files converted this way lose nothing more."
                .into(),
        );
    }
    notes.push(
        "Files on the stick are browsed by folder. Cue points, loops, and beatgrids come from your DJ software's own USB export."
            .into(),
    );

    PlayerExportPlan {
        players: players.to_vec(),
        folder: dir.display().to_string(),
        volume,
        problems,
        notes,
        tracks: planned,
        copy_count,
        convert_count,
        skip_count,
        estimated_bytes,
    }
}

/// A size as the app's `formatBytes` shows it. Pass `f64::ceil` for space
/// needed and `f64::floor` for space free, so a drive that is slightly too
/// small never looks big enough.
pub fn human_bytes(bytes: u64, round: fn(f64) -> f64) -> String {
    let b = bytes as f64;
    // Rounding comes first, so 999,999,999 bytes is 1.0 GB, not 1000.0 MB.
    let kb = round(b / 1e3);
    let mb = round(b / 1e5) / 10.0;
    if mb >= 1000.0 {
        format!("{:.1} GB", round(b / 1e8) / 10.0)
    } else if kb >= 100.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{kb:.0} KB")
    }
}

/// Checks whether `players` read each track and the drive `dir` is on.
/// Writes nothing.
pub fn plan_player_export(
    library: &Library,
    ids: &[TrackId],
    dir: &Path,
    players: &[Player],
) -> Result<PlayerExportPlan, CoreError> {
    let tracks = ids
        .iter()
        .map(|&id| library.track(id))
        .collect::<Result<Vec<_>, _>>()?;
    let damaged = library.tracks_with_integrity_errors()?;
    Ok(build_plan(
        &tracks,
        &damaged,
        players,
        dir,
        probe_volume(dir),
    ))
}

/// Shares the player checks. The caller checks space and file counts for
/// the subset being written and for each destination folder.
pub(crate) fn plan_managed_export(
    library: &Library,
    tracks: &[Track],
    dir: &Path,
    players: &[Player],
) -> Result<PlayerExportPlan, CoreError> {
    Ok(build_plan_with_layout(
        tracks,
        &library.tracks_with_integrity_errors()?,
        players,
        dir,
        probe_managed_volume(dir),
        false,
    ))
}

/// A file name every player and drive format accepts: no characters FAT
/// forbids, no trailing dots or spaces, and at most 200 characters.
pub fn portable_name(stem: &str) -> String {
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|') {
                '_'
            } else {
                c
            }
        })
        .take(200)
        .collect();
    let trimmed = cleaned.trim_end_matches(['.', ' ']).trim_start();
    if trimmed.is_empty() {
        "track".into()
    } else {
        trimmed.into()
    }
}

/// The path a player export would put the track at, before de-duplication.
pub fn player_file_name(source: &Path, extension: &str) -> PathBuf {
    let stem = source
        .file_stem()
        .map_or_else(|| "track".into(), |s| s.to_string_lossy().into_owned());
    PathBuf::from(format!("{}.{extension}", portable_name(&stem)))
}

#[cfg(test)]
mod tests {
    use overtone_model::{AudioProperties, TrackTags};

    use super::*;

    fn track(
        id: i64,
        format: AudioFormat,
        rate: u32,
        bits: Option<u8>,
        kbps: Option<u32>,
    ) -> Track {
        Track {
            id: TrackId(id),
            path: format!("/music/{id}"),
            file_size: 50_000_000,
            modified_at: 0,
            audio_hash: None,
            properties: AudioProperties {
                format: Some(format),
                sample_rate_hz: Some(rate),
                bit_depth: bits,
                channels: Some(2),
                bitrate_kbps: kbps,
                duration_ms: Some(300_000),
            },
            tags: TrackTags::default(),
            vibes: Vec::new(),
            quality: None,
            added_at: 0,
            missing_since: None,
            key_bpm: overtone_model::KeyBpm::default(),
        }
    }

    fn stick(fs: FileSystem) -> Volume {
        Volume {
            mount_point: "/Volumes/USB".into(),
            file_system: fs,
            available_bytes: 32_000_000_000,
            external: true,
            depth: 1,
            existing_files: 0,
        }
    }

    fn plan(tracks: &[Track], players: &[Player], volume: Volume) -> PlayerExportPlan {
        build_plan(
            tracks,
            &[],
            players,
            Path::new("/Volumes/USB/Set"),
            Some(volume),
        )
    }

    #[test]
    fn ids_round_trip() {
        for player in Player::ALL {
            assert_eq!(Player::parse(player.id()), Some(player));
            let json = serde_json::to_string(&player).expect("json");
            assert_eq!(json, format!("\"{}\"", player.id()));
        }
        assert_eq!(Player::parse("CDJ-3000"), Some(Player::Cdj3000));
        assert_eq!(Player::parse("cdj-1000"), None);
    }

    #[test]
    fn flac_copies_on_a_cdj_3000_and_converts_on_a_2000nxs() {
        let flac = track(1, AudioFormat::Flac, 44_100, Some(16), None);
        let new = plan(
            std::slice::from_ref(&flac),
            &[Player::Cdj3000],
            stick(FileSystem::Fat),
        );
        assert_eq!(new.tracks[0].action, PlayerAction::Copy);
        let old = plan(&[flac], &[Player::Cdj2000Nxs], stick(FileSystem::Fat));
        assert_eq!(
            old.tracks[0].action,
            PlayerAction::Convert {
                settings: ExportSettings {
                    format: ExportFormat::Aiff,
                    bitrate_kbps: None,
                    sample_rate_hz: Some(44_100),
                    bit_depth: Some(16),
                }
            }
        );
        assert_eq!(old.tracks[0].reasons, ["These players don't read FLAC."]);
    }

    #[test]
    fn hi_res_drops_to_the_highest_rate_in_the_same_family() {
        let hi = track(1, AudioFormat::Wav, 96_000, Some(24), None);
        let nxs2 = plan(
            std::slice::from_ref(&hi),
            &[Player::Cdj2000Nxs2],
            stick(FileSystem::Fat),
        );
        assert_eq!(nxs2.tracks[0].action, PlayerAction::Copy);
        // Mixing in an XDJ-1000MK2 limits the booth to 48 kHz.
        let mixed = plan(
            &[hi, track(2, AudioFormat::Aiff, 176_400, Some(24), None)],
            &[Player::Cdj2000Nxs2, Player::Xdj1000Mk2],
            stick(FileSystem::Fat),
        );
        let rate_and_bits = |t: &PlannedTrack| match &t.action {
            PlayerAction::Convert { settings } => (settings.sample_rate_hz, settings.bit_depth),
            other => panic!("expected a conversion, got {other:?}"),
        };
        assert_eq!(rate_and_bits(&mixed.tracks[0]), (Some(48_000), Some(24)));
        assert_eq!(rate_and_bits(&mixed.tracks[1]), (Some(44_100), Some(24)));
        assert_eq!(
            mixed.tracks[0].reasons,
            ["WAV at 96 kHz: these players read it at 44.1 kHz or 48 kHz."]
        );
    }

    #[test]
    fn lossy_files_outside_the_manuals_convert_to_16_bit_aiff() {
        let tracks = [
            track(1, AudioFormat::Mp3, 44_100, None, Some(320)),
            track(2, AudioFormat::Mp3, 22_050, None, Some(64)),
            track(3, AudioFormat::Aac, 48_000, None, Some(256)),
            track(4, AudioFormat::Other, 44_100, None, None),
            track(5, AudioFormat::Wav, 44_100, Some(32), None),
        ];
        let p = plan(&tracks, &[Player::Cdj2000], stick(FileSystem::HfsPlus));
        let kinds: Vec<_> = p
            .tracks
            .iter()
            .map(|t| matches!(t.action, PlayerAction::Copy))
            .collect();
        assert_eq!(kinds, [true, false, true, false, false]);
        assert_eq!((p.copy_count, p.convert_count, p.skip_count), (2, 3, 0));
        assert!(p.problems.is_empty(), "{:?}", p.problems);
        // 32-bit WAV is lossless, so it keeps 24 bits.
        let PlayerAction::Convert { settings } = &p.tracks[4].action else {
            panic!("expected a conversion");
        };
        assert_eq!(settings.bit_depth, Some(24));
    }

    #[test]
    fn the_drive_must_be_one_every_player_reads() {
        let tracks = [track(1, AudioFormat::Mp3, 44_100, None, Some(320))];
        assert!(
            plan(&tracks, &[Player::Cdj3000], stick(FileSystem::HfsPlus))
                .problems
                .is_empty()
        );
        let rx = plan(
            &tracks,
            &[Player::Cdj3000, Player::XdjRx],
            stick(FileSystem::HfsPlus),
        );
        assert_eq!(rx.problems.len(), 1);
        assert!(rx.problems[0].contains("CDJ-3000 and XDJ-RX read FAT32."));
        for fs in [FileSystem::Exfat, FileSystem::Apfs, FileSystem::Ntfs] {
            assert!(!plan(&tracks, &[Player::Cdj3000], stick(fs)).can_export());
        }
    }

    #[test]
    fn folder_depth_count_and_space_are_checked() {
        let tracks = [track(1, AudioFormat::Mp3, 44_100, None, Some(320))];
        let deep = Volume {
            depth: 8,
            ..stick(FileSystem::Fat)
        };
        assert!(!plan(&tracks, &[Player::Cdj3000], deep).can_export());
        let full_folder = Volume {
            existing_files: MAX_FILES_PER_FOLDER,
            ..stick(FileSystem::Fat)
        };
        assert!(!plan(&tracks, &[Player::Cdj3000], full_folder).can_export());
        let small = Volume {
            available_bytes: 1_000_000,
            ..stick(FileSystem::Fat)
        };
        let p = plan(&tracks, &[Player::Cdj3000], small);
        assert!(
            p.problems[0].contains("50.0 MB") && p.problems[0].contains("has 1.0 MB free"),
            "{:?}",
            p.problems
        );
    }

    #[test]
    fn space_needed_rounds_up_and_space_free_rounds_down() {
        assert_eq!(human_bytes(1_210_000_000, f64::ceil), "1.3 GB");
        assert_eq!(human_bytes(1_290_000_000, f64::floor), "1.2 GB");
        assert_eq!(human_bytes(52_000_000, f64::ceil), "52.0 MB");
        assert_eq!(human_bytes(1_200, f64::ceil), "2 KB");
        assert_eq!(human_bytes(0, f64::floor), "0 KB");
    }

    #[test]
    fn a_size_that_rounds_up_to_the_next_unit_is_shown_in_it() {
        assert_eq!(human_bytes(999_949_999, f64::round), "999.9 MB");
        assert_eq!(human_bytes(999_950_000, f64::round), "1.0 GB");
        assert_eq!(human_bytes(999_999_999, f64::floor), "999.9 MB");
        assert_eq!(human_bytes(99_499, f64::round), "99 KB");
        assert_eq!(human_bytes(99_500, f64::round), "0.1 MB");
        assert_eq!(human_bytes(99_999, f64::floor), "99 KB");
    }

    #[test]
    fn the_macs_own_disk_gets_a_note_not_a_refusal() {
        let tracks = [track(1, AudioFormat::Mp3, 44_100, None, Some(320))];
        let mac = Volume {
            mount_point: "/".into(),
            external: false,
            ..stick(FileSystem::Apfs)
        };
        let p = plan(&tracks, &[Player::Cdj3000], mac);
        assert!(p.can_export());
        assert!(p.notes[0].contains("your Mac's own disk"));
    }

    #[test]
    fn missing_damaged_and_oversized_tracks() {
        let mut missing = track(1, AudioFormat::Mp3, 44_100, None, Some(320));
        missing.missing_since = Some(1);
        let damaged = track(2, AudioFormat::Mp3, 44_100, None, Some(320));
        let mut long = track(3, AudioFormat::Flac, 96_000, Some(24), None);
        long.properties.duration_ms = Some(5 * 60 * 60 * 1000);
        let p = build_plan(
            &[missing, damaged, long],
            &[TrackId(2)],
            &[Player::Cdj2000Nxs],
            Path::new("/Volumes/USB/Set"),
            Some(stick(FileSystem::Fat)),
        );
        assert_eq!(p.tracks[0].action, PlayerAction::Skip);
        assert_eq!(p.tracks[1].action, PlayerAction::Copy);
        assert_eq!(p.tracks[1].warnings.len(), 1);
        // Five hours at 48 kHz, 24-bit stereo is over 4 GB.
        assert_eq!(p.tracks[2].action, PlayerAction::Skip);
        assert_eq!(p.skip_count, 2);
    }

    #[test]
    fn portable_names_drop_what_fat_forbids() {
        assert_eq!(portable_name("AC/DC: Live?"), "AC_DC_ Live_");
        assert_eq!(portable_name("Ends with dots..."), "Ends with dots");
        assert_eq!(portable_name("   "), "track");
        assert_eq!(portable_name(&"x".repeat(300)).chars().count(), 200);
    }
}
