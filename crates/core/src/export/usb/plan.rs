use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use overtone_fs::{FsError, ProtectedRoots};
use overtone_library::Library;
use overtone_model::{Track, TrackId, Vibe, VibePath};
use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::CoreError;
use crate::players::{
    self, MAX_FILES_PER_FOLDER, MAX_FOLDER_DEPTH, PlannedTrack, PlayerAction, Volume, human_bytes,
};

use super::super::{self as export, Job};
use super::device_library::{
    DeviceLibraryPlan, ExportedCopySpec, output_spec, plan_device_library,
};
use super::manifest::{
    Manifest, Record, destination_root, digest, ensure_directory, folded, observe, refusal,
};
use super::{UsbLayout, UsbProfile, UsbSelection};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, TS, Deserialize)]
#[serde(rename_all = "snake_case")]
#[ts(export)]
pub enum UsbAction {
    Add,
    Update,
    Unchanged,
    Missing,
    Conflict,
    Skipped,
}

impl UsbAction {
    fn writes(self) -> bool {
        matches!(self, Self::Add | Self::Update)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct UsbEntry {
    pub track_id: Option<TrackId>,
    pub source: String,
    pub path: Option<String>,
    pub action: UsbAction,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, TS, Deserialize)]
#[ts(export)]
pub struct UsbPlan {
    pub folder: String,
    pub volume: Option<Volume>,
    pub entries: Vec<UsbEntry>,
    pub playlist: Option<UsbEntry>,
    pub device_library: Option<UsbEntry>,
    /// Number of ANLZ `.DAT`/`.EXT` files to write or update in this run.
    pub anlz_count: usize,
    pub problems: Vec<String>,
    pub notes: Vec<String>,
    /// Copies from earlier exports that this selection leaves on the drive.
    pub retained: usize,
    /// Peak additional space while writing files sequentially.
    pub estimated_bytes: u64,
    pub estimated_seconds: u64,
    pub token: String,
}

pub(super) struct Change {
    pub record: Record,
    pub expected: Option<String>,
    pub source_hash: String,
    pub job: Job,
}

pub(super) struct PlaylistChange {
    pub record: Record,
    pub expected: Option<String>,
    pub contents: String,
}

pub(super) struct Prepared {
    pub view: UsbPlan,
    pub changes: Vec<Change>,
    pub playlist: Option<PlaylistChange>,
    pub device_library: Option<DeviceLibraryPlan>,
    pub manifest: Manifest,
}

pub fn preview(
    library: &Library,
    profile: &UsbProfile,
    selection: &UsbSelection,
    roots: &ProtectedRoots,
) -> Result<UsbPlan, CoreError> {
    let root = destination_root(library, profile, roots)?;
    Ok(prepare(library, profile, selection, &root)?.view)
}

#[derive(Default)]
struct Folder {
    reserved: HashSet<String>,
    existing_names: HashSet<String>,
    existing: usize,
    added: usize,
}

impl Folder {
    fn read(root: &Path, parent: &str) -> Result<Self, CoreError> {
        let path = root.join(parent);
        let mut folder = Self::default();
        if ensure_directory(root, &path, None)? {
            let files = fs::read_dir(&path).map_err(|err| FsError::io(&path, err))?;
            for file in files {
                let file = file.map_err(|err| FsError::io(&path, err))?;
                let name = file.file_name().to_string_lossy().into_owned();
                folder.existing += usize::from(!name.starts_with('.'));
                folder.existing_names.insert(folded(&name));
                folder.reserved.insert(folded(&name));
            }
        }
        Ok(folder)
    }

