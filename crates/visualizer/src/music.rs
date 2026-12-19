//! What the track's music map says about the moment at the playhead: how
//! strongly the vocals, drums, bass, and everything else play, which section
//! it is and which comes next, how close the next one is, and the colors the
//! section calls for. A port of `musicMap.ts` and the color and easing parts
//! of `engine.ts`; the two should change together.
//!
//! [`evaluate`] works from the position alone, so it is right at once after a
//! seek or a track change. [`Conductor`] owns what must carry over from frame
//! to frame: the eased levels, the palette, and the one [`MusicEvents`] that
//! every visualizer shares, which stays warm while another one is on screen.

use std::sync::Arc;

use glam::Vec3;
use overtone_model::{
    BeatStructure, Instrument, MusicMap, SectionKind, TrackId, TrackSection, activity_level,
    loudness_lufs,
};

use crate::events::MusicEvents;
use crate::frame::{BeatState, Frame};
use crate::levels::{Levels, LoudnessReference, ease};

/// Bars in the run-up that `anticipation` covers: one phrase.
const ANTICIPATION_BARS: usize = 2;
const RELEASE_SECONDS: f32 = 1.6;

/// How strongly the run-up into each kind of section builds.
const fn lift(kind: SectionKind) -> f32 {
    match kind {
        SectionKind::Drop => 1.0,
        SectionKind::Verse => 0.7,
        SectionKind::Buildup => 0.5,
        SectionKind::Breakdown => 0.3,
        SectionKind::Intro => 0.2,
        SectionKind::Outro => 0.25,
    }
}

/// Sections where the drums and bass play: what a release lands on.
const fn is_full(kind: SectionKind) -> bool {
    matches!(kind, SectionKind::Drop | SectionKind::Verse)
}

/// The section playing now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionNow {
    /// Position in the track's list of sections.
    pub index: usize,
    pub kind: SectionKind,
    pub start: f32,
    pub end: f32,
    /// How loud and full the section is, 0 to 1, relative to the track.
    pub energy: f32,
    /// How far through the section the playhead is, 0 to 1.
    pub progress: f32,
}

/// The section after the one playing now.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectionNext {
    pub index: usize,
    pub kind: SectionKind,
    pub start: f32,
    pub energy: f32,
}

/// Colors and brightness for a section, in linear light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Palette {
    pub primary: Vec3,
    pub secondary: Vec3,
    pub accent: Vec3,
    /// How bright the section is, about 0.65 to 1.35.
    pub intensity: f32,
}

/// A color written as sRGB hex, in linear light.
pub(crate) fn linear(hex: u32) -> Vec3 {
    Vec3::from_array([16, 8, 0].map(|shift| {
        let srgb = ((hex >> shift) & 0xff) as f32 / 255.0;
        if srgb <= 0.04045 {
            srgb / 12.92
        } else {
            ((srgb + 0.055) / 1.055).powf(2.4)
        }
    }))
}

impl Palette {
    /// The palette of a kind of section, as the page's `SECTION_PALETTES`.
    /// The colors are the page's hex values, kept as they are written there.
    #[allow(clippy::unreadable_literal)]
    pub fn of(kind: SectionKind) -> Self {
        let (primary, secondary, accent, intensity) = match kind {
            SectionKind::Intro => (0x38bdf8, 0x1e3a8a, 0x7dd3fc, 0.72),
            SectionKind::Verse => (0x22d3ee, 0x6366f1, 0xa5f3fc, 0.9),
            SectionKind::Buildup => (0xf59e0b, 0xec4899, 0xfde68a, 1.12),
            SectionKind::Drop => (0xf43f5e, 0x06b6d4, 0xffffff, 1.35),
            SectionKind::Breakdown => (0xa855f7, 0x14b8a6, 0xe9d5ff, 0.8),
            SectionKind::Outro => (0x60a5fa, 0x334155, 0x93c5fd, 0.65),
        };
        Self {
            primary: linear(primary),
            secondary: linear(secondary),
            accent: linear(accent),
            intensity,
        }
    }

    fn mix(self, other: Self, amount: f32) -> Self {
        Self {
            primary: self.primary.lerp(other.primary, amount),
            secondary: self.secondary.lerp(other.secondary, amount),
            accent: self.accent.lerp(other.accent, amount),
            intensity: self.intensity + (other.intensity - self.intensity) * amount,
        }
    }
}

