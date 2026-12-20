//! Runs the Particles shaders: the fluid, the dust it carries, the light in
//! the dust, and the finished picture.

use encase::ShaderType;

use super::Quality;
use super::motion::{GLINTS, JETS, Motion, STREAMS, WAVES};
use crate::gpu::{
    Bloom, BloomPasses, BloomTextures, Constants, Pass, Vec3, Vec4, bind, buffer, grade_pipeline,
    kernel, shader, texture, uniform_buffer, view, write_uniform,
};
use crate::pace::Level;

/// How often the fluid moves, at full detail and with less. The particles
/// move with every frame, so a slower fluid barely shows.
const FLUID_HZ: f32 = 60.0;
const SLOW_FLUID_HZ: f32 = 30.0;
/// Less detail than this slows the fluid down.
const SLOW_FLUID_BELOW: f32 = 0.9;
/// Longest step the fluid takes at once.
const LONGEST_FLUID_STEP: f32 = 0.05;
/// Rounds of pressure solving per step.
const PRESSURE_ROUNDS: usize = 10;
/// Milliseconds each pass of the fluid takes, to split them evenly: curl,
/// stir, gather, the pressure's halves, and settle.
const FLUID_COSTS: [f32; 4 + 2 * PRESSURE_ROUNDS] = {
    let mut costs = [0.13; 4 + 2 * PRESSURE_ROUNDS];
    costs[0] = 0.3;
    costs[1] = 0.8;
    costs[2] = 0.3;
    costs[3 + 2 * PRESSURE_ROUNDS] = 0.4;
    costs
};
/// Cells along each side of the light volume.
const LIGHT_GRID: u32 = 64;
/// Most pixels on the picture's short side. Each particle is one pixel, so
/// more would only thin the crowd out.
const PICTURE_SIDE: u32 = 1440;
/// The haze is soft, so it needs few pixels.
const HAZE_DIVISOR: u32 = 4;
/// The picture's short side spans this many units at distance 1.
const LENS: f32 = 2.75;
const PARTICLE_BYTES: u64 = 32;

/// Matches `Params` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    right: Vec4,
    up: Vec4,
    forward: Vec4,
    eye: Vec4,
    axis: Vec4,
    time: Vec4,
    size: Vec4,
    looks: Vec4,
    forms: Vec4,
    pattern: Vec4,
    frame_x: Vec4,
    frame_z: Vec4,
    change: Vec4,
    sweep: Vec4,
    mood: Vec4,
    bass: Vec4,
    flow: Vec4,
    drop: Vec4,
    waves: [Vec4; WAVES],
    origins: [Vec4; WAVES],
    leans: [Vec4; WAVES],
    folds: [Vec4; WAVES],
    jets: [Vec4; JETS],
    streams: [Vec4; STREAMS],
    glints: [Vec4; GLINTS],
}

const CURL: &str = shader!("shaders/common.wgsl", "shaders/curl.wgsl");
const STIR: &str = shader!("shaders/common.wgsl", "shaders/stir.wgsl");
const GATHER: &str = shader!("shaders/common.wgsl", "shaders/gather.wgsl");
const PRESSURE: &str = shader!("shaders/pressure.wgsl");
const SETTLE: &str = shader!("shaders/common.wgsl", "shaders/settle.wgsl");
const DUST: &str = shader!(
    "shaders/common.wgsl",
    "shaders/shapes.wgsl",
    "shaders/dust.wgsl"
);
const LIGHT: &str = shader!("shaders/common.wgsl", "shaders/light.wgsl");
const SPLAT: &str = shader!(
    "shaders/common.wgsl",
    "shaders/paint.wgsl",
    "shaders/splat.wgsl"
);
const HAZE: &str = shader!(
    "shaders/common.wgsl",
    "shaders/paint.wgsl",
    "shaders/haze.wgsl"
);
const RESOLVE: &str = shader!("shaders/common.wgsl", "shaders/resolve.wgsl");
const GRADE: &str = shader!(
    "shaders/common.wgsl",
    "../shaders/screen.wgsl",
    "shaders/grade.wgsl"
);

/// Begins a compute pass of the frame, timed when the probe is on.
fn stage(encoder: &mut wgpu::CommandEncoder, label: &str) -> wgpu::ComputePass<'static> {
    encoder
        .begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some(label),
            timestamp_writes: crate::probe::compute(label),
        })
        .forget_lifetime()
}

