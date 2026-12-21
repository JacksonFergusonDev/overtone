//! System media integration for native playback: the Now Playing info that
//! Control Center and the menu bar show, remote commands from media keys,
//! Control Center, and AirPods, and keeping the display awake while the
//! Visualizer plays. Modeled on IINA's `NowPlayingInfoManager`,
//! `MediaPlayerIntegration`, and `SleepPreventer`; see
//! `engineering/decisions/system-media-integration.md`.
//!
//! Remote commands go to the webview over a [`Channel`], so the player store
//! handles them exactly like its own buttons and next/previous follow the
//! app's queue. Now Playing is published from the player commands on load,
//! play, pause, and seek, never on a timer: macOS extrapolates the elapsed
//! time from the playback rate.
//!
//! Overtone registers with Now Playing only once a track is loaded, and
//! gives it up when the track ends or fails, as IINA does (its issue #4331).
//! A player that stays registered keeps the play key from Music and Spotify.
//!
//! On macOS, Now Playing calls run on the main thread through the dispatcher
//! [`MediaSession::attach`] receives. On Linux, they go to MPRIS and
//! `org.freedesktop.ScreenSaver` over D-Bus on a dedicated background thread
//! ([`background_dispatcher`]) so a slow or stalled session bus can never
//! freeze the UI. Before `attach` (in tests) the session publishes nothing.

#[cfg(target_os = "android")]
pub mod android;
#[cfg(any(target_os = "macos", target_os = "linux"))]
mod system;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use overtone_core::model::{PlaybackState, TrackId};
use tauri::ipc::Channel;

use crate::ipc::MediaCommand;

/// Runs a closure on the platform's media thread (the main thread on macOS,
/// or a dedicated background thread on Linux).
pub type Dispatcher = Box<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

/// Spawns a single background thread that runs media closures in order.
///
/// On Android, plugin calls run here so they can wait for the main thread.
/// On Linux, blocking D-Bus calls in `playwire` (MPRIS) and
/// `keepawake` (`org.freedesktop.ScreenSaver`) never stall the GTK main
/// thread, while keeping every `zbus` call on one thread.
#[cfg(any(target_os = "linux", target_os = "android", test))]
pub fn background_dispatcher() -> Dispatcher {
    use std::sync::mpsc;

    let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
    if let Err(err) = std::thread::Builder::new()
        .name("overtone-media".into())
        .spawn(move || {
            while let Ok(task) = rx.recv() {
                task();
            }
        })
    {
        log::warn!("failed to spawn media worker thread: {err}");
    }
    let tx = Mutex::new(tx);
    Box::new(move |task| {
        // Fails only if the worker thread couldn't start or already exited.
        let _ = lock(&tx).send(task);
    })
}

/// Where remote commands go: the webview's subscription, if it has one.
type Listener = Arc<Mutex<Option<Channel<MediaCommand>>>>;

/// What Now Playing shows about the loaded track.
#[derive(Debug, Clone, PartialEq)]
pub struct NowPlayingTrack {
    pub id: TrackId,
    pub title: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    /// The embedded cover, written out by [`cache_artwork`].
    pub artwork: Option<PathBuf>,
}

/// The transport part of Now Playing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NowPlayingTransport {
    pub elapsed_sec: f64,
    pub duration_sec: f64,
    pub playing: bool,
}

impl NowPlayingTransport {
    pub fn from_state(state: &PlaybackState) -> Self {
        Self {
            elapsed_sec: finite_seconds(state.position_sec),
            duration_sec: finite_seconds(state.duration_sec),
            playing: state.playing && !state.ended,
        }
    }
}

fn finite_seconds(value: f64) -> f64 {
    if value.is_finite() {
        value.max(0.0)
    } else {
        0.0
    }
}

/// What was last published, so play, pause, and seek republish the track
/// with a new transport, and polling can tell when playback stopped on its
/// own.
#[derive(Debug, Clone, Default)]
struct Published {
    track: Option<NowPlayingTrack>,
    playing: Option<bool>,
}

/// What the session does with Now Playing for a playback state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Publish,
    /// The track ended or failed: give up Now Playing and the media keys.
    Release,
}

impl Action {
    fn for_state(state: &PlaybackState) -> Self {
        if state.ended || (!state.playing && state.error.is_some()) {
            Self::Release
        } else {
            Self::Publish
        }
    }
}

/// The app's connection to the system's media controls.
#[derive(Default)]
pub struct MediaSession {
    dispatcher: OnceLock<Dispatcher>,
    listener: Listener,
    published: Mutex<Published>,
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    platform: Arc<Mutex<system::Platform>>,
    #[cfg(target_os = "android")]
    android: OnceLock<android::Platform>,
}

