//! Turns the audio frame and the beat grid into separate musical events, so a
//! scene can answer a kick, a clap, a downbeat, and a drop each in its own
//! way. A port of the page's former `musicEvents.ts`.

use std::collections::VecDeque;

use crate::frame::{BeatState, Frame};
use crate::levels::{ease, lufs_to_unit, smoothstep};

/// A jump this far between two frames is a seek or a new track.
const SEEK_SECONDS: f32 = 0.35;

/// One drum voice: fires once per attack and remembers how hard it was.
#[derive(Debug, Clone)]
pub struct HitLatch {
    /// True only on the frame a hit starts.
    pub hit: bool,
    /// Seconds since the last hit.
    pub age: f32,
    /// Strength of the last hit, 0 to 1.
    pub strength: f32,
    armed: bool,
    threshold: f32,
    refractory: f32,
}

impl HitLatch {
    fn new(threshold: f32, refractory: f32) -> Self {
        Self {
            hit: false,
            age: f32::INFINITY,
            strength: 0.0,
            armed: true,
            threshold,
            refractory,
        }
    }

    fn update(&mut self, dt: f32, level: f32) {
        self.age += dt;
        self.hit = false;
        // An attack spans several analysis hops; re-arm once it has passed.
        if level < self.threshold * 0.6 {
            self.armed = true;
        }
        let ready = self.armed || self.age > self.refractory * 2.0;
        if level >= self.threshold && ready && self.age >= self.refractory {
            self.hit = true;
            self.age = 0.0;
            self.strength = level;
            self.armed = false;
        } else if self.age < 0.05 {
            // Keep the strongest value while the same attack is rising.
            self.strength = self.strength.max(level);
        }
    }
}

const STEP_SECONDS: f32 = 0.25;
/// History compared with now: the 5 seconds before the last half second.
const HISTORY_STEPS: usize = 20;
const LEAD_STEPS: usize = 2;
/// Least history that can call a drop, so a track's first beat isn't one.
const MIN_HISTORY_STEPS: usize = 10;
const DROP_REFRACTORY_SECONDS: f32 = 7.0;
/// Lift that counts as a drop on its own, and next to a known boundary.
const DROP_LIFT: f32 = 1.45;
const BOUNDARY_DROP_LIFT: f32 = 0.9;
const BOUNDARY_SECONDS: f32 = 1.5;
const PICKUP_SECONDS: f32 = 1.2;

/// Finds the moment the low end and the loudness come back together.
#[derive(Debug, Clone)]
struct DropDetector {
    lift: f32,
    /// Low end and loudness for each quarter second.
    history: VecDeque<[f32; 2]>,
    sum: [f32; 2],
    step_time: f32,
    since_drop: f32,
    now: [f32; 2],
}

impl Default for DropDetector {
    fn default() -> Self {
        Self {
            lift: 0.0,
            history: VecDeque::with_capacity(HISTORY_STEPS + LEAD_STEPS + 1),
            sum: [0.0; 2],
            step_time: 0.0,
            since_drop: f32::INFINITY,
            now: [0.0; 2],
        }
    }
}

impl DropDetector {
    /// How big a drop the current lift amounts to, 0 to 1.
    fn strength(&self) -> f32 {
        (0.4 + (self.lift - BOUNDARY_DROP_LIFT) * 0.32).clamp(0.0, 1.0)
    }