/// What stays the size of a full quality picture when the picture shrinks.
/// The glow then spreads as far as before, and there is little to allocate.
#[derive(Debug, Clone)]
struct Surroundings {
    size: [u32; 2],
    /// Has room for the specks of any smaller picture.
    specks: wgpu::Buffer,
    haze_size: [u32; 2],
    haze: wgpu::TextureView,
    bloom: BloomTextures,
}

impl Surroundings {
    fn new(device: &wgpu::Device, size: [u32; 2]) -> Self {
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);
        let haze_size = size.map(|side| side.div_ceil(HAZE_DIVISOR));
        Self {
            size,
            specks: buffer(device, "specks", speck_bytes(size)),
            haze_size,
            haze: flat("haze", haze_size),
            bloom: BloomTextures::new(device, size),
        }
    }
}

/// Everything sized to the picture.
#[derive(Debug)]
struct Picture {
    /// Whether nothing was drawn before it that it could blend with.
    first: bool,
    size: [u32; 2],
    around: Surroundings,
    pictures: [wgpu::TextureView; 2],
    /// Until the first frame: the picture of another size to blend with,
    /// and the pass that does.
    before: Option<(wgpu::TextureView, Pass)>,
    splat: Pass,
    haze: Pass,
    /// One per frame parity: each reads the picture the other wrote.
    resolve: [Pass; 2],
    /// Per parity, the halvings and then the widenings.
    bloom: BloomPasses,
    grade: [wgpu::BindGroup; 2],
}

/// Spreads the fluid's work over several frames when they come faster than
/// the fluid needs to move.
#[derive(Debug, Clone, Copy)]
struct Fluid {
    /// How many frames to spread it over.
    parts: f32,
    /// How much of the current step is done.
    done: f32,
    /// Seconds since the current step began.
    since: f32,
    /// Seconds the current step moves the fluid by.
    step: f32,
}

