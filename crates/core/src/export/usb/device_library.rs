//! Rekordbox CDJ USB Device Library (`export.pdb` + `ANLZ0000.{DAT,EXT}`)
//! planning and execution for incremental USB profiles.

#![cfg_attr(not(feature = "dj-sync"), allow(dead_code, unused_imports))]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use overtone_audio::analysis::{AnalysisOptions, Waveform, analyze};
use overtone_fs::{FsError, ProtectedRoots};
use overtone_library::Library;
use overtone_model::{AudioFormat, MetadataField, Track, TrackId, Vibe, VibeId};

use super::manifest::{Manifest, Record, ensure_directory, folded, observe, refusal};
use super::plan::{UsbAction, UsbEntry};
use super::{UsbLayout, UsbProfile, UsbSelection, install};
use crate::CoreError;
use crate::players::{PlannedTrack, PlayerAction};

#[cfg(feature = "dj-sync")]
use overtone_sync_rekordbox::{
    anlz::{
        AnlzPaths, AnlzTrackInput, BeatGridEntry, CueEntry, CueKind, anlz_paths_for,
        beatgrid_from_beats, build_anlz, constant_bpm_beatgrid, estimate_anlz_bytes, validate_anlz,
    },
    date_from_unix_secs,
    pdb::{
        DeviceLibrary, EXPORT_PDB_RELATIVE_PATH, PAGE_SIZE, PdbFileType, PdbPlaylistNode, PdbTrack,
        string::sanitize_text,
        tables::{MAX_PDB_COMMENT_CHARS, MAX_PDB_FIELD_CHARS, MAX_PDB_TITLE_CHARS},
        validate_pdb, write_pdb,
    },
};

/// One exported audio copy that will be indexed in `export.pdb` and given
/// companion `ANLZ0000.{DAT,EXT}` files.
#[derive(Debug, Clone)]
pub(super) struct ExportedCopySpec {
    pub track_id: TrackId,
    pub relative_path: String,
    pub folder: String,
    pub output_format: AudioFormat,
    pub output_sample_rate: u32,
    pub output_bit_depth: u16,
    pub output_bitrate_kbps: u32,
    pub duration_ms: u64,
    pub source_hash: String,
}

/// Planned write for one ANLZ file (`.DAT` or `.EXT`).
pub(super) struct AnlzFilePlan {
    pub record: Record,
    pub expected: Option<String>,
    pub action: UsbAction,
    pub previous_bytes: u64,
    pub estimated_bytes: u64,
}

/// Planned ANLZ pair for one exported track copy.
pub(super) struct TrackAnlzPlan {
    pub copy: ExportedCopySpec,
    pub usb_file_path: String,
    pub pdb_analyze_path: String,
    pub dat: AnlzFilePlan,
    pub ext: AnlzFilePlan,
}

/// Complete planned Device Library write for one USB export run.
pub(super) struct DeviceLibraryPlan {
    pub entry: UsbEntry,
    pub pdb_record: Record,
    pub pdb_expected: Option<String>,
    pub pdb_previous_bytes: u64,
    pub estimated_pdb_bytes: u64,
    pub tracks: Vec<TrackAnlzPlan>,
    pub estimated_anlz_bytes: u64,
    pub anlz_writes: usize,
    pub vibe_id: Option<VibeId>,
    pub recursive: bool,
    pub layout: UsbLayout,
    pub profile_name: String,
    pub direct_track_ids: Vec<TrackId>,
}

/// Outcome of writing ANLZ files and `export.pdb`.
#[derive(Debug, Default)]
pub(super) struct DeviceLibraryOutcome {
    pub anlz_written: usize,
    pub pdb_written: bool,
    pub error: Option<String>,
}