impl Default for Palette {
    fn default() -> Self {
        Self::of(SectionKind::Verse)
    }
}

/// What the music map says about the moment at the playhead. Everything is
/// 0 or `None` while there is nothing to say, so check `has_map` before
/// preferring it over the audio.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MusicState {
    /// Whether a music map is loaded for the track. Without one (analysis is
    /// still pending, or this track has none) the instrument levels,
    /// `anticipation`, `release`, and the palette's lean into the next
    /// section are 0, as on the page, and the sections come from the beat
    /// structure if that has any.
    pub has_map: bool,
    /// Activity at the playhead, 0 (silent) to 1, between curve steps.
    pub vocal: f32,
    pub drums: f32,
    pub bass: f32,
    pub other: f32,
    pub section: Option<SectionNow>,
    pub next: Option<SectionNext>,
    /// Seconds until the next section starts, or infinity with none.
    pub seconds_to_next: f32,
    /// Bars left before the next section, counting the one playing now.
    pub bars_to_next: Option<u32>,
    /// 0 to 1 over the last phrase (2 bars) before the next section, scaled
    /// by how much that section lifts the track. `evaluate` gives it raw, as
    /// the shared events read it; the `Conductor` hands visualizers an eased
    /// copy.
    pub anticipation: f32,
    /// 1 on the downbeat where the drums and bass come back after a section
    /// without them, fading over about a second and a half.
    pub release: f32,
    /// The map's short-term (3 s) loudness at the playhead.
    pub loudness_lufs: Option<f32>,
    /// The map's integrated loudness of the whole track.
    pub integrated_lufs: Option<f32>,
    /// The track's tempo from the map, or the beat structure without one.
    /// Drum and bass often comes back at half.
    pub bpm: Option<f32>,
    /// The colors of the section playing now, leaning toward the next one
    /// over the run-up and always gliding, never jumping.
    pub palette: Palette,
}

impl Default for MusicState {
    fn default() -> Self {
        Self {
            has_map: false,
            vocal: 0.0,
            drums: 0.0,
            bass: 0.0,
            other: 0.0,
            section: None,
            next: None,
            seconds_to_next: f32::INFINITY,
            bars_to_next: None,
            anticipation: 0.0,
            release: 0.0,
            loudness_lufs: None,
            integrated_lufs: None,
            bpm: None,
            palette: Palette::default(),
        }
    }
}

/// The last index whose time is at or before `value`.
fn last_at_or_before(sorted: &[f32], value: f32) -> Option<usize> {
    sorted.partition_point(|&time| time <= value).checked_sub(1)
}

/// A byte curve at `position`, linearly interpolated after `unit` turns each
/// byte into its unit.
fn curve_at(map: &MusicMap, curve: &[u8], position: f32, unit: impl Fn(u8) -> f32) -> Option<f32> {
    if curve.is_empty() || map.curve_interval_sec <= 0.0 {
        return None;
    }
    let last = curve.len() - 1;
    let at = (position - map.curve_start_sec) / map.curve_interval_sec;
    let value = |i: usize| unit(curve[i.min(last)]);
    let level = if at <= 0.0 {
        value(0)
    } else if at >= last as f32 {
        value(last)
    } else {
        // Between 0 and the last step, so the truncation is in range.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let i = at.floor() as usize;
        let frac = at - at.floor();
        value(i) + (value(i + 1) - value(i)) * frac
    };
    Some(level)
}

/// An instrument's activity at `position`, 0 to 1.
pub fn instrument_level(map: &MusicMap, instrument: Instrument, position: f32) -> f32 {
    map.lane(instrument)
        .and_then(|lane| curve_at(map, &lane.activity, position, activity_level))
        .unwrap_or(0.0)
}

/// Where the sections, bars, and tempo of a track are.
struct Timeline<'a> {
    sections: &'a [TrackSection],
    bars: &'a [f32],
    bpm: f32,
}

/// What the timeline says at `position`.
struct Reading {
    section: Option<SectionNow>,
    next: Option<SectionNext>,
    seconds_to_next: f32,
    bars_to_next: Option<u32>,
    anticipation: f32,
    release: f32,
}

