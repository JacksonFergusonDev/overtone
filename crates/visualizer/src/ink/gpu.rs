//! Runs the Ink shaders: the fluid, the ink it carries, and the finished
//! picture.

use encase::ShaderType;

use super::Quality;
use super::motion::{CUTS, Motion, NIBS, POPS, WELLS, WHIRLS};
use super::score::{TOTALS, VOICES};
use crate::gpu::{
    Bloom, BloomPasses, Pass, Vec4, bind, buffer, grade_pipeline, kernel, shader, texture,
    texture_of, uniform_buffer, view, write_uniform,
};

/// Rounds of pressure solving per step.
const PRESSURE_ROUNDS: usize = 16;
/// How much larger than the picture the tank is, so its walls stay unseen.
const TANK: f32 = 1.06;
/// Most pixels on the picture's short side.
const PICTURE_SIDE: u32 = 1440;

/// Matches `Params` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    size: Vec4,
    cells: Vec4,
    time: Vec4,
    change: Vec4,
    sweep: Vec4,
    mood: Vec4,
    bass: Vec4,
    beat: Vec4,
    drop: Vec4,
    focus: Vec4,
    marble: Vec4,
    comb: Vec4,
    mandala: Vec4,
    foam: Vec4,
    wells: [Vec4; WELLS],
    nibs: [Vec4; NIBS],
    hairs: [Vec4; NIBS],
    whirls: [Vec4; WHIRLS],
    slashes: [Vec4; CUTS],
    cuts: [Vec4; CUTS],
    pops: [Vec4; POPS],
    washes: [Vec4; VOICES],
}

const STIR: &str = shader!(
    "shaders/common.wgsl",
    "shaders/flows.wgsl",
    "shaders/stir.wgsl"
);
const GATHER: &str = shader!("shaders/gather.wgsl");
const PRESSURE: &str = shader!("shaders/common.wgsl", "shaders/pressure.wgsl");
const SETTLE: &str = shader!("shaders/settle.wgsl");
const CURRENT: &str = shader!(
    "shaders/common.wgsl",
    "shaders/flows.wgsl",
    "shaders/current.wgsl"
);
const INK: &str = shader!(
    "shaders/common.wgsl",
    "shaders/flows.wgsl",
    "shaders/ink.wgsl"
);
const DEVELOP: &str = shader!("shaders/common.wgsl", "shaders/develop.wgsl");
const GRADE: &str = shader!(
    "shaders/common.wgsl",
    "../shaders/screen.wgsl",
    "shaders/grade.wgsl"
);

/// The fluid and the ink in it. Its size follows the picture's shape, not its
/// pixels, so the ink outlives a picture that is let go of.
#[derive(Debug)]
struct Tank {
    /// Half its size, with the picture's short side from -1 to 1.
    half: [f32; 2],
    cells: [u32; 2],
    /// Two textures that take turns holding the newest ink.
    ink: [wgpu::TextureView; 2],
    /// Stir and gather.
    stir: [Pass; 2],
    /// The two halves of the checkerboard.
    pressure: [Pass; 2],
    settle: Pass,
    current: Pass,
    /// Per frame parity: each reads the ink the other wrote.
    carry: [Pass; 2],
}

/// Everything sized to the picture's pixels.
#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    /// Per frame parity, like `carry`.
    develop: [Pass; 2],
    bloom: BloomPasses,
    grade: wgpu::BindGroup,
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    frame: u32,
    /// Frames since the tank was last filled.
    drawn: u32,
    params: wgpu::Buffer,
    score: wgpu::Buffer,
    sampler: wgpu::Sampler,
    stir: wgpu::ComputePipeline,
    gather: wgpu::ComputePipeline,
    pressure: [wgpu::ComputePipeline; 2],
    settle: wgpu::ComputePipeline,
    current: wgpu::ComputePipeline,
    carry: wgpu::ComputePipeline,
    develop: wgpu::ComputePipeline,
    bloom: Bloom,
    grade: wgpu::RenderPipeline,
    tank: Option<Tank>,
    picture: Option<Picture>,
}