fn input_hash(value: &impl serde::Serialize) -> Result<String, CoreError> {
    let bytes = serde_json::to_vec(value).map_err(|err| refusal(err.to_string()))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

/// Checks conflict/update status for a fixed destination path that cannot be
/// auto-renamed (such as `PIONEER/rekordbox/export.pdb` or `ANLZ0000.DAT`).
fn fixed_target(
    root: &Path,
    manifest: &Manifest,
    rel_path: &str,
    owner: String,
    input: String,
) -> Result<(Record, UsbAction, Option<String>, u64, String), CoreError> {
    let Some(previous) = manifest.records.get(&owner) else {
        return match observe(root, rel_path) {
            Ok(None) => Ok((
                Record {
                    owner,
                    path: rel_path.to_owned(),
                    input,
                    content: String::new(),
                },
                UsbAction::Add,
                None,
                0,
                String::new(),
            )),
            Ok(Some(_)) => Ok((
                Record {
                    owner,
                    path: rel_path.to_owned(),
                    input,
                    content: String::new(),
                },
                UsbAction::Conflict,
                None,
                0,
                format!("An existing {rel_path} was created outside Overtone and will be kept."),
            )),
            Err(err) => Ok((
                Record {
                    owner,
                    path: rel_path.to_owned(),
                    input,
                    content: String::new(),
                },
                UsbAction::Conflict,
                None,
                0,
                err.to_string(),
            )),
        };
    };

    let record = Record {
        input,
        ..previous.clone()
    };
    if previous.path != rel_path {
        return Ok((
            record,
            UsbAction::Conflict,
            None,
            0,
            format!("The manifest path for {rel_path} does not match. The file will be kept."),
        ));
    }
    match observe(root, rel_path) {
        Ok(Some(content)) if content != previous.content => Ok((
            record,
            UsbAction::Conflict,
            None,
            0,
            format!("{rel_path} changed outside Overtone and will be kept."),
        )),
        Ok(Some(content)) if previous.input == record.input => Ok((
            record,
            UsbAction::Unchanged,
            Some(content),
            0,
            String::new(),
        )),
        Ok(found) => {
            let previous_bytes = if found.is_some() {
                let path = root.join(rel_path);
                fs::metadata(&path)
                    .map_err(|err| FsError::io(&path, err))?
                    .len()
            } else {
                0
            };
            let message = if found.is_none() {
                format!("{rel_path} is missing and will be restored.")
            } else {
                String::new()
            };
            Ok((record, UsbAction::Update, found, previous_bytes, message))
        }
        Err(err) => Ok((record, UsbAction::Conflict, None, 0, err.to_string())),
    }
}

/// Computes the exported output format/rate/depth/bitrate for one track copy.
pub(super) fn output_spec(
    track: &Track,
    planned: &PlannedTrack,
    relative_path: String,
    folder: String,
    source_hash: String,
) -> ExportedCopySpec {
    let props = &track.properties;
    let (output_format, output_sample_rate, output_bit_depth, output_bitrate_kbps) =
        match &planned.action {
            PlayerAction::Convert { settings } => {
                let rate = settings
                    .sample_rate_hz
                    .or(props.sample_rate_hz)
                    .unwrap_or(44_100);
                let depth = u16::from(settings.bit_depth.unwrap_or(16));
                let channels = u32::from(props.channels.unwrap_or(2).max(1));
                let kbps = rate
                    .saturating_mul(u32::from(depth))
                    .saturating_mul(channels)
                    / 1000;
                (AudioFormat::Aiff, rate, depth, kbps)
            }
            PlayerAction::Copy | PlayerAction::Skip => {
                let fmt = props.format.unwrap_or(AudioFormat::Other);
                let rate = props.sample_rate_hz.unwrap_or(44_100);
                let depth =
                    u16::from(
                        props
                            .bit_depth
                            .unwrap_or(if fmt.is_lossless() { 16 } else { 0 }),
                    );
                let kbps = props.bitrate_kbps.unwrap_or_else(|| {
                    if fmt.is_lossless() {
                        let channels = u32::from(props.channels.unwrap_or(2).max(1));
                        rate.saturating_mul(u32::from(depth.max(16)))
                            .saturating_mul(channels)
                            / 1000
                    } else {
                        320
                    }
                });
                (fmt, rate, depth, kbps)
            }
        };

    ExportedCopySpec {
        track_id: track.id,
        relative_path,
        folder,
        output_format,
        output_sample_rate,
        output_bit_depth,
        output_bitrate_kbps,
        duration_ms: props.duration_ms.unwrap_or(0),
        source_hash,
    }
}

/// Plans `PIONEER/rekordbox/export.pdb` and `PIONEER/USBANLZ/...` changes
/// during `preview` and before `export`.
#[cfg(feature = "dj-sync")]
pub(super) fn plan_device_library(
    library: &Library,
    root: &Path,
    manifest: &Manifest,
    profile: &UsbProfile,
    selection: &UsbSelection,
    copies: &[ExportedCopySpec],
    selected_owners: &mut std::collections::HashSet<String>,
) -> Result<DeviceLibraryPlan, CoreError> {
    let mut track_plans = Vec::with_capacity(copies.len());
    let mut estimated_anlz_bytes = 0u64;
    let mut anlz_writes = 0usize;
    let mut conflicts = Vec::new();
    let mut pdb_fingerprint_items = Vec::with_capacity(copies.len());

    // Deduplicate copies by folded relative path while keeping deterministic order.
    let mut seen_paths = BTreeSet::new();
    let mut unique_copies: Vec<ExportedCopySpec> = Vec::with_capacity(copies.len());
    for copy in copies {
        let normalized = copy.relative_path.replace('\\', "/");
        if seen_paths.insert(folded(&normalized)) {
            let mut normalized_copy = copy.clone();
            normalized_copy.relative_path = normalized;
            unique_copies.push(normalized_copy);
        }
    }
    unique_copies.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));

    let waveform_times = library.waveform_times()?;
    let map_times = library.music_map_times()?;

    for copy in unique_copies {
        let usb_file_path = format!("/{}", copy.relative_path);
        let AnlzPaths {
            dat_relative,
            ext_relative,
            pdb_analyze_path,
        } = anlz_paths_for(&usb_file_path);

        let track = library.track(copy.track_id)?;
        let fields = resolved_fields(library, &track)?;
        let bpm_hundredths = fields.bpm.map_or(0u32, |b| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let v = (b * 100.0).round().clamp(0.0, f64::from(u32::MAX)) as u32;
            v
        });
        let wf_time = waveform_times.get(&copy.track_id).copied();
        let map_time = map_times.get(&copy.track_id).copied();
        let beat_cache_mtime = cached_beat_this_mtime(track.audio_hash.as_deref());

        let anlz_input = input_hash(&(
            1u32,
            &usb_file_path,
            &copy.source_hash,
            copy.duration_ms,
            bpm_hundredths,
            wf_time,
            map_time,
            beat_cache_mtime,
        ))?;

        let dat_owner = input_hash(&("anlz_dat", folded(&copy.relative_path)))?;
        let ext_owner = input_hash(&("anlz_ext", folded(&copy.relative_path)))?;
        selected_owners.insert(dat_owner.clone());
        selected_owners.insert(ext_owner.clone());

        let (dat_rec, dat_action, dat_expected, dat_prev, dat_msg) =
            fixed_target(root, manifest, &dat_relative, dat_owner, anlz_input.clone())?;
        let (ext_rec, ext_action, ext_expected, ext_prev, ext_msg) =
            fixed_target(root, manifest, &ext_relative, ext_owner, anlz_input)?;

        if dat_action == UsbAction::Conflict {
            conflicts.push(dat_msg);
        }
        if ext_action == UsbAction::Conflict {
            conflicts.push(ext_msg);
        }

        let est_pair = estimate_anlz_bytes(copy.duration_ms, usb_file_path.len());
        let est_dat = (est_pair / 8).max(4096);
        let est_ext = est_pair.saturating_sub(est_dat).max(8192);
        if matches!(dat_action, UsbAction::Add | UsbAction::Update) {
            anlz_writes += 1;
            estimated_anlz_bytes += est_dat;
        }
        if matches!(ext_action, UsbAction::Add | UsbAction::Update) {
            anlz_writes += 1;
            estimated_anlz_bytes += est_ext;
        }

        pdb_fingerprint_items.push((
            usb_file_path.clone(),
            pdb_analyze_path.clone(),
            copy.source_hash.clone(),
            copy.output_format.as_str().to_owned(),
            copy.output_sample_rate,
            copy.output_bit_depth,
            copy.output_bitrate_kbps,
            copy.duration_ms,
            fields.fingerprint_hash()?,
        ));

        track_plans.push(TrackAnlzPlan {
            copy,
            usb_file_path,
            pdb_analyze_path,
            dat: AnlzFilePlan {
                record: dat_rec,
                expected: dat_expected,
                action: dat_action,
                previous_bytes: dat_prev,
                estimated_bytes: est_dat,
            },
            ext: AnlzFilePlan {
                record: ext_rec,
                expected: ext_expected,
                action: ext_action,
                previous_bytes: ext_prev,
                estimated_bytes: est_ext,
            },
        });
    }

    let playlist_fingerprint = playlist_tree_fingerprint(library, profile, selection)?;
    let pdb_input = input_hash(&(1u32, &pdb_fingerprint_items, &playlist_fingerprint))?;
    let pdb_owner = input_hash(&("device_library_pdb",))?;
    selected_owners.insert(pdb_owner.clone());

    let (pdb_record, mut pdb_action, pdb_expected, pdb_previous_bytes, mut pdb_message) =
        fixed_target(
            root,
            manifest,
            EXPORT_PDB_RELATIVE_PATH,
            pdb_owner,
            pdb_input,
        )?;

    if !conflicts.is_empty() && pdb_action != UsbAction::Conflict {
        pdb_action = UsbAction::Conflict;
        pdb_message = conflicts.remove(0);
    }

    let estimated_pdb_bytes =
        u64::try_from((25 + track_plans.len() / 8 + track_plans.len().div_ceil(100)) * PAGE_SIZE)
            .unwrap_or(256 * 1024);

    if pdb_action != UsbAction::Conflict && pdb_message.is_empty() {
        let track_count = track_plans.len();
        pdb_message = match pdb_action {
            UsbAction::Unchanged if anlz_writes == 0 => {
                format!("Up to date ({track_count} tracks indexed).")
            }
            UsbAction::Unchanged => {
                pdb_action = UsbAction::Update;
                format!(
                    "Updates {anlz_writes} track analysis files under PIONEER/USBANLZ/ ({track_count} tracks)."
                )
            }
            _ => format!(
                "Rekordbox Device Library for {track_count} tracks ({anlz_writes} analysis files to write)."
            ),
        };
    }

    let entry = UsbEntry {
        track_id: None,
        source: "Rekordbox Device Library".into(),
        path: Some(EXPORT_PDB_RELATIVE_PATH.into()),
        action: pdb_action,
        message: pdb_message,
    };

    Ok(DeviceLibraryPlan {
        entry,
        pdb_record,
        pdb_expected,
        pdb_previous_bytes,
        estimated_pdb_bytes,
        tracks: track_plans,
        estimated_anlz_bytes,
        anlz_writes,
        vibe_id: selection.vibe_id,
        recursive: profile.recursive,
        layout: profile.layout,
        profile_name: profile.name.clone(),
        direct_track_ids: selection.track_ids.clone(),
    })
}

