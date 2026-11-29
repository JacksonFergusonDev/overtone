//! Cost of finding ffmpeg, as each analysis, export, or conversion does.
//! `cargo run --release -p overtone-ffmpeg --example locate_bench`
use std::time::Instant;

use overtone_ffmpeg::Ffmpeg;

fn main() {
    const CALLS: u32 = 20;
    let start = Instant::now();
    let first = Ffmpeg::locate().expect("ffmpeg");
    let first_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    for _ in 1..CALLS {
        let again = Ffmpeg::locate().expect("ffmpeg");
        assert_eq!(again.path(), first.path());
    }
    let rest_ms = start.elapsed().as_secs_f64() * 1000.0 / f64::from(CALLS - 1);
    println!("first locate {first_ms:.1} ms | later locates {rest_ms:.2} ms each");
}
