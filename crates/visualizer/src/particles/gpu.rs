//! Runs the Particles shaders: the fluid, the dust it carries, the light in
//! the dust, and the finished picture.

use wgpu::util::{BufferInitDescriptor, DeviceExt};

use super::Quality;
use super::motion::{GLINTS, JETS, Motion, STREAMS, Vec3, Vec4, WAVES, cross, normalize};

/// Rounds of pressure solving per step.
const PRESSURE_ROUNDS: usize = 10;
const BLOOM_LEVELS: usize = 6;
/// Cells along each side of the light volume.
const LIGHT_GRID: u32 = 64;
/// Most pixels on the picture's short side. Each particle is one pixel, so
/// more would only thin the crowd out.
const PICTURE_SIDE: u32 = 1440;
/// The haze is soft, so it needs few pixels.
const HAZE_DIVISOR: u32 = 4;
/// The picture's short side spans this many units at distance 1.
const LENS: f32 = 2.75;
const PARAM_ROWS: usize = 18 + 4 * WAVES + JETS + STREAMS + GLINTS;
const PARTICLE_BYTES: u64 = 32;
const HDR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// Joins the shared WGSL with one shader's own.
macro_rules! shader {
    ($($file:literal),+) => {
        concat!($(include_str!(concat!("shaders/", $file, ".wgsl")), "\n"),+)
    };
}

const CURL: &str = shader!("common", "curl");
const STIR: &str = shader!("common", "stir");
const GATHER: &str = shader!("common", "gather");
const PRESSURE: &str = shader!("pressure");
const SETTLE: &str = shader!("common", "settle");
const DUST: &str = shader!("common", "shapes", "dust");
const LIGHT: &str = shader!("common", "light");
const SPLAT: &str = shader!("common", "paint", "splat");
const HAZE: &str = shader!("common", "paint", "haze");
const RESOLVE: &str = shader!("common", "resolve");
const BLOOM: &str = shader!("bloom");
const GRADE: &str = shader!("common", "grade");

/// A compute shader and the resources it runs on.
#[derive(Debug)]
struct Pass {
    pipeline: wgpu::ComputePipeline,
    bindings: wgpu::BindGroup,
    groups: [u32; 3],
}

impl Pass {
    fn run(&self, pass: &mut wgpu::ComputePass<'_>) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bindings, &[]);
        let [x, y, z] = self.groups;
        pass.dispatch_workgroups(x, y, z);
    }
}

type Constants<'a> = &'a [(&'a str, f64)];

fn module(device: &wgpu::Device, label: &str, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

fn kernel(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    entry: &str,
    constants: Constants<'_>,
) -> wgpu::ComputePipeline {
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(label),
        layout: None,
        module: &module(device, label, source),
        entry_point: Some(entry),
        compilation_options: wgpu::PipelineCompilationOptions {
            constants,
            ..Default::default()
        },
        cache: None,
    })
}

/// Binds resources to a shader's slots, counted from `first`.
fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    first: u32,
    resources: &[wgpu::BindingResource<'_>],
) -> wgpu::BindGroup {
    let entries: Vec<_> = (first..)
        .zip(resources)
        .map(|(binding, resource)| wgpu::BindGroupEntry {
            binding,
            resource: resource.clone(),
        })
        .collect();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries: &entries,
    })
}