impl Fluid {
    /// Moves on by one frame, and returns the share of the work to do in it.
    fn advance(&mut self, dt: f32) -> std::ops::Range<f32> {
        self.since += dt;
        if self.done >= 0.99 {
            self.done = 0.0;
            self.step = self.since.min(LONGEST_FLUID_STEP);
            self.since = 0.0;
        }
        let from = self.done;
        self.done += 1.0 / self.parts;
        from..if self.done >= 0.99 { 2.0 } else { self.done }
    }
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    level: Level,
    target: [u32; 2],
    /// How many particles there are now.
    count: u32,
    fluid: Fluid,
    frame: u32,
    params: wgpu::Buffer,
    crowd: wgpu::Buffer,
    particles: wgpu::Buffer,
    light: wgpu::TextureView,
    sampler: wgpu::Sampler,
    /// Curl, stir, gather.
    stir: [Pass; 3],
    /// The two halves of the checkerboard.
    pressure: [Pass; 2],
    settle: Pass,
    dust: Pass,
    lighting: Pass,
    splat: wgpu::ComputePipeline,
    haze: wgpu::ComputePipeline,
    resolve: wgpu::ComputePipeline,
    bloom: Bloom,
    grade: wgpu::RenderPipeline,
    picture: Option<Picture>,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, output: wgpu::TextureFormat, quality: Quality) -> Self {
        let quality = Quality {
            particles: quality.particles.clamp(10_000, 16_000_000),
            // The fluid runs in blocks of 4 cells, half a checkerboard each.
            grid: quality.grid.clamp(32, 192).next_multiple_of(8),
        };
        let n = quality.grid;
        let cells = u64::from(n).pow(3) * 4;
        let params = uniform_buffer::<Params>(device, "particles params");
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("particles sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let velocity = texture(device, "velocity", [n; 3]);
        let stirred = texture(device, "stirred velocity", [n; 3]);
        let curl = texture(device, "curl", [n; 3]);
        let light = texture(device, "light", [LIGHT_GRID; 3]);
        let excess = buffer(device, "excess", cells);
        let pressure = buffer(device, "pressure", cells);
        let crowd = buffer(device, "crowd", cells);
        let particles = buffer(
            device,
            "particles",
            u64::from(quality.particles) * PARTICLE_BYTES,
        );

        let constants = [("CELLS", f64::from(n))];
        let pass = |label: &str,
                    source: &str,
                    entry: &str,
                    constants: Constants<'_>,
                    groups: [u32; 3],
                    resources: &[wgpu::BindingResource<'_>]| {
            let pipeline = kernel(device, label, source, entry, constants);
            // Slot 0 holds the parameters, which these don't read. The layout
            // comes from the shader, so it has no slot they could go in.
            let first = u32::from([CURL, GATHER, PRESSURE, SETTLE].contains(&source));
            let layout = pipeline.get_bind_group_layout(0);
            Pass {
                bindings: bind(device, &layout, first, resources),
                pipeline,
                groups,
            }
        };
        let block = [n / 4; 3];
        let half = [n / 8, n / 4, n / 4];
        let uniform = || params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&sampler);
        let checkerboard = [excess.as_entire_binding(), pressure.as_entire_binding()];
        Self {
            stir: [
                pass(
                    "curl",
                    CURL,
                    "main",
                    &[],
                    block,
                    &[view(&velocity), view(&curl)],
                ),
                pass(
                    "stir",
                    STIR,
                    "main",
                    &[],
                    block,
                    &[
                        uniform(),
                        view(&velocity),
                        view(&curl),
                        filter(),
                        view(&stirred),
                    ],
                ),
                pass(
                    "gather",
                    GATHER,
                    "main",
                    &[],
                    block,
                    &[view(&stirred), excess.as_entire_binding()],
                ),
            ],
            pressure: [
                pass(
                    "pressure even",
                    PRESSURE,
                    "even",
                    &constants,
                    half,
                    &checkerboard,
                ),
                pass(
                    "pressure odd",
                    PRESSURE,
                    "odd",
                    &constants,
                    half,
                    &checkerboard,
                ),
            ],
            settle: pass(
                "settle",
                SETTLE,
                "main",
                &[],
                block,
                &[
                    view(&stirred),
                    pressure.as_entire_binding(),
                    view(&velocity),
                ],
            ),
            dust: pass(
                "dust",
                DUST,
                "main",
                &constants,
                [quality.particles.div_ceil(256), 1, 1],
                &[
                    uniform(),
                    view(&velocity),
                    filter(),
                    particles.as_entire_binding(),
                    crowd.as_entire_binding(),
                ],
            ),
            lighting: pass(
                "light",
                LIGHT,
                "main",
                &constants,
                [LIGHT_GRID / 4; 3],
                &[uniform(), crowd.as_entire_binding(), view(&light)],
            ),
            splat: kernel(device, "splat", SPLAT, "main", &[]),
            haze: kernel(device, "haze", HAZE, "main", &[]),
            resolve: kernel(device, "resolve", RESOLVE, "main", &[]),
            bloom: Bloom::new(device),
            grade: grade_pipeline(device, output, GRADE),
            quality,
            level: Level::default(),
            target: [1; 2],
            count: quality.particles,
            fluid: Fluid {
                parts: 1.0,
                done: 1.0,
                since: 0.0,
                step: 0.0,
            },
            frame: 0,
            params,
            crowd,
            particles,
            light,
            sampler,
            picture: None,
        }
    }

    /// Lets go of the picture until the next `resize`.
    pub fn rest(&mut self) {
        self.picture = None;
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    pub fn set_level(&mut self, device: &wgpu::Device, level: Level, rate: f32) {
        self.level = level;
        let hz = if level.detail < SLOW_FLUID_BELOW {
            SLOW_FLUID_HZ
        } else {
            FLUID_HZ
        };
        self.fluid.parts = (rate / hz).round().max(1.0);
        if self.picture.is_some() {
            self.fit(device);
        }
    }

    /// Makes the picture the size it should be.
    fn fit(&mut self, device: &wgpu::Device) {
        let size = self.level.picture(self.target, PICTURE_SIDE);
        let full = Level {
            pixels: 1.0,
            ..self.level
        }
        .picture(self.target, PICTURE_SIDE);
        if self
            .picture
            .as_ref()
            .is_none_or(|p| p.size != size || p.around.size != full)
        {
            let old = self.picture.take();
            self.picture = Some(self.picture(device, size, full, old));
        }
    }

    fn picture(
        &self,
        device: &wgpu::Device,
        size: [u32; 2],
        full: [u32; 2],
        old: Option<Picture>,
    ) -> Picture {
        let pass = |pipeline: &wgpu::ComputePipeline,
                    size: [u32; 2],
                    resources: &[wgpu::BindingResource<'_>]| {
            Pass::flat(device, pipeline, size, resources)
        };
        let uniform = || self.params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&self.sampler);
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);

        let around = match &old {
            Some(old) if old.around.size == full => old.around.clone(),
            _ => Surroundings::new(device, full),
        };
        let Surroundings {
            specks,
            haze_size,
            haze,
            bloom: bloom_textures,
            ..
        } = &around;
        let pictures = [flat("picture 0", size), flat("picture 1", size)];
        let bloom = self
            .bloom
            .passes_with(device, &self.sampler, &pictures, bloom_textures);
        let parity = (self.frame % 2) as usize;
        let resolve = |before: &wgpu::TextureView, picture: &wgpu::TextureView| {
            pass(
                &self.resolve,
                size,
                &[
                    uniform(),
                    specks.as_entire_binding(),
                    view(haze),
                    view(before),
                    filter(),
                    view(picture),
                ],
            )
        };
        let first = old.as_ref().is_none_or(|old| old.first);
        let before = old.map(|old| {
            let [even, odd] = old.pictures;
            let newest = match old.before {
                // It never got to draw, so what came before it is still newest.
                Some((before, _)) => before,
                None if parity == 0 => odd,
                None => even,
            };
            let blend = resolve(&newest, &pictures[parity]);
            (newest, blend)
        });
        Picture {
            first,
            splat: pass(
                &self.splat,
                size,
                &[
                    uniform(),
                    self.particles.as_entire_binding(),
                    view(&self.light),
                    filter(),
                    specks.as_entire_binding(),
                ],
            ),
            haze: pass(
                &self.haze,
                *haze_size,
                &[uniform(), view(&self.light), filter(), view(haze)],
            ),
            resolve: [0, 1].map(|parity| resolve(&pictures[1 - parity], &pictures[parity])),
            before,
            grade: [0, 1].map(|parity| {
                bind(
                    device,
                    &self.grade.get_bind_group_layout(0),
                    0,
                    &[
                        uniform(),
                        view(&pictures[parity]),
                        view(&bloom.glow),
                        filter(),
                    ],
                )
            }),
            bloom,
            size,
            around,
            pictures,
        }
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        motion: &Motion,
        dt: f32,
    ) {
        let Some(picture) = &mut self.picture else {
            return;
        };
        let had = self.count;
        // At most 16 million, and a share of them.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let count = (self.quality.particles as f32 * self.level.detail) as u32;
        // New ones split off from at least 87 others (see `dust.wgsl`).
        self.count = count.max(87);
        let work = self.fluid.advance(dt);
        let mut params = params(motion, picture, self.count, self.frame, dt);
        params.pattern.w = self.fluid.step;
        params.drop.w = had as f32;
        params.frame_x.w = self.level.headroom;
        params.frame_z.w = f32::from(std::mem::take(&mut picture.first));
        write_uniform(queue, &self.params, &params);
        encoder.clear_buffer(&self.crowd, 0, None);
        encoder.clear_buffer(&picture.around.specks, 0, Some(speck_bytes(picture.size)));
        let groups = [self.count.div_ceil(256), 1, 1];
        self.dust.groups = groups;
        picture.splat.groups = groups;
        let before = picture.before.take();
        let parity = (self.frame % 2) as usize;
        {
            // One pass for all of it, unless the passes are being timed
            // (`probe.rs`), when each stage is a pass of its own.
            let mut pass = stage(encoder, "particles fluid");
            let rounds = (0..PRESSURE_ROUNDS).flat_map(|_| &self.pressure);
            let steps = self.stir.iter().chain(rounds).chain([&self.settle]);
            let total: f32 = FLUID_COSTS.iter().sum();
            let mut done = 0.0;
            for (step, cost) in steps.zip(FLUID_COSTS) {
                if work.contains(&((done + cost / 2.0) / total)) {
                    step.run(&mut pass);
                }
                done += cost;
            }
            let resolve = before
                .as_ref()
                .map_or(&picture.resolve[parity], |(_, blend)| blend);
            for (label, step) in [
                ("particles dust", &self.dust),
                ("particles light", &self.lighting),
                ("particles splat", &picture.splat),
                ("particles haze", &picture.haze),
                ("particles resolve", resolve),
            ] {
                if crate::probe::on() {
                    drop(pass);
                    pass = stage(encoder, label);
                }
                step.run(&mut pass);
            }
            if crate::probe::on() {
                drop(pass);
                pass = stage(encoder, "particles bloom");
            }
            for step in &picture.bloom.steps[parity] {
                step.run(&mut pass);
            }
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particles grade"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.grade);
            pass.set_bind_group(0, &picture.grade[parity], &[]);
            pass.draw(0..3, 0..1);
        }
        crate::probe::after(encoder, "particles grade", target);
        self.frame = self.frame.wrapping_add(1);
    }
}