#[cfg(not(feature = "dj-sync"))]
pub(super) fn plan_device_library(
    _library: &Library,
    _root: &Path,
    _manifest: &Manifest,
    _profile: &UsbProfile,
    _selection: &UsbSelection,
    _copies: &[ExportedCopySpec],
    _selected_owners: &mut std::collections::HashSet<String>,
) -> Result<DeviceLibraryPlan, CoreError> {
    Err(refusal(
        "CDJ device library export is not available on this platform.",
    ))
}

/// Writes pending ANLZ `.DAT`/`.EXT` files and `PIONEER/rekordbox/export.pdb`
/// atomically with backup/rollback protection on the existing `export.pdb`.
#[cfg(feature = "dj-sync")]
pub(super) fn write_device_library(
    library: &Library,
    root: &Path,
    manifest: &mut Manifest,
    plan: &DeviceLibraryPlan,
    roots: &ProtectedRoots,
    cancel: &AtomicBool,
) -> DeviceLibraryOutcome {
    let mut outcome = DeviceLibraryOutcome::default();
    if plan.entry.action == UsbAction::Conflict {
        outcome.error = Some(plan.entry.message.clone());
        return outcome;
    }
    if plan.entry.action == UsbAction::Unchanged && plan.anlz_writes == 0 {
        return outcome;
    }

    let today = today_iso_date();
    let mut pdb_tracks = Vec::with_capacity(plan.tracks.len());
    let mut track_has_hotcues = Vec::with_capacity(plan.tracks.len());

    for item in &plan.tracks {
        if cancel.load(Ordering::Relaxed) {
            return outcome;
        }
        let track = match library.track(item.copy.track_id) {
            Ok(t) => t,
            Err(err) => {
                outcome.error = Some(err.to_string());
                return outcome;
            }
        };
        let fields = match resolved_fields(library, &track) {
            Ok(f) => f,
            Err(err) => {
                outcome.error = Some(err.to_string());
                return outcome;
            }
        };
        let cues = read_serato_cues(Path::new(&track.path));
        let has_hotcues = cues.iter().any(|c| c.hot_cue_slot.is_some());
        track_has_hotcues.push(has_hotcues);

        let need_dat = matches!(item.dat.action, UsbAction::Add | UsbAction::Update);
        let need_ext = matches!(item.ext.action, UsbAction::Add | UsbAction::Update);
        if need_dat || need_ext {
            let beats = resolve_beatgrid(library, &track, fields.bpm, item.copy.duration_ms);
            let waveform_buckets = load_waveform_buckets(library, &track);
            let anlz_input = AnlzTrackInput {
                file_path: item.usb_file_path.clone(),
                duration_ms: item.copy.duration_ms,
                beats,
                waveform_buckets,
                cues,
            };
            let files = match build_anlz(&anlz_input) {
                Ok(f) => f,
                Err(err) => {
                    outcome.error = Some(format!(
                        "ANLZ build failed for {}: {err}",
                        item.usb_file_path
                    ));
                    return outcome;
                }
            };
            if let Err(err) = validate_anlz(&files.dat).and_then(|_| validate_anlz(&files.ext)) {
                outcome.error = Some(format!(
                    "ANLZ validation failed for {}: {err}",
                    item.usb_file_path
                ));
                return outcome;
            }
            if need_dat {
                if let Err(err) = install(
                    root,
                    manifest,
                    roots,
                    item.dat.record.clone(),
                    item.dat.expected.as_deref(),
                    |path| fs::write(path, &files.dat).map_err(|e| FsError::io(path, e).into()),
                ) {
                    outcome.error = Some(err.to_string());
                    return outcome;
                }
                outcome.anlz_written += 1;
            }
            if need_ext {
                if let Err(err) = install(
                    root,
                    manifest,
                    roots,
                    item.ext.record.clone(),
                    item.ext.expected.as_deref(),
                    |path| fs::write(path, &files.ext).map_err(|e| FsError::io(path, e).into()),
                ) {
                    outcome.error = Some(err.to_string());
                    return outcome;
                }
                outcome.anlz_written += 1;
            }
        }

        let dest_audio = root.join(&item.copy.relative_path);
        let file_size = fs::metadata(&dest_audio).map_or(track.file_size, |m| m.len());
        let ext_str = Path::new(&item.copy.relative_path)
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("");
        let file_type = match PdbFileType::from_audio_format(item.copy.output_format) {
            PdbFileType::Unknown => PdbFileType::from_extension(ext_str),
            known => known,
        };
        let duration_secs = u32::try_from((item.copy.duration_ms + 500) / 1000).unwrap_or(u32::MAX);
        let title = sanitize_text(
            &fields.title.unwrap_or_else(|| {
                Path::new(&item.copy.relative_path)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Track")
                    .to_owned()
            }),
            MAX_PDB_TITLE_CHARS,
        );
        let opt_field = |value: Option<String>, limit: usize| -> Option<String> {
            value
                .map(|v| sanitize_text(v.trim(), limit))
                .filter(|v| !v.is_empty())
        };

        pdb_tracks.push(PdbTrack {
            title,
            artist: opt_field(fields.artist, MAX_PDB_FIELD_CHARS),
            remixer: opt_field(fields.remixer, MAX_PDB_FIELD_CHARS),
            album: opt_field(fields.album, MAX_PDB_FIELD_CHARS),
            genre: opt_field(fields.genre, MAX_PDB_FIELD_CHARS),
            label: opt_field(fields.label, MAX_PDB_FIELD_CHARS),
            key: opt_field(fields.key, 32),
            comment: opt_field(fields.comment, MAX_PDB_COMMENT_CHARS),
            mix_name: None,
            isrc: opt_field(fields.isrc, 64),
            bpm: fields.bpm,
            duration_secs,
            bitrate_kbps: item.copy.output_bitrate_kbps,
            sample_rate: item.copy.output_sample_rate,
            sample_depth: item.copy.output_bit_depth,
            file_size,
            file_type,
            year: fields.year,
            track_number: fields.track_number,
            disc_number: fields.disc_number,
            rating: 0,
            color_id: 0,
            artwork_path: None,
            file_path: item.usb_file_path.clone(),
            analyze_path: item.pdb_analyze_path.clone(),
            analyze_date: today.clone(),
            date_added: date_from_unix_secs(track.added_at / 1000),
            release_date: opt_field(fields.release_date, 32),
            autoload_hotcues: has_hotcues,
        });
    }

    if cancel.load(Ordering::Relaxed) {
        return outcome;
    }

    let playlists = match build_playlists(library, plan) {
        Ok(p) => p,
        Err(err) => {
            outcome.error = Some(err.to_string());
            return outcome;
        }
    };

    let device_lib = DeviceLibrary {
        tracks: pdb_tracks,
        playlists,
    };
    let pdb_bytes = match write_pdb(&device_lib) {
        Ok(bytes) => bytes,
        Err(err) => {
            outcome.error = Some(format!("export.pdb encoding failed: {err}"));
            return outcome;
        }
    };
    if let Err(err) = validate_pdb(&pdb_bytes) {
        outcome.error = Some(format!("export.pdb self-verification failed: {err}"));
        return outcome;
    }

    if let Err(err) = install_pdb_with_backup(
        root,
        manifest,
        roots,
        &plan.pdb_record,
        plan.pdb_expected.as_deref(),
        &pdb_bytes,
    ) {
        outcome.error = Some(err.to_string());
        return outcome;
    }

    outcome.pdb_written = true;
    outcome
}

