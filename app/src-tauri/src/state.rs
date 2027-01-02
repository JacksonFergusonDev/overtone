//! Shared application state: the main library connection plus the flags and
//! paths that long-running jobs need.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use overtone_audio::PlaybackEngine;
use overtone_core::apple::{AppleFeatures, MusicAnalyzer};
use overtone_core::beat_cache::BeatDirs;
use overtone_core::check::CheckedSessionItem;
use overtone_core::library::Library;
use overtone_core::model::{HostId, TrackId};
use overtone_core::{AppStatus, CoreError};

use crate::commands::double::DoubleCache;
use crate::error::CommandError;
use crate::media::MediaSession;
use crate::stage::Stage;

/// The open library, shared by every short command. Long jobs open their own
/// connection to `library_path` so they never hold this lock.
pub struct AppState {
    /// `Err` holds why the library couldn't be opened, so the UI can explain
    /// instead of the app failing to start.
    library: Result<Mutex<Library>, CommandError>,
    library_path: PathBuf,
    spectrogram_dir: PathBuf,
    check_files_dir: PathBuf,
    model_dir: PathBuf,
    beats_dir: PathBuf,
    now_playing_dir: PathBuf,
    updates_dir: PathBuf,
    companion_cache_dir: PathBuf,
    #[cfg(desktop)]
    companion_transcode_dir: PathBuf,
    apple_cache_file: PathBuf,
    /// The Apple feature probe's answer, once it has run this session.
    apple_features: Mutex<Option<AppleFeatures>>,
    /// The Music Understanding helper process, started on first use and
    /// kept so later tracks skip loading its models. The lock also keeps
    /// two analyses of the same track from running at once.
    music_analyzer: Mutex<Option<MusicAnalyzer>>,
    double_cache: Mutex<DoubleCache>,
    /// Monotonic generation token for Quick Double prepare/stop and single-track loads
    /// so slower superseded `double_prepare` tasks never clobber newer cache or playback state.
    double_prepare_gen: AtomicU64,
    /// Serializes on-demand cross-platform (`rten`) music map analyses so
    /// concurrent UI requests don't oversubscribe CPU threads or memory.
    local_music_analyzer: Mutex<()>,
    /// Tracks whose stored map a paired desktop's map replaced since the
    /// frontend last asked, so it reloads maps it already showed.
    changed_music_maps: Mutex<BTreeSet<TrackId>>,
    /// When each companion desktop last couldn't be reached for a track map,
    /// so opening tracks away from home doesn't wait on it each time.
    unreachable_companion_hosts: Mutex<BTreeMap<HostId, Instant>>,
    player: Arc<PlaybackEngine>,
    media: MediaSession,
    stage: Stage,
    library_job: JobSlot,
    check_session: Mutex<CheckSession>,
    check_job: JobSlot,
    mirror_job: JobSlot,
    identify_job: JobSlot,
    #[cfg(desktop)]
    history_cache: Arc<Mutex<HistoryCache>>,
    #[cfg(desktop)]
    companion_server: Mutex<Option<overtone_companion::CompanionServerHandle>>,
}

/// Cached [`History`] snapshot validated against SQLite's `PRAGMA data_version`
/// on a dedicated read-only connection so any write from another connection
/// invalidates it automatically.
#[cfg(desktop)]
#[derive(Default)]
pub struct HistoryCache {
    observer: Option<Library>,
    cached: Option<(i64, Arc<overtone_core::play_history::History>)>,
}

#[cfg(desktop)]
impl HistoryCache {
    pub fn load(
        cache: &Mutex<Self>,
        library_path: &Path,
    ) -> Result<Arc<overtone_core::play_history::History>, CoreError> {
        let version = {
            let mut guard = cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if guard.observer.is_none() {
                guard.observer = Some(Library::open_read_only(library_path)?);
            }
            let version = guard
                .observer
                .as_ref()
                .expect("initialized above")
                .data_version()?;
            if let Some((cached_version, history)) = &guard.cached
                && *cached_version == version
            {
                return Ok(Arc::clone(history));
            }
            version
        };

        let library = Library::open_read_only(library_path)?;
        let history = Arc::new(overtone_core::play_history::History::load(
            &library,
            overtone_core::play_history::TimeZone::system(),
        )?);
        let mut guard = cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard
            .observer
            .as_ref()
            .and_then(|observer| observer.data_version().ok())
            == Some(version)
        {
            guard.cached = Some((version, Arc::clone(&history)));
        }
        Ok(history)
    }
}

