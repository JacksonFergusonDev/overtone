//! Key/BPM analysis spike: runs stratum-dsp, Beat This!, libkeyfinder,
//! qm-dsp, and aubio on the same decoded audio, and dumps DJ-app ground
//! truth (Serato 4 master.sqlite, Rekordbox master.db) for the same files.
//!
//!   keybpm-spike truth <serato master.sqlite copy> <rekordbox master.db copy> <music root>
//!   keybpm-spike analyze <music root> <models dir> <threads> [limit]
//!
//! Both print JSON lines to stdout.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use beat_this::{BeatThis, RtenRuntime, Runtime};

use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

const SR: u32 = 44_100;
const AUDIO_EXT: &[&str] = &["mp3", "flac", "m4a", "wav", "aiff", "aif"];

unsafe extern "C" {
    fn kf_key(mono: *const f32, n: usize, sr: u32) -> i32;
    fn qm_key(mono: *const f32, n: usize, sr: u32) -> i32;
    fn qm_beats(mono: *const f32, n: usize, sr: u32, out: *mut f64, cap: usize) -> usize;
    fn aubio_beats(
        mono: *const f32,
        n: usize,
        sr: u32,
        out: *mut f64,
        cap: usize,
        bpm: *mut f64,
    ) -> usize;
}

fn audio_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(|x| AUDIO_EXT.contains(&x.to_ascii_lowercase().as_str()))
                && !p.file_name().unwrap().to_string_lossy().starts_with("._")
            {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn nfc(s: &str) -> String {
    s.nfc().collect()
}

fn rel(root: &Path, p: &Path) -> String {
    nfc(&p.strip_prefix(root).unwrap().to_string_lossy())
}

/// Finds the DJ-app path that ends with `/<rel>`; ambiguous matches are dropped.
fn match_suffix<'a, T>(by_name: &'a HashMap<String, Vec<(String, T)>>, rel: &str) -> Option<&'a T> {
    let name = rel.rsplit('/').next().unwrap();
    let cands = by_name.get(name)?;
    let suffix = format!("/{rel}");
    let hits: Vec<_> = cands.iter().filter(|(p, _)| p.ends_with(&suffix)).collect();
    if hits.len() == 1 {
        Some(&hits[0].1)
    } else {
        None
    }
}

fn index<T>(rows: impl IntoIterator<Item = (String, T)>) -> HashMap<String, Vec<(String, T)>> {
    let mut m: HashMap<String, Vec<(String, T)>> = HashMap::new();
    for (p, v) in rows {
        let p = nfc(&p);
        let name = p.rsplit('/').next().unwrap().to_string();
        m.entry(name).or_default().push((p, v));
    }
    m
}

fn key_json(text: Option<&str>) -> Value {
    match text.and_then(overtone_model::MusicalKey::parse) {
        Some(k) => json!({"pc": k.pitch, "minor": k.minor}),
        None => Value::Null,
    }
}

fn truth(serato: &Path, rekordbox: &Path, root: &Path) {
    let s = overtone_sync_serato::library::read_master_sqlite(serato).expect("serato");
    let s_idx = index(
        s.into_iter()
            .map(|r| (r.path.to_string_lossy().into_owned(), (r.bpm, r.key))),
    );
    let db = overtone_sync_rekordbox::master_db::MasterDb::open(rekordbox).expect("rekordbox");
    let r = db.key_bpm_by_path().expect("rekordbox rows");
    eprintln!("rekordbox rows: {}", r.len());
    // Serato vs Rekordbox on every file both libraries know (by path or by
    // file name when the name is unique in both), whatever folder it is in.
    {
        let names = |it: Vec<String>| {
            let mut m: HashMap<String, usize> = HashMap::new();
            for p in it {
                *m.entry(nfc(p.rsplit('/').next().unwrap())).or_default() += 1;
            }
            m
        };
        let sn = names(s_idx.values().flatten().map(|(p, _)| p.clone()).collect());
        let rn = names(r.keys().cloned().collect());
        for (p, (rb, rk)) in &r {
            let name = nfc(p.rsplit('/').next().unwrap());
            if sn.get(&name) != Some(&1) || rn.get(&name) != Some(&1) {
                continue;
            }
            let (sb, sk) = &s_idx[&name][0].1;
            eprintln!(
                "OVERLAP\t{name}\tserato\t{sb:?}\t{sk:?}\trekordbox\t{rb:?}\t{rk:?}\tsame_key={}",
                sk.as_deref().and_then(overtone_model::MusicalKey::parse)
                    == rk.as_deref().and_then(overtone_model::MusicalKey::parse)
            );
        }
    }
    let r_idx = index(r.into_iter());
    let mut out = std::io::stdout().lock();
    for p in audio_files(root) {
        let rel = rel(root, &p);
        let s = match_suffix(&s_idx, &rel);
        let r = match_suffix(&r_idx, &rel);
        let line = json!({
            "rel": rel,
            "serato_bpm": s.and_then(|v| v.0),
            "serato_key_text": s.and_then(|v| v.1.clone()),
            "serato_key": key_json(s.and_then(|v| v.1.as_deref())),
            "rb_bpm": r.and_then(|v| v.0),
            "rb_key_text": r.and_then(|v| v.1.clone()),
            "rb_key": key_json(r.and_then(|v| v.1.as_deref())),
        });
        writeln!(out, "{line}").unwrap();
    }
}