impl MediaSession {
    /// Connects the session to its platform dispatcher and sets where remote
    /// commands go. Registering for them waits for the first track. Call
    /// once, from setup.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "linux")),
        allow(
            clippy::needless_return,
            reason = "only macOS and Linux register for commands after this"
        )
    )]
    pub fn attach(&self, dispatcher: Dispatcher) {
        if self.dispatcher.set(dispatcher).is_err() {
            return;
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let listener = Arc::clone(&self.listener);
            let platform = Arc::clone(&self.platform);
            self.dispatch_task(move || {
                lock(&platform).start(move |command| dispatch(&listener, command));
            });
        }
    }

    #[cfg(target_os = "android")]
    pub fn attach_android(&self, platform: android::Platform) {
        if self.android.set(platform.clone()).is_ok() {
            self.attach(background_dispatcher());
            let listener = Arc::clone(&self.listener);
            self.dispatch_task(move || {
                platform.start(move |command| {
                    dispatch(&listener, command);
                })
            });
        }
    }

    /// Sends remote commands to `channel` from now on, replacing any earlier
    /// subscriber (a webview reload subscribes again).
    pub fn subscribe(&self, channel: Channel<MediaCommand>) {
        *lock(&self.listener) = Some(channel);
    }

    /// Publishes a newly loaded track with its transport.
    pub fn set_track(&self, track: NowPlayingTrack, state: &PlaybackState) {
        lock(&self.published).track = Some(track);
        self.set_transport(state);
    }

    /// Publishes the transport after play, pause, or seek, or releases Now
    /// Playing if the track has ended or failed.
    pub fn set_transport(&self, state: &PlaybackState) {
        let transport = NowPlayingTransport::from_state(state);
        let track = {
            let mut published = lock(&self.published);
            published.playing = Some(transport.playing);
            published.track.clone()
        };
        let Some(track) = track else {
            return;
        };
        let action = Action::for_state(state);
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let platform = Arc::clone(&self.platform);
            self.dispatch_task(move || {
                let mut platform = lock(&platform);
                match action {
                    Action::Publish => platform.publish(&track, transport),
                    Action::Release => platform.release(),
                }
            });
        }
        #[cfg(target_os = "android")]
        if let Some(platform) = self.android.get().cloned() {
            self.dispatch_task(move || match action {
                Action::Publish => platform.publish(&track, transport),
                Action::Release => platform.release(),
            });
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux", target_os = "android")))]
        self.dispatch_task(move || drop((track, transport, action)));
    }

    /// Publishes polled state only if it stopped or started playing on its
    /// own, such as at the end of a track.
    pub fn sync_transport(&self, state: &PlaybackState) {
        let playing = NowPlayingTransport::from_state(state).playing;
        let published = lock(&self.published).playing;
        if published.is_some_and(|was| was != playing) {
            self.set_transport(state);
        }
    }

    /// Keeps the display from sleeping while `awake`, as a video player does.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "linux")),
        allow(
            clippy::unused_self,
            reason = "only macOS and Linux hold a sleep assertion"
        )
    )]
    pub fn keep_display_awake(&self, awake: bool) {
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let platform = Arc::clone(&self.platform);
            self.dispatch_task(move || lock(&platform).keep_display_awake(awake));
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        let _ = awake;
    }

    fn dispatch_task(&self, f: impl FnOnce() + Send + 'static) {
        if let Some(dispatcher) = self.dispatcher.get() {
            dispatcher(Box::new(f));
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sends `command` to the webview. Returns whether anyone was listening.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", target_os = "android")),
    allow(dead_code)
)]
fn dispatch(listener: &Listener, command: MediaCommand) -> bool {
    lock(listener)
        .as_ref()
        .is_some_and(|channel| channel.send(command).is_ok())
}

/// The side of the square cover handed to Now Playing. Control Center and
/// the lock screen draw it at most about this large on a Retina display.
const ARTWORK_SIDE: u32 = 600;

