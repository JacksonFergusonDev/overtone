//! The transitions from one visualizer to the next when you switch.
//!
//! Shuffle picks a wipe, match transition, dust, film burn, datamosh, or a beat cut on a downbeat.
//! Manual switches pick a match transition, dust, or datamosh.
//! They work on the final graded pictures of the two visualizers, so every
//! visualizer gets them, whatever its own grade. Both pictures stay live
//! while a transition lasts: the stage draws the visualizer you left into
//! one texture and the one you chose into another, and `transition.wgsl`
//! combines them as a function of the time since the switch alone, so the
//! picture on screen can be drawn again at any moment. That is what lets a
//! switch during a transition start from what is on screen.
//!
//! None turns white or brighter than its pictures, which are mostly black.
//! Some go dark for a moment (see [`flashes`]). Those are
//! kept at least [`FLASH_GAP`] apart, never follow a switch that interrupted
//! another transition, and are left out when the person asked for reduced
//! motion, so that nothing flashes more than three times a second.

mod timing;

use std::cell::Cell;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use encase::ShaderType;

use crate::frame::BeatState;
use crate::gpu::{self, Vec2, Vec4, shader};
pub use timing::Wait;

const SOURCE: &str = shader!("shaders/screen.wgsl", "shaders/transition.wgsl");

/// Pixels between the particles of dust, at least. About one for each few
/// pixels of the old picture.
const DUST_SPACING: f32 = 3.0;
/// Most particles of dust, so that a very large picture stays affordable.
const MOST_DUST: f32 = 700_000.0;
/// Pixels in each side of a block of the datamosh's motion.
const MOTION_BLOCK: u32 = 32;
/// Shortest time between the starts of two transitions that flash to black.
pub const FLASH_GAP: Duration = Duration::from_secs(2);

/// The kinds of transition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A crisp edge crosses the picture: straight, a clock hand, or an iris.
    Wipe,
    /// The new picture grows out of the old one's light.
    Match,
    /// The old picture turns to dust on the wind.
    Dust,
    /// The old picture chars from a corner and the new one comes out of black.
    Burn,
    /// A hard cut on the beat, through a moment of black.
    Cut,
    /// The old picture melts in blocks along the new one's motion.
    Mosh,
}

impl Kind {
    pub const ALL: [Self; 6] = [
        Self::Wipe,
        Self::Match,
        Self::Dust,
        Self::Burn,
        Self::Cut,
        Self::Mosh,
    ];

    /// The ways this kind can go.
    fn variants(self) -> u32 {
        match self {
            Self::Wipe => 3,
            Self::Match => 2,
            _ => 1,
        }
    }

    /// Milliseconds of GPU time at 2560 × 1720, from the measurements in
    /// `engineering/decisions/gpu-visualizers.md`, scaled by pixel count.
    fn cost(self, variant: u32) -> f32 {
        match (self, variant) {
            (Self::Wipe, _) => 0.3,
            (Self::Match, 0) => 0.25,
            (Self::Match, _) => 2.2,
            (Self::Cut, _) => 0.4,
            (Self::Dust, _) => 6.5,
            (Self::Burn, _) => 1.3,
            (Self::Mosh, _) => 4.5,
        }
    }
}

/// Whether a way of going darkens the whole picture for a moment: the iris,
/// the zoom into the brightest point, the burn, and the beat cut.
pub fn flashes(kind: Kind, variant: u32) -> bool {
    matches!(
        (kind, variant),
        (Kind::Wipe, 2) | (Kind::Match, 1) | (Kind::Burn | Kind::Cut, _)
    )
}

/// Which transitions a switch may use.
#[derive(Debug, Clone, Copy, Default)]
pub struct Allow {
    /// Leaves out those that [`flashes`].
    pub no_flashes: bool,
    /// Leaves out those that cost more than a few tenths of a millisecond.
    pub cheap: bool,
    /// Manual switches use morphing effects, not wipes or burns.
    pub manual: bool,
    /// Only allow a beat cut when Shuffle reaches a downbeat.
    pub downbeat: bool,
}

impl Allow {
    fn permits(self, kind: Kind, variant: u32) -> bool {
        !(self.no_flashes && flashes(kind, variant)
            || self.cheap && kind.cost(variant) > 0.5
            || self.manual && matches!(kind, Kind::Wipe | Kind::Burn | Kind::Cut)
            || kind == Kind::Cut && !self.downbeat)
    }
}

