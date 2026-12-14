//! Quick Double audio DSP: bounded drop-window decoding, time-stretching,
//! `< 150 Hz` kick micro-alignment, 3-band Linkwitz-Riley (LR4) isolator EQ,
//! drop loudness leveling, soft-knee master limiting, and [`DoubleMixer`].
//!
//! Pure library/compatibility planning lives in `overtone-core::quick_double`;
//! this module has no dependency on `overtone-library` or `overtone-sync-*`.

pub mod align;
pub mod dsp;
pub mod mixer;
pub mod stretch;
pub mod window;

pub use align::{MAX_MICRO_ALIGN_MS, micro_align_offset_ms};
pub use dsp::{
    DeckGains, LOW_MID_CROSSOVER_HZ, MAX_TRIM_BOOST_DB, MAX_TRIM_CUT_DB, MID_HIGH_CROSSOVER_HZ,
    SoftLimiter, TARGET_DROP_LUFS, ThreeBandIsolator, db_to_linear, measure_window_lufs,
    trim_db_for_lufs,
};
pub use mixer::{
    CANONICAL_SAMPLE_RATE, DoubleDeckAudio, DoubleMixer, DoubleSession, VOCAL_ACTIVE_THRESHOLD,
};
pub use stretch::{RubatoVarispeedStretcher, SignalsmithStretcher, TimeStretcher, stretch_window};
pub use window::{DecodedWindow, decode_deck_window};