impl Timeline<'_> {
    /// Start of the run-up to a section starting at `start`.
    fn run_up_start(&self, start: f32) -> f32 {
        match last_at_or_before(self.bars, start + 1e-3) {
            Some(bar) if bar >= ANTICIPATION_BARS => self.bars[bar - ANTICIPATION_BARS],
            _ => {
                let bar_seconds = if self.bpm > 0.0 {
                    240.0 / self.bpm
                } else {
                    4.0
                };
                start - ANTICIPATION_BARS as f32 * bar_seconds
            }
        }
    }

    fn read(&self, position: f32) -> Reading {
        let index = self
            .sections
            .partition_point(|s| s.start_sec <= position)
            .checked_sub(1);
        let section = index.and_then(|i| {
            let s = &self.sections[i];
            (position < s.end_sec).then(|| SectionNow {
                index: i,
                kind: s.kind,
                start: s.start_sec,
                end: s.end_sec,
                energy: s.energy,
                progress: ((position - s.start_sec) / (s.end_sec - s.start_sec).max(1e-3))
                    .clamp(0.0, 1.0),
            })
        });
        let next_index = index.map_or(0, |i| i + 1);
        let next = self.sections.get(next_index).map(|s| SectionNext {
            index: next_index,
            kind: s.kind,
            start: s.start_sec,
            energy: s.energy,
        });
        let seconds_to_next = next.map_or(f32::INFINITY, |next| next.start - position);

        let mut bars_to_next = None;
        let mut anticipation = 0.0;
        if let Some(next) = next {
            let next_bar = last_at_or_before(self.bars, next.start + 1e-3);
            let current = last_at_or_before(self.bars, position + 1e-3);
            if let (Some(next_bar), Some(current)) = (next_bar, current) {
                bars_to_next = u32::try_from(next_bar.saturating_sub(current)).ok();
            }
            let start = self.run_up_start(next.start);
            let span = next.start - start;
            if span > 0.0 && position >= start {
                let t = ((position - start) / span).min(1.0);
                anticipation = t * t * lift(next.kind);
            }
        }

        let mut release = 0.0;
        if let (Some(now), Some(i)) = (section, index)
            && i > 0
            && is_full(now.kind)
        {
            let since = position - now.start;
            if !is_full(self.sections[i - 1].kind) && since < RELEASE_SECONDS {
                release = (-since * 2.2).exp();
            }
        }
        Reading {
            section,
            next,
            seconds_to_next,
            bars_to_next,
            anticipation,
            release,
        }
    }

    /// `mapped` is whether a music map backs the timeline. Without one, the
    /// run-up and the release stay 0, as on the page, which has no music
    /// state then; only where the sections are is known.
    fn state(&self, position: f32, mapped: bool) -> MusicState {
        let reading = self.read(position);
        MusicState {
            section: reading.section,
            next: reading.next,
            seconds_to_next: reading.seconds_to_next,
            bars_to_next: reading.bars_to_next,
            anticipation: if mapped { reading.anticipation } else { 0.0 },
            release: if mapped { reading.release } else { 0.0 },
            bpm: (self.bpm > 0.0).then_some(self.bpm),
            ..MusicState::default()
        }
    }
}

/// The state at `position` from a music map. `bars` replaces the map's own
/// bar grid, as when the beat structure's fused grid is better.
pub fn evaluate(map: &MusicMap, position: f32, bars: Option<&[f32]>) -> MusicState {
    let timeline = Timeline {
        sections: &map.sections,
        bars: bars.unwrap_or(&map.bars),
        bpm: map.bpm.unwrap_or(0.0),
    };
    MusicState {
        has_map: true,
        vocal: instrument_level(map, Instrument::Vocal, position),
        drums: instrument_level(map, Instrument::Drum, position),
        bass: instrument_level(map, Instrument::Bass, position),
        other: instrument_level(map, Instrument::Other, position),
        loudness_lufs: curve_at(map, &map.loudness, position, loudness_lufs),
        integrated_lufs: map.integrated_lufs,
        ..timeline.state(position, true)
    }
}

/// The state at `position` when there is no music map: the sections, bars,
/// and tempo of the beat structure, and no instrument levels.
pub fn evaluate_structure(structure: &BeatStructure, position: f32) -> MusicState {
    Timeline {
        sections: &structure.sections,
        bars: &structure.downbeats,
        bpm: structure.bpm,
    }
    .state(position, false)
}

/// How long each instrument's level takes to follow the map, as the page.
const LEVEL_SECONDS: [f32; 4] = [0.25, 0.15, 0.15, 0.25];
const ANTICIPATION_EASE_SECONDS: f32 = 0.08;
const PALETTE_EASE_SECONDS: f32 = 1.0 / 2.4;