    /// Returns true on the frame a drop lands. `to_boundary` is the time to
    /// the nearest known section start, negative after it.
    fn update(&mut self, dt: f32, low: f32, loudness: f32, to_boundary: f32) -> bool {
        self.since_drop += dt;
        self.now[0] = ease(self.now[0], low, 0.12, dt);
        self.now[1] = ease(self.now[1], loudness, 0.08, dt);
        self.sum[0] += low * dt;
        self.sum[1] += loudness * dt;
        self.step_time += dt;
        if self.step_time >= STEP_SECONDS {
            self.history.push_back(self.sum.map(|s| s / self.step_time));
            self.sum = [0.0; 2];
            self.step_time = 0.0;
            if self.history.len() > HISTORY_STEPS + LEAD_STEPS {
                self.history.pop_front();
            }
        }
        let steps = self.history.len().saturating_sub(LEAD_STEPS);
        if steps < MIN_HISTORY_STEPS {
            self.lift = 0.0;
            return false;
        }
        let past = self.history.iter().take(steps).fold([0.0; 2], |sum, step| {
            [
                sum[0] + step[0] / steps as f32,
                sum[1] + step[1] / steps as f32,
            ]
        });
        // 0.35 of sub-bass level and 6 LU of loudness each count as one unit.
        let low_lift = (self.now[0] - past[0]).max(0.0) / 0.35;
        let loud_lift = (self.now[1] - past[1]).max(0.0) / 0.1;
        // A riser is loud without bass, and a lone sub note is bass without
        // loudness; a drop is both.
        self.lift = if low_lift < 0.25 || loud_lift < 0.25 || self.now[0] < 0.3 {
            0.0
        } else {
            low_lift.min(1.8) + loud_lift.min(1.8)
        };
        // A fill can bring the bass in a beat early; hold on for the drop.
        let pickup = to_boundary > 0.05 && to_boundary < PICKUP_SECONDS;
        let after = to_boundary <= 0.05 && to_boundary > -BOUNDARY_SECONDS;
        let needed = if after { BOUNDARY_DROP_LIFT } else { DROP_LIFT };
        if pickup || self.lift < needed || self.since_drop < DROP_REFRACTORY_SECONDS {
            return false;
        }
        self.since_drop = 0.0;
        true
    }
}

/// A drop's size is still settling for this long after it lands.
const DROP_SETTLE_SECONDS: f32 = 0.7;
/// Run-up over which a passage without low end builds toward its end.
const RUN_UP_SECONDS: f32 = 8.0;

/// Which list a section index belongs to: the music map's or the beat
/// structure's, which number their sections differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SectionRef {
    Map(usize),
    Structure(usize),
}

/// Turns the audio frame and the beat state into events. With a music map (`beat.music.has_map`) the section,
/// the time to the next one, and the run-up come from the map; without one they come from the beat structure.
#[derive(Debug, Clone)]
pub struct MusicEvents {
    pub kick: HitLatch,
    pub snare: HitLatch,
    pub hat: HitLatch,
    /// True only on the frame a bar starts.
    pub downbeat: bool,
    /// True only on the frame a drop lands.
    pub dropped: bool,
    /// Seconds since the last drop, and how big it was.
    pub drop_age: f32,
    pub drop_strength: f32,
    /// 0 in a breakdown to 1 with the full low end playing.
    pub drive: f32,
    /// 0 to 1 as the track builds toward its next drop.
    pub tension: f32,
    /// Bass note, 0 (about 25 Hz) to 1 (about 120 Hz).
    pub bass_pitch: f32,
    drops: DropDetector,
    hit_rate: f32,
    /// The track's usual hit rate, which a drum roll stands out against.
    usual_rate: f32,
    low_ceiling: f32,
    position: Option<f32>,
    duration: f32,
    bar: Option<usize>,
    section: Option<SectionRef>,
    /// Whether `section` has been read since the last seek.
    placed: bool,
    since_boundary: f32,
}

impl Default for MusicEvents {
    fn default() -> Self {
        Self {
            kick: HitLatch::new(0.5, 0.11),
            snare: HitLatch::new(0.6, 0.11),
            hat: HitLatch::new(0.5, 0.06),
            downbeat: false,
            dropped: false,
            drop_age: f32::INFINITY,
            drop_strength: 0.0,
            drive: 0.0,
            tension: 0.0,
            bass_pitch: 0.4,
            drops: DropDetector::default(),
            hit_rate: 0.0,
            usual_rate: 8.0,
            low_ceiling: 0.45,
            position: None,
            duration: 0.0,
            bar: None,
            section: None,
            placed: false,
            since_boundary: f32::INFINITY,
        }
    }
}

