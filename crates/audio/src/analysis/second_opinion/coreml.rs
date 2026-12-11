//! The Core ML backend: lossprint's network converted to an fp16 ML Program
//! by `scripts/convert-lossprint-coreml.py`, embedded in the binary, and run
//! on whichever of CPU, GPU, and Neural Engine Core ML picks.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use overtone_coreml::{ComputeUnits, Model};

use super::WindowScore;
use super::front_end::{CHANNELS, N_BINS};

/// Frame counts the model accepts: a full 14.5 s window in the 44.1 kHz
/// family and in the 48 kHz family. Other windows go to tract.
pub const FRAME_COUNTS: [usize; 2] = [1245, 1356];

const INPUT: &str = "spectrogram";
const OUTPUTS: [&str; 3] = [
    "transcode_probability",
    "family_probability",
    "bitrate_kbps",
];

/// The compiled models' own files; their SHA-256 digests are in
/// `models/SHA256SUMS`.
macro_rules! model_files {
    ($frames:literal) => {
        [
            model_file!($frames, "coremldata.bin"),
            model_file!($frames, "metadata.json"),
            model_file!($frames, "model.mil"),
            model_file!($frames, "analytics/coremldata.bin"),
            // Both models have the same weights, embedded once
            // (`model_weights_are_shared` checks).
            ("weights/weight.bin", WEIGHTS),
        ]
    };
}

macro_rules! model_file {
    ($frames:literal, $name:literal) => {
        (
            $name,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/models/lossprint-",
                $frames,
                ".mlmodelc/",
                $name
            ))
            .as_slice(),
        )
    };
}

const WEIGHTS: &[u8] = include_bytes!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/models/lossprint-1245.mlmodelc/weights/weight.bin"
));

type Files = [(&'static str, &'static [u8]); 5];

const MODELS: [(usize, Files); 2] = [
    (FRAME_COUNTS[0], model_files!("1245")),
    (FRAME_COUNTS[1], model_files!("1356")),
];

/// One fixed-shape model per frame count: a model with two enumerated
/// shapes converts, but Core ML then keeps it off the Neural Engine.
pub struct Models([(usize, Model); 2]);

impl Models {
    pub fn get(&self, frames: usize) -> Option<&Model> {
        self.0
            .iter()
            .find(|(count, _)| *count == frames)
            .map(|(_, model)| model)
    }
}

/// The shared models, loaded on first use. `None` when Core ML couldn't
/// load them, and the caller falls back to tract.
pub fn models() -> Option<&'static Models> {
    static MODELS: OnceLock<Option<Models>> = OnceLock::new();
    MODELS
        .get_or_init(|| match load(ComputeUnits::All) {
            Ok(models) => Some(models),
            Err(error) => {
                log::warn!("Core ML model unavailable, using tract: {error}");
                None
            }
        })
        .as_ref()
}

/// Loads fresh copies of the models on `units`, for benchmarks.
pub fn load(units: ComputeUnits) -> Result<Models, Box<dyn std::error::Error>> {
    let [(a, a_files), (b, b_files)] = &MODELS;
    Ok(Models([
        (*a, Model::load(&install(a_files)?, units)?),
        (*b, Model::load(&install(b_files)?, units)?),
    ]))
}

/// Writes an embedded model to a folder named for its content in the
/// temporary directory, once per model version, and returns that folder.
/// Core ML loads compiled models only from disk.
///
/// Several processes (the app and `ot`) may install at once. Each writes its
/// own staging folder and renames it into place, so the folder is never
/// half written by an installer; it can only lose files to macOS's cleanup
/// of the temporary directory. A complete folder is never removed, so one
/// process can't delete the copy another has just installed and is loading.
fn install(files: &Files) -> io::Result<PathBuf> {
    install_in(&std::env::temp_dir(), files)
}

fn install_in(base: &Path, files: &Files) -> io::Result<PathBuf> {
    let mut hasher = blake3::Hasher::new();
    for (name, bytes) in files {
        hasher.update(name.as_bytes());
        hasher.update(bytes);
    }
    let tag = hasher.finalize().to_hex();
    let dir = base.join(format!("overtone-lossprint-{}.mlmodelc", &tag[..16]));
    if is_installed(&dir, files) {
        return Ok(dir);
    }
    let unique = |kind: &str| {
        base.join(format!(
            "overtone-lossprint-{}-{}.{kind}",
            &tag[..16],
            std::process::id()
        ))
    };
    let staging = unique("partial");
    let _ = std::fs::remove_dir_all(&staging);
    for (name, bytes) in files {
        let path = staging.join(name);
        std::fs::create_dir_all(path.parent().expect("model files sit in a folder"))?;
        std::fs::write(path, bytes)?;
    }
    for _ in 0..3 {
        match std::fs::rename(&staging, &dir) {
            Ok(()) => return Ok(dir),
            Err(error) => {
                if is_installed(&dir, files) {
                    // Another process installed it first.
                    let _ = std::fs::remove_dir_all(&staging);
                    return Ok(dir);
                }
                if !dir.exists() {
                    let _ = std::fs::remove_dir_all(&staging);
                    return Err(error);
                }
                // An incomplete copy that lost files to cleanup: move it
                // aside (a rename can't take a folder from under a load)
                // and try again.
                let stale = unique("stale");
                let _ = std::fs::remove_dir_all(&stale);
                if std::fs::rename(&dir, &stale).is_ok() {
                    let _ = std::fs::remove_dir_all(&stale);
                }
            }
        }
    }
    let _ = std::fs::remove_dir_all(&staging);
    if is_installed(&dir, files) {
        Ok(dir)
    } else {
        Err(io::Error::other(format!(
            "couldn't install the Core ML model in {}",
            dir.display()
        )))
    }
}