/// Everything one frame of one visualizer can read, borrowed from the
/// [`Conductor`] and the frame that `Conductor::step` was given.
#[derive(Debug, Clone, Copy)]
pub struct Moment<'a> {
    pub frame: &'a Frame,
    /// The beat grid and, in `beat.music`, the music map's state.
    pub beat: &'a BeatState,
    /// The music events, kept warm across every visualizer the stage shows.
    pub events: &'a MusicEvents,
    /// The normalized levels, shared the same way and seeded from the
    /// track's audited loudness.
    pub levels: &'a Levels,
}

/// Everything the visualizers get from the track's structure, kept up to
/// date every frame whichever visualizer is on screen. It is the native
/// counterpart of the page's engine-wide `MusicEvents` and
/// `AudioLevelTracker`: nothing in it starts over when the stage switches
/// from one visualizer to another.
#[derive(Debug, Clone, Default)]
pub struct Conductor {
    /// The track the map and the loudness reference belong to.
    track: Option<TrackId>,
    map: Option<Arc<MusicMap>>,
    beats: Option<Box<BeatStructure>>,
    events: MusicEvents,
    levels: Levels,
    /// Eased vocal, drum, bass, and other levels.
    layers: [f32; 4],
    anticipation: f32,
    palette: Palette,
}

impl Conductor {
    /// Names the playing track. A different one forgets the old track's map
    /// and loudness reference at once, so they can't be mistaken for the new
    /// track's while it loads. The eased layers and the shared events carry
    /// on and glide, as the page's do.
    pub fn set_track(&mut self, track: Option<TrackId>) {
        if track != self.track {
            self.track = track;
            self.map = None;
            self.levels.set_reference(None);
        }
    }

    pub fn track(&self) -> Option<TrackId> {
        self.track
    }

    /// What was loaded for `track`: its stored music map and loudness audit,
    /// either of which may be missing. Ignored, and false, if the playing
    /// track has moved on since the load began. The eased layers keep their
    /// values, so a map that arrives or is replaced mid-track glides in.
    pub fn set_track_data(
        &mut self,
        track: Option<TrackId>,
        map: Option<Arc<MusicMap>>,
        reference: Option<LoudnessReference>,
    ) -> bool {
        if track != self.track {
            return false;
        }
        self.map = map;
        if reference != self.levels.reference() {
            self.levels.set_reference(reference);
        }
        true
    }

    /// The playing track's beat structure, or `None` while it is unknown.
    pub fn set_beats(&mut self, beats: Option<Box<BeatStructure>>) {
        self.beats = beats;
    }

    pub fn has_map(&self) -> bool {
        self.map.is_some()
    }

    pub fn events(&self) -> &MusicEvents {
        &self.events
    }

    pub fn levels(&self) -> &Levels {
        &self.levels
    }