fn buffer(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size,
        // Read back by the tests.
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

fn texture(device: &wgpu::Device, label: &str, size: [u32; 3]) -> wgpu::TextureView {
    let [width, height, depth_or_array_layers] = size;
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: if depth_or_array_layers > 1 {
                wgpu::TextureDimension::D3
            } else {
                wgpu::TextureDimension::D2
            },
            format: HDR,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

fn view(texture: &wgpu::TextureView) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::TextureView(texture)
}

/// Everything sized to the picture.
#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    haze_size: [u32; 2],
    specks: wgpu::Buffer,
    splat: Pass,
    haze: Pass,
    /// One per frame parity: each reads the picture the other wrote.
    resolve: [Pass; 2],
    /// Per parity, the halvings and then the widenings.
    bloom: [Vec<Pass>; 2],
    grade: [wgpu::BindGroup; 2],
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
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
    bloom_down: wgpu::ComputePipeline,
    bloom_up: wgpu::ComputePipeline,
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
        let params = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("particles params"),
            contents: &[0; PARAM_ROWS * 16],
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });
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
            bloom_down: kernel(device, "bloom down", BLOOM, "down", &[]),
            bloom_up: kernel(device, "bloom up", BLOOM, "up", &[]),
            grade: grade_pipeline(device, output),
            quality,
            frame: 0,
            params,
            crowd,
            particles,
            light,
            sampler,
            picture: None,
        }
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        let (width, height) = (width.max(1), height.max(1));
        let short = width.min(height);
        let fit = |side: u32| {
            if short > PICTURE_SIDE {
                side * PICTURE_SIDE / short
            } else {
                side
            }
            .max(1)
        };
        let size = [fit(width), fit(height)];
        if self.picture.as_ref().is_none_or(|p| p.size != size) {
            self.picture = Some(self.picture(device, size));
        }
    }

    fn picture(&self, device: &wgpu::Device, size: [u32; 2]) -> Picture {
        let pass = |pipeline: &wgpu::ComputePipeline,
                    size: [u32; 2],
                    resources: &[wgpu::BindingResource<'_>]| Pass {
            bindings: bind(device, &pipeline.get_bind_group_layout(0), 0, resources),
            pipeline: pipeline.clone(),
            groups: [size[0].div_ceil(8), size[1].div_ceil(8), 1],
        };
        let uniform = || self.params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&self.sampler);
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);

        let haze_size = size.map(|side| side.div_ceil(HAZE_DIVISOR));
        let specks = buffer(
            device,
            "specks",
            u64::from(size[0]) * u64::from(size[1]) * 12,
        );
        let haze = flat("haze", haze_size);
        let pictures = [flat("picture 0", size), flat("picture 1", size)];
        let level_size = |level: usize| size.map(|side| (side >> (level + 1)).max(1));
        let levels: Vec<_> = (0..BLOOM_LEVELS)
            .map(|level| flat("bloom", level_size(level)))
            .collect();
        // The smallest level has nothing wider to add, so it stays as it is.
        let widened: Vec<_> = (0..BLOOM_LEVELS - 1)
            .map(|level| flat("wide bloom", level_size(level)))
            .collect();
        let bloom = [0, 1].map(|parity| {
            let down = (0..BLOOM_LEVELS).map(|level| {
                let source = level
                    .checked_sub(1)
                    .map_or(&pictures[parity], |i| &levels[i]);
                pass(
                    &self.bloom_down,
                    level_size(level),
                    &[view(source), filter(), view(&levels[level])],
                )
            });
            let up = (0..BLOOM_LEVELS - 1).rev().map(|level| {
                let wider = widened.get(level + 1).unwrap_or(&levels[level + 1]);
                pass(
                    &self.bloom_up,
                    level_size(level),
                    &[
                        view(&levels[level]),
                        filter(),
                        view(&widened[level]),
                        view(wider),
                    ],
                )
            });
            down.chain(up).collect()
        });
        Picture {
            splat: Pass {
                groups: [self.quality.particles.div_ceil(256), 1, 1],
                ..pass(
                    &self.splat,
                    size,
                    &[
                        uniform(),
                        self.particles.as_entire_binding(),
                        view(&self.light),
                        filter(),
                        specks.as_entire_binding(),
                    ],
                )
            },
            haze: pass(
                &self.haze,
                haze_size,
                &[uniform(), view(&self.light), filter(), view(&haze)],
            ),
            resolve: [0, 1].map(|parity| {
                pass(
                    &self.resolve,
                    size,
                    &[
                        uniform(),
                        specks.as_entire_binding(),
                        view(&haze),
                        view(&pictures[1 - parity]),
                        filter(),
                        view(&pictures[parity]),
                    ],
                )
            }),
            bloom,
            grade: [0, 1].map(|parity| {
                bind(
                    device,
                    &self.grade.get_bind_group_layout(0),
                    0,
                    &[
                        uniform(),
                        view(&pictures[parity]),
                        view(&widened[0]),
                        filter(),
                    ],
                )
            }),
            size,
            haze_size,
            specks,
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
        let Some(picture) = &self.picture else {
            return;
        };
        let rows = params(motion, picture, self.quality, self.frame, dt);
        queue.write_buffer(&self.params, 0, bytemuck::cast_slice(&rows));
        encoder.clear_buffer(&self.crowd, 0, None);
        encoder.clear_buffer(&picture.specks, 0, None);
        let parity = (self.frame % 2) as usize;
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("particles"),
                timestamp_writes: None,
            });
            for step in &self.stir {
                step.run(&mut pass);
            }
            for _ in 0..PRESSURE_ROUNDS {
                for half in &self.pressure {
                    half.run(&mut pass);
                }
            }
            for step in [
                &self.settle,
                &self.dust,
                &self.lighting,
                &picture.splat,
                &picture.haze,
                &picture.resolve[parity],
            ] {
                step.run(&mut pass);
            }
            for step in &picture.bloom[parity] {
                step.run(&mut pass);
            }
        }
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
        self.frame = self.frame.wrapping_add(1);
    }
}

