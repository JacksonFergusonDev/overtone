//! Names the song playing at a moment of a recording.
//!
//! Nothing is sent until the DJ picks a service. Every request then goes
//! through the service's limits, which are stored in the library so they
//! hold across restarts and between the app and the CLI. Files are only
//! read.

use std::path::Path;
use std::time::Duration;

use overtone_audio::analysis::clip::mono_clip;
use overtone_ffmpeg::Ffmpeg;
pub use overtone_identify::IdentifyError;
use overtone_identify::{CLIP_RATE, Clip, Pace, SongIdentifier, Wait};
use overtone_library::Library;
use overtone_model::now_millis;
pub use overtone_model::{IdentifiedSong, IdentifyProvider};

use crate::CoreError;

const SETTING_PROVIDER: &str = "identify.provider";

/// Where to listen, in clip lengths from the playhead: what just played,
/// then a little earlier, then what comes next. A spot can hold a blend of
/// two songs, and another one often works.
const SPOTS: [f64; 3] = [-1.0, -2.5, 0.5];

/// Anything shorter has too few peaks to recognize.
const MIN_CLIP_SEC: f64 = 3.0;

/// The service the DJ picked, or `None` while identification is off (the
/// default).
pub fn chosen_provider(library: &Library) -> Result<Option<IdentifyProvider>, CoreError> {
    Ok(library
        .setting::<Option<IdentifyProvider>>(SETTING_PROVIDER)?
        .flatten())
}

/// Picks a service, or turns identification off.
pub fn choose_provider(
    library: &Library,
    provider: Option<IdentifyProvider>,
) -> Result<(), CoreError> {
    Ok(library.set_setting(SETTING_PROVIDER, &provider)?)
}

/// Time as the workflow sees it, so tests don't wait.
struct Clock<'a> {
    now: &'a dyn Fn() -> i64,
    sleep: &'a dyn Fn(Duration),
}

/// Names the song playing at `position_sec` of `path`, with up to three
/// requests. `None` when the service doesn't know it.
pub fn identify_song(
    library: &Library,
    path: &Path,
    position_sec: f64,
) -> Result<Option<IdentifiedSong>, CoreError> {
    let provider = chosen_provider(library)?.ok_or(IdentifyError::Off)?;
    let service = overtone_identify::provider(provider);
    let ffmpeg = Ffmpeg::locate().ok();
    let listen = |start: f64, seconds: f64| -> Result<Clip, CoreError> {
        let samples = mono_clip(path, start, seconds, CLIP_RATE, ffmpeg.as_ref())?;
        Ok(Clip::from_f32(&samples))
    };
    let clock = Clock {
        now: &now_millis,
        sleep: &std::thread::sleep,
    };
    identify_with(library, service.as_ref(), &listen, position_sec, &clock)
}