    /// What a visualizer reads this frame, for the `frame` and `beat` that
    /// `step` has just produced.
    pub fn moment<'a>(&'a self, frame: &'a Frame, beat: &'a BeatState) -> Moment<'a> {
        Moment {
            frame,
            beat,
            events: &self.events,
            levels: &self.levels,
        }
    }

    /// The beat state at `position`, with the music map's state unsmoothed.
    /// Reads only: nothing advances, so it can be called any number of times
    /// and for any position, such as the one a switch will land on.
    ///
    /// `phase` and `bar_seconds` after the last downbeat borrow the previous
    /// bar's length, so don't use them to time a landing on the next
    /// downbeat; use the grid itself.
    pub fn beat_at(&self, position: f32) -> BeatState {
        let mut beat = BeatState::at(self.beats.as_deref(), position);
        let structure_bars = self
            .beats
            .as_deref()
            .map(|beats| beats.downbeats.as_slice())
            .filter(|bars| !bars.is_empty());
        beat.music = match (&self.map, self.beats.as_deref()) {
            (Some(map), _) => evaluate(map, position, structure_bars),
            (None, Some(beats)) => evaluate_structure(beats, position),
            (None, None) => MusicState::default(),
        };
        beat.music.palette = self.palette;
        beat
    }

    /// Advances the events, levels, layers, and palette by `dt` seconds and
    /// reads the beat and music state at the frame's position. Call exactly
    /// once per frame that advances the music, however many visualizers
    /// there are.
    pub fn step(&mut self, dt: f32, frame: &Frame) -> BeatState {
        let dt = if dt.is_finite() {
            dt.clamp(0.0, 0.1)
        } else {
            0.0
        };
        let mut beat = self.beat_at(frame.position);
        let playing = frame.playing;
        if !playing {
            beat.beat_pulse = 0.0;
            beat.downbeat_pulse = 0.0;
        }
        // The events read the map's anticipation as it is, before it is
        // eased for the visualizers below, as on the page.
        self.events.update(dt, frame, &beat);
        self.levels.update(dt, frame);
        let mut music = beat.music;

        // Paused, the layers settle to nothing instead of holding the last
        // note, and nothing switches off in one frame.
        let targets = [music.vocal, music.drums, music.bass, music.other];
        for ((level, target), seconds) in self.layers.iter_mut().zip(targets).zip(LEVEL_SECONDS) {
            let target = if playing { target } else { 0.0 };
            *level = ease(*level, target, seconds, dt);
        }
        let target = if playing { music.anticipation } else { 0.0 };
        self.anticipation = ease(self.anticipation, target, ANTICIPATION_EASE_SECONDS, dt);

        // Lean toward the next section's colors over the run-up, which only
        // a map has.
        let current = beat
            .section
            .map(|(_, kind, _)| kind)
            .or(music.section.map(|s| s.kind))
            .unwrap_or(SectionKind::Verse);
        let upcoming = music.next.map_or(SectionKind::Verse, |next| next.kind);
        let leaning = if music.has_map && music.next.is_some() {
            (music.anticipation * 0.6).min(0.6)
        } else {
            0.0
        };
        let wanted = Palette::of(current).mix(Palette::of(upcoming), leaning);
        let blend = 1.0 - (-dt / PALETTE_EASE_SECONDS).exp();
        self.palette = self.palette.mix(wanted, blend);

        [music.vocal, music.drums, music.bass, music.other] = self.layers;
        music.anticipation = self.anticipation;
        if !playing {
            music.release = 0.0;
        }
        music.palette = self.palette;
        beat.music = music;
        beat
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::levels::LoudnessReference;
    use overtone_model::InstrumentLane;

    const BAR: f32 = 2.0; // 120 BPM

    fn section(start: f32, end: f32, kind: SectionKind) -> TrackSection {
        TrackSection {
            start_sec: start,
            end_sec: end,
            kind,
            energy: 0.5,
        }
    }

    fn lane(instrument: Instrument, activity: Vec<u8>) -> InstrumentLane {
        InstrumentLane {
            instrument,
            spans: vec![],
            activity,
        }
    }

    fn test_map() -> MusicMap {
        let bars: Vec<f32> = (0..24).map(|i| i as f32 * BAR).collect();
        // Drums off for the first 16 s (the breakdown), then on.
        let drums: Vec<u8> = (0..481).map(|i| if i < 160 { 0 } else { 255 }).collect();
        let vocal: Vec<u8> = (0..481).map(|i| if i % 2 == 0 { 0 } else { 200 }).collect();
        MusicMap {
            duration_sec: 48.0,
            bpm: Some(120.0),
            beats: (0..96).map(|i| i as f32 * 0.5).collect(),
            phrase_starts: bars.iter().copied().step_by(2).collect(),
            bars,
            sections: vec![
                section(0.0, 16.0, SectionKind::Breakdown),
                section(16.0, 32.0, SectionKind::Drop),
                section(32.0, 48.0, SectionKind::Outro),
            ],
            segment_starts: vec![0.0, 8.0, 16.0, 24.0, 32.0, 40.0],
            curve_start_sec: 0.0,
            curve_interval_sec: 0.1,
            instruments: vec![
                lane(Instrument::Vocal, vocal),
                lane(Instrument::Drum, drums.clone()),
                lane(Instrument::Bass, drums),
                lane(Instrument::Other, vec![128]),
            ],
            loudness: vec![],
            integrated_lufs: Some(-9.0),
        }
    }

    #[test]
    fn interpolates_between_curve_steps_and_clamps_at_the_ends() {
        let map = test_map();
        let vocal = &map.lane(Instrument::Vocal).unwrap().activity;
        assert!(
            (curve_at(&map, vocal, 0.05, activity_level).unwrap() - 100.0 / 255.0).abs() < 1e-4
        );
        assert_eq!(curve_at(&map, vocal, -3.0, activity_level), Some(0.0));
        assert_eq!(curve_at(&map, vocal, 999.0, activity_level), Some(0.0));
        assert_eq!(curve_at(&map, &[], 1.0, activity_level), None);
    }

    #[test]
    fn reads_each_instruments_lane() {
        let map = test_map();
        assert!(instrument_level(&map, Instrument::Drum, 10.0).abs() < 1e-6);
        assert!((instrument_level(&map, Instrument::Drum, 20.0) - 1.0).abs() < 1e-6);
        assert!((instrument_level(&map, Instrument::Other, 20.0) - 128.0 / 255.0).abs() < 1e-6);
    }

    #[test]
    fn counts_bars_to_the_next_section() {
        let state = evaluate(&test_map(), 9.0, None);
        assert!(state.has_map);
        assert_eq!(state.section.unwrap().kind, SectionKind::Breakdown);
        assert_eq!(state.next.unwrap().kind, SectionKind::Drop);
        assert!((state.seconds_to_next - 7.0).abs() < 1e-5);
        assert_eq!(state.bars_to_next, Some(4));
        assert!((state.section.unwrap().progress - 9.0 / 16.0).abs() < 1e-5);
    }

    #[test]
    fn builds_over_the_last_phrase_before_a_drop() {
        let map = test_map();
        assert!(evaluate(&map, 11.9, None).anticipation.abs() < 1e-6);
        assert!((evaluate(&map, 14.0, None).anticipation - 0.25).abs() < 1e-5);
        assert!(evaluate(&map, 15.99, None).anticipation > 0.99);
    }

    #[test]
    fn builds_less_into_a_quieter_section() {
        let map = test_map();
        let into_drop = evaluate(&map, 15.5, None).anticipation;
        let into_outro = evaluate(&map, 31.5, None).anticipation;
        assert!(into_outro < into_drop * 0.5);
    }

    #[test]
    fn releases_on_the_downbeat_where_the_drums_return() {
        let map = test_map();
        assert!((evaluate(&map, 16.0, None).release - 1.0).abs() < 1e-6);
        assert!(evaluate(&map, 16.5, None).release > 0.2);
        assert!(evaluate(&map, 18.0, None).release.abs() < 1e-6);
        // The outro follows a drop, so nothing comes back.
        assert!(evaluate(&map, 32.0, None).release.abs() < 1e-6);
    }

    #[test]
    fn has_nothing_ahead_in_the_last_section() {
        let state = evaluate(&test_map(), 40.0, None);
        assert!(state.next.is_none());
        assert!(state.seconds_to_next.is_infinite());
        assert_eq!(state.bars_to_next, None);
        assert!(state.anticipation.abs() < 1e-6);
    }

    #[test]
    fn counts_bars_against_an_explicit_fused_bar_grid() {
        let map = test_map();
        // Twice as many bars (half-time Music Understanding fused to full tempo).
        let split: Vec<f32> = (0..48).map(|i| i as f32 * BAR / 2.0).collect();
        let at = |position| evaluate(&map, position, Some(&split));
        assert_eq!(at(12.1).bars_to_next, Some(4));
        // Anticipation covers the last 2 split bars (14 s to 16 s), not 12 s to 16 s.
        assert!(at(13.5).anticipation.abs() < 1e-6);
        assert!((at(15.0).anticipation - 0.25).abs() < 1e-5);
    }

    #[test]
    fn reads_the_loudness_curve_in_lufs() {
        let mut map = test_map();
        map.loudness = vec![overtone_model::loudness_byte(-12.0); 481];
        let state = evaluate(&map, 5.0, None);
        assert!((state.loudness_lufs.unwrap() + 12.0).abs() < 0.2);
        assert_eq!(state.integrated_lufs, Some(-9.0));
        assert_eq!(evaluate(&test_map(), 5.0, None).loudness_lufs, None);
    }

    fn structure() -> BeatStructure {
        BeatStructure {
            bpm: 120.0,
            beats: (0..96).map(|i| i as f32 * 0.5).collect(),
            downbeats: (0..24).map(|i| i as f32 * BAR).collect(),
            phrase_boundaries: vec![],
            sections: vec![
                section(0.0, 16.0, SectionKind::Intro),
                section(16.0, 48.0, SectionKind::Drop),
            ],
            duration_sec: 48.0,
            model_used: "test".into(),
            grid_review: None,
        }
    }

    #[test]
    fn without_a_map_the_sections_come_from_the_beat_structure() {
        let state = evaluate_structure(&structure(), 14.0);
        assert!(!state.has_map);
        assert_eq!(state.section.unwrap().kind, SectionKind::Intro);
        assert_eq!(state.next.unwrap().kind, SectionKind::Drop);
        // The run-up and the release are the map's alone, as on the page.
        assert!(state.anticipation.abs() < 1e-6 && state.release.abs() < 1e-6);
        assert!(state.vocal.abs() < 1e-6 && state.drums.abs() < 1e-6);
        assert_eq!(state.bpm, Some(120.0));
    }

    fn playing_at(position: f32) -> Frame {
        Frame {
            playing: true,
            position,
            duration: 48.0,
            ..Frame::default()
        }
    }

    const DT: f32 = 1.0 / 60.0;
    const TRACK: TrackId = TrackId(1);

    /// A conductor on track 1 that has loaded `map`.
    fn with_map(map: MusicMap) -> Conductor {
        let mut conductor = Conductor::default();
        conductor.set_track(Some(TRACK));
        assert!(conductor.set_track_data(Some(TRACK), Some(Arc::new(map)), None));
        conductor
    }

    #[test]
    fn levels_ease_in_and_settle_when_paused() {
        let mut conductor = with_map(test_map());
        let first = conductor.step(DT, &playing_at(20.0)).music;
        assert!(first.has_map);
        assert!(
            first.drums > 0.0 && first.drums < 0.5,
            "eases in, not a jump"
        );
        let mut last = first;
        for _ in 0..120 {
            last = conductor.step(DT, &playing_at(20.0)).music;
        }
        assert!(last.drums > 0.95);
        // Pausing lets the layers fall away over a few frames.
        let mut paused = Frame {
            playing: false,
            ..playing_at(20.0)
        };
        let after = conductor.step(DT, &paused).music;
        assert!(after.drums > 0.5 && after.drums < last.drums);
        for _ in 0..240 {
            paused.position = 20.0;
            conductor.step(DT, &paused);
        }
        let settled = conductor.step(DT, &paused).music;
        assert!(settled.drums < 0.01);
        assert!(settled.release.abs() < 1e-6);
        // The section is still known while paused.
        assert_eq!(settled.section.unwrap().kind, SectionKind::Drop);
    }

    #[test]
    fn a_seek_reads_the_new_place_at_once() {
        let mut conductor = with_map(test_map());
        conductor.set_beats(Some(Box::new(structure())));
        let before = conductor.step(DT, &playing_at(5.0));
        assert_eq!(before.music.section.unwrap().kind, SectionKind::Breakdown);
        let after = conductor.step(DT, &playing_at(36.5));
        assert_eq!(after.music.section.unwrap().kind, SectionKind::Outro);
        assert_eq!(after.bar, Some(19));
        assert!((after.phase.unwrap() - 0.25).abs() < 1e-4);
    }

    #[test]
    fn a_new_track_eases_from_the_old_levels_and_falls_back_without_a_map() {
        let mut conductor = with_map(test_map());
        for _ in 0..120 {
            conductor.step(DT, &playing_at(20.0));
        }
        let before = conductor.step(DT, &playing_at(20.0)).music.drums;
        conductor.set_track(Some(TrackId(2)));
        conductor.set_beats(Some(Box::new(structure())));
        let state = conductor.step(DT, &playing_at(20.0)).music;
        assert!(!state.has_map);
        // The layers glide down instead of dipping to zero in one frame.
        assert!(state.drums > before * 0.85, "{} vs {before}", state.drums);
        assert!(state.drums < before);
        assert_eq!(state.section.unwrap().kind, SectionKind::Drop);
        let none = Conductor::default().step(DT, &playing_at(20.0)).music;
        assert!(none.section.is_none() && !none.has_map);
    }

    /// The drums level after 120 frames at 20 s, then `then`, then one frame.
    fn drums_after(mut then: impl FnMut(&mut Conductor)) -> (f32, f32) {
        let mut conductor = with_map(test_map());
        for _ in 0..120 {
            conductor.step(DT, &playing_at(20.0));
        }
        let before = conductor.step(DT, &playing_at(20.0)).music.drums;
        then(&mut conductor);
        (before, conductor.step(DT, &playing_at(20.0)).music.drums)
    }

    #[test]
    fn levels_dont_dip_when_the_same_map_is_sent_again() {
        let (before, after) = drums_after(|conductor| {
            let map = Arc::new(test_map());
            assert!(conductor.set_track_data(Some(TRACK), Some(map), None));
        });
        assert!(before > 0.95 && after > 0.95, "{before} then {after}");
    }

    #[test]
    fn levels_dont_dip_across_a_switch_between_visualizers() {
        // A switch changes who reads the conductor, and nothing in it.
        let (before, after) = drums_after(|_| {});
        assert!(after >= before - 1e-6);
    }

    #[test]
    fn a_late_answer_for_another_track_is_ignored() {
        let mut conductor = Conductor::default();
        conductor.set_track(Some(TrackId(1)));
        conductor.set_track(Some(TrackId(2)));
        let map = Some(Arc::new(test_map()));
        assert!(!conductor.set_track_data(Some(TrackId(1)), map.clone(), None));
        assert!(!conductor.has_map());
        // Changing track forgets the old one's map until the new one's arrives.
        assert!(conductor.set_track_data(Some(TrackId(2)), map, None));
        assert!(conductor.has_map());
        conductor.set_track(Some(TrackId(3)));
        assert!(!conductor.has_map());
    }

    #[test]
    fn the_loudness_audit_seeds_the_level_and_survives_the_track_starting() {
        let frame = |lufs| Frame {
            momentary_lufs: lufs,
            ..playing_at(10.0)
        };
        let run = |reference: Option<LoudnessReference>| {
            let mut conductor = Conductor::default();
            conductor.set_track(Some(TRACK));
            conductor.set_track_data(Some(TRACK), None, reference);
            for _ in 0..30 {
                conductor.step(DT, &frame(-10.0));
            }
            conductor.levels().loudness
        };
        let audited = run(Some(LoudnessReference {
            integrated_lufs: -10.0,
            range_lu: 6.0,
        }));
        // Without the audit, a loud master reads as the top of its own range
        // only after it has learned that range.
        let unaudited = run(None);
        assert!(audited > 0.2, "{audited}");
        assert!(
            (audited - unaudited).abs() > 0.02,
            "{audited} vs {unaudited}"
        );
    }

    #[test]
    fn the_levels_carry_over_with_the_events() {
        let mut conductor = with_map(test_map());
        for _ in 0..300 {
            conductor.step(DT, &playing_at(20.0));
        }
        let loud = conductor.levels().loudness;
        // A moment is only a view: reading it changes nothing.
        let frame = playing_at(20.0);
        let beat = conductor.beat_at(20.0);
        let moment = conductor.moment(&frame, &beat);
        assert!((moment.levels.loudness - loud).abs() < 1e-9);
        assert_eq!(beat.music.section.unwrap().kind, SectionKind::Drop);
        let again = conductor.beat_at(20.0);
        assert_eq!(again, beat);
    }

    #[test]
    fn the_palette_glides_to_the_section_and_leans_into_the_next() {
        let mut conductor = with_map(test_map());
        conductor.set_beats(Some(Box::new(structure())));
        let first = conductor.step(DT, &playing_at(5.0)).music.palette;
        // Starts on the default and glides toward the intro's colors.
        let intro = Palette::of(SectionKind::Intro);
        assert!((first.intensity - Palette::default().intensity).abs() < 0.02);
        for _ in 0..600 {
            conductor.step(DT, &playing_at(5.0));
        }
        let settled = conductor.step(DT, &playing_at(5.0)).music.palette;
        assert!((settled.intensity - intro.intensity).abs() < 0.01);
        assert!((settled.primary[2] - intro.primary[2]).abs() < 0.02);
        // In the last bar before the drop, it leans toward the drop's.
        let mut leaning = settled;
        for _ in 0..600 {
            leaning = conductor.step(DT, &playing_at(15.9)).music.palette;
        }
        let drop = Palette::of(SectionKind::Drop);
        assert!(leaning.intensity > intro.intensity + 0.05);
        assert!(leaning.intensity < drop.intensity);
    }

    #[test]
    fn the_shared_events_stay_warm_while_the_music_plays() {
        let mut conductor = Conductor::default();
        conductor.set_beats(Some(Box::new(structure())));
        let loud = |position| Frame {
            sub_bass: 0.9,
            momentary_lufs: -8.0,
            ..playing_at(position)
        };
        for step in 0..600 {
            conductor.step(DT, &loud(step as f32 * DT));
        }
        assert!(conductor.events().drive > 0.5);
    }
}