    fn choose_name(&mut self, parent: &str, stem: &str, extension: &str) -> (String, bool) {
        for number in 1.. {
            let name = if number == 1 {
                format!("{stem}.{extension}")
            } else {
                format!("{stem} ({number}).{extension}")
            };
            if self.reserved.insert(folded(&name)) {
                let path = Path::new(parent).join(name).to_string_lossy().into_owned();
                return (path, number > 1);
            }
        }
        unreachable!()
    }
}

fn safe_component(name: &str) -> String {
    let portable = players::portable_name(name);
    let portable = portable.trim_start_matches('.');
    let end = portable.floor_char_boundary(200);
    let portable = portable[..end].trim_end_matches(['.', ' ']);
    let stem = portable
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let numbered_device = ["COM", "LPT"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            matches!(suffix, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9")
        })
    });
    match stem.as_str() {
        "" => "track".into(),
        "CON" | "PRN" | "AUX" | "NUL" => format!("_{portable}"),
        _ if numbered_device => format!("_{portable}"),
        _ => portable.to_string(),
    }
}

pub(super) fn track_folder(path: &VibePath, root_depth: usize) -> String {
    path.segments()[root_depth - 1..]
        .iter()
        .map(|segment| safe_component(segment))
        .collect::<Vec<_>>()
        .join("/")
}

type TrackFolders = BTreeMap<TrackId, BTreeSet<String>>;

fn select(
    library: &Library,
    profile: &UsbProfile,
    selection: &UsbSelection,
) -> Result<(Vec<Track>, TrackFolders, Option<Vibe>), CoreError> {
    let mut folders: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
    let vibe = selection.vibe_id.map(|id| library.vibe(id)).transpose()?;
    if let Some(vibe) = &vibe {
        let id = vibe.id;
        if profile.layout == UsbLayout::Flat {
            let ids = if profile.recursive {
                library.tracks_in_vibe_branch(id)?
            } else {
                library.tracks_in_vibe(id)?
            };
            for id in ids {
                folders.entry(id).or_default().insert(String::new());
            }
        } else {
            let mut owners = BTreeMap::new();
            for member in library.vibes()?.into_iter().filter(|member| {
                member.id == id || (profile.recursive && vibe.path.is_ancestor_of(&member.path))
            }) {
                let folder = track_folder(&member.path, vibe.path.depth());
                if let Some(other) = owners.insert(folded(&folder), member.path.to_string()) {
                    return Err(refusal(format!(
                        "Vibes {other} and {} both use the portable folder {folder}. Rename one vibe or choose one folder.",
                        member.path
                    )));
                }
                for id in library.tracks_in_vibe(member.id)? {
                    folders.entry(id).or_default().insert(folder.clone());
                }
            }
        }
    }
    for &id in &selection.track_ids {
        folders
            .entry(id)
            .or_insert_with(|| BTreeSet::from([String::new()]));
    }
    let mut tracks = folders
        .keys()
        .map(|id| library.track(*id))
        .collect::<Result<Vec<_>, _>>()?;
    tracks.sort_unstable_by(|left, right| left.path.cmp(&right.path));
    Ok((tracks, folders, vibe))
}

/// A track and a new subfolder can want the same portable name, including
/// the extension. Reserve the folders before allocating any file names.
fn planned_subfolders(folders: &TrackFolders) -> BTreeMap<String, HashSet<String>> {
    let mut subfolders = BTreeMap::<_, HashSet<_>>::new();
    for folder in folders.values().flatten() {
        let mut parent = PathBuf::new();
        for segment in Path::new(folder) {
            subfolders
                .entry(folded(&parent.to_string_lossy()))
                .or_default()
                .insert(folded(&segment.to_string_lossy()));
            parent.push(segment);
        }
    }
    subfolders
}

