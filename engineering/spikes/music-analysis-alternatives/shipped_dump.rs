//! Prints `analyze_beat_structure` as JSON: what Linux and Windows get today.
//! Copy to crates/audio/examples/segment_dump.rs, then
//! `cargo build --release -p overtone-audio --example segment_dump` and run
//! `segment_dump <track> <model dir>` per track. Not part of the build.

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (path, models) = (args.next().ok_or("path")?, args.next().ok_or("models")?);
    let s = overtone_audio::analysis::beats::analyze_beat_structure(path.as_ref(), models.as_ref())?;
    println!("{}", serde_json::to_string(&s)?);
    Ok(())
}
