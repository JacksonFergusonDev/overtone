//! The headless Overtone server.
//!
//! One process owns a music library on an always-on machine, keeps it scanned
//! and audited, and serves the companion API (`overtone-companion`) to phones.
//! The scan, audit and sync logic lives in `overtone-core` and
//! `overtone-companion`; this crate only wires it together: configuration,
//! the scheduler, signal handling and logging.
//!
//! # What the server never does
//!
//! It never modifies, overwrites, moves or deletes an audio file. The scanner
//! and the audit open audio read-only, the companion server only streams it,
//! and everything the server writes (its database, the transcode cache) lives
//! in the state directory. [`ServerConfig::prepare`] refuses a state directory
//! that overlaps a music folder, because the transcode cache deletes its own
//! files to stay within its size limit.

mod config;
mod maintenance;
mod runtime;

pub mod pairing;

pub mod logging;

pub use config::{DEFAULT_BIND, Prepared, ServerConfig, ServerError};
pub use maintenance::{PassReport, run_pass};
pub use overtone_companion::PairingPayload;
pub use runtime::RunningServer;