pub(super) fn input_hash(value: &impl Serialize) -> Result<String, CoreError> {
    let bytes = serde_json::to_vec(value).map_err(|err| refusal(err.to_string()))?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

fn source_digest(track: &Track, planned: &PlannedTrack) -> Result<String, (UsbAction, String)> {
    if track.missing_since.is_some() {
        return Err((UsbAction::Missing, "The source file is missing.".into()));
    }
    let source = Path::new(&track.path);
    match fs::metadata(source) {
        Ok(found) if !found.is_file() => {
            return Err((
                UsbAction::Skipped,
                "The source is not a regular file.".into(),
            ));
        }
        Err(err) => {
            let action = if err.kind() == std::io::ErrorKind::NotFound {
                UsbAction::Missing
            } else {
                UsbAction::Skipped
            };
            return Err((action, format!("Couldn't open the source: {err}")));
        }
        Ok(_) => {}
    }
    if planned.action == PlayerAction::Skip {
        return Err((UsbAction::Skipped, planned.reasons.join(" ")));
    }
    digest(source).map_err(|err| (UsbAction::Skipped, err.to_string()))
}

fn matches_planned_path(path: &str, parent: &str, stem: &str, extension: &str) -> bool {
    let path = Path::new(path);
    if path
        .parent()
        .is_none_or(|found| folded(&found.to_string_lossy()) != folded(parent))
        || path.extension().and_then(|found| found.to_str()) != Some(extension)
    {
        return false;
    }
    let Some(basename) = path.file_stem().and_then(|name| name.to_str()) else {
        return false;
    };
    let basename = folded(basename);
    let stem = folded(stem);
    basename == stem
        || basename
            .strip_prefix(&stem)
            .and_then(|suffix| suffix.strip_prefix(" ("))
            .and_then(|suffix| suffix.strip_suffix(')'))
            .is_some_and(|number| {
                !number.starts_with('0')
                    && number.bytes().all(|byte| byte.is_ascii_digit())
                    && number.parse::<u64>().is_ok_and(|number| number >= 2)
            })
}

struct Target {
    record: Record,
    action: UsbAction,
    expected: Option<String>,
    previous_bytes: u64,
    message: String,
}

fn target(
    library: &Library,
    root: &Path,
    manifest: &Manifest,
    folder: &mut Folder,
    name: (&str, &str, &str),
    owner: String,
    input: String,
) -> Result<Target, CoreError> {
    let (parent, stem, extension) = name;
    let Some(previous) = manifest.records.get(&owner) else {
        let (path, renamed) = folder.choose_name(parent, stem, extension);
        folder.added += 1;
        return Ok(Target {
            record: Record {
                owner,
                path,
                input,
                content: String::new(),
            },
            expected: None,
            previous_bytes: 0,
            action: UsbAction::Add,
            message: if renamed {
                "Existing names were kept. Overtone chose an unused name.".into()
            } else {
                String::new()
            },
        });
    };
    let mut target = Target {
        record: Record {
            input,
            ..previous.clone()
        },
        action: UsbAction::Conflict,
        expected: None,
        previous_bytes: 0,
        message: String::new(),
    };
    if !matches_planned_path(&previous.path, parent, stem, extension) {
        target.message =
            "The manifest path does not match this copy. The file will be kept.".into();
        return Ok(target);
    }
    match observe(root, &previous.path) {
        Ok(Some(content)) if content != previous.content => {
            target.message = "The drive copy changed outside Overtone and will be kept.".into();
        }
        Ok(Some(content)) if previous.input == target.record.input => {
            target.expected = Some(content);
            target.action = UsbAction::Unchanged;
        }
        Ok(found) => {
            let path = root.join(&previous.path);
            if found.is_none()
                && path.file_name().is_some_and(|name| {
                    folder
                        .existing_names
                        .contains(&folded(&name.to_string_lossy()))
                })
            {
                target.message =
                    "The drive copy was renamed outside Overtone and will be kept.".into();
                return Ok(target);
            }
            let library_path = path.canonicalize().unwrap_or_else(|_| path.clone());
            if library
                .track_by_path(&library_path.to_string_lossy())?
                .is_some()
                || library.track_by_path(&path.to_string_lossy())?.is_some()
            {
                target.message =
                    "The drive copy is indexed in your library and will be kept.".into();
                return Ok(target);
            }
            target.action = UsbAction::Update;
            if found.is_none() {
                folder.added += 1;
                target.message = "The drive copy is missing and will be restored.".into();
            }
            if found.is_some() {
                target.previous_bytes = fs::metadata(&path)
                    .map_err(|err| FsError::io(&path, err))?
                    .len();
            }
            target.expected = found;
        }
        Err(err) => target.message = err.to_string(),
    }
    Ok(target)
}

#[derive(Default)]
struct StagingSpace {
    growth: i128,
    peak: u64,
}

impl StagingSpace {
    fn account(&mut self, bytes: u64, previous_bytes: u64) {
        // Staged bytes and the old file coexist until publication. A smaller
        // replacement releases space for the jobs that follow.
        self.growth += i128::from(bytes);
        self.peak = self
            .peak
            .max(u64::try_from(self.growth.max(0)).unwrap_or(u64::MAX));
        self.growth -= i128::from(previous_bytes);
    }
}

struct Planner<'a> {
    root: &'a Path,
    library: &'a Library,
    manifest: &'a Manifest,
    folders: BTreeMap<String, Folder>,
    subfolders: BTreeMap<String, HashSet<String>>,
    selected: HashSet<String>,
    view: UsbPlan,
    staging_space: StagingSpace,
    changes: Vec<Change>,
    copies: Vec<ExportedCopySpec>,
}

