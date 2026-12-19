//! Throwaway measurements of notify 9 and notify-debouncer-full on macOS
//! (FSEvents). Everything happens inside a fresh temporary directory.
//!
//! usage: [WATCH_DIR=/Volumes/Drive/scratch] watch_spike [latency|storm|clone|rename|debounced]...
//! (default: all)

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use notify::event::{ModifyKind, RenameMode};
use notify::{Event, EventKind, RecursiveMode, Watcher};
use notify_debouncer_full::new_debouncer;
use tempfile::TempDir;

/// A fresh temporary folder, under `$WATCH_DIR` when set (an external drive or
/// a network share to try), else the system temporary folder.
fn scratch() -> TempDir {
    match std::env::var_os("WATCH_DIR") {
        Some(dir) => TempDir::new_in(dir).expect("tempdir in WATCH_DIR"),
        None => TempDir::new().expect("tempdir"),
    }
}

fn kind_name(kind: &EventKind) -> String {
    match kind {
        EventKind::Create(_) => "create".into(),
        EventKind::Remove(_) => "remove".into(),
        EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => "rename-both".into(),
        EventKind::Modify(ModifyKind::Name(m)) => format!("rename-{m:?}"),
        EventKind::Modify(ModifyKind::Data(_)) => "modify-data".into(),
        EventKind::Modify(ModifyKind::Metadata(_)) => "modify-meta".into(),
        EventKind::Modify(_) => "modify-other".into(),
        EventKind::Other => "other(rescan?)".into(),
        EventKind::Access(_) => "access".into(),
        EventKind::Any => "any".into(),
    }
}

fn setup() -> (TempDir, PathBuf, notify::RecommendedWatcher, Receiver<notify::Result<Event>>) {
    let dir = scratch();
    let root = dir.path().canonicalize().expect("canonical");
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(tx).expect("watcher");
    watcher.watch(&root, RecursiveMode::Recursive).expect("watch");
    // FSEvents can replay history from just before the stream started.
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}
    (dir, root, watcher, rx)
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

fn latency() {
    let (_dir, root, _w, rx) = setup();
    let mut ms = Vec::new();
    for i in 0..60 {
        let path = root.join(format!("track-{i}.flac"));
        let start = Instant::now();
        fs::write(&path, b"x").unwrap();
        loop {
            match rx.recv_timeout(Duration::from_secs(5)) {
                Ok(Ok(ev)) if ev.paths.contains(&path) => {
                    ms.push(start.elapsed().as_secs_f64() * 1000.0);
                    break;
                }
                Ok(_) => {}
                Err(_) => {
                    println!("latency: timed out on {i}");
                    break;
                }
            }
        }
        std::thread::sleep(Duration::from_millis(150));
        while rx.try_recv().is_ok() {}
    }
    ms.sort_by(f64::total_cmp);
    println!(
        "latency (create -> first event naming the path), n={}: min {:.1} ms, median {:.1}, p95 {:.1}, max {:.1}",
        ms.len(), ms[0], percentile(&ms, 0.5), percentile(&ms, 0.95), ms[ms.len() - 1]
    );
}

/// Drains events until `quiet` passes with none. Returns (events, kinds, paths seen, last-event time).
fn drain(rx: &Receiver<notify::Result<Event>>, start: Instant, quiet: Duration) -> (usize, BTreeMap<String, usize>, HashSet<PathBuf>, f64, usize) {
    let mut count = 0;
    let mut kinds = BTreeMap::new();
    let mut seen = HashSet::new();
    let mut last = 0.0;
    let mut errors = 0;
    loop {
        match rx.recv_timeout(quiet) {
            Ok(Ok(ev)) => {
                count += 1;
                *kinds.entry(kind_name(&ev.kind)).or_insert(0) += 1;
                if ev.need_rescan() { *kinds.entry("NEED_RESCAN flag".into()).or_insert(0) += 1; }
                for p in ev.paths { seen.insert(p); }
                last = start.elapsed().as_secs_f64();
            }
            Ok(Err(_)) => errors += 1,
            Err(_) => break,
        }
    }
    (count, kinds, seen, last, errors)
}

fn storm() {
    let (_dir, root, _w, rx) = setup();
    let files = 5000;
    let start = Instant::now();
    let mut expected = HashSet::new();
    for d in 0..50 {
        let sub = root.join(format!("dir{d}"));
        fs::create_dir(&sub).unwrap();
        for f in 0..(files / 50) {
            let p = sub.join(format!("t{f}.flac"));
            fs::write(&p, vec![0u8; 4096]).unwrap();
            expected.insert(p);
        }
    }
    let write_s = start.elapsed().as_secs_f64();
    let (count, kinds, seen, last, errors) = drain(&rx, start, Duration::from_secs(2));
    let missing = expected.iter().filter(|p| !seen.contains(*p)).count();
    println!("storm: {files} files in 50 dirs written in {write_s:.2}s; {count} events ({errors} errors), last at {last:.2}s, paths missing from events: {missing}");
    println!("  kinds: {kinds:?}");
}