#[cfg(not(feature = "dj-sync"))]
pub(super) fn write_device_library(
    _library: &Library,
    _root: &Path,
    _manifest: &mut Manifest,
    _plan: &DeviceLibraryPlan,
    _roots: &ProtectedRoots,
    _cancel: &AtomicBool,
) -> DeviceLibraryOutcome {
    DeviceLibraryOutcome {
        anlz_written: 0,
        pdb_written: false,
        error: Some("CDJ device library export is not available on this platform.".into()),
    }
}

/// Installs `PIONEER/rekordbox/export.pdb` atomically, taking a sibling backup
/// of any existing Overtone-managed `export.pdb` first and rolling back only if
/// our write left the destination missing or partially committed (never
/// clobbering a concurrent external modification).
#[cfg(feature = "dj-sync")]
pub(super) fn install_pdb_with_backup(
    root: &Path,
    manifest: &mut Manifest,
    roots: &ProtectedRoots,
    record: &Record,
    expected: Option<&str>,
    bytes: &[u8],
) -> Result<(), CoreError> {
    use std::io::Write as _;

    manifest.check_root(root)?;
    let dest = root.join(&record.path);
    let parent = dest.parent().expect("export.pdb has parent");
    ensure_directory(root, parent, Some(roots))?;
    roots.check(&dest)?;

    // Verify expected digest (and regular-file status, rejecting symlinks)
    // BEFORE reading or staging any backup.
    if observe(root, &record.path)?.as_deref() != expected {
        return Err(FsError::Changed { path: dest }.into());
    }

    let backup = if expected.is_some() {
        let existing_bytes = fs::read(&dest).map_err(|err| FsError::io(&dest, err))?;
        let mut bak = tempfile::Builder::new()
            .prefix(".export.pdb.bak-")
            .suffix(".tmp")
            .tempfile_in(parent)
            .map_err(|err| FsError::io(parent, err))?;
        bak.write_all(&existing_bytes)
            .and_then(|()| bak.as_file().sync_all())
            .map_err(|err| FsError::io(bak.path(), err))?;
        Some(bak)
    } else {
        None
    };

    let new_digest = blake3::hash(bytes).to_hex().to_string();
    let result = install(root, manifest, roots, record.clone(), expected, |temp| {
        fs::write(temp, bytes).map_err(|err| FsError::io(temp, err).into())
    });

    if result.is_err()
        && let Some(bak) = backup
    {
        // Only restore if the destination vanished or holds our own newly
        // written bytes; never overwrite a concurrent external edit.
        let should_restore = match observe(root, &record.path) {
            Ok(None) => true,
            Ok(Some(current)) => current == new_digest,
            Err(_) => false,
        };
        if should_restore {
            let _ = bak.persist(&dest);
        }
    }

    result
}