impl MusicEvents {
    pub fn update(&mut self, dt: f32, frame: &Frame, beat: &BeatState) {
        let jump = self.position.map_or(0.0, |from| frame.position - from);
        if (frame.duration - self.duration).abs() > 1e-3 {
            *self = Self {
                duration: frame.duration,
                ..Self::default()
            };
        } else if !(-0.05..=SEEK_SECONDS).contains(&jump) {
            // The same track from another place keeps what it learned.
            *self = Self {
                duration: self.duration,
                low_ceiling: self.low_ceiling,
                usual_rate: self.usual_rate,
                bass_pitch: self.bass_pitch,
                ..Self::default()
            };
        }
        self.position = Some(frame.position);
        self.drop_age += dt;
        self.dropped = false;

        let playing = frame.playing;
        let mapped = beat.music.has_map;
        let low = if playing {
            frame.sub_bass.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Voices are scaled to their own recent peak, so quiet passages would
        // otherwise turn bleed into hits. Kicks also need real low end.
        let loud = if playing {
            lufs_to_unit(frame.momentary_lufs)
        } else {
            0.0
        };
        let audible = smoothstep(0.35, 0.6, loud);
        let voice = |level: f32| level.clamp(0.0, 1.0) * audible;
        let kick = voice(frame.kick_hit) * smoothstep(0.1, 0.3, low);
        // A kick's click reaches the clap band; only a clearly strong clap
        // layered on a kick counts.
        let mut snare = voice(frame.snare_hit);
        if kick > 0.6 && snare < 0.8 {
            snare = 0.0;
        }
        self.kick.update(dt, kick);
        self.snare.update(dt, snare);
        self.hat.update(dt, voice(frame.hat_hit));

        let hits = [&self.kick, &self.snare, &self.hat]
            .iter()
            .map(|voice| f32::from(u8::from(voice.hit)))
            .sum::<f32>();
        self.hit_rate = self.hit_rate * (-dt / 1.5).exp() + hits / 1.5;
        if playing {
            self.usual_rate = ease(self.usual_rate, self.hit_rate, 25.0, dt);
        }

        let bar = beat.bar.filter(|_| playing);
        self.downbeat = matches!((self.bar, bar), (Some(from), Some(to)) if to == from + 1);
        self.bar = bar;

        let mut to_next = f32::INFINITY;
        if playing {
            self.since_boundary += dt;
            let from_structure = beat.section.map(|(index, ..)| SectionRef::Structure(index));
            let section = if mapped {
                (beat.music.section.map(|s| SectionRef::Map(s.index))).or(from_structure)
            } else {
                from_structure
            };
            if self.placed && self.section != section {
                self.since_boundary = 0.0;
            }
            self.section = section;
            self.placed = true;
            if mapped {
                to_next = beat.music.seconds_to_next;
            } else if let Some((_, _, end)) = beat.section {
                to_next = end - frame.position;
            }
            let to_boundary = if to_next < PICKUP_SECONDS {
                to_next
            } else {
                -self.since_boundary
            };
            if self.drops.update(dt, low, loud, to_boundary) {
                self.dropped = true;
                self.drop_age = 0.0;
                self.drop_strength = self.drops.strength();
            } else if self.drop_age < DROP_SETTLE_SECONDS {
                self.drop_strength = self.drop_strength.max(self.drops.strength());
            }
        }

        // Judge "full low end" against the most this track has shown so far.
        let seconds = if low > self.low_ceiling { 0.8 } else { 90.0 };
        self.low_ceiling = ease(self.low_ceiling, low, seconds, dt).max(0.45);
        let full = smoothstep(0.35, 0.85, low / self.low_ceiling) * audible;
        let seconds = if full > self.drive { 0.25 } else { 1.1 };
        self.drive = ease(self.drive, full, seconds, dt);

        let roll = smoothstep(1.3, 2.1, self.hit_rate / self.usual_rate.max(1.0))
            * smoothstep(8.0, 14.0, self.hit_rate);
        // Section ends are reliable even where the labels aren't, so any
        // passage without its low end builds toward the next one.
        let run_up = (1.0 - self.drive)
            * (1.0 - smoothstep(0.0, RUN_UP_SECONDS, to_next.clamp(0.0, RUN_UP_SECONDS)));
        let target = if playing && self.drop_age > 4.0 {
            // The map's anticipation is raw here: `Conductor` eases it only
            // after the events have read it.
            let anticipation = if mapped { beat.music.anticipation } else { 0.0 };
            (roll * 0.85).max(run_up * 0.95).max(anticipation)
        } else {
            0.0
        };
        // Build gradually, then let go at once when the drop lands.
        let seconds = if target > self.tension {
            0.6
        } else if self.dropped {
            0.02
        } else {
            0.35
        };
        self.tension = ease(self.tension, target, seconds, dt);

        let [cycles, amplitude] = frame.bass_partial;
        if playing && cycles > 0.0 && amplitude > 0.02 {
            // 0.55 to 2.6 cycles fit the window between 25 and 120 Hz.
            let pitch = ((cycles / 0.55).log2() / 2.25).clamp(0.0, 1.0);
            self.bass_pitch = ease(self.bass_pitch, pitch, 0.07, dt);
        }
    }
}

impl MusicEvents {
    /// Whether the track has a bar grid here, so that `downbeat` can fire.
    pub const fn on_grid(&self) -> bool {
        self.bar.is_some()
    }