impl Gpu {
    pub fn new(device: &wgpu::Device, output: wgpu::TextureFormat, quality: Quality) -> Self {
        let quality = Quality {
            grid: quality.grid.clamp(32, 512).next_multiple_of(8),
            detail: quality.detail.clamp(1, 8),
        };
        Self {
            params: uniform_buffer::<Params>(device, "ink params"),
            score: buffer(device, "score", TOTALS as u64 * 16),
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ink sampler"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            stir: kernel(device, "stir ink", STIR, "main", &[]),
            gather: kernel(device, "gather ink", GATHER, "main", &[]),
            pressure: ["even", "odd"]
                .map(|entry| kernel(device, "ink pressure", PRESSURE, entry, &[])),
            settle: kernel(device, "settle ink", SETTLE, "main", &[]),
            current: kernel(device, "ink current", CURRENT, "main", &[]),
            carry: kernel(device, "carry ink", INK, "main", &[]),
            develop: kernel(device, "develop ink", DEVELOP, "main", &[]),
            bloom: Bloom::new(device),
            grade: grade_pipeline(device, output, GRADE),
            quality,
            frame: 0,
            drawn: 0,
            tank: None,
            picture: None,
        }
    }

    /// Lets go of the picture until the next `resize`. The tank keeps its ink.
    pub fn rest(&mut self) {
        self.picture = None;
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
        if self.picture.as_ref().is_some_and(|p| p.size == size) {
            return;
        }
        let most = device.limits().max_texture_dimension_2d / self.quality.detail;
        let cells = tank_cells(size, self.quality.grid, most);
        let tank = match self.tank.take() {
            Some(tank) if tank.cells == cells => tank,
            _ => {
                self.drawn = 0;
                self.tank(device, cells)
            }
        };
        self.picture = Some(self.picture(device, size, &tank));
        self.tank = Some(tank);
    }

    fn tank(&self, device: &wgpu::Device, cells: [u32; 2]) -> Tank {
        let cell = 2.0 * TANK / self.quality.grid as f32;
        let half = cells.map(|n| n as f32 * cell / 2.0);
        let ink_size = cells.map(|n| n * self.quality.detail);

        let pass = |pipeline: &wgpu::ComputePipeline,
                    size: [u32; 2],
                    resources: &[wgpu::BindingResource<'_>]| {
            Pass::flat(device, pipeline, size, resources)
        };
        let uniform = || self.params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&self.sampler);
        let flat = |label, [w, h]: [u32; 2]| texture(device, label, [w, h, 1]);
        let bytes = u64::from(cells[0]) * u64::from(cells[1]) * 4;
        let excess = buffer(device, "ink excess", bytes);
        let pressure = buffer(device, "ink pressure", bytes);
        let velocity = flat("ink velocity", cells);
        let stirred = flat("stirred ink velocity", cells);
        let current_size = ink_size.map(|side| side.div_ceil(2));
        let current = flat("ink current", current_size);
        let ink = ["ink 0", "ink 1"].map(|label| {
            let [w, h] = ink_size;
            texture_of(device, label, [w, h, 1], wgpu::TextureFormat::Rg32Float)
        });
        let checkerboard = [cells[0] / 2, cells[1]];
        Tank {
            stir: [
                pass(
                    &self.stir,
                    cells,
                    &[uniform(), view(&velocity), filter(), view(&stirred)],
                ),
                pass(
                    &self.gather,
                    cells,
                    &[view(&stirred), excess.as_entire_binding()],
                ),
            ],
            pressure: self.pressure.each_ref().map(|pipeline| {
                pass(
                    pipeline,
                    checkerboard,
                    &[
                        uniform(),
                        excess.as_entire_binding(),
                        pressure.as_entire_binding(),
                    ],
                )
            }),
            settle: pass(
                &self.settle,
                cells,
                &[
                    view(&stirred),
                    pressure.as_entire_binding(),
                    view(&velocity),
                ],
            ),
            current: pass(
                &self.current,
                current_size,
                &[uniform(), view(&velocity), filter(), view(&current)],
            ),
            carry: [0, 1].map(|parity| {
                pass(
                    &self.carry,
                    ink_size,
                    &[
                        uniform(),
                        view(&current),
                        filter(),
                        view(&ink[1 - parity]),
                        view(&ink[parity]),
                    ],
                )
            }),
            half,
            cells,
            ink,
        }
    }

    fn picture(&self, device: &wgpu::Device, size: [u32; 2], tank: &Tank) -> Picture {
        let uniform = || self.params.as_entire_binding();
        let filter = || wgpu::BindingResource::Sampler(&self.sampler);
        let developed = texture(device, "ink picture", [size[0], size[1], 1]);
        let pictures = [developed.clone(), developed.clone()];
        let bloom = self.bloom.passes(device, &self.sampler, &pictures, size);
        Picture {
            develop: tank.ink.each_ref().map(|ink| {
                Pass::flat(
                    device,
                    &self.develop,
                    size,
                    &[
                        uniform(),
                        view(ink),
                        self.score.as_entire_binding(),
                        view(&developed),
                    ],
                )
            }),
            grade: bind(
                device,
                &self.grade.get_bind_group_layout(0),
                0,
                &[uniform(), view(&developed), view(&bloom.glow), filter()],
            ),
            bloom,
            size,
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
        let (Some(tank), Some(picture)) = (&self.tank, &self.picture) else {
            return;
        };
        let params = params(motion, picture.size, tank, self.quality, self.drawn, dt);
        write_uniform(queue, &self.params, &params);
        queue.write_buffer(&self.score, 0, bytemuck::cast_slice(&motion.score.totals()));
        let parity = (self.frame % 2) as usize;
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("ink"),
                timestamp_writes: None,
            });
            for step in &tank.stir {
                step.run(&mut pass);
            }
            for _ in 0..PRESSURE_ROUNDS {
                for half in &tank.pressure {
                    half.run(&mut pass);
                }
            }
            tank.settle.run(&mut pass);
            tank.current.run(&mut pass);
            tank.carry[parity].run(&mut pass);
            picture.develop[parity].run(&mut pass);
            for step in &picture.bloom.steps[0] {
                step.run(&mut pass);
            }
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ink grade"),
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
        pass.set_bind_group(0, &picture.grade, &[]);
        pass.draw(0..3, 0..1);
        self.frame = self.frame.wrapping_add(1);
        self.drawn = self.drawn.saturating_add(1);
    }
}