#[cfg(feature = "dj-sync")]
struct ResolvedFields {
    title: Option<String>,
    artist: Option<String>,
    remixer: Option<String>,
    album: Option<String>,
    genre: Option<String>,
    label: Option<String>,
    key: Option<String>,
    comment: Option<String>,
    isrc: Option<String>,
    release_date: Option<String>,
    bpm: Option<f64>,
    year: u16,
    track_number: u32,
    disc_number: u16,
}

#[cfg(feature = "dj-sync")]
impl ResolvedFields {
    fn fingerprint_hash(&self) -> Result<String, CoreError> {
        #[allow(clippy::cast_possible_truncation)]
        let bpm_hundredths = self.bpm.map(|b| (b * 100.0).round() as i64);
        input_hash(&(
            &self.title,
            &self.artist,
            &self.remixer,
            &self.album,
            &self.genre,
            &self.label,
            &self.key,
            &self.comment,
            &self.isrc,
            &self.release_date,
            bpm_hundredths,
            self.year,
            self.track_number,
            self.disc_number,
        ))
    }
}

#[cfg(feature = "dj-sync")]
fn parse_leading_u32(text: &str) -> Option<u32> {
    let digits: String = text
        .trim()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

#[cfg(feature = "dj-sync")]
fn resolved_fields(library: &Library, track: &Track) -> Result<ResolvedFields, CoreError> {
    let mut fields = ResolvedFields {
        title: track.tags.title.clone(),
        artist: track.tags.artist.clone(),
        remixer: track.tags.remixer.clone(),
        album: track.tags.album.clone(),
        genre: track.tags.genre.clone(),
        label: track.tags.label.clone(),
        key: track
            .key_bpm
            .key
            .as_ref()
            .map(|k| {
                k.camelot
                    .as_deref()
                    .or(k.name.as_deref())
                    .unwrap_or(&k.raw)
                    .to_owned()
            })
            .or_else(|| track.tags.key.clone()),
        comment: track.tags.comment.clone(),
        isrc: track.tags.isrc.clone(),
        release_date: track.tags.release_date.clone(),
        bpm: track.key_bpm.bpm.or(track.tags.bpm),
        year: track
            .tags
            .year
            .and_then(|y| u16::try_from(y).ok())
            .unwrap_or(0),
        track_number: track
            .tags
            .track_number
            .as_deref()
            .and_then(parse_leading_u32)
            .unwrap_or(0),
        disc_number: track
            .tags
            .disc_number
            .as_deref()
            .and_then(parse_leading_u32)
            .and_then(|d| u16::try_from(d).ok())
            .unwrap_or(0),
    };

    for value in library.field_values(track.id)? {
        match value.field {
            MetadataField::Title => fields.title = value.value,
            MetadataField::Artist => fields.artist = value.value,
            MetadataField::Remixer => fields.remixer = value.value,
            MetadataField::Album => fields.album = value.value,
            MetadataField::Genre => fields.genre = value.value,
            MetadataField::Label => fields.label = value.value,
            MetadataField::Key => {
                if value.value.is_some() {
                    fields.key = value.value;
                }
            }
            MetadataField::Comment => fields.comment = value.value,
            MetadataField::Isrc => fields.isrc = value.value,
            MetadataField::ReleaseDate => fields.release_date = value.value,
            MetadataField::Bpm => {
                if let Some(parsed) = value.value.as_deref().and_then(|s| s.parse::<f64>().ok()) {
                    fields.bpm = Some(parsed);
                }
            }
            MetadataField::Year => {
                fields.year = value
                    .value
                    .as_deref()
                    .and_then(parse_leading_u32)
                    .and_then(|y| u16::try_from(y).ok())
                    .unwrap_or(0);
            }
            MetadataField::TrackNumber => {
                fields.track_number = value
                    .value
                    .as_deref()
                    .and_then(parse_leading_u32)
                    .unwrap_or(0);
            }
            MetadataField::DiscNumber => {
                fields.disc_number = value
                    .value
                    .as_deref()
                    .and_then(parse_leading_u32)
                    .and_then(|d| u16::try_from(d).ok())
                    .unwrap_or(0);
            }
            _ => {}
        }
    }
    Ok(fields)
}

#[cfg(feature = "dj-sync")]
fn resolve_beatgrid(
    library: &Library,
    track: &Track,
    resolved_bpm: Option<f64>,
    duration_ms: u64,
) -> Vec<BeatGridEntry> {
    // 1. Prefer cached/fused Overtone beatgrid when available on disk.
    let map = crate::music_map::load_any(library, track.id, track.audio_hash.as_deref())
        .ok()
        .flatten();
    let cached_bt = load_cached_beat_this(track.audio_hash.as_deref());

    match (cached_bt, map) {
        (Some(bt), Some(m)) => {
            let fusion = crate::beat_fusion::fuse(&bt, &m);
            let grid = beatgrid_from_beats(
                &fusion.structure.beats,
                &fusion.structure.downbeats,
                resolved_bpm.or(Some(f64::from(fusion.structure.bpm))),
            );
            if !grid.is_empty() {
                return grid;
            }
        }
        (Some(bt), None) => {
            let grid = beatgrid_from_beats(
                &bt.beats,
                &bt.downbeats,
                resolved_bpm.or(Some(f64::from(bt.bpm))),
            );
            if !grid.is_empty() {
                return grid;
            }
        }
        (None, Some(m)) => {
            let grid = beatgrid_from_beats(
                &m.beats,
                &m.bars,
                resolved_bpm.or_else(|| m.bpm.map(f64::from)),
            );
            if !grid.is_empty() {
                return grid;
            }
        }
        (None, None) => {}
    }

    // 2. Fall back to Serato BeatGrid embedded in the source file.
    if let Ok(serato) = overtone_sync_serato::read_serato_tags(Path::new(&track.path))
        && let Some(bg) = serato.beatgrid
        && let Some(bpm) = bg.first_bpm().map(f64::from)
    {
        let start_s = bg
            .markers
            .first()
            .map(|m| m.position_s)
            .or_else(|| bg.terminal.as_ref().map(|t| t.position_s))
            .unwrap_or(0.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let first_ms = (f64::from(start_s.max(0.0)) * 1000.0).round() as u64;
        let grid = constant_bpm_beatgrid(bpm, duration_ms, first_ms);
        if !grid.is_empty() {
            return grid;
        }
    }

    // 3. Clean constant-BPM grid from track BPM metadata.
    if let Some(bpm) = resolved_bpm {
        return constant_bpm_beatgrid(bpm, duration_ms, 0);
    }

    Vec::new()
}

/// Reads an already-cached Beat This! JSON without triggering model downloads
/// or ML inference during USB export.
#[cfg(feature = "dj-sync")]
fn load_cached_beat_this(audio_hash: Option<&str>) -> Option<overtone_model::BeatStructure> {
    let hash = audio_hash?;
    let dirs = crate::beat_cache::BeatDirs::app_default()?;
    let cache_path = dirs.cache.join(format!("{hash}.json"));
    let raw = fs::read_to_string(cache_path).ok()?;
    let cached: overtone_model::BeatStructure = serde_json::from_str(&raw).ok()?;
    overtone_audio::analysis::beats::is_model_result(&cached).then_some(cached)
}

/// Modification timestamp (nanoseconds since epoch) of an already-cached Beat
/// This! file so updating beat analysis marks ANLZ files for update.
#[cfg(feature = "dj-sync")]
fn cached_beat_this_mtime(audio_hash: Option<&str>) -> Option<u128> {
    let hash = audio_hash?;
    let dirs = crate::beat_cache::BeatDirs::app_default()?;
    let cache_path = dirs.cache.join(format!("{hash}.json"));
    fs::metadata(cache_path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_nanos())
}

#[cfg(feature = "dj-sync")]
fn load_waveform_buckets(library: &Library, track: &Track) -> Vec<[f32; 2]> {
    if let Ok(Some(stored)) = library.waveform(track.id)
        && let Some(wf) = Waveform::decode(&stored.data)
        && !wf.buckets.is_empty()
    {
        return wf.buckets;
    }
    let options = AnalysisOptions {
        skip_loudness: true,
        ..AnalysisOptions::default()
    };
    if let Ok(analysis) = analyze(Path::new(&track.path), &options)
        && !analysis.waveform.buckets.is_empty()
    {
        return analysis.waveform.buckets;
    }
    Vec::new()
}

#[cfg(feature = "dj-sync")]
fn read_serato_cues(source: &Path) -> Vec<CueEntry> {
    let Ok(tags) = overtone_sync_serato::read_serato_tags(source) else {
        return Vec::new();
    };
    let mut cues = Vec::new();
    if let Some(m2) = tags.markers2 {
        for cue in m2.cues {
            if cue.index < 8 {
                cues.push(CueEntry {
                    hot_cue_slot: Some(cue.index + 1),
                    position_ms: cue.position_ms,
                    kind: CueKind::Single,
                    color_rgb: Some([cue.color.0, cue.color.1, cue.color.2]),
                    comment: cue.name,
                });
            }
        }
        for lp in m2.loops {
            if lp.end_ms > lp.start_ms {
                cues.push(CueEntry {
                    hot_cue_slot: None,
                    position_ms: lp.start_ms,
                    kind: CueKind::Loop { end_ms: lp.end_ms },
                    color_rgb: Some([lp.color.0, lp.color.1, lp.color.2]),
                    comment: lp.name,
                });
            }
        }
        if !cues.is_empty() {
            return cues;
        }
    }
    if let Some(legacy) = tags.legacy_markers {
        for cue in legacy.cues {
            if cue.index < 8 {
                cues.push(CueEntry {
                    hot_cue_slot: Some(cue.index + 1),
                    position_ms: cue.position_ms,
                    kind: CueKind::Single,
                    color_rgb: Some([cue.color.0, cue.color.1, cue.color.2]),
                    comment: String::new(),
                });
            }
        }
        for lp in legacy.loops {
            if lp.end_ms > lp.start_ms {
                cues.push(CueEntry {
                    hot_cue_slot: None,
                    position_ms: lp.start_ms,
                    kind: CueKind::Loop { end_ms: lp.end_ms },
                    color_rgb: Some([lp.color.0, lp.color.1, lp.color.2]),
                    comment: String::new(),
                });
            }
        }
    }
    cues
}

#[cfg(feature = "dj-sync")]
fn today_iso_date() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0));
    date_from_unix_secs(secs)
}