/// Decodes to mono f32 at 44.1 kHz with ffmpeg (the same input for every candidate).
fn decode(p: &Path) -> Option<Vec<f32>> {
    let mut child = Command::new("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(p)
        .args(["-vn", "-ac", "1", "-ar", "44100", "-f", "f32le", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let mut bytes = Vec::new();
    child.stdout.take()?.read_to_end(&mut bytes).ok()?;
    child.wait().ok()?;
    if bytes.len() < 4 * SR as usize {
        return None;
    }
    Some(
        bytes
            .chunks_exact(4)
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
    )
}

/// BPM from beat times, two ways: `median` is 60 / median interval (what
/// overtone-audio's `estimate_bpm` does), `mean` is 60 / mean of the
/// intervals within 10% of the median, which averages out frame quantization.
fn median_bpm(beats: &[f64]) -> Option<Value> {
    let mut iv: Vec<f64> = beats
        .windows(2)
        .map(|w| w[1] - w[0])
        .filter(|d| *d > 0.0)
        .collect();
    if iv.len() < 4 {
        return None;
    }
    iv.sort_by(f64::total_cmp);
    let med = iv[iv.len() / 2];
    let kept: Vec<f64> = iv
        .iter()
        .copied()
        .filter(|d| (d - med).abs() <= 0.1 * med)
        .collect();
    let mean = kept.iter().sum::<f64>() / kept.len() as f64;
    Some(json!({"median": 60.0 / med, "mean": 60.0 / mean}))
}

fn kf_to_key(k: i32) -> Value {
    if !(0..24).contains(&k) {
        return Value::Null;
    }
    // 0 = A major, 1 = A minor, 2 = Bb major, ...
    json!({"pc": (9 + k / 2) % 12, "minor": k % 2 == 1})
}

fn qm_to_key(k: i32) -> Value {
    match k {
        1..=12 => json!({"pc": k - 1, "minor": false}),
        13..=24 => json!({"pc": k - 13, "minor": true}),
        _ => Value::Null,
    }
}

type BtModel = <RtenRuntime as Runtime>::Model;
thread_local! {
    static BT: RefCell<Option<BeatThis<BtModel>>> = const { RefCell::new(None) };
}

fn timed<T>(f: impl FnOnce() -> T) -> (T, f64) {
    let t = Instant::now();
    let v = f();
    (v, t.elapsed().as_secs_f64() * 1000.0)
}

fn analyze_one(root: &Path, models: &Path, p: &Path) -> Value {
    let rel = rel(root, p);
    let (audio, decode_ms) = timed(|| decode(p));
    let Some(x) = audio else {
        return json!({"rel": rel, "error": "decode"});
    };
    let n = x.len();
    let dur = n as f64 / f64::from(SR);

    let slow = std::env::var_os("SKIP_SLOW").is_none();
    let (stratum, stratum_ms) = timed(|| {
        if !slow {
            return None;
        }
        stratum_dsp::analyze_audio(&x, SR, &stratum_dsp::AnalysisConfig::default()).ok()
    });
    let stratum = stratum.map(|r| {
        let key = match r.key {
            Some(stratum_dsp::Key::Major(pc)) => json!({"pc": pc % 12, "minor": false}),
            Some(stratum_dsp::Key::Minor(pc)) => json!({"pc": pc % 12, "minor": true}),
            _ => serde_json::Value::Null,
        };
        json!({"bpm": r.bpm, "bpm_conf": r.bpm_confidence, "key": key, "key_conf": r.key_confidence})
    });

    let (kf, kf_ms) = timed(|| unsafe { kf_key(x.as_ptr(), n, SR) });
    let (qmk, qmk_ms) = timed(|| unsafe { qm_key(x.as_ptr(), n, SR) });
    let mut buf = vec![0.0f64; 4096];
    let (qmb, qmb_ms) = timed(|| {
        let m = unsafe { qm_beats(x.as_ptr(), n, SR, buf.as_mut_ptr(), buf.len()) };
        median_bpm(&buf[..m])
    });
    let mut aubio_raw = 0.0f64;
    let (ab, ab_ms) = timed(|| {
        let m = unsafe {
            aubio_beats(
                x.as_ptr(),
                n,
                SR,
                buf.as_mut_ptr(),
                buf.len(),
                &raw mut aubio_raw,
            )
        };
        median_bpm(&buf[..m])
    });
    // SKIP_BEAT=1 leaves out Beat This! (the slowest step) but keeps stratum-dsp.
    let skip_beat = std::env::var_os("SKIP_BEAT").is_some();
    let (bt, bt_ms) = timed(|| {
        if !slow || skip_beat {
            return None;
        }
        // Take the model out of the slot while it runs: rten's own rayon work
        // can steal another track onto this thread, which then loads its own.
        let mut bt = BT.with(|cell| cell.borrow_mut().take()).or_else(|| {
            BeatThis::new(
                &RtenRuntime,
                &models.join("mel_spectrogram.onnx"),
                &models.join("beat_this_small.onnx"),
            )
            .ok()
        })?;
        let a = bt.analyze_audio(&x, SR).ok();
        BT.with(|cell| *cell.borrow_mut() = Some(bt));
        let beats: Vec<f64> = a?.beats.iter().map(|b| f64::from(*b)).collect();
        median_bpm(&beats)
    });

    json!({
        "rel": rel,
        "duration_s": dur,
        "decode_ms": decode_ms,
        "stratum": stratum, "stratum_ms": stratum_ms,
        "keyfinder_key": kf_to_key(kf), "keyfinder_ms": kf_ms,
        "qm_key": qm_to_key(qmk), "qm_key_ms": qmk_ms,
        "qm_bpm": qmb, "qm_bpm_ms": qmb_ms,
        "aubio_bpm": ab, "aubio_bpm_raw": aubio_raw, "aubio_ms": ab_ms,
        "beatthis_bpm": bt, "beatthis_ms": bt_ms,
    })
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        // One key text per stdin line -> one parsed key (or null) per line.
        Some("parse-keys") => {
            let mut s = String::new();
            std::io::stdin().read_to_string(&mut s).unwrap();
            for line in s.lines() {
                println!("{}", key_json(Some(line)));
            }
        }
        Some("truth") => truth(
            Path::new(&args[2]),
            Path::new(&args[3]),
            Path::new(&args[4]),
        ),
        Some("analyze") => {
            let root = PathBuf::from(&args[2]);
            let models = PathBuf::from(&args[3]);
            let threads: usize = args[4].parse().unwrap();
            let mut files = audio_files(&root);
            if let Some(limit) = args.get(5) {
                let limit: usize = limit.parse().unwrap();
                // Evenly spaced subset so every folder is represented.
                let step = (files.len() / limit).max(1);
                files = files.into_iter().step_by(step).take(limit).collect();
            }
            // Plain threads, not rayon, so rten's rayon work can't run another
            // track inside a timed section.
            let out = std::sync::Mutex::new(std::io::stdout());
            let next = std::sync::atomic::AtomicUsize::new(0);
            let total = files.len();
            std::thread::scope(|s| {
                for _ in 0..threads {
                    s.spawn(|| {
                        loop {
                            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(p) = files.get(i) else { break };
                            let v = analyze_one(&root, &models, p);
                            let mut o = out.lock().unwrap();
                            writeln!(o, "{v}").unwrap();
                            o.flush().unwrap();
                            if (i + 1) % 25 == 0 {
                                eprintln!("{}/{total}", i + 1);
                            }
                        }
                    });
                }
            });
        }
        _ => eprintln!("usage: see module docs"),
    }
}