    /// One line about what the music is doing, for debugging.
    pub fn status(&self, bass: f32, beat: f32) -> String {
        format!(
            "kick {:.2} clap {:.2} drive {:.2} tension {:.2} drop {:.2} bass {bass:.2} pitch {:.2} downbeat {beat:.2}",
            self.kick.age.min(99.0),
            self.snare.age.min(99.0),
            self.drive,
            self.tension,
            self.drop_age.min(99.0),
            self.bass_pitch,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use overtone_model::SectionKind;

    const DT: f32 = 1.0 / 60.0;

    struct Track {
        events: MusicEvents,
        frame: Frame,
        beat: BeatState,
    }

    impl Track {
        fn new() -> Self {
            Self {
                events: MusicEvents::default(),
                frame: Frame {
                    playing: true,
                    duration: 200.0,
                    momentary_lufs: -10.0,
                    ..Frame::default()
                },
                beat: BeatState::default(),
            }
        }

        fn step(&mut self) {
            self.frame.position += DT;
            self.events.update(DT, &self.frame, &self.beat);
        }

        /// Returns how many drops landed.
        fn run(&mut self, seconds: f32) -> usize {
            let end = self.frame.position + seconds;
            let mut drops = 0;
            while self.frame.position < end {
                self.step();
                drops += usize::from(self.events.dropped);
            }
            drops
        }
    }

    #[test]
    fn one_attack_is_one_hit() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.6;
        let mut hits = 0;
        for level in [0.2, 0.9, 1.0, 0.8, 0.7, 0.1, 0.1, 0.1, 0.1, 0.1, 0.9] {
            track.frame.kick_hit = level;
            track.step();
            hits += usize::from(track.events.kick.hit);
        }
        assert_eq!(hits, 2);
    }

    #[test]
    fn quiet_bleed_and_kick_clicks_are_not_claps() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.6;
        track.frame.kick_hit = 1.0;
        track.frame.snare_hit = 0.7;
        track.step();
        assert!(track.events.kick.hit && !track.events.snare.hit);
        let mut quiet = Track::new();
        quiet.frame.momentary_lufs = -45.0;
        quiet.frame.snare_hit = 1.0;
        quiet.step();
        assert!(!quiet.events.snare.hit);
    }