#[cfg(feature = "dj-sync")]
fn playlist_tree_fingerprint(
    library: &Library,
    profile: &UsbProfile,
    selection: &UsbSelection,
) -> Result<Vec<(String, Vec<i64>)>, CoreError> {
    let mut out = Vec::new();
    if let Some(vibe_id) = selection.vibe_id {
        let root = library.vibe(vibe_id)?;
        let mut members: Vec<Vibe> = library
            .vibes()?
            .into_iter()
            .filter(|v| v.id == root.id || (profile.recursive && root.path.is_ancestor_of(&v.path)))
            .collect();
        members.sort_by_key(|a| a.path.slug());
        for member in members {
            let mut ids: Vec<i64> = library
                .tracks_in_vibe(member.id)?
                .into_iter()
                .map(|id| id.0)
                .collect();
            ids.sort_unstable();
            out.push((member.path.to_string(), ids));
        }
    }
    if !selection.track_ids.is_empty() {
        let mut ids: Vec<i64> = selection.track_ids.iter().map(|id| id.0).collect();
        ids.sort_unstable();
        out.push((format!("__direct__:{}", profile.name), ids));
    }
    Ok(out)
}

#[cfg(feature = "dj-sync")]
fn build_playlists(
    library: &Library,
    plan: &DeviceLibraryPlan,
) -> Result<Vec<PdbPlaylistNode>, CoreError> {
    // Map (track_id, folder) -> track_index and track_id -> first track_index.
    let mut by_track_and_folder: BTreeMap<(TrackId, String), usize> = BTreeMap::new();
    let mut by_track: BTreeMap<TrackId, usize> = BTreeMap::new();
    for (idx, item) in plan.tracks.iter().enumerate() {
        by_track_and_folder.insert((item.copy.track_id, folded(&item.copy.folder)), idx);
        by_track.entry(item.copy.track_id).or_insert(idx);
    }

    let mut nodes = Vec::new();
    if let Some(vibe_id) = plan.vibe_id {
        let root = library.vibe(vibe_id)?;
        let all_vibes: Vec<Vibe> = library
            .vibes()?
            .into_iter()
            .filter(|v| v.id == root.id || (plan.recursive && root.path.is_ancestor_of(&v.path)))
            .collect();
        if let Some(node) = build_vibe_node(
            library,
            &root,
            &all_vibes,
            root.path.depth(),
            plan.layout,
            &by_track_and_folder,
            &by_track,
        )? {
            nodes.push(node);
        }
    }

    if !plan.direct_track_ids.is_empty() {
        let mut indices: Vec<usize> = plan
            .direct_track_ids
            .iter()
            .filter_map(|id| by_track.get(id).copied())
            .collect();
        indices.sort_unstable();
        indices.dedup();
        if !indices.is_empty() {
            nodes.push(PdbPlaylistNode::Playlist {
                name: plan.profile_name.clone(),
                track_indices: indices,
            });
        }
    }

    Ok(nodes)
}