struct ActiveJob {
    label: &'static str,
    cancel: Arc<AtomicBool>,
}

/// Single-concurrency slot for a long-running background job, tracking the
/// human-readable name of the active job and carrying a per-run cooperative
/// cancel flag.
#[derive(Default)]
pub struct JobSlot {
    active: Arc<Mutex<Option<ActiveJob>>>,
}

impl JobSlot {
    /// Claims this slot for `label` with a fresh cancel flag.
    /// Returns a `busy` error naming the job that already holds the slot.
    pub fn try_acquire(&self, label: &'static str) -> Result<JobGuard, CommandError> {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(running) = active.as_ref() {
            return Err(CommandError::busy(format!(
                "{} is already running",
                running.label
            )));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        *active = Some(ActiveJob {
            label,
            cancel: Arc::clone(&cancel),
        });
        Ok(JobGuard {
            active: Arc::clone(&self.active),
            cancel,
        })
    }

    /// Asks the running job (if any) to stop cooperatively.
    pub fn cancel(&self) {
        let active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(running) = active.as_ref() {
            running.cancel.store(true, Ordering::Release);
        }
    }

    /// Whether a job currently holds this slot.
    #[cfg(test)]
    pub fn is_busy(&self) -> bool {
        self.active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }
}

/// Held while a background job runs; releases its [`JobSlot`] when dropped.
pub struct JobGuard {
    active: Arc<Mutex<Option<ActiveJob>>>,
    cancel: Arc<AtomicBool>,
}

impl JobGuard {
    /// Cooperative cancel flag shared with the job's [`JobSlot`].
    pub fn cancel_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }
}

impl Drop for JobGuard {
    fn drop(&mut self) {
        let mut active = self
            .active
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *active = None;
    }
}

/// Active standalone quality-check session (kept in memory for inspection and
/// playback without touching the library database). Dropping or clearing it
/// deletes extracted archive files automatically.
#[derive(Default)]
pub struct CheckSession {
    pub generation: u64,
    pub extract_dir: Option<crate::commands::check::ExtractDir>,
    /// Copies that Android's file picker staged for this session.
    pub picked_dirs: Vec<PathBuf>,
    pub items: HashMap<u32, CheckedSessionItem>,
}