fn grade_pipeline(device: &wgpu::Device, output: wgpu::TextureFormat) -> wgpu::RenderPipeline {
    let module = module(device, "grade", GRADE);
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("grade"),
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
            entry_point: Some("develop"),
            compilation_options: wgpu::PipelineCompilationOptions::default(),
            targets: &[Some(output.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// Lays the motion out as `Params` in `common.wgsl`.
fn params(
    motion: &Motion,
    picture: &Picture,
    quality: Quality,
    frame: u32,
    dt: f32,
) -> [Vec4; PARAM_ROWS] {
    let row = |[x, y, z]: Vec3, w: f32| [x, y, z, w];
    let [width, height] = picture.size.map(|side| side as f32);
    let short = width.min(height);
    let forward = normalize(motion.eye.map(|x| -x));
    let right = normalize(cross(forward, [0.0, 1.0, 0.0]));
    let up = cross(right, forward);
    let distance = motion.eye.iter().map(|x| x * x).sum::<f32>().sqrt();
    // Keeps the cloud as bright with any number of particles or pixels.
    let light = 620_000.0 / quality.particles as f32 * (short * short / (1000.0 * 1000.0));
    let [cloud, knot, galaxy, sphere, cube] = motion.looks;
    let head = [
        row(right, LENS * short / width),
        row(up, LENS * short / height),
        // Focus a little in front of the middle, where the detail is.
        row(forward, distance - 0.45 * motion.radius),
        row(motion.eye, quality.particles as f32),
        row(motion.axis, motion.spin),
        [motion.time, dt, frame as f32, light],
        [
            width,
            height,
            picture.haze_size[0] as f32,
            picture.haze_size[1] as f32,
        ],
        [cloud, knot, galaxy, motion.radius],
        [sphere, cube, motion.grip, motion.variation],
        [motion.ripples, motion.fourth, knot + sphere + cube, 0.0],
        row(motion.frame[0], 0.0),
        row(motion.frame[1], 0.0),
        motion.change.row(),
        motion.change.sweep(),
        [motion.drive, motion.tension, motion.drain, motion.loudness],
        [motion.bass, motion.bass_pitch, motion.stir, motion.mids],
        [motion.source, motion.rings, motion.shiver, motion.dye],
        [motion.drop_age, motion.drop, motion.beat, 0.0],
    ];
    let mut rows = [[0.0; 4]; PARAM_ROWS];
    let all = head
        .iter()
        .chain(&motion.waves)
        .chain(&motion.origins)
        .chain(&motion.leans)
        .chain(&motion.folds)
        .chain(&motion.jets)
        .chain(&motion.streams)
        .chain(&motion.glints);
    for (slot, value) in rows.iter_mut().zip(all) {
        *slot = *value;
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MusicEvents;
    use crate::levels::Levels;

    /// Catches shader mistakes on machines without a GPU, such as CI.
    #[test]
    fn every_shader_is_valid() {
        use wgpu::naga::{front::wgsl, valid};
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
            ("bloom", BLOOM),
            ("grade", GRADE),
        ] {
            let module = wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
            valid::Validator::new(valid::ValidationFlags::all(), valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(source)));
        }
    }

    /// Runs the real shaders, where there is a GPU to run them on.
    #[test]
    fn draws_a_cloud_that_stays_finite_through_a_drop() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) =
            pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
        else {
            eprintln!("skipped: no GPU");
            return;
        };
        let Ok((device, queue)) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
        else {
            eprintln!("skipped: the GPU can't run this visualizer");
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
        for step in 0..120 {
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
                (step - 40) as f32 / 60.0
            };
            events.tension = if step < 40 { 1.0 } else { 0.0 };
            events.kick.hit = step % 20 == 0;
            events.kick.strength = 1.0;
            events.snare.hit = step % 40 == 10;
            events.snare.strength = 1.0;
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
}