/// Lays the motion out as `Params` in `common.wgsl`.
fn params(
    motion: &Motion,
    size: [u32; 2],
    tank: &Tank,
    quality: Quality,
    frame: u32,
    dt: f32,
) -> Params {
    let [width, height] = size.map(|side| side as f32);
    let sweep = motion.sweep();
    Params {
        size: Vec4::new(width, height, tank.half[0], tank.half[1]),
        cells: Vec4::new(
            tank.cells[0] as f32,
            tank.cells[1] as f32,
            quality.detail as f32,
            0.0,
        ),
        time: Vec4::new(motion.time, dt, frame as f32, motion.score.since()),
        change: Vec4::new(
            motion.change.origin() as f32,
            motion.change.target() as f32,
            motion.change.progress(),
            motion.pace,
        ),
        sweep: Vec4::new(
            sweep.x,
            sweep.y,
            tank.half[0] * sweep.x.abs() + tank.half[1] * sweep.y.abs(),
            0.45,
        ),
        mood: Vec4::new(motion.drive, motion.tension, motion.drain, motion.loudness),
        bass: Vec4::new(motion.bass, motion.bass_pitch, motion.ripple, motion.mids),
        beat: Vec4::new(
            motion.kick,
            (motion.kicks_heard % 64) as f32 * 0.37,
            motion.beat * motion.beat,
            0.0,
        ),
        drop: Vec4::new(motion.drop_age, motion.drop, motion.burst, motion.splash),
        focus: motion.focus,
        marble: motion.marble,
        comb: motion.comb,
        mandala: motion.mandala,
        foam: motion.foam,
        wells: motion.wells,
        nibs: motion.nibs,
        hairs: motion.hairs,
        whirls: motion.whirls,
        slashes: motion.slashes,
        cuts: motion.cuts,
        pops: motion.pops,
        washes: *motion.score.washes(),
    }
}

