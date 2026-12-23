//! The transition from one visualizer to the next when you switch.
//!
//! There is one: the light of the picture you left moves into the places
//! where the new picture is lit. `transition.wgsl` measures the light of both
//! pictures on a small grid every frame, finds the way to carry the one to the
//! other that moves it the least (optimal transport), and draws both pictures
//! along that way, handing over from the old one to the new while the two are
//! lit in the same places. Nothing in it is an effect of its own: what you see
//! depends on the two pictures alone, so no two switches look the same.
//!
//! It works on the final graded pictures, so every visualizer gets it,
//! whatever its own grade. Both stay live while it lasts: the stage draws the
//! visualizer you left into one texture and the one you chose into another. A
//! switch during a transition starts from what is on screen.
//!
//! Light only moves, so the picture never flashes, neither to white nor to
//! black. With reduced motion it stays where it is, and the one picture
//! softens into the other.

mod timing;

use std::cell::Cell;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use encase::ShaderType;

use crate::frame::BeatState;
use crate::gpu::{self, HDR, Vec2, shader};
pub use timing::Wait;

const SOURCE: &str = shader!("shaders/screen.wgsl", "shaders/transition.wgsl");

/// Cells along the longer side of the grid that light is measured on.
const CELLS: u32 = 64;
/// How far light is spread while its way is found, in cells, and how many
/// steps to take at each. Starting wide finds the way across the whole picture
/// in few steps. The last is as sharp as the way gets: lower follows smaller
/// shapes, but tears neighbors apart.
const REACHES: [(f32, u32); 6] = [
    (24.0, 3),
    (14.0, 4),
    (9.0, 5),
    (6.0, 6),
    (4.0, 8),
    (3.0, 10),
];
/// Steps for each frame after the first, which starts from the last answer.
const STEPS_LATER: u32 = 4;
/// Seconds in which the measured light follows the pictures, so that a kick
/// doesn't tug at the picture while it moves.
const FOLLOW: f32 = 0.12;
/// Squares of the drawn mesh along a cell. The shader has the same number.
const FINE: u32 = 2;
/// How early a clicked switch does most of its change: 1 is evenly. At 1.7 it
/// is half over after a third of its time, and then settles.
const PROMPT: f32 = 1.7;
/// Milliseconds of GPU time at 2560 × 1720.
const COST: f32 = 2.3;

/// Everything about one transition that is settled when it starts.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    duration: Duration,
    /// Whether most of the change comes early, to answer a click.
    prompt: bool,
    /// Whether the old visualizer is drawn small.
    soft: bool,
}

impl Plan {
    /// A transition for a switch made by Shuffle or by a click, at a point in
    /// the music. `soft` says whether the GPU has no room for two full
    /// pictures.
    pub fn new(shuffled: bool, beat: &BeatState, soft: bool) -> Self {
        Self {
            duration: timing::length(shuffled, beat),
            prompt: !shuffled,
            soft,
        }
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }

    pub fn soft(&self) -> bool {
        self.soft
    }
}

/// What `transition.wgsl` reads each frame. The shader's `Params` has the
/// same layout.
#[derive(ShaderType)]
struct Params {
    resolution: Vec2,
    grid: Vec2,
    /// 0 to 1 over the transition.
    progress: f32,
    /// How much of this frame's measurement of the light to take.
    follow: f32,
    /// Which soft copy the grid measures.
    level: f32,
    /// 0 leaves the light where it is, and 1 moves it.
    motion: f32,
}

#[derive(ShaderType)]
struct Reach {
    cells: f32,
}