/// Three numbers of 4 bytes for each pixel.
fn speck_bytes(size: [u32; 2]) -> u64 {
    u64::from(size[0]) * u64::from(size[1]) * 12
}

/// The rows of `Params` that `render` completes.
/// Lays the motion out as `Params` in `common.wgsl`, with `count` particles.
fn params(motion: &Motion, picture: &Picture, count: u32, frame: u32, dt: f32) -> Params {
    let [width, height] = picture.size.map(|side| side as f32);
    let short = width.min(height);
    let forward = (-motion.eye).normalize_or_zero();
    let right = forward.cross(Vec3::Y).normalize_or_zero();
    let up = right.cross(forward);
    let distance = motion.eye.length();
    // Keeps the cloud as bright with any number of particles or pixels.
    let light = 620_000.0 / count as f32 * (short * short / (1000.0 * 1000.0));
    let [cloud, knot, galaxy, sphere, cube] = motion.looks;
    Params {
        right: right.extend(LENS * short / width),
        up: up.extend(LENS * short / height),
        // Focus a little in front of the middle, where the detail is.
        forward: forward.extend(distance - 0.45 * motion.radius),
        eye: motion.eye.extend(count as f32),
        axis: motion.axis.extend(motion.spin),
        time: Vec4::new(motion.time, dt, frame as f32, light),
        size: Vec4::new(
            width,
            height,
            picture.around.haze_size[0] as f32,
            picture.around.haze_size[1] as f32,
        ),
        looks: Vec4::new(cloud, knot, galaxy, motion.radius),
        forms: Vec4::new(sphere, cube, motion.grip, motion.variation),
        pattern: Vec4::new(motion.ripples, motion.fourth, knot + sphere + cube, 0.0),
        frame_x: motion.frame[0].extend(0.0),
        frame_z: motion.frame[1].extend(0.0),
        change: motion.change.row(),
        sweep: motion.change.sweep(),
        mood: Vec4::new(motion.drive, motion.tension, motion.drain, motion.loudness),
        bass: Vec4::new(motion.bass, motion.bass_pitch, motion.stir, motion.mids),
        flow: Vec4::new(motion.source, motion.rings, motion.shiver, motion.dye),
        drop: Vec4::new(motion.drop_age, motion.drop, motion.beat, 0.0),
        waves: motion.waves,
        origins: motion.origins,
        leans: motion.leans,
        folds: motion.folds,
        jets: motion.jets,
        streams: motion.streams,
        glints: motion.glints,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MusicEvents;
    use crate::gpu::testing::{check_shader, test_device};
    use crate::levels::Levels;

    /// Catches shader mistakes on machines without a GPU, such as CI.
    #[test]
    fn every_shader_is_valid() {
        for (name, source) in [
            ("curl", CURL),
            ("stir", STIR),
            ("gather", GATHER),
            ("pressure", PRESSURE),
            ("settle", SETTLE),
            ("dust", DUST),
            ("light", LIGHT),
            ("splat", SPLAT),
            ("haze", HAZE),
            ("resolve", RESOLVE),
            ("bloom", crate::gpu::BLOOM),
            ("grade", GRADE),
        ] {
            check_shader(name, source);
        }
    }

    /// Runs the real shaders, where there is a GPU to run them on.
    #[test]
    fn draws_a_cloud_that_stays_finite_through_a_drop_and_a_change_of_quality() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let size = 128;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let quality = Quality {
            particles: 20_000,
            grid: 32,
        };
        let mut gpu = Gpu::new(&device, format, quality);
        gpu.resize(&device, size, size);
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let target = picture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut motion = Motion::default();
        let mut events = MusicEvents::default();
        for step in 0..120_i16 {
            // Changes look, turns back, and moves on to a third.
            match step {
                10 => motion.set_look(1, false),
                50 => motion.set_look(0, false),
                70 => motion.set_look(4, false),
                _ => {}
            }
            events.dropped = step == 40;
            events.drop_strength = 1.0;
            events.drop_age = if step < 40 {
                99.0
            } else {
                f32::from(step - 40) / 60.0
            };
            events.tension = if step < 40 { 1.0 } else { 0.0 };
            events.kick.hit = step % 20 == 0;
            events.kick.strength = 1.0;
            events.snare.hit = step % 40 == 10;
            events.snare.strength = 1.0;
            // Quality drops to the bottom during the drop and comes back.
            let cut = (f32::from(50 - (step - 70_i16).abs()) / 25.0).clamp(0.0, 1.0);
            let level = Level {
                pixels: 1.0 - 0.4 * cut,
                detail: 1.0 - 0.8 * cut,
                ..Level::default()
            };
            gpu.set_level(&device, level, 60.0);
            motion.update(1.0 / 60.0, &events, &Levels::default());
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            gpu.render(&queue, &mut encoder, &target, &motion, 1.0 / 60.0);
            queue.submit([encoder.finish()]);
        }
        let pixels = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(size * size * 4),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let dust = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: gpu.particles.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(&gpu.particles, 0, &dust, 0, None);
        encoder.copy_texture_to_buffer(
            picture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &pixels,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 4),
                    rows_per_image: None,
                },
            },
            picture.size(),
        );
        queue.submit([encoder.finish()]);
        for buffer in [&pixels, &dust] {
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, Result::unwrap);
        }
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();

        let bytes = dust.slice(..).get_mapped_range().unwrap().to_vec();
        // Each particle starts with its position and life.
        let values = bytes
            .as_chunks::<32>()
            .0
            .iter()
            .flat_map(|particle| particle[..16].as_chunks().0)
            .map(|&b| f32::from_le_bytes(b));
        for value in values {
            assert!(value.abs() < 100.0, "a particle flew off: {value}");
        }
        let bytes = pixels.slice(..).get_mapped_range().unwrap().to_vec();
        let lit = bytes
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].max(p[2]) > 40)
            .count();
        assert!(lit > 300, "only {lit} pixels are lit");
    }

    /// The picture has to come back as bright as it left, not fade in from a
    /// last picture that is gone.
    #[test]
    fn it_is_as_bright_after_resting() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let size = 128;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let quality = Quality {
            particles: 20_000,
            grid: 32,
        };
        let mut gpu = Gpu::new(&device, format, quality);
        gpu.resize(&device, size, size);
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let target = picture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut motion = Motion::default();
        let mut draw = |gpu: &mut Gpu, dt: f32| {
            motion.update(dt, &MusicEvents::default(), &Levels::default());
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            gpu.render(&queue, &mut encoder, &target, &motion, dt);
            queue.submit([encoder.finish()]);
        };
        let light = || -> u64 {
            let pixels = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(size * size * 4),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.copy_texture_to_buffer(
                picture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &pixels,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size * 4),
                        rows_per_image: None,
                    },
                },
                picture.size(),
            );
            queue.submit([encoder.finish()]);
            pixels
                .slice(..)
                .map_async(wgpu::MapMode::Read, Result::unwrap);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            let bytes = pixels.slice(..).get_mapped_range().unwrap().to_vec();
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|pixel| &pixel[..3])
                .map(|c| u64::from(*c))
                .sum()
        };
        for _ in 0..60 {
            draw(&mut gpu, 1.0 / 60.0);
        }
        let before = light();
        gpu.rest();
        gpu.resize(&device, size, size);
        // The first frame comes right after the pictures are made again.
        draw(&mut gpu, 0.001);
        let after = light();
        assert!(
            after * 10 > before * 8,
            "it came back at {after} after {before}"
        );
    }
}