/// Writes `track`'s cover art into `dir` for Now Playing to load, removing
/// the previous track's. Returns the file, or `None` if there is no cover or
/// it can't be written.
///
/// The cover is written as a 600 px square JPEG, as IINA's
/// `NowPlayingInfoManager` does with a thumbnail: a 3000 px cover would
/// otherwise be decoded in full by AppKit and held for as long as it plays,
/// and macOS draws a small one with grey bars. A cover that can't be decoded
/// is written as it is.
pub fn cache_artwork(dir: &Path, track: TrackId, bytes: &[u8]) -> Option<PathBuf> {
    let thumbnail = artwork_thumbnail(bytes);
    let (bytes, extension) = match &thumbnail {
        Some(jpeg) => (jpeg.as_slice(), "jpg"),
        None => (bytes, image_extension(bytes)?),
    };
    fs::create_dir_all(dir).ok()?;
    let name = format!("{}.{extension}", track.0);
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            if entry.file_name() != name.as_str() {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    let path = dir.join(&name);
    let tmp = dir.join(format!("{name}.part"));
    fs::write(&tmp, bytes).ok()?;
    fs::rename(&tmp, &path).ok()?;
    Some(path)
}

/// `bytes` decoded, cropped to a centered square, scaled to
/// [`ARTWORK_SIDE`], and encoded as JPEG.
fn artwork_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let cover = image::load_from_memory(bytes).ok()?;
    let side = cover.width().min(cover.height());
    if side == 0 {
        return None;
    }
    let square = cover.crop_imm(
        (cover.width() - side) / 2,
        (cover.height() - side) / 2,
        side,
        side,
    );
    let scaled = square
        .resize_exact(
            ARTWORK_SIDE,
            ARTWORK_SIDE,
            image::imageops::FilterType::CatmullRom,
        )
        .to_rgb8();
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
        .encode_image(&scaled)
        .ok()?;
    Some(jpeg)
}

/// The extension for an image format AppKit decodes, from its magic bytes.
fn image_extension(bytes: &[u8]) -> Option<&'static str> {
    match bytes {
        [0xFF, 0xD8, 0xFF, ..] => Some("jpg"),
        [0x89, b'P', b'N', b'G', ..] => Some("png"),
        [b'G', b'I', b'F', b'8', ..] => Some("gif"),
        [b'B', b'M', ..] => Some("bmp"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("webp"),
        _ => None,
    }
}