#[cfg(feature = "dj-sync")]
fn build_vibe_node(
    library: &Library,
    vibe: &Vibe,
    all_vibes: &[Vibe],
    root_depth: usize,
    layout: UsbLayout,
    by_track_and_folder: &BTreeMap<(TrackId, String), usize>,
    by_track: &BTreeMap<TrackId, usize>,
) -> Result<Option<PdbPlaylistNode>, CoreError> {
    let mut direct_children: Vec<&Vibe> = all_vibes
        .iter()
        .filter(|candidate| {
            candidate.path.depth() == vibe.path.depth() + 1
                && vibe.path.is_ancestor_of(&candidate.path)
        })
        .collect();
    direct_children.sort_by_key(|a| a.path.name().to_lowercase());

    let folder_key = if layout == UsbLayout::VibeFolders {
        let folder = super::plan::track_folder(&vibe.path, root_depth);
        Some(folded(&folder))
    } else {
        None
    };

    let mut own_indices: Vec<usize> = library
        .tracks_in_vibe(vibe.id)?
        .into_iter()
        .filter_map(|track_id| {
            folder_key
                .as_ref()
                .and_then(|f| by_track_and_folder.get(&(track_id, f.clone())).copied())
                .or_else(|| by_track.get(&track_id).copied())
        })
        .collect();
    own_indices.sort_unstable();
    own_indices.dedup();

    let mut child_nodes = Vec::new();
    for child in direct_children {
        if let Some(node) = build_vibe_node(
            library,
            child,
            all_vibes,
            root_depth,
            layout,
            by_track_and_folder,
            by_track,
        )? {
            child_nodes.push(node);
        }
    }

    if child_nodes.is_empty() {
        return Ok(Some(PdbPlaylistNode::Playlist {
            name: vibe.path.name().to_owned(),
            track_indices: own_indices,
        }));
    }

    let mut folder_children = Vec::with_capacity(child_nodes.len() + 1);
    if !own_indices.is_empty() {
        folder_children.push(PdbPlaylistNode::Playlist {
            name: vibe.path.name().to_owned(),
            track_indices: own_indices,
        });
    }
    folder_children.extend(child_nodes);
    Ok(Some(PdbPlaylistNode::Folder {
        name: vibe.path.name().to_owned(),
        children: folder_children,
    }))
}