/// Which transition a switch uses, and the random numbers that make it
/// different from the last time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub kind: Kind,
    pub variant: u32,
    seed: [f32; 4],
}

/// Chooses transitions at random, never the same kind twice in a row.
#[derive(Debug)]
pub struct Picker {
    last: Option<Kind>,
    state: u64,
}

impl Picker {
    /// Starts from the clock, so that every run differs.
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(1, |since| since.as_nanos());
        // Truncating is the point: any 64 bits of the clock will do.
        #[allow(clippy::cast_possible_truncation)]
        Self::seeded(nanos as u64)
    }

    pub fn seeded(seed: u64) -> Self {
        Self {
            last: None,
            // xorshift gets stuck at zero.
            state: seed ^ 0x9E37_79B9_7F4A_7C15 | 1,
        }
    }

    fn random(&mut self) -> u64 {
        // xorshift64*
        self.state ^= self.state >> 12;
        self.state ^= self.state << 25;
        self.state ^= self.state >> 27;
        self.state.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A number from 0 up to, not including, 1.
    fn unit(&mut self) -> f32 {
        // The top 24 bits fit an f32 exactly.
        #[allow(clippy::cast_precision_loss)]
        let unit = (self.random() >> 40) as f32 / 16_777_216.0;
        unit
    }

    /// Below `count`.
    fn below(&mut self, count: usize) -> usize {
        usize::try_from(self.random() % count as u64).unwrap_or(0)
    }

    /// A kind other than the last one used, and one of its ways, that
    /// `allow` permits. Call [`Picker::accept`] with the one you use.
    pub fn pick(&mut self, allow: Allow) -> Choice {
        let kinds: Vec<Kind> = Kind::ALL
            .into_iter()
            .filter(|kind| Some(*kind) != self.last)
            .filter(|kind| (0..kind.variants()).any(|v| allow.permits(*kind, v)))
            .collect();
        // On a busy GPU, Match may be the only permitted manual effect.
        let kinds = if kinds.is_empty() {
            vec![if allow.manual {
                Kind::Match
            } else {
                Kind::Wipe
            }]
        } else {
            kinds
        };
        let kind = kinds[self.below(kinds.len())];
        let variants: Vec<u32> = (0..kind.variants())
            .filter(|v| allow.permits(kind, *v))
            .collect();
        let variant = variants
            .get(self.below(variants.len().max(1)))
            .copied()
            .unwrap_or(0);
        Choice {
            kind,
            variant,
            seed: std::array::from_fn(|_| self.unit()),
        }
    }

    /// Records the kind that was used, so that the next one differs.
    pub fn accept(&mut self, choice: &Choice) {
        self.last = Some(choice.kind);
    }
}

impl Default for Picker {
    fn default() -> Self {
        Self::new()
    }
}

/// Everything about one transition that is settled when it starts.
#[derive(Debug, Clone, Copy)]
pub struct Plan {
    choice: Choice,
    duration: Duration,
    /// For a beat cut, how long until it cuts.
    cut: Duration,
    /// Whether the old visualizer is drawn small.
    soft: bool,
}

impl Plan {
    /// A transition for a switch made by Shuffle or by a click, at a point in
    /// the music. `soft` says whether the GPU has no room for two full
    /// pictures.
    pub fn new(choice: Choice, shuffled: bool, beat: &BeatState, soft: bool) -> Self {
        let cut = timing::cut_after(shuffled, beat);
        let duration = if choice.kind == Kind::Cut {
            cut + timing::FLASH
        } else {
            timing::length(choice.kind, shuffled, beat)
        };
        Self {
            choice,
            duration,
            cut,
            soft,
        }
    }

    pub fn kind(&self) -> Kind {
        self.choice.kind
    }

    pub fn variant(&self) -> u32 {
        self.choice.variant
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
    progress: f32,
    seconds: f32,
    seed: Vec4,
    grid: Vec4,
    variant: u32,
    step: f32,
    cut: f32,
    frame: u32,
}

/// Columns and rows of dust particles over a picture, and the pixels between
/// them.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn dust_grid(width: u32, height: u32) -> (u32, u32, f32) {
    let area = width as f32 * height as f32;
    let spacing = DUST_SPACING.max((area / MOST_DUST).sqrt());
    (
        (width as f32 / spacing).ceil() as u32,
        (height as f32 / spacing).ceil() as u32,
        spacing,
    )
}

