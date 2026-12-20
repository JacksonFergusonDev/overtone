//! Times each pass of a frame on the GPU, for finding where a
//! visualizer's budget goes.
//!
//! It is off until [`enable`] is called, and then every compute pass that
//! asks ([`compute`]) gets a pair of timestamps. Apple's GPUs tell the time
//! only at the edges of a pass, so a pass is the finest unit there is, and a
//! pass with nothing to do is not timed at all (see `clock.rs`). Reading the
//! times back needs a wait for the GPU, so this is for benchmarks, not for the
//! app.
//!
//! Render passes can't be timed by their own stamps: on Apple's GPUs the begin
//! and end stamps of a heavy render pass do not line up with the compute
//! passes' (the end can come before the begin). [`after`] marks where one
//! ends with a one-dispatch compute pass that reads its target, and the grade
//! pass is best found by difference from the frame time `clock.rs` reports.

// Counts of passes are at most 64, so these casts lose nothing.
#![allow(clippy::cast_possible_truncation)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

/// Passes timed in one frame.
const MAX: usize = 64;

/// How a timed pass was stamped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A compute pass with begin and end stamps.
    Compute,
    /// A marker: only the end stamp means anything.
    After,
}

/// One timed pass, in seconds on the GPU's clock.
#[derive(Debug, Clone)]
pub struct Timed {
    pub label: String,
    pub kind: Kind,
    pub begin: f64,
    pub end: f64,
}

struct Probe {
    device: wgpu::Device,
    reader: wgpu::ComputePipeline,
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    readback: wgpu::Buffer,
    labels: Mutex<Vec<(String, Kind)>>,
    next: AtomicUsize,
    /// Seconds per tick.
    tick: f64,
}

static PROBE: OnceLock<Probe> = OnceLock::new();

/// Starts timing passes. Returns whether the GPU can.
pub fn enable(device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
    if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
        return false;
    }
    let size = (MAX * 2 * 8) as u64;
    let buffer = |usage| {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("pass times"),
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("pass time"),
        source: wgpu::ShaderSource::Wgsl(
            "@group(0) @binding(0) var seen: texture_2d<f32>;
             @group(0) @binding(1) var<storage, read_write> sink: array<f32, 4>;
             @compute @workgroup_size(1) fn main() { sink[0] = textureLoad(seen, vec2u(0u, 0u), 0).r; }"
                .into(),
        ),
    });
    PROBE
        .set(Probe {
            device: device.clone(),
            reader: device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("pass time"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            }),
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("pass times"),
                ty: wgpu::QueryType::Timestamp,
                count: (MAX * 2) as u32,
            }),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            readback: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
            labels: Mutex::new(Vec::new()),
            next: AtomicUsize::new(0),
            tick: f64::from(queue.get_timestamp_period()) * 1e-9,
        })
        .is_ok()
}

/// Whether passes are being timed.
pub fn on() -> bool {
    PROBE.get().is_some()
}

/// Call before the frame's first pass.
pub fn start() {
    if let Some(probe) = PROBE.get() {
        probe.next.store(0, Ordering::Relaxed);
        if let Ok(mut labels) = probe.labels.lock() {
            labels.clear();
        }
    }
}

fn take(label: &str, kind: Kind) -> Option<(&'static Probe, u32)> {
    let probe = PROBE.get()?;
    let index = probe.next.fetch_add(1, Ordering::Relaxed);
    if index >= MAX {
        return None;
    }
    probe.labels.lock().ok()?.push((label.to_string(), kind));
    Some((probe, (index * 2) as u32))
}

/// Timestamps for a compute pass called `label`.
pub fn compute(label: &str) -> Option<wgpu::ComputePassTimestampWrites<'static>> {
    let (probe, at) = take(label, Kind::Compute)?;
    Some(wgpu::ComputePassTimestampWrites {
        query_set: &probe.queries,
        beginning_of_pass_write_index: Some(at),
        end_of_pass_write_index: Some(at + 1),
    })
}

/// Stamps the time at which everything drawn so far to `target` is done: a
/// compute pass that reads `target`, so that it can't start before the pass
/// that drew it is over, and so is on the same clock as the other compute
/// passes. `target` needs `TEXTURE_BINDING`.
pub fn after(encoder: &mut wgpu::CommandEncoder, label: &str, target: &wgpu::TextureView) {
    let Some((probe, at)) = take(label, Kind::After) else {
        return;
    };
    let sink = probe.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("pass time"),
        size: 16,
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    });
    let bind = probe.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("pass time"),
        layout: &probe.reader.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(target),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: sink.as_entire_binding(),
            },
        ],
    });
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("pass time"),
        timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
            query_set: &probe.queries,
            beginning_of_pass_write_index: Some(at),
            end_of_pass_write_index: Some(at + 1),
        }),
    });
    pass.set_pipeline(&probe.reader);
    pass.set_bind_group(0, &bind, &[]);
    pass.dispatch_workgroups(1, 1, 1);
}

/// Call after the frame's last pass, before submitting it.
pub fn resolve(encoder: &mut wgpu::CommandEncoder) {
    let Some(probe) = PROBE.get() else {
        return;
    };
    let count = probe.next.load(Ordering::Relaxed).min(MAX);
    if count == 0 {
        return;
    }
    let bytes = (count * 2 * 8) as u64;
    encoder.resolve_query_set(&probe.queries, 0..(count * 2) as u32, &probe.resolved, 0);
    encoder.copy_buffer_to_buffer(&probe.resolved, 0, &probe.readback, 0, bytes);
}

/// Each timed pass of the last submitted frame, in submission order. Wait
/// for the GPU first.
pub fn read(device: &wgpu::Device) -> Vec<Timed> {
    let Some(probe) = PROBE.get() else {
        return Vec::new();
    };
    let labels = probe
        .labels
        .lock()
        .map_or_else(|_| Vec::new(), |l| l.clone());
    let count = labels.len().min(MAX);
    if count == 0 {
        return Vec::new();
    }
    let bytes = (count * 2 * 8) as u64;
    let (tx, rx) = std::sync::mpsc::channel();
    probe
        .readback
        .slice(..bytes)
        .map_async(wgpu::MapMode::Read, move |result| {
            tx.send(result).ok();
        });
    if device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .is_err()
        || !matches!(rx.recv(), Ok(Ok(())))
    {
        return Vec::new();
    }
    let times = probe.readback.get_mapped_range(..bytes).ok().map(|view| {
        (0..count)
            .map(|i| bytemuck::pod_read_unaligned::<[u64; 2]>(&view[i * 16..i * 16 + 16]))
            .collect::<Vec<_>>()
    });
    probe.readback.unmap();
    let Some(times) = times else {
        return Vec::new();
    };
    labels
        .into_iter()
        .zip(times)
        .map(|((label, kind), [begin, end])| Timed {
            label,
            kind,
            begin: begin as f64 * probe.tick,
            end: end as f64 * probe.tick,
        })
        .collect()
}