fn clone_burst() {
    let (_dir, root, _w, rx) = setup();
    // Build a source tree outside the watched folder, then `cp -c` it in.
    let src_dir = scratch();
    let src = src_dir.path().join("lib");
    fs::create_dir(&src).unwrap();
    for d in 0..20 {
        let sub = src.join(format!("d{d}"));
        fs::create_dir(&sub).unwrap();
        for f in 0..100 {
            fs::write(sub.join(format!("t{f}.flac")), vec![1u8; 200_000]).unwrap();
        }
    }
    let start = Instant::now();
    let status = Command::new("cp").args(["-c", "-R"]).arg(&src).arg(root.join("clone")).status().unwrap();
    let cp_s = start.elapsed().as_secs_f64();
    let (count, kinds, seen, last, _) = drain(&rx, start, Duration::from_secs(2));
    let clones = seen.iter().filter(|p| p.extension().is_some_and(|e| e == "flac")).count();
    println!("clone: cp -c -R of 2000 files ok={} in {cp_s:.2}s; {count} events, last at {last:.2}s, distinct .flac paths seen {clones}/2000", status.success());
    println!("  kinds: {kinds:?}");
}

fn rename() {
    let (_dir, root, _w, rx) = setup();
    let a = root.join("a.flac");
    let b = root.join("b.flac");
    let sub = root.join("sub");
    fs::write(&a, b"x").unwrap();
    fs::create_dir(&sub).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    let show = |label: &str, rx: &Receiver<notify::Result<Event>>| {
        std::thread::sleep(Duration::from_millis(600));
        let mut lines = Vec::new();
        while let Ok(Ok(ev)) = rx.try_recv() {
            let names: Vec<_> = ev.paths.iter().map(|p| p.strip_prefix(&root).unwrap_or(p).display().to_string()).collect();
            lines.push(format!("{} {:?} tracker={:?}", kind_name(&ev.kind), names, ev.tracker()));
        }
        println!("{label}:");
        for l in lines { println!("    {l}"); }
    };
    fs::rename(&a, &b).unwrap();
    show("rename a -> b (same dir)", &rx);
    fs::rename(&b, sub.join("b.flac")).unwrap();
    show("move b into sub/", &rx);
    fs::remove_file(sub.join("b.flac")).unwrap();
    show("delete sub/b.flac", &rx);
    fs::write(sub.join("c.flac"), b"y").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    fs::remove_dir_all(&sub).unwrap();
    show("remove_dir_all sub/ (one file inside)", &rx);
    // Atomic replace: write temp then rename over the original, like Overtone's tag writes.
    let t = root.join("t.flac");
    fs::write(&t, b"1").unwrap();
    std::thread::sleep(Duration::from_millis(500));
    while rx.try_recv().is_ok() {}
    fs::write(root.join("t.flac.tmp"), b"2").unwrap();
    fs::rename(root.join("t.flac.tmp"), &t).unwrap();
    show("atomic replace (temp file renamed over t.flac)", &rx);
}

fn debounced() {
    let dir = scratch();
    let root = dir.path().canonicalize().unwrap();
    let (tx, rx) = mpsc::channel();
    let mut deb = new_debouncer(Duration::from_millis(500), None, tx).expect("debouncer");
    deb.watch(&root, RecursiveMode::Recursive).expect("watch");
    std::thread::sleep(Duration::from_millis(300));
    while rx.try_recv().is_ok() {}
    let collect = |label: &str, rx: &Receiver<notify_debouncer_full::DebounceEventResult>, wait: Duration| {
        let mut kinds: BTreeMap<String, usize> = BTreeMap::new();
        let mut batches = 0;
        let mut paths = HashSet::new();
        let mut renames = Vec::new();
        let start = Instant::now();
        let mut last = 0.0;
        while let Ok(res) = rx.recv_timeout(wait) {
            let Ok(events) = res else { continue };
            batches += 1;
            last = start.elapsed().as_secs_f64();
            for e in events {
                *kinds.entry(kind_name(&e.kind)).or_insert(0) += 1;
                if matches!(e.kind, EventKind::Modify(ModifyKind::Name(RenameMode::Both))) { renames.push(e.paths.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>()); }
                paths.extend(e.paths.clone());
            }
        }
        println!("{label}: {batches} batches, {} distinct paths, last batch at {last:.2}s (after wait started)", paths.len());
        println!("  kinds: {kinds:?}");
        if !renames.is_empty() { println!("  stitched renames: {renames:?}"); }
    };
    for d in 0..50 {
        let sub = root.join(format!("dir{d}"));
        fs::create_dir(&sub).unwrap();
        for f in 0..100 { fs::write(sub.join(format!("t{f}.flac")), b"x").unwrap(); }
    }
    collect("debounced storm (5000 files)", &rx, Duration::from_secs(2));
    fs::rename(root.join("dir0/t0.flac"), root.join("dir1/moved.flac")).unwrap();
    collect("debounced rename across dirs", &rx, Duration::from_secs(2));
    // Many writes to one file within the window collapse to one event.
    for i in 0..50 { fs::write(root.join("hot.flac"), vec![0u8; i + 1]).unwrap(); }
    collect("debounced 50 rapid writes to one file", &rx, Duration::from_secs(2));
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let all = args.is_empty();
    let want = |n: &str| all || args.iter().any(|a| a == n);
    let _ = Path::new("");
    if want("latency") { latency(); }
    if want("storm") { storm(); }
    if want("clone") { clone_burst(); }
    if want("rename") { rename(); }
    if want("debounced") { debounced(); }
}