fn identify_with(
    library: &Library,
    service: &dyn SongIdentifier,
    listen: &dyn Fn(f64, f64) -> Result<Clip, CoreError>,
    position_sec: f64,
    clock: &Clock<'_>,
) -> Result<Option<IdentifiedSong>, CoreError> {
    let provider = service.provider();
    let limits = service.limits();
    let seconds = service.clip_seconds();
    let pace_key = format!("identify.pace.{provider}");
    let position = if position_sec.is_finite() {
        position_sec.max(0.0)
    } else {
        0.0
    };

    let mut tried: Vec<f64> = Vec::new();
    for spot in SPOTS {
        let start = (position + spot * seconds).max(0.0);
        // Near the start of a recording, spots fall on top of each other.
        if tried
            .iter()
            .any(|other| (other - start).abs() < seconds / 2.0)
        {
            continue;
        }
        let clip = listen(start, seconds)?;
        if (clip.samples.len() as f64) < MIN_CLIP_SEC * f64::from(CLIP_RATE) || clip.is_silent() {
            continue;
        }

        // The claim is stored before the request, so another window or the
        // CLI can't use the same slot.
        let mut claim = Ok(Duration::ZERO);
        library.update_setting(&pace_key, |pace: &mut Pace| {
            claim = pace.claim(&limits, (clock.now)());
        })?;
        match claim {
            Ok(wait) if !wait.is_zero() => (clock.sleep)(wait),
            Ok(_) => {}
            // The first spots already gave an answer: no match.
            Err(Wait::Limit(_)) if !tried.is_empty() => break,
            Err(wait) => return Err(IdentifyError::Wait { provider, wait }.into()),
        }
        tried.push(start);

        let result = service.identify(&clip);
        if let Err(IdentifyError::Status {
            status,
            retry_after,
            ..
        }) = result
        {
            let pace = library.update_setting(&pace_key, |pace: &mut Pace| {
                pace.refused(status, retry_after, (clock.now)());
            })?;
            let wait = Wait::ServiceBusy(pace.pause_left((clock.now)()));
            return Err(IdentifyError::Wait { provider, wait }.into());
        }
        let found = result?;
        library.update_setting(&pace_key, Pace::answered)?;
        if let Some(song) = found {
            return Ok(Some(IdentifiedSong {
                provider,
                title: song.title,
                artist: song.artist,
                isrc: song.isrc,
                url: song.url,
                speed_percent: song.speed_percent,
                heard_at_sec: start,
            }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use overtone_identify::{Limits, SongMatch};

    use super::*;

    type Answer = Result<Option<SongMatch>, IdentifyError>;

    struct Fake {
        answers: RefCell<Vec<Answer>>,
        requests: Cell<usize>,
        per_hour: usize,
    }

    impl Fake {
        fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
            let mut answers: Vec<_> = answers.into_iter().collect();
            answers.reverse();
            Self {
                answers: RefCell::new(answers),
                requests: Cell::new(0),
                per_hour: 10,
            }
        }
    }

    impl SongIdentifier for Fake {
        fn provider(&self) -> IdentifyProvider {
            IdentifyProvider::Shazam
        }

        fn limits(&self) -> Limits {
            Limits {
                gap: Duration::from_secs(3),
                per_hour: self.per_hour,
                per_day: 100,
            }
        }

        fn clip_seconds(&self) -> f64 {
            12.0
        }

        fn identify(&self, _clip: &Clip) -> Answer {
            self.requests.set(self.requests.get() + 1);
            self.answers.borrow_mut().pop().unwrap_or(Ok(None))
        }
    }

    /// A fake clock and recording.
    struct Scene {
        library: Library,
        now: Cell<i64>,
        slept: RefCell<Vec<u64>>,
        heard: RefCell<Vec<f64>>,
        loudness: i16,
    }

    impl Scene {
        fn new() -> Self {
            Self {
                library: Library::open_in_memory().expect("library"),
                now: Cell::new(1_800_000_000_000),
                slept: RefCell::default(),
                heard: RefCell::default(),
                loudness: 9_000,
            }
        }

        fn identify(
            &self,
            service: &Fake,
            position: f64,
        ) -> Result<Option<IdentifiedSong>, CoreError> {
            let listen = |start: f64, _seconds: f64| {
                self.heard.borrow_mut().push(start);
                Ok(Clip {
                    samples: vec![self.loudness; 12 * 16_000],
                })
            };
            let sleep = |wait: Duration| {
                let ms = u64::try_from(wait.as_millis()).expect("short");
                self.slept.borrow_mut().push(ms);
                self.now
                    .set(self.now.get() + i64::try_from(ms).expect("short"));
            };
            let clock = Clock {
                now: &|| self.now.get(),
                sleep: &sleep,
            };
            identify_with(&self.library, service, &listen, position, &clock)
        }
    }

    #[allow(clippy::unnecessary_wraps, reason = "the other answers are errors")]
    fn song() -> Answer {
        Ok(Some(SongMatch {
            title: "Roots".into(),
            artist: "Myselor".into(),
            isrc: None,
            url: None,
            speed_percent: Some(3.0),
        }))
    }

    fn refusal(status: u16) -> Answer {
        Err(IdentifyError::Status {
            provider: IdentifyProvider::Shazam,
            status,
            retry_after: None,
        })
    }

    #[test]
    fn is_off_until_a_service_is_chosen() {
        let library = Library::open_in_memory().expect("library");
        assert_eq!(chosen_provider(&library).expect("read"), None);
        let err = identify_song(&library, Path::new("/nowhere.wav"), 1.0).expect_err("off");
        assert!(matches!(err, CoreError::Identify(IdentifyError::Off)));

        choose_provider(&library, Some(IdentifyProvider::Shazam)).expect("on");
        assert_eq!(
            chosen_provider(&library).expect("read"),
            Some(IdentifyProvider::Shazam)
        );
        choose_provider(&library, None).expect("off");
        assert_eq!(chosen_provider(&library).expect("read"), None);
    }

    #[test]
    fn stops_at_the_first_match() {
        let scene = Scene::new();
        let service = Fake::new([Ok(None), song()]);
        let found = scene.identify(&service, 100.0).expect("ok").expect("song");
        assert_eq!((found.title.as_str(), found.heard_at_sec), ("Roots", 70.0));
        assert_eq!(*scene.heard.borrow(), [88.0, 70.0]);
        assert_eq!(*scene.slept.borrow(), [3_000]);
    }

    #[test]
    fn an_unknown_song_takes_three_spaced_requests() {
        let scene = Scene::new();
        let service = Fake::new([]);
        assert_eq!(scene.identify(&service, 100.0).expect("ok"), None);
        assert_eq!(*scene.heard.borrow(), [88.0, 70.0, 106.0]);
        assert_eq!(*scene.slept.borrow(), [3_000, 3_000]);
    }

    #[test]
    fn overlapping_spots_near_the_start_are_asked_once() {
        let scene = Scene::new();
        let service = Fake::new([]);
        assert_eq!(scene.identify(&service, 4.0).expect("ok"), None);
        assert_eq!(*scene.heard.borrow(), [0.0, 10.0]);
    }

    #[test]
    fn silence_sends_nothing() {
        let mut scene = Scene::new();
        scene.loudness = 0;
        let service = Fake::new([song()]);
        assert_eq!(scene.identify(&service, 100.0).expect("ok"), None);
        assert_eq!(service.requests.get(), 0);
    }

    #[test]
    fn a_refusal_stops_this_lookup_and_the_next() {
        let scene = Scene::new();
        let service = Fake::new([refusal(429), song(), song()]);
        for _ in 0..2 {
            let err = scene.identify(&service, 100.0).expect_err("paused");
            assert!(
                matches!(
                    err,
                    CoreError::Identify(IdentifyError::Wait {
                        wait: Wait::ServiceBusy(left),
                        ..
                    }) if left == Duration::from_mins(5)
                ),
                "{err:?}"
            );
            assert_eq!(err.code(), overtone_model::ErrorCode::RateLimited);
        }
        assert_eq!(service.requests.get(), 1);

        scene.now.set(scene.now.get() + 5 * 60_000);
        assert!(scene.identify(&service, 100.0).expect("ok").is_some());
    }

    #[test]
    fn the_hourly_limit_covers_every_lookup() {
        let scene = Scene::new();
        let mut service = Fake::new([]);
        service.per_hour = 4;
        assert_eq!(scene.identify(&service, 100.0).expect("ok"), None);
        // One request is left, so this lookup ends early but has an answer.
        assert_eq!(scene.identify(&service, 200.0).expect("ok"), None);
        assert_eq!(service.requests.get(), 4);
        let err = scene.identify(&service, 300.0).expect_err("limit");
        assert!(matches!(
            err,
            CoreError::Identify(IdentifyError::Wait {
                wait: Wait::Limit(_),
                ..
            })
        ));
        assert_eq!(service.requests.get(), 4);
    }

    #[test]
    fn a_lost_connection_does_not_pause_the_service() {
        let scene = Scene::new();
        let offline = Err(IdentifyError::Network {
            provider: IdentifyProvider::Shazam,
            message: "offline".into(),
        });
        let service = Fake::new([offline, song()]);
        let err = scene.identify(&service, 100.0).expect_err("offline");
        assert_eq!(err.code(), overtone_model::ErrorCode::Identify);
        assert_eq!(service.requests.get(), 1);
        assert!(scene.identify(&service, 100.0).expect("ok").is_some());
    }
}
