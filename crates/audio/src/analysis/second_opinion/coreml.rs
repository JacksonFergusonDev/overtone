//! The Core ML backend: lossprint's network converted to an fp16 ML Program
//! by `scripts/convert-lossprint-coreml.py`, embedded in the binary, and run
//! on whichever of CPU, GPU, and Neural Engine Core ML picks.

use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;

use overtone_coreml::{ComputeUnits, Model};

use super::WindowScore;
use super::front_end::{CHANNELS, N_BINS};
use crate::analysis::embedded_model;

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

/// Installs an embedded model for loading; see [`embedded_model::install`].
fn install(files: &Files) -> io::Result<PathBuf> {
    embedded_model::install("lossprint", files)
}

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
    // Intel Macs have no Neural Engine, and macOS 26's MPSGraph GPU path
    // prints "MPSGraph doesn't support padded tensors on Intel macs" to
    // stdout, which corrupts CLI `--json` output.
    let units = if cfg!(target_arch = "x86_64") {
        ComputeUnits::CpuOnly
    } else {
        ComputeUnits::All
    };
    MODELS
        .get_or_init(|| match load(units) {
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
            sums.lines()
                .filter(|line| line.contains("  lossprint-"))
                .count(),
            "SHA256SUMS lists other lossprint files"
        );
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