/// A `file://` URL for `path`, percent-encoding everything but unreserved
/// characters and separators, so paths with spaces survive `NSURL`.
#[cfg_attr(
    not(any(target_os = "macos", target_os = "linux", target_os = "android")),
    allow(dead_code)
)]
fn file_url(path: &Path) -> String {
    let mut url = String::from("file://");
    for &byte in path.as_os_str().as_encoded_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            url.push(char::from(byte));
        } else {
            url.push_str(&format!("%{byte:02X}"));
        }
    }
    url
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn state(playing: bool, ended: bool, position_sec: f64) -> PlaybackState {
        PlaybackState {
            playing,
            position_sec,
            duration_sec: 300.0,
            volume: 1.0,
            ended,
            error: None,
        }
    }

    /// A session whose main-thread dispatcher counts calls instead of running
    /// them, so nothing reaches the real Now Playing center.
    fn counting_session() -> (MediaSession, Arc<AtomicUsize>) {
        let session = MediaSession::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        session.attach(Box::new(move |f| {
            counter.fetch_add(1, Ordering::SeqCst);
            drop(f);
        }));
        calls.store(0, Ordering::SeqCst);
        (session, calls)
    }

    #[test]
    fn transport_stops_when_paused_or_ended() {
        assert!(NowPlayingTransport::from_state(&state(true, false, 1.0)).playing);
        assert!(!NowPlayingTransport::from_state(&state(false, false, 1.0)).playing);
        assert!(!NowPlayingTransport::from_state(&state(true, true, 300.0)).playing);
        let clamped = NowPlayingTransport::from_state(&state(false, false, f64::NAN));
        assert!(clamped.elapsed_sec.abs() < f64::EPSILON);
        let clamped = NowPlayingTransport::from_state(&state(false, false, -2.0));
        assert!(clamped.elapsed_sec.abs() < f64::EPSILON);
    }

    #[test]
    fn polled_state_republishes_only_when_playback_changes_on_its_own() {
        let (session, calls) = counting_session();
        let published = || calls.load(Ordering::SeqCst);

        // Nothing loaded: neither polling nor transport changes publish.
        session.sync_transport(&state(true, false, 1.0));
        session.set_transport(&state(true, false, 1.0));
        assert_eq!(published(), 0);

        let track = NowPlayingTrack {
            id: TrackId(1),
            title: "Track".into(),
            artist: None,
            album: None,
            artwork: None,
        };
        session.set_track(track, &state(true, false, 0.0));
        assert_eq!(published(), 1);

        // Still playing: polls at 150 ms don't republish.
        session.sync_transport(&state(true, false, 1.2));
        session.sync_transport(&state(true, false, 1.4));
        assert_eq!(published(), 1);

        // The track ended: publish once with rate 0, then stay quiet.
        session.sync_transport(&state(true, true, 300.0));
        assert_eq!(published(), 2);
        session.sync_transport(&state(false, true, 300.0));
        assert_eq!(published(), 2);

        // Pause, play, and seek always publish.
        session.set_transport(&state(true, false, 10.0));
        session.set_transport(&state(true, false, 20.0));
        assert_eq!(published(), 4);
    }

    #[test]
    fn now_playing_is_released_when_a_track_ends_or_fails() {
        assert_eq!(Action::for_state(&state(true, false, 1.0)), Action::Publish);
        // Paused keeps Now Playing, so the play key resumes Overtone.
        assert_eq!(
            Action::for_state(&state(false, false, 1.0)),
            Action::Publish
        );
        assert_eq!(
            Action::for_state(&state(false, true, 300.0)),
            Action::Release
        );
        let mut failed = state(false, false, 1.0);
        failed.error = Some("The audio output device was disconnected".into());
        assert_eq!(Action::for_state(&failed), Action::Release);
    }

    #[test]
    fn commands_without_a_subscriber_are_not_handled() {
        let session = MediaSession::default();
        assert!(!dispatch(&session.listener, MediaCommand::Play));
    }

    fn encoded(width: u32, height: u32, format: image::ImageFormat) -> Vec<u8> {
        let cover = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([
                u8::try_from(x % 256).unwrap_or(0),
                u8::try_from(y % 256).unwrap_or(0),
                128,
            ])
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        cover.write_to(&mut bytes, format).expect("encode");
        bytes.into_inner()
    }

    #[test]
    fn artwork_cache_keeps_only_the_current_cover() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        let covers = dir.path().join("now-playing");
        let png = encoded(40, 40, image::ImageFormat::Png);
        let unreadable_jpeg = [0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3];

        let first = cache_artwork(&covers, TrackId(1), &png).expect("png");
        assert_eq!(first.file_name().unwrap(), "1.jpg");

        // A cover that doesn't decode is passed through as it is.
        let second = cache_artwork(&covers, TrackId(2), &unreadable_jpeg).expect("jpeg");
        assert_eq!(second.file_name().unwrap(), "2.jpg");
        assert_eq!(fs::read(&second).unwrap(), unreadable_jpeg);
        assert!(!first.exists());
        assert_eq!(fs::read_dir(&covers).unwrap().count(), 1);

        assert_eq!(cache_artwork(&covers, TrackId(3), b"not an image"), None);
    }

    #[test]
    fn covers_become_a_600_px_square() {
        let dir = tempfile::TempDir::new().expect("tempdir");
        for (width, height, format) in [
            // Large covers are scaled down, small ones up, and a wide one
            // is cropped to its middle.
            (3_000, 3_000, image::ImageFormat::Jpeg),
            (200, 200, image::ImageFormat::Png),
            (1_200, 800, image::ImageFormat::Png),
        ] {
            let path = cache_artwork(dir.path(), TrackId(1), &encoded(width, height, format))
                .expect("cached");
            let cached = image::open(&path).expect("decodes");
            assert_eq!(
                (cached.width(), cached.height()),
                (600, 600),
                "{width}x{height}"
            );
            assert_eq!(image_extension(&fs::read(&path).unwrap()), Some("jpg"));
        }
    }

    #[test]
    fn file_urls_escape_spaces_and_unicode() {
        assert_eq!(
            file_url(Path::new("/Users/dj/Library/Caches/Over tone/1é.jpg")),
            "file:///Users/dj/Library/Caches/Over%20tone/1%C3%A9.jpg"
        );
    }

    #[test]
    fn background_dispatcher_runs_tasks_in_order_off_calling_thread() {
        use std::sync::mpsc;
        use std::time::Duration;

        let caller = std::thread::current().id();
        let dispatch = background_dispatcher();
        let (tx, rx) = mpsc::channel();
        for step in 0..3 {
            let tx = tx.clone();
            dispatch(Box::new(move || {
                let _ = tx.send((step, std::thread::current().id()));
            }));
        }
        let mut results = Vec::new();
        for _ in 0..3 {
            results.push(
                rx.recv_timeout(Duration::from_secs(5))
                    .expect("worker ran task"),
            );
        }
        assert_eq!(
            results.iter().map(|(step, _)| *step).collect::<Vec<_>>(),
            vec![0, 1, 2]
        );
        let worker = results[0].1;
        assert_ne!(worker, caller, "tasks must not run on the calling thread");
        assert!(
            results.iter().all(|(_, id)| *id == worker),
            "every task should share one worker thread"
        );
    }
}