/// The film burn's baked edge, a quarter of the picture's size.
const NOISE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The pipelines of every transition.
#[derive(Debug)]
struct Pipelines {
    wipe: wgpu::RenderPipeline,
    grow: wgpu::RenderPipeline,
    burn: wgpu::RenderPipeline,
    bake: wgpu::RenderPipeline,
    cut: wgpu::RenderPipeline,
    mosh: wgpu::RenderPipeline,
    dust: wgpu::RenderPipeline,
    specks: wgpu::RenderPipeline,
    survey: wgpu::ComputePipeline,
    estimate: wgpu::ComputePipeline,
}

impl Pipelines {
    fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let module = gpu::module(device, "transition", SOURCE);
        let screen = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("corners"),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &module,
                    entry_point: Some(entry),
                    compilation_options: wgpu::PipelineCompilationOptions::default(),
                    targets: &[Some(format.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let bake = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("burn_noise"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("corners"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("burn_noise"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(NOISE_FORMAT.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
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
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let specks = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("dust"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("dust_dots"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("dust_glow"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState {
                        color: additive,
                        alpha: additive,
                    }),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            wipe: screen("wipe"),
            grow: screen("grow"),
            burn: screen("burn"),
            bake,
            cut: screen("cut"),
            mosh: screen("mosh"),
            dust: screen("dust_base"),
            specks,
            survey: compute("survey"),
            estimate: compute("estimate"),
        }
    }

    fn of(&self, kind: Kind) -> &wgpu::RenderPipeline {
        match kind {
            Kind::Wipe => &self.wipe,
            Kind::Match => &self.grow,
            Kind::Dust => &self.dust,
            Kind::Burn => &self.burn,
            Kind::Cut => &self.cut,
            Kind::Mosh => &self.mosh,
        }
    }
}

/// What only some transitions need while they last.
#[derive(Debug)]
enum Extra {
    Nothing,
    /// The datamosh's motion for each block, and the new picture a frame ago.
    Motion {
        estimate: wgpu::BindGroup,
        groups: [u32; 2],
        previous: wgpu::Texture,
    },
    /// The film burn's edge, drawn once on the first frame.
    Burn {
        bake: wgpu::BindGroup,
        edge: wgpu::TextureView,
        _texture: wgpu::Texture,
    },
    /// The dust: how many particles, and where the specks bind.
    Dust {
        specks: wgpu::BindGroup,
        count: u32,
        /// Columns, rows, and pixels between particles.
        grid: [f32; 3],
    },
}

#[derive(Debug)]
struct Running {
    plan: Plan,
    started: Instant,
    size: (u32, u32),
    /// The name of the visualizer being left.
    leaving: String,
    /// Whether the old picture is a frozen one, which nothing draws into.
    frozen: bool,
    from_texture: wgpu::Texture,
    from: wgpu::TextureView,
    to_texture: wgpu::Texture,
    to: wgpu::TextureView,
    bind: wgpu::BindGroup,
    /// For the match transition, finds the old picture's brightest point on
    /// the first frame.
    survey: Option<wgpu::BindGroup>,
    extra: Extra,
    /// Pictures drawn so far.
    frames: Cell<u32>,
    /// When the last one was drawn.
    last: Cell<Option<Instant>>,
}

impl Running {
    fn ends(&self) -> Instant {
        self.started + self.plan.duration
    }
}

/// Combines the pictures of the visualizer you left and the one you chose
/// while a switch lasts. It holds two pictures, and whatever its kind needs,
/// only while a transition lasts, plus textures to reuse until the stage
/// rests or changes size.
#[derive(Debug)]
pub struct Transitions {
    device: wgpu::Device,
    /// Compiled on another thread, so that opening the stage doesn't wait.
    pipelines: Arc<OnceLock<Pipelines>>,
    format: wgpu::TextureFormat,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    /// Where the old picture was brightest, for the match transition.
    focus: wgpu::Buffer,
    /// Stands in for the motion where there is none.
    still: wgpu::TextureView,
    picker: Picker,
    running: Option<Running>,
    /// Pictures from earlier transitions, to draw into again.
    spare: Vec<(u32, u32, wgpu::Texture)>,
    /// When the last transition that flashes to black started.
    last_flash: Option<Instant>,
    /// The person asked for less motion: nothing that flashes.
    reduced_motion: bool,
    #[cfg(test)]
    forced: Option<(Kind, u32)>,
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
            focus: gpu::buffer(device, "transition focus", 16),
            still: gpu::texture_of(
                device,
                "no motion",
                [1, 1, 1],
                wgpu::TextureFormat::Rgba16Float,
            ),
            picker: Picker::new(),
            running: None,
            spare: Vec::new(),
            last_flash: None,
            reduced_motion: false,
            #[cfg(test)]
            forced: None,
        }
    }

    /// The same transitions for another `format`, with what was asked of
    /// these, compiling their shaders.
    pub fn rebuilt(&self, format: wgpu::TextureFormat) -> Self {
        let mut new = Self::new(&self.device, format);
        new.reduced_motion = self.reduced_motion;
        new.last_flash = self.last_flash;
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

    /// Whether to leave out the transitions that flash.
    pub fn set_reduced_motion(&mut self, reduced: bool) {
        self.reduced_motion = reduced;
    }

    /// Which transitions a switch at `now` may use: none that flashes if one
    /// started within [`FLASH_GAP`], if this switch interrupts a transition,
    /// or if the person wants less motion.
    pub fn allowed(&self, now: Instant) -> Allow {
        let interrupts = self.running.as_ref().is_some_and(|r| now < r.ends());
        let recent = self
            .last_flash
            .is_some_and(|at| now.saturating_duration_since(at) < FLASH_GAP);
        Allow {
            no_flashes: self.reduced_motion || interrupts || recent,
            cheap: false,
            manual: false,
            downbeat: false,
        }
    }

    /// Chooses the next transition under `allow`: never the kind that was just
    /// used.
    pub fn pick(&mut self, allow: Allow) -> Choice {
        #[allow(unused_mut)]
        let mut choice = self.picker.pick(allow);
        #[cfg(test)]
        if let Some((kind, variant)) = self.forced {
            choice.kind = kind;
            choice.variant = variant;
        }
        choice
    }

    /// The milliseconds of GPU time that `choice` is expected to take at
    /// `size`.
    pub fn cost(choice: &Choice, (width, height): (u32, u32)) -> f32 {
        #[allow(clippy::cast_precision_loss)]
        let scale = width as f32 * height as f32 / (2560.0 * 1720.0);
        choice.kind.cost(choice.variant) * scale
    }

    /// Always uses `kind` and `variant`.
    #[cfg(test)]
    pub fn force(&mut self, kind: Kind, variant: u32) {
        self.forced = Some((kind, variant));
    }

    /// Replaces the random choices with a sequence that starts from `seed`.
    #[cfg(test)]
    pub fn reseed(&mut self, seed: u64) {
        self.picker = Picker::seeded(seed);
    }

    /// A texture of `width` × `height` to draw into and read from, one kept
    /// from an earlier transition if there is one.
    fn texture(&mut self, width: u32, height: u32) -> wgpu::Texture {
        if let Some(at) = self
            .spare
            .iter()
            .position(|(w, h, _)| (*w, *h) == (width, height))
        {
            return self.spare.swap_remove(at).2;
        }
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

    /// Keeps a transition's pictures for the next one.
    fn keep(&mut self, running: Running) {
        let (w, h) = running.size;
        for texture in [Some(running.from_texture), Some(running.to_texture)]
            .into_iter()
            .chain([match running.extra {
                Extra::Motion { previous, .. } => Some(previous),
                _ => None,
            }])
            .flatten()
        {
            if self.spare.len() < 4 {
                self.spare.push((w, h, texture));
            }
        }
    }

    /// Starts a transition for a picture of `width` × `height` pixels.
    /// Without `live`, `leaving` draws the visualizer you left into the view
    /// it is given once; with it, the stage draws that visualizer every frame
    /// from the first, through [`Transitions::leaving`]. If a transition is
    /// still running, the new one starts from what it shows now, so nothing
    /// jumps, and the old visualizer is not drawn again.
    ///
    /// Does nothing, and returns `false`, while the shaders are compiling.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        (width, height): (u32, u32),
        now: Instant,
        plan: Plan,
        leaving_name: &str,
        live: bool,
        leaving: impl FnOnce(&mut wgpu::CommandEncoder, &wgpu::TextureView),
    ) -> bool {
        if self.pipelines.get().is_none() {
            return false;
        }
        let was = self.running.take();
        let running = was.filter(|running| running.size == (width, height) && now < running.ends());
        let mut frozen = false;
        let (from_texture, to_texture) = if let Some(running) = running {
            // The one you left was fading in: freeze what the screen shows
            // now, and draw the next arrival over what it was drawn in.
            frozen = true;
            let from_texture = self.texture(width, height);
            let from = from_texture.create_view(&wgpu::TextureViewDescriptor::default());
            self.render(queue, encoder, &running, &from, now, false);
            let Running {
                from_texture: old, ..
            } = running;
            if self.spare.len() < 4 {
                self.spare.push((width, height, old));
            }
            (from_texture, running.to_texture)
        } else {
            let from_texture = self.texture(width, height);
            let to_texture = self.texture(width, height);
            if !live {
                let from = from_texture.create_view(&wgpu::TextureViewDescriptor::default());
                leaving(encoder, &from);
                frozen = true;
            }
            (from_texture, to_texture)
        };
        let from = from_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let to = to_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let (extra, motion) = self.extra(&plan, (width, height), &from, &to);
        let bind = self.group(plan.kind(), &from, &to, &motion);
        let survey = (plan.kind() == Kind::Match).then(|| {
            gpu::bind_at(
                &self.device,
                &self.pipelines().survey.get_bind_group_layout(0),
                &[(0, gpu::view(&from)), (8, self.focus.as_entire_binding())],
            )
        });
        if flashes(plan.kind(), plan.variant()) {
            self.last_flash = Some(now);
        }
        self.picker.accept(&plan.choice);
        self.running = Some(Running {
            plan,
            started: now,
            size: (width, height),
            leaving: leaving_name.to_owned(),
            frozen,
            from_texture,
            from,
            to_texture,
            to,
            bind,
            survey,
            extra,
            frames: Cell::new(0),
            last: Cell::new(None),
        });
        true
    }

    fn pipelines(&self) -> &Pipelines {
        self.pipelines.get().expect("the shaders are compiled")
    }

    /// What `plan` needs besides the two pictures, and the motion's view.
    fn extra(
        &mut self,
        plan: &Plan,
        (width, height): (u32, u32),
        from: &wgpu::TextureView,
        to: &wgpu::TextureView,
    ) -> (Extra, wgpu::TextureView) {
        match plan.kind() {
            Kind::Mosh => {
                let blocks = [width.div_ceil(MOTION_BLOCK), height.div_ceil(MOTION_BLOCK)];
                let motion = gpu::texture_of(
                    &self.device,
                    "motion",
                    [blocks[0], blocks[1], 1],
                    wgpu::TextureFormat::Rgba16Float,
                );
                let previous = self.texture(width, height);
                let before = previous.create_view(&wgpu::TextureViewDescriptor::default());
                let estimate = gpu::bind_at(
                    &self.device,
                    &self.pipelines().estimate.get_bind_group_layout(0),
                    &[
                        (1, gpu::view(to)),
                        (2, gpu::view(&before)),
                        (3, self.params.as_entire_binding()),
                        (7, gpu::view(&motion)),
                    ],
                );
                (
                    Extra::Motion {
                        estimate,
                        groups: blocks.map(|side| side.div_ceil(8)),
                        previous,
                    },
                    motion,
                )
            }
            Kind::Dust => {
                let (columns, rows, spacing) = dust_grid(width, height);
                let specks = gpu::bind_at(
                    &self.device,
                    &self.pipelines().specks.get_bind_group_layout(0),
                    &[(0, gpu::view(from)), (3, self.params.as_entire_binding())],
                );
                #[allow(clippy::cast_precision_loss)]
                let grid = [columns as f32, rows as f32, spacing];
                (
                    Extra::Dust {
                        specks,
                        count: columns * rows,
                        grid,
                    },
                    self.still.clone(),
                )
            }
            Kind::Burn => {
                let texture = self.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("burn edge"),
                    size: wgpu::Extent3d {
                        width: width.div_ceil(4).max(1),
                        height: height.div_ceil(4).max(1),
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: NOISE_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                let edge = texture.create_view(&wgpu::TextureViewDescriptor::default());
                let bake = gpu::bind_at(
                    &self.device,
                    &self.pipelines().bake.get_bind_group_layout(0),
                    &[(3, self.params.as_entire_binding())],
                );
                (
                    Extra::Burn {
                        bake,
                        edge: edge.clone(),
                        _texture: texture,
                    },
                    edge,
                )
            }
            _ => (Extra::Nothing, self.still.clone()),
        }
    }

    /// The bindings that `kind`'s fragment shader uses.
    fn group(
        &self,
        kind: Kind,
        from: &wgpu::TextureView,
        to: &wgpu::TextureView,
        flow: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let mut resources = vec![
            (0, gpu::view(from)),
            (1, gpu::view(to)),
            (3, self.params.as_entire_binding()),
            (4, wgpu::BindingResource::Sampler(&self.sampler)),
        ];
        match kind {
            Kind::Match => resources.push((5, self.focus.as_entire_binding())),
            Kind::Mosh | Kind::Burn => resources.push((6, gpu::view(flow))),
            _ => {}
        }
        gpu::bind_at(
            &self.device,
            &self.pipelines().of(kind).get_bind_group_layout(0),
            &resources,
        )
    }

    /// Where to draw the new visualizer's picture while a transition lasts,
    /// or `None` once it is over, which keeps its pictures for the next one.
    pub fn target(&mut self, now: Instant) -> Option<wgpu::TextureView> {
        let running = self.running.as_ref()?;
        if now >= running.ends() {
            if let Some(over) = self.running.take() {
                self.keep(over);
            }
            return None;
        }
        Some(running.to.clone())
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
        Some((running.leaving.as_str(), &running.from))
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
    /// views that `target` and `leaving` gave.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        now: Instant,
    ) {
        if let Some(running) = &self.running {
            self.render(queue, encoder, running, target, now, true);
        }
    }

    /// The uniforms are written when the encoder is submitted, so draw one
    /// transition per submission.
    fn render(
        &self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        running: &Running,
        target: &wgpu::TextureView,
        now: Instant,
        advance: bool,
    ) {
        let pipelines = self.pipelines();
        let seconds = now.saturating_duration_since(running.started).as_secs_f32();
        let plan = &running.plan;
        let step = running.last.get().map_or(1.0 / 60.0, |last| {
            now.saturating_duration_since(last)
                .as_secs_f32()
                .clamp(1.0 / 240.0, 0.1)
        });
        let grid = match &running.extra {
            #[allow(clippy::cast_precision_loss)]
            Extra::Dust { count, grid, .. } => Vec4::new(grid[0], grid[1], grid[2], *count as f32),
            _ => Vec4::ZERO,
        };
        #[allow(clippy::cast_precision_loss)]
        let resolution = Vec2::new(running.size.0 as f32, running.size.1 as f32);
        gpu::write_uniform(
            queue,
            &self.params,
            &Params {
                resolution,
                progress: (seconds / plan.duration.as_secs_f32()).clamp(0.0, 1.0),
                seconds,
                seed: Vec4::from_array(plan.choice.seed),
                grid,
                variant: plan.choice.variant,
                step,
                cut: plan.cut.as_secs_f32(),
                frame: running.frames.get(),
            },
        );
        if let (Some(survey), 0) = (&running.survey, running.frames.get()) {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("transition survey"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipelines.survey);
            pass.set_bind_group(0, survey, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        if let Extra::Motion {
            estimate, groups, ..
        } = &running.extra
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("transition motion"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipelines.estimate);
            pass.set_bind_group(0, estimate, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        }
        if let (Extra::Burn { bake, edge, .. }, 0) = (&running.extra, running.frames.get()) {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("burn edge"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: edge,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipelines.bake);
            pass.set_bind_group(0, bake, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("transition"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(pipelines.of(plan.kind()));
            pass.set_bind_group(0, &running.bind, &[]);
            pass.draw(0..3, 0..1);
            if let Extra::Dust { specks, count, .. } = &running.extra {
                pass.set_pipeline(&pipelines.specks);
                pass.set_bind_group(0, specks, &[]);
                pass.draw(0..4, 0..*count);
            }
        }
        if advance {
            if let Extra::Motion { previous, .. } = &running.extra {
                encoder.copy_texture_to_texture(
                    running.to_texture.as_image_copy(),
                    previous.as_image_copy(),
                    running.to_texture.size(),
                );
            }
            running.frames.set(running.frames.get().saturating_add(1));
            running.last.set(Some(now));
        }
    }

    /// How long the transition running lasts, if any.
    #[cfg(test)]
    pub fn duration(&self) -> Option<Duration> {
        self.running.as_ref().map(|running| running.plan.duration)
    }

    /// The kind of the transition running, if any.
    #[cfg(test)]
    pub fn kind(&self) -> Option<Kind> {
        self.running.as_ref().map(|running| running.plan.kind())
    }

    /// The way the transition running goes, if any.
    #[cfg(test)]
    pub fn way(&self) -> Option<(Kind, u32)> {
        self.running
            .as_ref()
            .map(|running| (running.plan.kind(), running.plan.variant()))
    }

    /// Whether a transition holds pictures.
    #[cfg(test)]
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    /// How many pictures are kept for the next transition.
    #[cfg(test)]
    pub fn spare(&self) -> usize {
        self.spare.len()
    }

    /// Ends a transition at once, as when the picture changes size or hides,
    /// and lets go of every picture.
    pub fn stop(&mut self) {
        self.running = None;
        self.spare.clear();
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
        let transitions = Transitions::new(&device, wgpu::TextureFormat::Bgra8UnormSrgb);
        assert!(!transitions.ready());
        transitions.build_now();
        assert!(transitions.ready());
        if let Some(error) = pollster::block_on(scope.pop()) {
            panic!("{error}");
        }
    }

    #[test]
    fn never_the_same_kind_twice_in_a_row() {
        for seed in 0..20 {
            let mut picker = Picker::seeded(seed);
            let mut last = None;
            let mut seen = std::collections::HashSet::new();
            for _ in 0..200 {
                let choice = picker.pick(Allow {
                    downbeat: true,
                    ..Allow::default()
                });
                picker.accept(&choice);
                assert_ne!(Some(choice.kind), last, "seed {seed}");
                assert!(choice.variant < choice.kind.variants());
                assert!(choice.seed.iter().all(|n| (0.0..1.0).contains(n)));
                last = Some(choice.kind);
                seen.insert(format!("{:?}{}", choice.kind, choice.variant));
            }
            // Every kind and every variant turns up.
            assert_eq!(seen.len(), 3 + 2 + 4, "seed {seed}: {seen:?}");
        }
    }

    #[test]
    fn manual_switches_only_pick_morphing_effects_even_under_load() {
        for cheap in [false, true] {
            for no_flashes in [false, true] {
                let mut picker = Picker::seeded(42);
                for _ in 0..200 {
                    let choice = picker.pick(Allow {
                        manual: true,
                        cheap,
                        no_flashes,
                        downbeat: false,
                    });
                    assert!(matches!(choice.kind, Kind::Match | Kind::Dust | Kind::Mosh));
                    assert!(!no_flashes || !flashes(choice.kind, choice.variant));
                    assert!(!cheap || choice.kind.cost(choice.variant) <= 0.5);
                    picker.accept(&choice);
                }
            }
        }
    }

    #[test]
    fn beat_cuts_require_a_shuffle_downbeat() {
        for downbeat in [false, true] {
            let mut picker = Picker::seeded(27);
            let mut saw_cut = false;
            for _ in 0..300 {
                let choice = picker.pick(Allow {
                    downbeat,
                    ..Allow::default()
                });
                if choice.kind == Kind::Cut {
                    saw_cut = true;
                }
                picker.accept(&choice);
            }
            assert_eq!(saw_cut, downbeat);
        }
    }

    #[test]
    fn what_is_not_allowed_is_never_picked() {
        let mut picker = Picker::seeded(3);
        let calm = Allow {
            no_flashes: true,
            cheap: false,
            manual: false,
            downbeat: false,
        };
        let cheap = Allow {
            no_flashes: false,
            cheap: true,
            manual: false,
            downbeat: false,
        };
        for _ in 0..300 {
            let choice = picker.pick(calm);
            picker.accept(&choice);
            assert!(!flashes(choice.kind, choice.variant), "{choice:?}");
            let choice = picker.pick(cheap);
            picker.accept(&choice);
            assert!(choice.kind.cost(choice.variant) <= 0.5, "{choice:?}");
        }
        // The flashing ways are the iris, the zoom, the burn, and
        // the cut.
        let flashing: Vec<_> = Kind::ALL
            .into_iter()
            .flat_map(|kind| (0..kind.variants()).map(move |v| (kind, v)))
            .filter(|(kind, variant)| flashes(*kind, *variant))
            .collect();
        assert_eq!(
            flashing,
            [
                (Kind::Wipe, 2),
                (Kind::Match, 1),
                (Kind::Burn, 0),
                (Kind::Cut, 0)
            ]
        );
    }
}