#[derive(Debug)]
struct Pipelines {
    halve: wgpu::ComputePipeline,
    measure: wgpu::ComputePipeline,
    total: wgpu::ComputePipeline,
    rows: wgpu::ComputePipeline,
    columns: wgpu::ComputePipeline,
    lead: wgpu::ComputePipeline,
    carry: wgpu::RenderPipeline,
}

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = gpu::module(device, "transition", SOURCE);
        let compute = |entry: &str| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: None,
                module: &module,
                entry_point: Some(entry),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                cache: None,
            })
        };
        // The two pictures' shares add up to one.
        let add = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let carry = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("transition"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("carry"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("shine"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: add,
                        alpha: add,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            halve: compute("halve"),
            measure: compute("measure"),
            total: compute("total"),
            rows: compute("rows"),
            columns: compute("columns"),
            lead: compute("lead"),
            carry,
        }
    }
}

/// Columns and rows of the grid over a picture, with cells near square.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn grid(width: u32, height: u32) -> (u32, u32) {
    let long = width.max(height) as f32;
    let side = |pixels: u32| ((pixels as f32 / long * CELLS as f32).round() as u32).clamp(8, CELLS);
    (side(width), side(height))
}

/// A picture, and the smaller and softer copies made from it.
#[derive(Debug)]
struct Picture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    soft: wgpu::TextureView,
    /// For each copy, how to make it from the one before, and its size in
    /// groups.
    halvings: Vec<(wgpu::BindGroup, [u32; 2])>,
}

/// What a transition draws with, for one size of picture. Kept for the next
/// transition until the stage rests or changes size.
#[derive(Debug)]
struct Pictures {
    size: (u32, u32),
    grid: (u32, u32),
    /// Which soft copy the grid measures.
    level: f32,
    old: Picture,
    new: Picture,
    /// Where a transition that is interrupted leaves what it shows.
    caught: Option<wgpu::Texture>,
    potential: wgpu::Buffer,
    measure: wgpu::BindGroup,
    total: wgpu::BindGroup,
    rows: wgpu::BindGroup,
    columns: wgpu::BindGroup,
    lead: wgpu::BindGroup,
    row_reaches: Vec<wgpu::BindGroup>,
    column_reaches: Vec<wgpu::BindGroup>,
    lead_reach: wgpu::BindGroup,
    carry: wgpu::BindGroup,
}

#[derive(Debug)]
struct Running {
    plan: Plan,
    started: Instant,
    /// The name of the visualizer being left.
    leaving: String,
    /// Whether the old picture is a frozen one, which nothing draws into.
    frozen: bool,
    /// Whether the light's way has been found.
    solved: Cell<bool>,
    /// When the last picture was drawn.
    last: Cell<Option<Instant>>,
}

impl Running {
    fn ends(&self) -> Instant {
        self.started + self.plan.duration
    }

    fn progress(&self, now: Instant) -> f32 {
        let seconds = now.saturating_duration_since(self.started).as_secs_f32();
        let steady = (seconds / self.plan.duration.as_secs_f32()).clamp(0.0, 1.0);
        if self.plan.prompt {
            1.0 - (1.0 - steady).powf(PROMPT)
        } else {
            steady
        }
    }
}

/// Combines the pictures of the visualizer you left and the one you chose
/// while a switch lasts.
#[derive(Debug)]
pub struct Transitions {
    device: wgpu::Device,
    /// Compiled on another thread, so that opening the stage doesn't wait.
    pipelines: Arc<OnceLock<Pipelines>>,
    format: wgpu::TextureFormat,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    reaches: Vec<wgpu::Buffer>,
    pictures: Option<Pictures>,
    running: Option<Running>,
    /// The person asked for less motion: the light stays where it is.
    reduced_motion: bool,
}

