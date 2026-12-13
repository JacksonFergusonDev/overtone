//! Measures how long the GPU spends on each frame.
//!
//! The time between frames can't show that: it waits for the display, so it
//! looks the same with the GPU half busy and almost overloaded.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

/// Frames whose times may be on their way back at once. With more than this
/// in flight, a frame goes without.
const SLOTS: usize = 8;
const BYTES: u64 = 16;

// What a slot is up to, in order.
const FREE: u8 = 0;
/// The GPU is working on its frame.
const DRAWING: u8 = 1;
/// The frame is done. Only now can its times be copied: Metal doesn't make a
/// copy wait for them, so one made along with the frame gets old ones.
const DRAWN: u8 = 2;
/// The times are on their way to the CPU.
const COPYING: u8 = 3;
const MAPPING: u8 = 4;
const READY: u8 = 5;

#[derive(Debug)]
struct Slot {
    queries: wgpu::QuerySet,
    readback: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// Which frame it timed.
    frame: u64,
}

#[derive(Debug)]
pub struct GpuClock {
    slots: Vec<Slot>,
    /// Does nothing. Metal skips the timestamps of a pass without any work.
    nothing: wgpu::ComputePipeline,
    resolved: wgpu::Buffer,
    /// Seconds per tick.
    tick: f64,
    next: usize,
    /// The slot timing the current frame.
    timing: Option<usize>,
    frame: u64,
    /// The last measured frame, and when it ended.
    last: (u64, u64),
}

impl GpuClock {
    /// What to ask of a device for this to work, as far as `adapter` can.
    pub fn features(adapter: &wgpu::Adapter) -> wgpu::Features {
        adapter.features() & wgpu::Features::TIMESTAMP_QUERY
    }

    /// `None` on a GPU that can't measure its own time.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("frame time"),
                size: BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("frame starts"),
            source: wgpu::ShaderSource::Wgsl("@compute @workgroup_size(1) fn main() {}".into()),
        });
        Some(Self {
            nothing: device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("frame starts"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            }),
            slots: (0..SLOTS)
                .map(|_| Slot {
                    queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                        label: Some("frame time"),
                        ty: wgpu::QueryType::Timestamp,
                        count: 2,
                    }),
                    readback: buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ),
                    state: Arc::new(AtomicU8::new(FREE)),
                    frame: 0,
                })
                .collect(),
            resolved: buffer(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            tick: f64::from(queue.get_timestamp_period()) * 1e-9,
            next: 0,
            timing: None,
            frame: 0,
            last: (0, 0),
        })
    }

    /// Call before the frame's first pass.
    pub fn start(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.timing = None;
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) == DRAWN {
                encoder.resolve_query_set(&slot.queries, 0..2, &self.resolved, 0);
                encoder.copy_buffer_to_buffer(&self.resolved, 0, &slot.readback, 0, BYTES);
                slot.state.store(COPYING, Ordering::Release);
            }
        }
        self.frame += 1;
        let slot = &mut self.slots[self.next];
        if slot.state.load(Ordering::Acquire) != FREE {
            return;
        }
        slot.frame = self.frame;
        self.timing = Some(self.next);
        self.next = (self.next + 1) % SLOTS;
        // Apple's GPUs only tell the time at the edges of a pass.
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("frame starts"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &slot.queries,
                beginning_of_pass_write_index: Some(0),
                end_of_pass_write_index: None,
            }),
        });
        pass.set_pipeline(&self.nothing);
        pass.dispatch_workgroups(1, 1, 1);
    }

    /// Call after the frame's last pass, which drew to `target`.
    pub fn stop(&mut self, encoder: &mut wgpu::CommandEncoder, target: &wgpu::TextureView) {
        let Some(slot) = self.timing.map(|i| &self.slots[i]) else {
            return;
        };
        // Attached to the same target, so it can't overtake that last pass.
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("frame ends"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: Some(wgpu::RenderPassTimestampWrites {
                query_set: &slot.queries,
                beginning_of_pass_write_index: None,
                end_of_pass_write_index: Some(1),
            }),
            ..Default::default()
        });
    }

    /// Call once the frame is submitted.
    pub fn submitted(&mut self, queue: &wgpu::Queue) {
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) == COPYING {
                slot.state.store(MAPPING, Ordering::Release);
                let state = Arc::clone(&slot.state);
                slot.readback
                    .map_async(wgpu::MapMode::Read, .., move |result| {
                        state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
                    });
            }
        }
        if let Some(slot) = self.timing.take().map(|i| &self.slots[i]) {
            slot.state.store(DRAWING, Ordering::Release);
            let state = Arc::clone(&slot.state);
            queue.on_submitted_work_done(move || state.store(DRAWN, Ordering::Release));
        }
    }

    /// The seconds of GPU time taken by the latest frame to come back, if any
    /// did since the last call.
    pub fn read(&mut self, device: &wgpu::Device) -> Option<f32> {
        // Only collects what is done; a lost device shows up elsewhere.
        device.poll(wgpu::PollType::Poll).ok()?;
        let mut latest = None;
        // From the oldest, so that each frame follows the one before it.
        for i in 0..SLOTS {
            let slot = &self.slots[(self.next + i) % SLOTS];
            if slot.state.load(Ordering::Acquire) != READY {
                continue;
            }
            let times = slot
                .readback
                .get_mapped_range(..)
                .ok()
                .map(|bytes| bytemuck::pod_read_unaligned::<[u64; 2]>(&bytes));
            slot.readback.unmap();
            slot.state.store(FREE, Ordering::Release);
            let Some([started, ended]) = times else {
                continue;
            };
            // A frame can start while the one before it is still being drawn,
            // so count from that one's end. That takes knowing when it was.
            let (before, ended_before) = std::mem::replace(&mut self.last, (slot.frame, ended));
            let ticks = ended.saturating_sub(started.max(ended_before));
            if before + 1 == slot.frame && started > 0 && ticks > 0 {
                // Milliseconds, so 32 bits are plenty.
                #[allow(clippy::cast_possible_truncation)]
                let seconds = (ticks as f64 * self.tick) as f32;
                latest = Some(seconds);
            }
        }
        latest
    }
}