impl Planner<'_> {
    fn target(
        &mut self,
        parent: &str,
        stem: &str,
        extension: &str,
        owner: String,
        input: String,
    ) -> Result<Target, CoreError> {
        let folder_key = folded(parent);
        if !self.folders.contains_key(&folder_key) {
            let mut folder = Folder::read(self.root, parent)?;
            if let Some(children) = self.subfolders.get(&folder_key) {
                folder.reserved.extend(children.iter().cloned());
            }
            for record in self.manifest.records.values() {
                if let Some(path) = Path::new(&record.path).parent()
                    && folded(&path.to_string_lossy()) == folder_key
                {
                    let name = Path::new(&record.path)
                        .file_name()
                        .expect("validated manifest file name");
                    folder.reserved.insert(folded(&name.to_string_lossy()));
                }
            }
            self.folders.insert(folder_key.clone(), folder);
        }
        self.selected.insert(owner.clone());
        target(
            self.library,
            self.root,
            self.manifest,
            self.folders.get_mut(&folder_key).expect("folder collected"),
            (parent, stem, extension),
            owner,
            input,
        )
    }

    fn track(
        &mut self,
        track: &Track,
        planned: &PlannedTrack,
        parents: BTreeSet<String>,
    ) -> Result<(), CoreError> {
        let id = track.id;
        let source = track.path.clone();
        let source_hash = match source_digest(track, planned) {
            Ok(hash) => hash,
            Err((action, message)) => {
                self.view.entries.push(UsbEntry {
                    track_id: Some(id),
                    source,
                    path: None,
                    action,
                    message,
                });
                return Ok(());
            }
        };
        let mode =
            export::player_mode(self.library, planned)?.expect("skipped tracks handled above");
        let (_, extension) = mode.container_and_extension();
        let stem = safe_component(
            Path::new(&source)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .unwrap_or("track"),
        );
        let mut folders_seen = HashSet::new();
        for parent in parents {
            if !folders_seen.insert(folded(&parent)) {
                continue;
            }
            let mut job = export::job_at(self.library, track, PathBuf::new(), mode.clone())?;
            let edits: Vec<_> = job
                .m4a_tags
                .iter()
                .map(|edit| (edit.field, &edit.value))
                .collect();
            let input = input_hash(&(1, &source_hash, &mode, &job.tags, edits))?;
            let owner = input_hash(&("track", &source, folded(&parent), extension))?;
            let Target {
                record,
                action,
                expected,
                previous_bytes,
                message,
            } = self.target(&parent, &stem, extension, owner, input)?;
            if action.writes() {
                let bytes = if matches!(planned.action, PlayerAction::Copy) {
                    planned
                        .estimated_bytes
                        .max(fs::metadata(&source).map_or(0, |file| file.len()))
                } else {
                    planned.estimated_bytes
                };
                if self
                    .view
                    .volume
                    .as_ref()
                    .is_some_and(|volume| volume.file_system == players::FileSystem::Fat)
                    && bytes > u64::from(u32::MAX)
                {
                    self.view.entries.push(UsbEntry {
                        track_id: Some(id),
                        source: source.clone(),
                        path: None,
                        action: UsbAction::Skipped,
                        message: "Over 4 GB, the largest file a FAT32 drive holds.".into(),
                    });
                    continue;
                }
                self.staging_space.account(bytes, previous_bytes);
                // Allow for writing and reading back at 20 MB/s each. Use a
                // rough 30x realtime budget for converting and decoding.
                self.view.estimated_seconds += bytes.div_ceil(10_000_000)
                    + match planned.action {
                        PlayerAction::Convert { .. } => {
                            job.duration_ms.unwrap_or(0).div_ceil(30_000)
                        }
                        _ => 0,
                    };
                job.dest = self.root.join(&record.path);
                self.changes.push(Change {
                    record: record.clone(),
                    expected,
                    source_hash: source_hash.clone(),
                    job,
                });
            }
            let message = [
                message,
                planned.reasons.join(" "),
                planned.warnings.join(" "),
            ]
            .into_iter()
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
            if matches!(
                action,
                UsbAction::Add | UsbAction::Update | UsbAction::Unchanged
            ) {
                self.copies.push(output_spec(
                    track,
                    planned,
                    record.path.clone(),
                    parent.clone(),
                    source_hash.clone(),
                ));
            }
            self.view.entries.push(UsbEntry {
                track_id: Some(id),
                source: source.clone(),
                path: Some(record.path),
                action,
                message,
            });
        }
        Ok(())
    }

    fn playlist(
        &mut self,
        profile: &UsbProfile,
        vibe: Option<&Vibe>,
    ) -> Result<Option<PlaylistChange>, CoreError> {
        if !profile.playlist {
            return Ok(None);
        }
        let paths: BTreeSet<_> = self
            .view
            .entries
            .iter()
            .filter(|entry| {
                matches!(
                    entry.action,
                    UsbAction::Add | UsbAction::Update | UsbAction::Unchanged
                )
            })
            .filter_map(|entry| entry.path.as_deref())
            .collect();
        let mut contents = "#EXTM3U\n".to_string();
        for path in paths {
            contents.push_str("./");
            contents.push_str(path);
            contents.push('\n');
        }
        let owner = input_hash(&(
            "playlist",
            folded(&profile.name),
            vibe.map(|vibe| vibe.path.slug()),
        ))?;
        let title = vibe.map_or(profile.name.as_str(), |vibe| vibe.path.name());
        let input = blake3::hash(contents.as_bytes()).to_hex().to_string();
        let Target {
            record,
            action,
            expected,
            previous_bytes,
            message,
        } = self.target("", &safe_component(title), "m3u8", owner, input)?;
        self.view.playlist = Some(UsbEntry {
            track_id: None,
            source: title.into(),
            path: Some(record.path.clone()),
            action,
            message,
        });
        Ok(action.writes().then(|| {
            self.staging_space
                .account(contents.len() as u64, previous_bytes);
            PlaylistChange {
                record,
                expected,
                contents,
            }
        }))
    }

    fn drive_limits(&mut self) {
        let Some(volume) = &self.view.volume else {
            return;
        };
        if self.view.estimated_bytes > volume.available_bytes {
            self.view.problems.push(format!(
                "This export needs about {}, and the drive has {} free.",
                human_bytes(self.view.estimated_bytes, f64::ceil),
                human_bytes(volume.available_bytes, f64::floor),
            ));
        }
        if !volume.external {
            return;
        }
        for (path, folder) in &self.folders {
            if folder.added > 0 && folder.existing + folder.added > MAX_FILES_PER_FOLDER {
                self.view.problems.push(format!(
                    "Players show at most {MAX_FILES_PER_FOLDER} files in one folder. This export would exceed that limit in {}.",
                    if path.is_empty() { "the destination folder" } else { path },
                ));
            }
        }
        if self
            .view
            .entries
            .iter()
            .filter_map(|entry| entry.path.as_deref())
            .any(|path| {
                volume.depth + Path::new(path).components().count().saturating_sub(1)
                    > MAX_FOLDER_DEPTH
            })
        {
            self.view.problems.push(format!(
                "Some files would be more than {MAX_FOLDER_DEPTH} folders below the top of the drive. Pick a folder nearer the top or use one folder."
            ));
        }
    }
}