impl CheckSession {
    pub fn clear(&mut self) {
        self.generation += 1;
        self.items.clear();
        self.extract_dir = None;
        for dir in self.picked_dirs.drain(..) {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

impl AppState {
    /// Opens the library at `explicit` (or the default path). Spectrogram
    /// PNGs are cached in `spectrogram_dir`.
    pub fn open(explicit: Option<&Path>, spectrogram_dir: PathBuf) -> Self {
        let library_path = overtone_core::library_path(explicit).unwrap_or_default();
        let library = overtone_core::open_library(explicit)
            .map(|(library, _)| Mutex::new(library))
            .map_err(|err| CommandError::from(&err));
        let cache_root = spectrogram_dir
            .parent()
            .unwrap_or(&spectrogram_dir)
            .to_path_buf();
        // Beside the library rather than in the cache folder, which Android
        // may empty at any time: pinned Vibes must stay playable offline.
        let companion_cache_dir = library_path
            .parent()
            .unwrap_or(&cache_root)
            .join("companion-cache");
        Self {
            library,
            library_path,
            spectrogram_dir,
            check_files_dir: cache_root.join("check-files"),
            model_dir: cache_root.join("models"),
            beats_dir: cache_root.join("beats"),
            now_playing_dir: cache_root.join("now-playing"),
            updates_dir: cache_root.join("updates"),
            companion_cache_dir,
            #[cfg(desktop)]
            companion_transcode_dir: cache_root.join("companion-transcode"),
            apple_cache_file: cache_root.join("apple-capabilities.json"),
            apple_features: Mutex::default(),
            music_analyzer: Mutex::default(),
            double_cache: Mutex::default(),
            double_prepare_gen: AtomicU64::new(0),
            local_music_analyzer: Mutex::default(),
            changed_music_maps: Mutex::default(),
            unreachable_companion_hosts: Mutex::default(),
            player: Arc::new(PlaybackEngine::new()),
            media: MediaSession::default(),
            stage: Stage::default(),
            library_job: JobSlot::default(),
            check_session: Mutex::default(),
            check_job: JobSlot::default(),
            mirror_job: JobSlot::default(),
            identify_job: JobSlot::default(),
            #[cfg(desktop)]
            history_cache: Arc::default(),
            #[cfg(desktop)]
            companion_server: Mutex::default(),
        }
    }

    /// Claims the right to run a server mirror pass. `None` if one is running.
    /// The pass ends, and another may start, when the guard is dropped.
    pub fn begin_mirror(&self) -> Option<JobGuard> {
        self.mirror_job.try_acquire("a mirror pass").ok()
    }

    /// Claims the right to identify a song, so lookups never overlap.
    pub fn begin_identify(&self) -> Result<JobGuard, CommandError> {
        self.identify_job.try_acquire("another song lookup")
    }

    /// Asks the running mirror pass to stop after the file it is on.
    pub fn cancel_mirror(&self) {
        self.mirror_job.cancel();
    }

    pub fn library_path(&self) -> &Path {
        &self.library_path
    }

    pub fn spectrogram_dir(&self) -> &Path {
        &self.spectrogram_dir
    }

    pub fn updates_dir(&self) -> &Path {
        &self.updates_dir
    }

    pub fn companion_cache_dir(&self) -> &Path {
        &self.companion_cache_dir
    }

    #[cfg(desktop)]
    pub fn companion_transcode_dir(&self) -> &Path {
        &self.companion_transcode_dir
    }

    #[cfg(desktop)]
    pub fn history_cache(&self) -> &Arc<Mutex<HistoryCache>> {
        &self.history_cache
    }

    #[cfg(desktop)]
    pub fn companion_server(&self) -> &Mutex<Option<overtone_companion::CompanionServerHandle>> {
        &self.companion_server
    }

    /// Whether `host_id` was marked unreachable within `pause` ago.
    pub fn is_companion_host_paused(&self, host_id: &HostId, pause: Duration) -> bool {
        self.unreachable_companion_hosts
            .lock()
            .ok()
            .and_then(|hosts| hosts.get(host_id).copied())
            .is_some_and(|since| since.elapsed() < pause)
    }

    /// Records that `host_id` couldn't be reached just now.
    pub fn mark_companion_host_unreachable(&self, host_id: HostId) {
        if let Ok(mut hosts) = self.unreachable_companion_hosts.lock() {
            hosts.insert(host_id, Instant::now());
        }
    }

    /// Clears any unreachable pause for `host_id` (for example after updating
    /// its address or unpairing).
    pub fn clear_companion_host_unreachable(&self, host_id: &HostId) {
        if let Ok(mut hosts) = self.unreachable_companion_hosts.lock() {
            hosts.remove(host_id);
        }
    }

    /// Where Android keeps picked copies and extracted archives for **Check**.
    /// `MainActivity.kt` uses the same folder and empties it at launch.
    pub fn check_files_dir(&self) -> &Path {
        &self.check_files_dir
    }

    /// Beat This! models and cached results.
    pub fn beat_dirs(&self) -> BeatDirs {
        BeatDirs {
            models: self.model_dir.clone(),
            cache: self.beats_dir.clone(),
            search_dirs: BeatDirs::bundled_model_dirs(),
        }
    }

    /// Where the playing track's cover art is written for Now Playing.
    pub fn now_playing_dir(&self) -> &Path {
        &self.now_playing_dir
    }

    /// Where the Apple feature probe's answer is cached between launches.
    pub fn apple_cache_file(&self) -> &Path {
        &self.apple_cache_file
    }

    pub fn apple_features(&self) -> Option<AppleFeatures> {
        self.apple_features.lock().ok()?.clone()
    }

    pub fn set_apple_features(&self, features: AppleFeatures) {
        if let Ok(mut slot) = self.apple_features.lock() {
            *slot = Some(features);
        }
    }

    pub fn music_analyzer(&self) -> &Mutex<Option<MusicAnalyzer>> {
        &self.music_analyzer
    }

    pub fn double_cache(&self) -> &Mutex<DoubleCache> {
        &self.double_cache
    }

    pub fn next_double_prepare_gen(&self) -> u64 {
        self.double_prepare_gen.fetch_add(1, Ordering::AcqRel) + 1
    }

    pub fn double_prepare_gen(&self) -> u64 {
        self.double_prepare_gen.load(Ordering::Acquire)
    }

    pub fn local_music_analyzer(&self) -> &Mutex<()> {
        &self.local_music_analyzer
    }

    /// Notes that `tracks`' stored maps changed behind the frontend's back.
    pub fn note_changed_music_maps(&self, tracks: impl IntoIterator<Item = TrackId>) {
        if let Ok(mut changed) = self.changed_music_maps.lock() {
            changed.extend(tracks);
        }
    }

    /// The tracks whose maps changed since the last call, emptying the list.
    pub fn take_changed_music_maps(&self) -> Vec<TrackId> {
        self.changed_music_maps.lock().map_or_else(
            |_| Vec::new(),
            |mut changed| std::mem::take(&mut *changed).into_iter().collect(),
        )
    }

    /// Forgets that `track`'s map changed, once the frontend has its new map.
    pub fn forget_changed_music_map(&self, track: TrackId) {
        if let Ok(mut changed) = self.changed_music_maps.lock() {
            changed.remove(&track);
        }
    }

    pub fn player(&self) -> &Arc<PlaybackEngine> {
        &self.player
    }

    /// Now Playing, remote commands, and display sleep.
    pub fn media(&self) -> &MediaSession {
        &self.media
    }

    /// The natively drawn visualizers.
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    /// Runs `f` with the library locked.
    pub fn with_library<T>(
        &self,
        f: impl FnOnce(&mut Library) -> Result<T, CoreError>,
    ) -> Result<T, CommandError> {
        let mutex = self.library.as_ref().map_err(Clone::clone)?;
        let mut library = mutex
            .lock()
            .map_err(|_| CommandError::internal("library lock poisoned"))?;
        f(&mut library).map_err(CommandError::from)
    }

    /// Opens a separate connection to the library, for jobs that read or
    /// write files for seconds or minutes. Using it instead of
    /// [`Self::with_library`] keeps the shared lock free, so short commands
    /// (selecting a track, tagging a vibe) answer while the job runs. The
    /// library's own writes are short transactions, and WAL lets readers
    /// and one writer proceed together.
    pub fn open_library(&self) -> Result<Library, CommandError> {
        self.library.as_ref().map_err(Clone::clone)?;
        Library::open(&self.library_path).map_err(CommandError::from)
    }

    /// Runs `f` on its own library connection; see [`Self::open_library`].
    pub fn with_own_library<T>(
        &self,
        f: impl FnOnce(&mut Library) -> Result<T, CoreError>,
    ) -> Result<T, CommandError> {
        let mut library = self.open_library()?;
        f(&mut library).map_err(CommandError::from)
    }

    pub fn status(&self) -> Result<AppStatus, CommandError> {
        self.with_library(|library| overtone_core::status(library, &self.library_path))
    }

    /// Claims the single library background job slot, clearing any earlier
    /// cancel request. Fails with code `busy` naming the job already running.
    pub fn start_job(&self, label: &'static str) -> Result<JobGuard, CommandError> {
        self.library_job.try_acquire(label)
    }

    /// Asks the running library job (if any) to stop after the tracks in flight.
    pub fn cancel_audit(&self) {
        self.library_job.cancel();
    }

    pub fn check_session(&self) -> &Mutex<CheckSession> {
        &self.check_session
    }

    /// Claims the standalone check slot, clearing any earlier cancel request.
    /// Fails with code `busy` while another check runs.
    pub fn start_check(&self) -> Result<JobGuard, CommandError> {
        self.check_job.try_acquire("a quality check")
    }

    /// Asks the running standalone check (if any) to stop.
    pub fn cancel_check(&self) {
        self.check_job.cancel();
    }
}

#[cfg(test)]
pub mod tests {
    use overtone_core::model::ErrorCode;
    use tempfile::TempDir;

    use super::*;

    /// A state backed by a library inside `dir`.
    pub fn state_in(dir: &TempDir) -> AppState {
        AppState::open(
            Some(&dir.path().join("lib.sqlite")),
            dir.path().join("spectrograms"),
        )
    }

    #[test]
    fn status_reads_the_opened_library() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        let status = state.status().expect("status");
        assert_eq!(status.library.track_count, 0);
        assert_eq!(
            status.library_path,
            dir.path().join("lib.sqlite").display().to_string()
        );
    }

    #[test]
    fn unopenable_library_reports_an_error_instead_of_panicking() {
        let dir = TempDir::new().expect("tempdir");
        let blocker = dir.path().join("file");
        std::fs::write(&blocker, b"").expect("seed");
        let state = AppState::open(Some(&blocker.join("lib.sqlite")), dir.path().join("c"));
        let err = state.status().expect_err("should fail");
        assert_eq!(err.code, ErrorCode::Library);
    }

    #[test]
    fn job_slot_names_active_job_and_releases_on_drop() {
        let slot = JobSlot::default();
        assert!(!slot.is_busy());

        let guard = slot.try_acquire("a USB export").expect("first");
        assert!(slot.is_busy());

        let err = slot.try_acquire("an audit").err().expect("busy");
        assert_eq!(err.code, ErrorCode::Busy);
        assert_eq!(err.message, "a USB export is already running");

        slot.cancel();
        assert!(guard.cancel_flag().load(Ordering::Acquire));

        drop(guard);
        assert!(!slot.is_busy());

        let next = slot
            .try_acquire("a metadata lookup")
            .expect("slot is free again");
        assert!(
            !next.cancel_flag().load(Ordering::Acquire),
            "a new job clears the old cancel request"
        );
        let err = slot.try_acquire("an audit").err().expect("busy");
        assert_eq!(err.message, "a metadata lookup is already running");
    }

    #[test]
    fn app_state_background_job_reports_running_job_name() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        let job = state.start_job("a FLAC conversion").expect("first");
        let err = state.start_job("an audit").err().expect("busy");
        assert_eq!(err.code, ErrorCode::Busy);
        assert_eq!(err.message, "a FLAC conversion is already running");

        state.cancel_audit();
        assert!(job.cancel_flag().load(Ordering::Acquire));
        drop(job);

        let again = state.start_job("an audit").expect("slot is free again");
        assert!(
            !again.cancel_flag().load(Ordering::Acquire),
            "a new job clears the old cancel request"
        );
    }

    #[test]
    fn unreachable_companion_hosts_are_isolated_per_app_state() {
        let dir_a = TempDir::new().expect("tempdir a");
        let dir_b = TempDir::new().expect("tempdir b");
        let state_a = state_in(&dir_a);
        let state_b = state_in(&dir_b);
        let pause = Duration::from_secs(60);

        assert!(!state_a.is_companion_host_paused(&HostId::new("host-1"), pause));
        state_a.mark_companion_host_unreachable(HostId::new("host-1"));
        assert!(state_a.is_companion_host_paused(&HostId::new("host-1"), pause));
        assert!(
            !state_b.is_companion_host_paused(&HostId::new("host-1"), pause),
            "separate AppState instances must not share unreachable host state"
        );
    }

    #[cfg(desktop)]
    #[test]
    fn history_cache_reuses_snapshot_until_library_changes() {
        let dir = TempDir::new().expect("tempdir");
        let state = state_in(&dir);
        let first = HistoryCache::load(state.history_cache(), state.library_path()).expect("first");
        let second =
            HistoryCache::load(state.history_cache(), state.library_path()).expect("second");
        assert!(
            Arc::ptr_eq(&first, &second),
            "unchanged library reuses cached History"
        );

        state
            .with_library(|lib| {
                lib.create_vibe(&"Warmup".parse().expect("vibe"))?;
                Ok(())
            })
            .expect("write");
        let third = HistoryCache::load(state.history_cache(), state.library_path()).expect("third");
        assert!(
            !Arc::ptr_eq(&first, &third),
            "library write invalidates cached History"
        );
    }
}