    #[test]
    fn a_kick_needs_low_end_behind_it() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.05;
        track.frame.kick_hit = 1.0;
        for _ in 0..30 {
            track.step();
            assert!(!track.events.kick.hit);
        }
    }

    #[test]
    fn claps_hats_and_a_clap_on_a_kick_each_register() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.7;
        track.frame.momentary_lufs = -7.0;
        let mut hit = |kick, snare, hat| {
            (
                track.frame.kick_hit,
                track.frame.snare_hit,
                track.frame.hat_hit,
            ) = (0.0, 0.0, 0.0);
            track.run(0.5);
            (
                track.frame.kick_hit,
                track.frame.snare_hit,
                track.frame.hat_hit,
            ) = (kick, snare, hat);
            track.step();
            let events = &track.events;
            (events.kick.hit, events.snare.hit, events.hat.hit)
        };
        assert_eq!(hit(0.1, 0.9, 0.2), (false, true, false));
        assert_eq!(hit(0.0, 0.1, 0.8), (false, false, true));
        assert_eq!(hit(1.0, 0.95, 0.0), (true, true, false));
    }

    #[test]
    fn a_hit_takes_the_strength_of_its_attacks_peak() {
        let mut latch = HitLatch::new(0.5, 0.1);
        latch.update(DT, 0.6);
        latch.update(DT, 0.95);
        assert!((latch.strength - 0.95).abs() < 1e-3);
    }

    #[test]
    fn a_steady_groove_or_a_first_beat_is_not_a_drop() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.7;
        track.frame.momentary_lufs = -7.0;
        assert_eq!(track.run(20.0), 0);
    }

    #[test]
    fn a_drop_waits_out_a_pickup_fill_for_the_section_start() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.12;
        track.frame.momentary_lufs = -15.0;
        track.beat.section = Some((0, SectionKind::Breakdown, 10.0));
        assert_eq!(track.run(9.3), 0);
        // The bass comes back in the fill, just before the section ends.
        track.frame.sub_bass = 0.7;
        track.frame.momentary_lufs = -7.0;
        assert_eq!(track.run(0.6), 0);
        track.beat.section = Some((1, SectionKind::Drop, 40.0));
        assert_eq!(track.run(0.3), 1);
        assert_eq!(track.run(3.0), 0);
    }

    #[test]
    fn a_drop_needs_bass_and_loudness_together() {
        let breakdown = |track: &mut Track| {
            track.frame.sub_bass = 0.05;
            track.frame.momentary_lufs = -22.0;
            assert_eq!(track.run(8.0), 0);
        };
        let mut riser = Track::new();
        breakdown(&mut riser);
        riser.frame.momentary_lufs = -9.0;
        assert_eq!(riser.run(3.0), 0);

        let mut drop = Track::new();
        breakdown(&mut drop);
        drop.frame.momentary_lufs = -9.0;
        drop.frame.sub_bass = 0.8;
        assert_eq!(drop.run(3.0), 1);
        assert!(drop.events.drop_strength > 0.6);
        assert!(drop.events.drive > 0.9);
    }

    #[test]
    fn builds_toward_the_end_of_a_breakdown_and_lets_go_on_the_drop() {
        let mut track = Track::new();
        track.frame.sub_bass = 0.05;
        track.frame.momentary_lufs = -22.0;
        track.beat.section = Some((0, SectionKind::Breakdown, 10.0));
        track.run(4.0);
        let early = track.events.tension;
        track.run(5.8);
        assert!(track.events.tension > early + 0.4);
        track.beat.section = Some((1, SectionKind::Drop, 60.0));
        track.frame.sub_bass = 0.8;
        track.frame.momentary_lufs = -9.0;
        assert_eq!(track.run(1.0), 1);
        assert!(track.events.tension < 0.2);
    }

    #[test]
    fn downbeats_come_from_the_next_bar_not_from_seeks() {
        let mut track = Track::new();
        let mut at = |bar| {
            track.beat.bar = bar;
            track.step();
            track.events.downbeat
        };
        assert!(!at(Some(4)));
        assert!(at(Some(5)));
        assert!(!at(Some(5)));
        assert!(!at(Some(9)));
        assert!(!at(None));
        assert!(!at(Some(10)));
    }

    /// A 120 BPM map with a breakdown to 30 s and a drop to 60 s.
    fn two_section_map() -> overtone_model::MusicMap {
        let section = |start, end, kind| overtone_model::TrackSection {
            start_sec: start,
            end_sec: end,
            kind,
            energy: 0.5,
        };
        overtone_model::MusicMap {
            duration_sec: 60.0,
            bpm: Some(120.0),
            beats: (0..120).map(|i| i as f32 * 0.5).collect(),
            bars: (0..30).map(|i| i as f32 * 2.0).collect(),
            sections: vec![
                section(0.0, 30.0, SectionKind::Breakdown),
                section(30.0, 60.0, SectionKind::Drop),
            ],
            segment_starts: vec![],
            phrase_starts: vec![],
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: vec![],
            loudness: vec![],
            integrated_lufs: None,
        }
    }

    /// A track whose beat state comes from a music map, as the stage's
    /// `Conductor` makes it, with no beat structure.
    struct Mapped {
        track: Track,
        map: overtone_model::MusicMap,
    }

    impl Mapped {
        fn new(start: f32) -> Self {
            let mut track = Track::new();
            track.frame.position = start;
            track.frame.sub_bass = 0.05;
            track.frame.momentary_lufs = -22.0;
            Self {
                track,
                map: two_section_map(),
            }
        }

        fn run(&mut self, seconds: f32) -> usize {
            let end = self.track.frame.position + seconds;
            let mut drops = 0;
            while self.track.frame.position < end {
                self.track.beat.music =
                    crate::music::evaluate(&self.map, self.track.frame.position + DT, None);
                self.track.step();
                drops += usize::from(self.track.events.dropped);
            }
            drops
        }
    }

    #[test]
    fn the_maps_run_up_builds_tension_without_a_structure() {
        // 22 s to 29.9 s: the last two bars are the run-up into the drop.
        let mut mapped = Mapped::new(18.0);
        mapped.run(4.0);
        let early = mapped.track.events.tension;
        mapped.run(7.9);
        assert!(mapped.track.events.tension > early + 0.4);
        // Let go at once when the drop lands.
        mapped.track.frame.sub_bass = 0.8;
        mapped.track.frame.momentary_lufs = -9.0;
        assert_eq!(mapped.run(1.5), 1);
        assert!(mapped.track.events.tension < 0.2);
    }

    #[test]
    fn the_last_section_of_a_map_has_no_run_up() {
        let mut mapped = Mapped::new(40.0);
        // The beat structure claims a section ends in two seconds. The map
        // knows better: nothing follows.
        mapped.track.beat.section = Some((3, SectionKind::Breakdown, 42.0));
        mapped.run(1.9);
        assert!(mapped.track.events.tension < 0.1);
        // Without the map, the same structure does build.
        let mut unmapped = Track::new();
        unmapped.frame.position = 40.0;
        unmapped.frame.sub_bass = 0.05;
        unmapped.frame.momentary_lufs = -22.0;
        unmapped.beat.section = Some((3, SectionKind::Breakdown, 42.0));
        unmapped.run(1.9);
        assert!(unmapped.events.tension > 0.1);
    }

    #[test]
    fn a_drop_lands_once_with_a_map_and_the_section_change_is_the_maps() {
        let mut mapped = Mapped::new(10.0);
        assert_eq!(mapped.run(8.0), 0);
        mapped.track.frame.sub_bass = 0.8;
        mapped.track.frame.momentary_lufs = -9.0;
        assert_eq!(mapped.run(3.0), 1);
        assert!(mapped.track.events.drop_strength > 0.6);
        assert!(mapped.track.events.drive > 0.9);
    }
}