impl Transitions {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            device: device.clone(),
            pipelines: Arc::new(OnceLock::new()),
            format,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("transition"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                address_mode_u: wgpu::AddressMode::ClampToEdge,
                address_mode_v: wgpu::AddressMode::ClampToEdge,
                ..Default::default()
            }),
            params: gpu::uniform_buffer::<Params>(device, "transition"),
            reaches: REACHES
                .iter()
                .map(|(cells, _)| {
                    use wgpu::util::DeviceExt;
                    let mut bytes = encase::UniformBuffer::new(Vec::new());
                    bytes
                        .write(&Reach { cells: *cells })
                        .expect("uniform fits in Vec");
                    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("transition reach"),
                        contents: bytes.as_ref(),
                        usage: wgpu::BufferUsages::UNIFORM,
                    })
                })
                .collect(),
            pictures: None,
            running: None,
            reduced_motion: false,
        }
    }

    /// The same transitions for another `format`, with what was asked of
    /// these, compiling their shaders.
    pub fn rebuilt(&self, format: wgpu::TextureFormat) -> Self {
        let mut new = Self::new(&self.device, format);
        new.reduced_motion = self.reduced_motion;
        new.warm();
        new
    }

    /// Compiles the shaders on a thread of their own. A switch before they are
    /// done is a plain cut.
    pub fn warm(&self) {
        if self.pipelines.get().is_some() {
            return;
        }
        let (device, format) = (self.device.clone(), self.format);
        let slot = Arc::clone(&self.pipelines);
        let started = std::thread::Builder::new()
            .name("transition shaders".into())
            .spawn(move || {
                slot.get_or_init(|| Pipelines::new(&device, format));
            });
        if let Err(err) = started {
            log::error!("visualizer: {err}");
        }
    }

    /// Whether the shaders are compiled.
    pub fn ready(&self) -> bool {
        self.pipelines.get().is_some()
    }

    /// Compiles the shaders now, waiting if another thread is at it.
    #[cfg(test)]
    pub fn build_now(&self) {
        self.pipelines
            .get_or_init(|| Pipelines::new(&self.device, self.format));
    }

    /// Whether to leave the light where it is.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
    }

    /// The milliseconds of GPU time that a transition is expected to take at
    /// `size`.
    pub fn cost((width, height): (u32, u32)) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let scale = width as f32 * height as f32 / (2560.0 * 1720.0);
        COST * scale
    }

    fn pipelines(&self) -> &Pipelines {
        self.pipelines.get().expect("the shaders are compiled")
    }

    /// A texture to draw a picture into and read it from.
    fn texture(&self, (width, height): (u32, u32)) -> wgpu::Texture {
        self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transition picture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
    }

    fn picture(&self, size: (u32, u32), levels: u32) -> Picture {
        let texture = self.texture(size);
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let half = [size.0.div_ceil(2), size.1.div_ceil(2)];
        let soft = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("transition soft picture"),
            size: wgpu::Extent3d {
                width: half[0],
                height: half[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: levels,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let level = |level: u32| {
            soft.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        let layout = self.pipelines().halve.get_bind_group_layout(0);
        let mut from = view.clone();
        let mut halvings = Vec::new();
        for at in 0..levels {
            let to = level(at);
            let bind = gpu::bind_at(
                &self.device,
                &layout,
                &[
                    (3, wgpu::BindingResource::Sampler(&self.sampler)),
                    (12, gpu::view(&from)),
                    (13, gpu::view(&to)),
                ],
            );
            let groups = half.map(|side| (side >> at).max(1).div_ceil(8));
            halvings.push((bind, groups));
            from = to;
        }
        Picture {
            texture,
            view,
            soft: soft.create_view(&wgpu::TextureViewDescriptor::default()),
            halvings,
        }
    }

    /// Gets ready for pictures of `size`, unless that is done.
    #[allow(clippy::cast_precision_loss)]
    fn prepare(&mut self, size: (u32, u32)) {
        if self.pictures.as_ref().is_some_and(|p| p.size == size) {
            return;
        }
        let grid = grid(size.0, size.1);
        // Down to a pixel or two for each cell.
        let most = size.0.max(size.1).ilog2().max(1);
        let levels = (size.0.max(size.1) / CELLS).max(1).ilog2().clamp(1, most);
        let old = self.picture(size, levels);
        let new = self.picture(size, levels);
        let cells = u64::from(grid.0 * grid.1);
        let buffer = |label: &str, cells: u64| gpu::buffer(&self.device, label, cells * 16);
        let light = buffer("transition light", cells + 1);
        let potential = buffer("transition potential", cells);
        let across = buffer("transition rows", cells);
        let middle = buffer("transition middle", cells);
        let paths = gpu::texture(&self.device, "transition paths", [grid.0, grid.1, 1]);
        let pipelines = self.pipelines();
        let params = || (2, self.params.as_entire_binding());
        let sampler = || (3, wgpu::BindingResource::Sampler(&self.sampler));
        let group = |pipeline: &wgpu::ComputePipeline, resources: &[_]| {
            gpu::bind_at(&self.device, &pipeline.get_bind_group_layout(0), resources)
        };
        let reach = |pipeline: &wgpu::ComputePipeline, buffer: &wgpu::Buffer| {
            gpu::bind_at(
                &self.device,
                &pipeline.get_bind_group_layout(1),
                &[(0, buffer.as_entire_binding())],
            )
        };
        let last = self.reaches.last().expect("a reach");
        self.pictures = Some(Pictures {
            size,
            grid,
            level: (levels - 1) as f32,
            measure: group(
                &pipelines.measure,
                &[
                    params(),
                    sampler(),
                    (4, gpu::view(&old.soft)),
                    (5, gpu::view(&new.soft)),
                    (8, light.as_entire_binding()),
                ],
            ),
            total: group(
                &pipelines.total,
                &[params(), (8, light.as_entire_binding())],
            ),
            rows: group(
                &pipelines.rows,
                &[
                    params(),
                    (9, potential.as_entire_binding()),
                    (10, across.as_entire_binding()),
                    (11, middle.as_entire_binding()),
                ],
            ),
            columns: group(
                &pipelines.columns,
                &[
                    params(),
                    (8, light.as_entire_binding()),
                    (9, potential.as_entire_binding()),
                    (10, across.as_entire_binding()),
                ],
            ),
            lead: group(
                &pipelines.lead,
                &[
                    params(),
                    (7, gpu::view(&paths)),
                    (10, across.as_entire_binding()),
                    (11, middle.as_entire_binding()),
                ],
            ),
            row_reaches: self
                .reaches
                .iter()
                .map(|buffer| reach(&pipelines.rows, buffer))
                .collect(),
            column_reaches: self
                .reaches
                .iter()
                .map(|buffer| reach(&pipelines.columns, buffer))
                .collect(),
            lead_reach: reach(&pipelines.lead, last),
            carry: gpu::bind_at(
                &self.device,
                &pipelines.carry.get_bind_group_layout(0),
                &[
                    (0, gpu::view(&old.view)),
                    (1, gpu::view(&new.view)),
                    params(),
                    sampler(),
                    (4, gpu::view(&old.soft)),
                    (5, gpu::view(&new.soft)),
                    (6, gpu::view(&paths)),
                ],
            ),
            old,
            new,
            caught: None,
            potential,
        });
    }

    /// Starts a transition for a picture of `size` in pixels. Without `live`,
    /// `leaving` draws the visualizer you left into the view it is given once;
    /// with it, the stage draws that visualizer every frame from the first,
    /// through [`Transitions::leaving`]. If a transition is still running, the
    /// new one starts from what it shows now, so nothing jumps, and the old
    /// visualizer is not drawn again.
    ///
    /// Does nothing, and returns `false`, while the shaders are compiling.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        size: (u32, u32),
        now: Instant,
        plan: Plan,
        leaving_name: &str,
        live: bool,
        leaving: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) -> bool {
        if self.pipelines.get().is_none() {
            return false;
        }
        let interrupted = self
            .running
            .take()
            .filter(|running| now < running.ends() && running.solved.get())
            .filter(|_| self.pictures.as_ref().is_some_and(|p| p.size == size));
        self.prepare(size);
        if let Some(running) = &interrupted {
            // Catch what the screen shows now, and go on from that.
            if self.pictures.as_ref().is_some_and(|p| p.caught.is_none()) {
                let caught = self.texture(size);
                if let Some(pictures) = &mut self.pictures {
                    pictures.caught = Some(caught);
                }
            }
            let pictures = self.pictures.as_ref().expect("prepared");
            let caught = pictures.caught.as_ref().expect("just made");
            let view = caught.create_view(&wgpu::TextureViewDescriptor::default());
            self.write(queue, pictures, running.progress(now), 0.0);
            self.carry(encoder, pictures, &view);
            encoder.copy_texture_to_texture(
                caught.as_image_copy(),
                pictures.old.texture.as_image_copy(),
                caught.size(),
            );
        } else if !live {
            leaving(encoder, &self.pictures.as_ref().expect("prepared").old.view);
        }
        self.running = Some(Running {
            plan,
            started: now,
            leaving: leaving_name.to_owned(),
            frozen: interrupted.is_some() || !live,
            solved: Cell::new(false),
            last: Cell::new(None),
        });
        true
    }

    /// Where to draw the new visualizer's picture while a transition lasts,
    /// or `None` once it is over.
    pub fn target(&mut self, now: Instant) -> Option<wgpu::TextureView> {
        if now >= self.running.as_ref()?.ends() {
            self.running = None;
            return None;
        }
        self.pictures.as_ref().map(|p| p.new.view.clone())
    }

    /// Where to draw the visualizer being left, so it keeps moving, while a
    /// transition lasts, and its name. `None` when the old picture is a frozen
    /// one: after a switch that interrupted another transition, or one that
    /// drew the old visualizer once.
    pub fn leaving(&self, now: Instant) -> Option<(&str, &wgpu::TextureView)> {
        let running = self
            .running
            .as_ref()
            .filter(|running| now < running.ends() && !running.frozen)?;
        Some((running.leaving.as_str(), &self.pictures.as_ref()?.old.view))
    }

    /// Whether a transition is running at `now`, live or not.
    pub fn active(&self, now: Instant) -> bool {
        self.running.as_ref().is_some_and(|r| now < r.ends())
    }

    /// Whether the transition draws the old picture small.
    pub fn soft(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.plan.soft)
    }

    /// Draws the transition into `target`. Call it after drawing into the
    /// views that `target` and `leaving` gave. The uniforms are written when
    /// the encoder is submitted, so draw one transition per submission.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        now: Instant,
    ) {
        let (Some(running), Some(pictures)) = (&self.running, &self.pictures) else {
            return;
        };
        let first = !running.solved.get();
        let follow = match running.last.get() {
            Some(last) if !first => {
                let step = now.saturating_duration_since(last).as_secs_f32();
                1.0 - (-step / FOLLOW).exp()
            }
            _ => 1.0,
        };
        self.write(queue, pictures, running.progress(now), follow);
        self.solve(encoder, pictures, first);
        self.carry(encoder, pictures, target);
        running.solved.set(true);
        running.last.set(Some(now));
    }

    #[allow(clippy::cast_precision_loss)]
    fn write(&self, queue: &wgpu::Queue, pictures: &Pictures, progress: f32, follow: f32) {
        let (width, height) = pictures.size;
        gpu::write_uniform(
            queue,
            &self.params,
            &Params {
                resolution: Vec2::new(width as f32, height as f32),
                grid: Vec2::new(pictures.grid.0 as f32, pictures.grid.1 as f32),
                progress,
                follow,
                level: pictures.level,
                motion: if self.reduced_motion { 0.0 } else { 1.0 },
            },
        );
    }

    /// Measures both pictures and finds the way from one to the other, from
    /// the start on the `first` frame.
    fn solve(&self, encoder: &mut wgpu::CommandEncoder, pictures: &Pictures, first: bool) {
        let pipelines = self.pipelines();
        if first {
            encoder.clear_buffer(&pictures.potential, 0, None);
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("transition paths"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&pipelines.halve);
        for picture in [&pictures.old, &pictures.new] {
            for (bind, [x, y]) in &picture.halvings {
                pass.set_bind_group(0, bind, &[]);
                pass.dispatch_workgroups(*x, *y, 1);
            }
        }
        if self.reduced_motion {
            return;
        }
        let (x, y) = (pictures.grid.0.div_ceil(8), pictures.grid.1.div_ceil(8));
        pass.set_pipeline(&pipelines.measure);
        pass.set_bind_group(0, &pictures.measure, &[]);
        pass.dispatch_workgroups(x, y, 1);
        pass.set_pipeline(&pipelines.total);
        pass.set_bind_group(0, &pictures.total, &[]);
        pass.dispatch_workgroups(1, 1, 1);
        let last = REACHES.len() - 1;
        for (at, (_, steps)) in REACHES.iter().enumerate() {
            let steps = match (first, at == last) {
                (true, _) => *steps,
                (false, true) => STEPS_LATER,
                (false, false) => 0,
            };
            for _ in 0..steps {
                pass.set_pipeline(&pipelines.rows);
                pass.set_bind_group(0, &pictures.rows, &[]);
                pass.set_bind_group(1, &pictures.row_reaches[at], &[]);
                pass.dispatch_workgroups(x, y, 1);
                pass.set_pipeline(&pipelines.columns);
                pass.set_bind_group(0, &pictures.columns, &[]);
                pass.set_bind_group(1, &pictures.column_reaches[at], &[]);
                pass.dispatch_workgroups(x, y, 1);
            }
        }
        pass.set_pipeline(&pipelines.rows);
        pass.set_bind_group(0, &pictures.rows, &[]);
        pass.set_bind_group(1, &pictures.row_reaches[last], &[]);
        pass.dispatch_workgroups(x, y, 1);
        pass.set_pipeline(&pipelines.lead);
        pass.set_bind_group(0, &pictures.lead, &[]);
        pass.set_bind_group(1, &pictures.lead_reach, &[]);
        pass.dispatch_workgroups(x, y, 1);
    }

    /// Draws both pictures along their paths into `target`.
    fn carry(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pictures: &Pictures,
        target: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("transition"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipelines().carry);
        pass.set_bind_group(0, &pictures.carry, &[]);
        let squares = (pictures.grid.0 * FINE + 2) * (pictures.grid.1 * FINE + 2);
        pass.draw(0..squares * 6, 0..2);
    }

    /// How long the transition running lasts, if any.
    #[cfg(test)]
    pub fn duration(&self) -> Option<Duration> {
        self.running.as_ref().map(|running| running.plan.duration)
    }

    /// How long until the light is halfway.
    #[cfg(test)]
    pub fn halfway(&self) -> Option<Duration> {
        let plan = self.running.as_ref()?.plan;
        let steady = if plan.prompt {
            1.0 - 0.5_f32.powf(1.0 / PROMPT)
        } else {
            0.5
        };
        Some(plan.duration.mul_f32(steady))
    }

    /// Whether a transition is held.
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    /// Whether pictures are kept for the next transition.
    #[cfg(test)]
    pub fn keeps_pictures(&self) -> bool {
        self.pictures.is_some()
    }

    /// Ends a transition at once, as when the picture changes size or hides,
    /// and lets go of every picture.
    pub fn stop(&mut self) {
        self.running = None;
        self.pictures = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::testing::check_shader;

    #[test]
    fn the_shaders_are_valid() {
        check_shader("transition", SOURCE);
    }

    #[test]
    fn the_pipelines_build() {
        let Some((device, _queue)) = crate::gpu::testing::test_device() else {
            return;
        };
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut transitions = Transitions::new(&device, wgpu::TextureFormat::Bgra8UnormSrgb);
        assert!(!transitions.ready());
        transitions.build_now();
        assert!(transitions.ready());
        for size in [(1, 1), (48, 48), (640, 401), (300, 2000), (5120, 2880)] {
            transitions.prepare(size);
        }
        if let Some(error) = pollster::block_on(scope.pop()) {
            panic!("{error}");
        }
    }
}
