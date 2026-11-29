//! Runs the import check over a folder and tallies findings, for
//! calibrating rules against a real library (read-only).
//!
//! `cargo run --release -p overtone-audio --example import_check_corpus -- local/music`
//!
//! With `--repair-into <dir>`, every repairable file is cloned (`cp -c`)
//! into `<dir>` and repaired there, to check repairs on real files. The
//! originals are only read.

use std::collections::BTreeMap;
use std::time::Instant;

use overtone_audio::import_check::check_file;
use rayon::prelude::*;
use walkdir::WalkDir;

fn main() {
    let root = std::env::args()
        .nth(1)
        .expect("usage: import_check_corpus <folder>");
    let verbose = std::env::args().any(|a| a == "-v");
    let files: Vec<_> = WalkDir::new(&root)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|x| x.to_str())
                .is_some_and(overtone_model::is_audio_extension)
        })
        .map(walkdir::DirEntry::into_path)
        .collect();
    let repair_dir = std::env::args()
        .skip_while(|a| a != "--repair-into")
        .nth(1)
        .map(std::path::PathBuf::from);
    let started = Instant::now();
    let results: Vec<_> = files.par_iter().map(|p| (p, check_file(p))).collect();
    let elapsed = started.elapsed();
    let mut tally: BTreeMap<&str, usize> = BTreeMap::new();
    let mut flagged = 0;
    for (path, result) in &results {
        match result {
            Ok(findings) if findings.is_empty() => {}
            Ok(findings) => {
                flagged += 1;
                for f in findings {
                    *tally.entry(f.issue.as_str()).or_default() += 1;
                    if verbose {
                        println!("{}\t{}\t{}", f.issue.as_str(), path.display(), f.detail);
                    }
                }
            }
            Err(err) => println!("error\t{}\t{err}", path.display()),
        }
    }
    if let Some(dir) = &repair_dir {
        let (mut ok, mut failed) = (0, 0);
        for (path, result) in &results {
            if !result
                .as_ref()
                .is_ok_and(|f| f.iter().any(|f| f.repairable))
            {
                continue;
            }
            let clone = dir.join(format!(
                "{ok}-{failed}-{}",
                path.file_name().unwrap().to_string_lossy()
            ));
            let status = std::process::Command::new("cp")
                .arg("-c")
                .arg(path)
                .arg(&clone)
                .status();
            assert!(
                status.is_ok_and(|s| s.success()),
                "clone {}",
                path.display()
            );
            let outcome =
                overtone_audio::import_check::repair::plan_repair(&clone).and_then(|plan| {
                    let plan = plan.expect("repairable");
                    overtone_audio::import_check::repair::write_repair(
                        overtone_fs::ProtectedRoots::global(),
                        &plan,
                    )
                    .map(|()| plan)
                });
            match outcome {
                Ok(plan) => {
                    ok += 1;
                    println!("repaired\t{}\t{:?}", path.display(), plan.fixes);
                }
                Err(err) => {
                    failed += 1;
                    println!("repair failed\t{}\t{err}", path.display());
                }
            }
        }
        println!("{ok} repaired, {failed} failed");
    }
    println!(
        "{} files, {flagged} with findings, {:.1} s",
        files.len(),
        elapsed.as_secs_f64()
    );
    for (issue, n) in tally {
        println!("{n:6}  {issue}");
    }
}