/// Whether `dir` holds exactly `files`. Reading them back costs a few
/// milliseconds once per process and catches a file that kept its size but
/// not its content.
fn is_installed(dir: &Path, files: &Files) -> bool {
    files
        .iter()
        .all(|(name, bytes)| std::fs::read(dir.join(name)).is_ok_and(|disk| disk == *bytes))
}

/// Scores one `[4, 1024, frames]` window on the model for `frames`, which
/// must be one of [`FRAME_COUNTS`].
pub fn run(
    models: &Models,
    window: &[f32],
    frames: usize,
) -> Result<WindowScore, overtone_coreml::Error> {
    let model = models
        .get(frames)
        .expect("frame count checked against FRAME_COUNTS");
    run_model(model, window, frames)
}

/// Scores one window on `model`, whose input must have `frames` frames.
pub fn run_model(
    model: &Model,
    window: &[f32],
    frames: usize,
) -> Result<WindowScore, overtone_coreml::Error> {
    let outputs = model.predict(INPUT, &[1, CHANNELS, N_BINS, frames], window, &OUTPUTS)?;
    let [transcode, families, bitrate] = outputs.as_slice() else {
        unreachable!("three outputs were requested");
    };
    let first = |values: &[f32], name: &str| {
        values
            .first()
            .copied()
            .ok_or_else(|| overtone_coreml::Error::MissingOutput(name.to_string()))
    };
    if families.len() != super::FAMILY_COUNT {
        return Err(overtone_coreml::Error::MissingOutput(
            OUTPUTS[1].to_string(),
        ));
    }
    Ok(WindowScore {
        transcode_probability: first(transcode, OUTPUTS[0])?,
        family_probabilities: std::array::from_fn(|index| families[index]),
        bitrate_kbps: first(bitrate, OUTPUTS[2])?,
    })
}

#[cfg(test)]
mod tests {
    use sha2::{Digest, Sha256};

    use super::*;

    /// The embedded files are the ones `scripts/convert-lossprint-coreml.py`
    /// produced and listed in `models/SHA256SUMS`.
    #[test]
    fn embedded_models_match_their_checksums() {
        let sums = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/models/SHA256SUMS"));
        let mut checked = 0;
        for (frames, files) in &MODELS {
            for (name, bytes) in files {
                let path = format!("lossprint-{frames}.mlmodelc/{name}");
                let digest: String = Sha256::digest(bytes)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect();
                let listed = sums
                    .lines()
                    .find_map(|line| line.strip_suffix(path.as_str()).map(str::trim_end))
                    .unwrap_or_else(|| panic!("{path} isn't in SHA256SUMS"));
                assert_eq!(
                    listed, digest,
                    "{path}: rerun scripts/convert-lossprint-coreml.py"
                );
                checked += 1;
            }
        }
        assert_eq!(
            checked,
            sums.lines().count(),
            "SHA256SUMS lists other files"
        );
    }

    #[test]
    fn install_reuses_a_complete_copy_and_replaces_an_incomplete_one() {
        let temp = tempfile::TempDir::new().expect("tempdir");
        let files = &MODELS[0].1;
        let dir = install_in(temp.path(), files).expect("install");
        assert!(is_installed(&dir, files));
        assert_eq!(install_in(temp.path(), files).expect("reinstall"), dir);

        // macOS's cleanup removed one file: the copy is replaced whole.
        std::fs::remove_file(dir.join("metadata.json")).expect("remove");
        assert!(!is_installed(&dir, files));
        assert_eq!(install_in(temp.path(), files).expect("repair"), dir);
        assert!(is_installed(&dir, files));
        // Nothing but the installed model is left behind.
        assert_eq!(std::fs::read_dir(temp.path()).expect("list").count(), 1);
    }

    #[test]
    fn model_weights_are_shared() {
        let other = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/models/lossprint-1356.mlmodelc/weights/weight.bin"
        ))
        .expect("read weights");
        assert!(
            other == WEIGHTS,
            "rerun scripts/convert-lossprint-coreml.py"
        );
    }
}
