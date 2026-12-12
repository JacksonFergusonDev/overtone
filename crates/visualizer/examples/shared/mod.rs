//! Setup both examples share: the GPU device and the beat grid.

// Each example uses a different part of this module.
#![allow(dead_code)]

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use overtone_model::BeatStructure;
use overtone_visualizer::particles::Particles;

/// The files the beat model needs inside the model directory.
const MODEL_FILES: [&str; 2] = ["beat_this_small.onnx", "mel_spectrogram.onnx"];

/// Picks the fastest adapter and opens a device with exactly the limits the
/// visualizer asks for. Any GPU error ends the process, so a bad shader shows
/// up at once instead of as a black window.
pub fn gpu(
    compatible_surface: Option<&wgpu::Surface>,
    instance: &wgpu::Instance,
) -> (wgpu::Adapter, wgpu::Device, wgpu::Queue) {
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        compatible_surface,
        ..Default::default()
    }))
    .unwrap_or_else(|err| fail(&format!("no usable GPU adapter: {err}")));
    let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("overtone-visualizer example"),
        required_limits: Particles::required_limits(&adapter),
        ..Default::default()
    }))
    .unwrap_or_else(|err| fail(&format!("could not open the GPU device: {err}")));
    device.on_uncaptured_error(Arc::new(|error: wgpu::Error| {
        eprintln!("GPU error: {error}");
        std::process::exit(1);
    }));
    (adapter, device, queue)
}

fn fail(message: &str) -> ! {
    eprintln!("error: {message}");
    std::process::exit(1);
}

/// Where the beat models live: `$OVERTONE_MODELS`, or the app's cache folder.
fn model_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("OVERTONE_MODELS") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Caches/com.jacksonferguson.overtone/models"))
}

fn cache_path(track: &Path) -> Option<PathBuf> {
    let len = std::fs::metadata(track).ok()?.len();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    track.to_string_lossy().hash(&mut hasher);
    len.hash(&mut hasher);
    Some(
        std::env::temp_dir()
            .join("overtone-visualizer")
            .join(format!("{:016x}.json", hasher.finish())),
    )
}

/// The beat grid and sections for `track`, from the cache when this track was
/// analyzed before. Problems go to stderr and the caller carries on without
/// a grid.
pub fn beats(track: &Path) -> Option<BeatStructure> {
    let cache = cache_path(track);
    if let Some(structure) = cache
        .as_deref()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<BeatStructure>(&bytes).ok())
    {
        return Some(structure);
    }
    let Some(models) = model_dir() else {
        eprintln!("beats: no model folder (set OVERTONE_MODELS)");
        return None;
    };
    if let Some(missing) = MODEL_FILES.iter().find(|name| !models.join(name).is_file()) {
        eprintln!(
            "beats: {} is missing from {} (set OVERTONE_MODELS)",
            missing,
            models.display()
        );
        return None;
    }
    let structure = match overtone_audio::analysis::beats::analyze_beat_structure(track, &models) {
        Ok(structure) => structure,
        Err(err) => {
            eprintln!("beats: analysis failed: {err}");
            return None;
        }
    };
    if let Some(path) = cache {
        let saved = path
            .parent()
            .map_or(Ok(()), std::fs::create_dir_all)
            .and_then(|()| {
                serde_json::to_vec(&structure)
                    .map_err(std::io::Error::other)
                    .and_then(|json| std::fs::write(&path, json))
            });
        if let Err(err) = saved {
            eprintln!("beats: could not cache the result: {err}");
        }
    }
    Some(structure)
}