fn is_device_library_path(path: &str) -> bool {
    folded(path).starts_with("pioneer/")
}

pub(super) fn prepare(
    library: &Library,
    profile: &UsbProfile,
    selection: &UsbSelection,
    root: &Path,
) -> Result<Prepared, CoreError> {
    if selection.vibe_id.is_none() && selection.track_ids.is_empty() {
        return Err(refusal("Choose a vibe or tracks to export."));
    }
    let manifest = Manifest::read(root)?;
    let (tracks, mut folders, vibe) = select(library, profile, selection)?;
    let compatibility = players::plan_managed_export(library, &tracks, root, &profile.players)?;
    let mut subfolders = planned_subfolders(&folders);
    if profile.device_library {
        subfolders
            .entry(String::new())
            .or_default()
            .insert(folded("PIONEER"));
    }
    let mut notes = compatibility.notes;
    let mut problems = compatibility.problems;
    if profile.device_library {
        notes.retain(|note| !note.starts_with("Files on the stick are browsed by folder."));
        notes.push(
            "Writes PIONEER/rekordbox/export.pdb and PIONEER/USBANLZ/ analysis files so CDJs and XDJs can browse playlists, waveforms, beatgrids, and cues."
                .into(),
        );
        if compatibility
            .volume
            .as_ref()
            .is_some_and(|volume| volume.external && volume.depth > 0)
        {
            problems.push(
                "CDJ device library export writes PIONEER/ at the top of the drive. Choose the drive's top folder instead of a subfolder."
                    .into(),
            );
        }
    }
    let mut planner = Planner {
        library,
        root,
        manifest: &manifest,
        folders: BTreeMap::new(),
        subfolders,
        selected: HashSet::new(),
        view: UsbPlan {
            folder: compatibility.folder,
            volume: compatibility.volume,
            problems,
            notes,
            entries: Vec::new(),
            playlist: None,
            device_library: None,
            anlz_count: 0,
            retained: 0,
            estimated_bytes: 0,
            estimated_seconds: 0,
            token: String::new(),
        },
        staging_space: StagingSpace::default(),
        changes: Vec::new(),
        copies: Vec::new(),
    };
    for (track, plan) in tracks.iter().zip(&compatibility.tracks) {
        let parents = folders
            .remove(&track.id)
            .expect("selected track has a folder");
        planner.track(track, plan, parents)?;
    }
    let playlist = planner.playlist(profile, vibe.as_ref())?;
    let device_library = if profile.device_library {
        let dl_plan = plan_device_library(
            library,
            root,
            &manifest,
            profile,
            selection,
            &planner.copies,
            &mut planner.selected,
        )?;
        for track in &dl_plan.tracks {
            if track.dat.action.writes() {
                planner
                    .staging_space
                    .account(track.dat.estimated_bytes, track.dat.previous_bytes);
            }
            if track.ext.action.writes() {
                planner
                    .staging_space
                    .account(track.ext.estimated_bytes, track.ext.previous_bytes);
            }
        }
        if dl_plan.estimated_anlz_bytes > 0 {
            planner.view.estimated_seconds += dl_plan.estimated_anlz_bytes.div_ceil(10_000_000);
        }
        if dl_plan.entry.action.writes() {
            if dl_plan.pdb_expected.is_some() {
                // Replacement temporarily keeps the previous export.pdb, a
                // sibling backup copy, and the newly staged temp file.
                planner.staging_space.account(
                    dl_plan
                        .pdb_previous_bytes
                        .saturating_add(dl_plan.estimated_pdb_bytes),
                    dl_plan.pdb_previous_bytes.saturating_mul(2),
                );
            } else {
                planner
                    .staging_space
                    .account(dl_plan.estimated_pdb_bytes, 0);
            }
        }
        planner.view.anlz_count = dl_plan.anlz_writes;
        planner.view.device_library = Some(dl_plan.entry.clone());
        Some(dl_plan)
    } else {
        None
    };
    planner.view.estimated_bytes = planner.staging_space.peak;
    planner.drive_limits();
    planner.view.retained = manifest
        .records
        .iter()
        .filter(|(owner, record)| {
            !planner.selected.contains(*owner) && !is_device_library_path(&record.path)
        })
        .count();
    if profile.device_library && planner.view.retained > 0 {
        planner.view.notes.push(
            "PIONEER/rekordbox/export.pdb will only list tracks from this selection on CDJs. Export a parent vibe to keep multiple vibes browsable together."
                .into(),
        );
        if let Some(entry) = planner.view.device_library.as_mut()
            && entry.action != UsbAction::Conflict
        {
            if !entry.message.is_empty() {
                entry.message.push(' ');
            }
            entry.message.push_str(
                "Only this selection will appear in CDJ playlists; export a parent vibe to include multiple vibes together.",
            );
        }
    } else if !profile.device_library
        && manifest
            .records
            .values()
            .any(|record| folded(&record.path) == "pioneer/rekordbox/export.pdb")
        && observe(root, "PIONEER/rekordbox/export.pdb")
            .ok()
            .flatten()
            .is_some()
    {
        planner.view.notes.push(
            "An Overtone-managed PIONEER/rekordbox/export.pdb is still on this drive and will stay stale until you turn Write CDJ Device Library back on or remove PIONEER/."
                .into(),
        );
    }
    let track_inputs: Vec<_> = planner
        .changes
        .iter()
        .map(|change| (&change.record, &change.expected))
        .collect();
    let playlist_input = playlist
        .as_ref()
        .map(|change| (&change.record, &change.expected));
    let device_library_input = device_library.as_ref().map(|dl| {
        let anlz_inputs: Vec<_> = dl
            .tracks
            .iter()
            .map(|t| {
                (
                    &t.dat.record,
                    &t.dat.expected,
                    &t.ext.record,
                    &t.ext.expected,
                )
            })
            .collect();
        (
            &dl.pdb_record,
            &dl.pdb_expected,
            dl.anlz_writes,
            anlz_inputs,
        )
    });
    planner.view.token = input_hash(&(
        &manifest.root_id,
        profile,
        selection,
        &planner.view.folder,
        &planner.view.entries,
        &planner.view.playlist,
        &planner.view.device_library,
        &planner.view.problems,
        track_inputs,
        playlist_input,
        device_library_input,
    ))?;
    Ok(Prepared {
        view: planner.view,
        changes: planner.changes,
        playlist,
        device_library,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_space_tracks_the_peak_with_a_staged_replacement() {
        let mut space = StagingSpace::default();
        space.account(500, 400);
        space.account(350, 200);
        assert_eq!(space.peak, 500);
        space.account(300, 0);
        assert_eq!(space.peak, 550);

        let mut space = StagingSpace::default();
        space.account(100, 400);
        space.account(250, 0);
        assert_eq!(space.peak, 100);
    }

    #[test]
    fn only_the_planned_parent_and_portable_basename_can_be_reused() {
        for valid in [
            "Vibe/Track.flac",
            "Vibe/Track (2).flac",
            "Vibe/Track (15).flac",
        ] {
            assert!(
                matches_planned_path(valid, "Vibe", "Track", "flac"),
                "{valid}"
            );
        }
        for invalid in [
            "Other/Track.flac",
            "Vibe/Track.aiff",
            "Vibe/Other.flac",
            "Vibe/Track (1).flac",
            "Vibe/Track (02).flac",
            "Vibe/Track (2) (3).flac",
        ] {
            assert!(
                !matches_planned_path(invalid, "Vibe", "Track", "flac"),
                "{invalid}"
            );
        }
    }
}
