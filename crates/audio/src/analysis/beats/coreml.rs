//! The Core ML backend for the `Beat This!` network: the small model
//! converted to an fp16 ML Program by `scripts/convert-beat-this-coreml.py`,
//! embedded in the binary, and run on the CPU and Neural Engine. Apple
//! silicon only.

use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;

use beat_this::Tensor;
use overtone_coreml::{ComputeUnits, Model};

use crate::analysis::embedded_model;

/// Frames in the one chunk shape the model accepts (30 s at 50 fps).
pub const CHUNK_FRAMES: usize = 1500;
/// Mel bands per frame.
pub const MELS: usize = 128;

const INPUT: &str = "mel_spectrogram";
const OUTPUTS: [&str; 2] = ["beat_logits", "downbeat_logits"];

/// The compiled model's own files; their SHA-256 digests are in
/// `models/SHA256SUMS`.
macro_rules! model_file {
    ($name:literal) => {
        (
            $name,
            include_bytes!(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/models/beat-this-small.mlmodelc/",
                $name
            ))
            .as_slice(),
        )
    };
}

pub(super) const FILES: [(&str, &[u8]); 5] = [
    model_file!("coremldata.bin"),
    model_file!("metadata.json"),
    model_file!("model.mil"),
    model_file!("analytics/coremldata.bin"),
    model_file!("weights/weight.bin"),
];

/// Writes the embedded model to disk once per model version and returns its
/// folder.
fn install() -> io::Result<PathBuf> {
    embedded_model::install("beat-this", &FILES)
}

/// The shared model, loaded on first use. `None` when Core ML couldn't load
/// it, and the caller uses the `rten` network instead.
///
/// Pinned to the CPU and Neural Engine: the network's 745 ops all plan on the
/// Neural Engine, and letting Core ML pick the GPU as well would spend more
/// power for no speed (`engineering/decisions/apple-on-device-ai.md`).
pub fn model() -> Option<&'static Model> {
    static MODEL: OnceLock<Option<Model>> = OnceLock::new();
    MODEL
        .get_or_init(|| match load(ComputeUnits::CpuAndNeuralEngine) {
            Ok(model) => Some(model),
            Err(error) => {
                log::warn!("Core ML Beat This! unavailable, using rten: {error}");
                None
            }
        })
        .as_ref()
}

/// Loads a fresh copy of the model on `units`, for tests and benchmarks.
pub fn load(units: ComputeUnits) -> Result<Model, Box<dyn std::error::Error>> {
    Ok(Model::load(&install()?, units)?)
}

/// Runs one chunk of `[1, frames, 128]` mel frames, with `frames` at most
/// [`CHUNK_FRAMES`]. A short chunk is zero-padded to the model's fixed
/// shape and the outputs cut back to `frames`, so the padding never reaches
/// the caller.
pub fn run(model: &Model, mel: &Tensor) -> anyhow::Result<HashMap<String, Tensor>> {
    anyhow::ensure!(
        mel.shape.len() == 3 && mel.shape[0] == 1 && mel.shape[2] == MELS,
        "expected a [1, T, {MELS}] chunk, got {:?}",
        mel.shape
    );
    let frames = mel.shape[1];
    anyhow::ensure!(
        frames <= CHUNK_FRAMES && mel.data.len() == frames * MELS,
        "a chunk of {frames} frames doesn't fit the {CHUNK_FRAMES}-frame model"
    );
    let outputs = if frames == CHUNK_FRAMES {
        model.predict(INPUT, &[1, CHUNK_FRAMES, MELS], &mel.data, &OUTPUTS)
    } else {
        let mut padded = Vec::with_capacity(CHUNK_FRAMES * MELS);
        padded.extend_from_slice(&mel.data);
        padded.resize(CHUNK_FRAMES * MELS, 0.0);
        model.predict(INPUT, &[1, CHUNK_FRAMES, MELS], &padded, &OUTPUTS)
    }?;
    Ok(OUTPUTS
        .iter()
        .zip(outputs)
        .map(|(name, mut values)| {
            values.truncate(frames);
            (
                (*name).to_owned(),
                Tensor {
                    shape: vec![values.len()],
                    data: values,
                },
            )
        })
        .collect())
}