/// The tank's cells for a picture of `size`, `grid` along its short side and
/// at most `most` along the other.
fn tank_cells(size: [u32; 2], grid: u32, most: u32) -> [u32; 2] {
    let short = size[0].min(size[1]);
    // Whole blocks of 16 cells, half a checkerboard each.
    size.map(|side| {
        (side * grid)
            .div_ceil(short)
            .next_multiple_of(16)
            .min(most / 16 * 16)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::MusicEvents;
    use crate::gpu::testing::{check_shader, test_device};
    use crate::levels::Levels;

    #[test]
    fn a_very_wide_view_keeps_the_tank_within_the_texture_limit() {
        assert_eq!(tank_cells([1920, 1080], 256, 4096), [464, 256]);
        assert_eq!(tank_cells([8000, 100], 256, 4100), [4096, 256]);
    }

    #[test]
    fn every_shader_is_valid() {
        for (name, source) in [
            ("stir", STIR),
            ("gather", GATHER),
            ("pressure", PRESSURE),
            ("settle", SETTLE),
            ("current", CURRENT),
            ("ink", INK),
            ("develop", DEVELOP),
            ("grade", GRADE),
        ] {
            check_shader(name, source);
        }
    }

    /// Runs the real shaders, where there is a GPU to run them on.
    #[test]
    fn ink_stays_finite_through_drops_and_changes_of_look() {
        let Some((device, queue)) = test_device() else {
            return;
        };
        let [width, height] = [256_u32, 144];
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mut gpu = Gpu::new(
            &device,
            format,
            Quality {
                grid: 32,
                detail: 2,
            },
        );
        gpu.resize(&device, width, height);
        let picture = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width,
                height,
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
        motion.resize(width as f32, height as f32);
        let mut events = MusicEvents::default();
        for step in 0..420 {
            // Goes through every look, turning back once and cutting in once.
            match step {
                20 => motion.set_look(4, false),
                60 => motion.set_look(0, false),
                90 => motion.set_look(1, false),
                130 => motion.set_look(2, false),
                300 => motion.set_look(3, true),
                _ => {}
            }
            let since_drop = step % 200;
            events.dropped = since_drop == 80;
            events.drop_strength = 1.0;
            events.drop_age = if since_drop < 80 {
                99.0
            } else {
                (since_drop - 80) as f32 / 60.0
            };
            events.tension = if since_drop < 80 { 1.0 } else { 0.0 };
            events.kick.hit = step % 20 == 0;
            events.kick.strength = 1.0;
            events.snare.hit = step % 40 == 10;
            events.snare.strength = 1.0;
            events.downbeat = step % 80 == 0;
            motion.update(1.0 / 60.0, &events, &Levels::default());
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            gpu.render(&queue, &mut encoder, &target, &motion, 1.0 / 60.0);
            queue.submit([encoder.finish()]);
        }

        let read = |texture: &wgpu::Texture, bytes_per_pixel: u32| {
            let row = texture.width() * bytes_per_pixel;
            let row = row.next_multiple_of(256);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: u64::from(row * texture.height()),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row),
                        rows_per_image: None,
                    },
                },
                texture.size(),
            );
            queue.submit([encoder.finish()]);
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, Result::unwrap);
            device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
            buffer.slice(..).get_mapped_range().unwrap().to_vec()
        };
        let ink = gpu.tank.as_ref().unwrap().ink[0].texture();
        for pair in read(ink, 8).as_chunks::<8>().0 {
            let [age, _] = pair.as_chunks::<4>().0 else {
                unreachable!()
            };
            let age = f32::from_le_bytes(*age);
            assert!((-1.0..40.0).contains(&age), "ink of age {age}");
        }

        // Resting lets go of the picture, and the ink is still there after.
        let before = read(ink, 8);
        let ink = ink.clone();
        gpu.rest();
        assert!(gpu.picture.is_none());
        gpu.resize(&device, width, height);
        assert_eq!(gpu.tank.as_ref().unwrap().ink[0].texture(), &ink);
        assert!(gpu.drawn > 0, "the tank was filled again");
        assert_eq!(read(&ink, 8), before);

        let lit = read(&picture, 4)
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[0].max(p[1]).max(p[2]) > 30)
            .count();
        assert!(lit > 8_000, "only {lit} of 36,864 pixels are lit");
    }
}
