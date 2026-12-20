//! Runs the Oscilloscope's passes through the rig: the beam alone, the
//! phosphor's afterglow, the CRT's face, bloom, and the grade.

use encase::ShaderType;

use super::Quality;
use super::motion::{Motion, ROWS};
use crate::frame::{PARTIALS, WAVEFORM_SAMPLES};
use crate::gpu::{self, Vec4, shader};
use crate::pace::Level;
use crate::rig::{self, Rig};

/// The glow is soft, so it is kept at half the picture's size.
const GLOW_SCALE: f32 = 0.5;
/// How bright the afterglow is next to the live beam.
const AFTERGLOW: f32 = 0.5;

/// Matches `Scope` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    variants: Vec4,
    trace: Vec4,
    partials: [Vec4; PARTIALS],
    reach: [Vec4; 2],
}

const BEAM: &str = shader!("shaders/common.wgsl", "shaders/beam.wgsl");
const GLOW: &str = shader!("shaders/common.wgsl", "shaders/glow.wgsl");
const FACE: &str = shader!("shaders/common.wgsl", "shaders/face.wgsl");
const GRADE: &str = shader!("shaders/grade.wgsl");

/// Everything sized to the picture.
#[derive(Debug)]
struct Picture {
    size: [u32; 2],
    beam: wgpu::TextureView,
    /// Last frame's afterglow and this frame's, swapped every frame.
    glow: [wgpu::TextureView; 2],
    /// Per frame parity: the beam and the glow the frame starts from.
    settle: [wgpu::BindGroup; 2],
    /// Per frame parity: the beam and the glow the frame ends with.
    face: [wgpu::BindGroup; 2],
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    level: Level,
    /// The size of the frame to draw into.
    target: [u32; 2],
    queue: wgpu::Queue,
    rig: Rig,
    params: wgpu::Buffer,
    waves: wgpu::Buffer,
    scene: wgpu::BindGroup,
    pair: wgpu::BindGroupLayout,
    carry: wgpu::RenderPipeline,
    /// Draws the last picture's glow into the new one after a resize.
    carried: Option<wgpu::BindGroup>,
    /// Set when the glow must start from black on the next frame.
    dark: bool,
    beam: wgpu::RenderPipeline,
    glow: wgpu::RenderPipeline,
    face: wgpu::RenderPipeline,
    grade: wgpu::RenderPipeline,
    frame: usize,
    picture: Option<Picture>,
}

impl Gpu {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: wgpu::TextureFormat,
        quality: Quality,
    ) -> Self {
        let quality = Quality {
            side: quality.side.clamp(64, 4096),
        };
        let rig = Rig::new(device, queue);
        let params = gpu::uniform_buffer::<Params>(device, "scope params");
        let waves = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("scope waves"),
            size: (ROWS * WAVEFORM_SAMPLES * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let scene_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scope"),
            entries: &[
                rig::entry(0, rig::uniform_type()),
                rig::entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
            ],
        });
        let scene = gpu::bind(
            device,
            &scene_layout,
            0,
            &[params.as_entire_binding(), waves.as_entire_binding()],
        );
        // Two pictures one pass reads from another.
        let pair = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scope pair"),
            entries: &[
                rig::entry(0, rig::texture_type(wgpu::TextureViewDimension::D2)),
                rig::entry(1, rig::texture_type(wgpu::TextureViewDimension::D2)),
            ],
        });
        Self {
            beam: rig.light(device, &scene_layout, None, "scope beam", BEAM, "draw_beam"),
            glow: rig.light(
                device,
                &scene_layout,
                Some(&pair),
                "scope glow",
                GLOW,
                "settle_glow",
            ),
            face: rig.light(
                device,
                &scene_layout,
                Some(&pair),
                "scope face",
                FACE,
                "draw_face",
            ),
            grade: rig.grade(device, &scene_layout, None, GRADE, "draw_frame", output),
            carry: rig.light(
                device,
                &scene_layout,
                Some(&pair),
                "scope carry",
                GLOW,
                "carry_glow",
            ),
            carried: None,
            dark: true,
            quality,
            level: Level::default(),
            target: [1, 1],
            queue: queue.clone(),
            rig,
            params,
            waves,
            scene,
            pair,
            frame: 0,
            picture: None,
        }
    }

    /// The glass goes dark: the next frame starts without any afterglow.
    pub fn show(&mut self) {
        self.dark = true;
    }

    /// Lets go of the picture until the next `resize`.
    pub fn rest(&mut self) {
        self.rig.rest();
        self.picture = None;
        self.carried = None;
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    pub fn set_level(&mut self, device: &wgpu::Device, level: Level) {
        self.level = level;
        self.rig.set_headroom(level.headroom);
        if self.picture.is_some() {
            self.fit(device);
        }
    }

    /// Makes the picture the size it should be.
    fn fit(&mut self, device: &wgpu::Device) {
        let size = self.level.picture(self.target, self.quality.side);
        if self.picture.as_ref().is_none_or(|p| p.size != size) {
            self.rig.resize(device, &self.queue, size[0], size[1]);
            let picture = self.picture(device, size);
            // The glow carries over to the new size, so a steady note
            // doesn't dim when the picture changes size.
            self.carried = self.picture.take().map(|old| {
                gpu::bind(
                    device,
                    &self.pair,
                    0,
                    &[
                        gpu::view(&picture.beam),
                        gpu::view(&old.glow[self.frame % 2]),
                    ],
                )
            });
            self.picture = Some(picture);
        }
    }

    fn picture(&self, device: &wgpu::Device, size: [u32; 2]) -> Picture {
        let [width, height] = size;
        let beam = rig::target(device, "scope beam", width, height);
        // A picture that is dark before the first frame: new textures are
        // cleared by wgpu.
        let half = |side: u32| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let half = (side as f32 * GLOW_SCALE).round() as u32;
            half.max(2)
        };
        let glow = [(); 2].map(|()| rig::target(device, "scope glow", half(width), half(height)));
        let pair = |now: &wgpu::TextureView, glow: &wgpu::TextureView| {
            gpu::bind(device, &self.pair, 0, &[gpu::view(now), gpu::view(glow)])
        };
        Picture {
            size,
            settle: [pair(&beam, &glow[0]), pair(&beam, &glow[1])],
            face: [pair(&beam, &glow[1]), pair(&beam, &glow[0])],
            beam,
            glow,
        }
    }

    pub fn render(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        motion: &Motion,
    ) {
        let Some(picture) = &self.picture else {
            return;
        };
        gpu::write_uniform(queue, &self.params, &params(motion));
        queue.write_buffer(
            &self.waves,
            0,
            bytemuck::cast_slice(motion.trace.rows.as_flattened()),
        );
        #[allow(clippy::cast_possible_truncation)]
        self.rig.set_time(queue, motion.time as f32, motion.dt);

        let parity = self.frame % 2;
        if std::mem::take(&mut self.dark) {
            self.carried = None;
            for glow in &picture.glow {
                rig::begin(encoder, "scope dark glass", glow);
            }
        } else if let Some(carried) = self.carried.take() {
            let mut pass = rig::begin(encoder, "scope carry", &picture.glow[parity]);
            pass.set_pipeline(&self.carry);
            pass.set_bind_group(0, self.rig.shared(), &[]);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.set_bind_group(3, &carried, &[]);
            pass.draw(0..3, 0..1);
        }
        self.frame = self.frame.wrapping_add(1);
        {
            let mut pass = rig::begin(encoder, "scope beam", &picture.beam);
            pass.set_pipeline(&self.beam);
            pass.set_bind_group(0, self.rig.shared(), &[]);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = rig::begin(encoder, "scope glow", &picture.glow[1 - parity]);
            pass.set_pipeline(&self.glow);
            pass.set_bind_group(0, self.rig.shared(), &[]);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.set_bind_group(3, &picture.settle[parity], &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = self.rig.draw(encoder);
            pass.set_pipeline(&self.face);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.set_bind_group(3, &picture.face[parity], &[]);
            pass.draw(0..3, 0..1);
        }
        self.rig.bloom(encoder);
        {
            let mut pass = rig::begin(encoder, "scope frame", target);
            pass.set_pipeline(&self.grade);
            pass.set_bind_group(0, self.rig.shared(), &[]);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.set_bind_group(2, self.rig.developed(), &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

fn params(motion: &Motion) -> Params {
    let trace = &motion.trace;
    let [x, y, z] = motion.variants;
    let r = trace.reach;
    Params {
        variants: Vec4::new(x, y, z, 0.0),
        trace: Vec4::new(trace.spread, motion.keep, AFTERGLOW, 0.0),
        partials: trace
            .partials
            .map(|[cycles, amp, phase]| Vec4::new(cycles, amp, phase, 0.0)),
        reach: [
            Vec4::new(r[0], r[1], r[2], r[3]),
            Vec4::new(r[4], r[5], 0.0, 0.0),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Frame;
    use crate::gpu::testing::{check_shader, test_device};

    #[test]
    fn shaders_are_valid() {
        check_shader("beam", &rig::light_source(BEAM));
        check_shader("glow", &rig::light_source(GLOW));
        check_shader("face", &rig::light_source(FACE));
        check_shader("grade", &rig::grade_source(GRADE));
    }

    /// Draws `frames` frames of a steady tone in `look`, and returns the
    /// finished picture's red, green, and blue, top row first.
    fn draw(width: u32, height: u32, look: usize, frames: usize) -> Option<Vec<[u8; 3]>> {
        draw_then(width, height, look, frames, 0)
    }

    /// As `draw`, then `silent` more frames with the music stopped.
    fn draw_then(
        width: u32,
        height: u32,
        look: usize,
        frames: usize,
        silent: usize,
    ) -> Option<Vec<[u8; 3]>> {
        let (device, queue) = test_device()?;
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut gpu = Gpu::new(&device, &queue, format, Quality::default());
        gpu.resize(&device, width, height);
        let target = device.create_texture(&wgpu::TextureDescriptor {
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
        let view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut motion = Motion::default();
        motion.set_look(look, true);
        let mut frame = Frame {
            playing: true,
            ..Frame::default()
        };
        for i in 0..WAVEFORM_SAMPLES {
            let x = i as f32 / WAVEFORM_SAMPLES as f32 * std::f32::consts::TAU;
            frame.waveform[i] = 0.8 * (x * 3.0).sin();
            frame.band_waves[0][i] = 0.5 * (x * 3.0).sin();
            frame.band_waves[1][i] = 0.3 * (x * 6.0).sin();
            frame.band_waves[2][i] = 0.2 * (x * 9.0).sin();
            frame.band_waves[3][i] = 0.1 * (x * 20.0).sin();
        }
        frame.partials = [
            [3.0, 0.5, 0.0],
            [6.0, 0.3, 0.0],
            [9.0, 0.2, 0.0],
            [20.0, 0.1, 0.0],
            [12.0, 0.05, 0.0],
        ];
        for step in 0..frames + silent {
            frame.playing = step < frames;
            motion.update(1.0 / 60.0, &frame);
            let mut encoder =
                device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
            gpu.render(&queue, &mut encoder, &view, &motion);
            queue.submit([encoder.finish()]);
        }

        let row = (width * 4).next_multiple_of(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(row * height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: None,
                },
            },
            target.size(),
        );
        queue.submit([encoder.finish()]);
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, Result::unwrap);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let bytes = buffer.slice(..).get_mapped_range().unwrap().to_vec();
        Some(
            (0..height)
                .flat_map(|y| (0..width).map(move |x| (x, y)))
                .map(|(x, y)| {
                    let i = (y * row + x * 4) as usize;
                    [bytes[i], bytes[i + 1], bytes[i + 2]]
                })
                .collect(),
        )
    }

    #[test]
    fn the_beam_lights_the_glass_and_the_bezel_stays_dark() {
        let (width, height) = (400, 300);
        let Some(picture) = draw(width, height, 2, 30) else {
            return;
        };
        let at = |x: u32, y: u32| picture[(y * width + x) as usize];
        // The classic look draws one trace across the middle: somewhere in
        // each of a handful of columns, green is lit hard.
        let lit = (0..width)
            .step_by(40)
            .filter(|&x| (0..height).any(|y| at(x + 20, y)[1] > 200))
            .count();
        assert!(lit >= 8, "the trace is lit in {lit} of 10 columns");
        // The phosphor is green: the beam's green outweighs its blue.
        let beam = (0..height)
            .map(|y| at(width / 2, y))
            .max_by_key(|p| p[1])
            .unwrap_or_default();
        assert!(beam[1] > beam[0] && beam[1] > 200, "the beam is {beam:?}");
        // The corner is bezel, and almost black.
        let corner = at(2, 2);
        assert!(
            corner.iter().all(|&c| c < 40),
            "the corner shows {corner:?}"
        );
    }

    #[test]
    fn the_bands_peel_into_lanes_down_the_glass() {
        let (width, height) = (400, 300);
        let Some(picture) = draw(width, height, 0, 150) else {
            return;
        };
        let at = |x: u32, y: u32| picture[(y * width + x) as usize];
        // Rows of the lower half hold the bass and sub lanes, which the
        // classic look leaves dark.
        let bright_rows = |from: u32, to: u32| {
            (from..to)
                .filter(|&y| (0..width).any(|x| at(x, y)[1] > 180))
                .count()
        };
        let lower = bright_rows(height * 11 / 20, height * 17 / 20);
        assert!(
            lower > 6,
            "only {lower} rows of lanes are lit below the middle"
        );
    }

    #[test]
    fn the_sines_and_their_sum_are_drawn_in_the_second_look() {
        let (width, height) = (400, 300);
        let Some(picture) = draw(width, height, 1, 150) else {
            return;
        };
        let at = |x: u32, y: u32| picture[(y * width + x) as usize];
        // The partials' sum and the lowest lane are warm: red well above blue.
        let warm = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let [r, g, b] = at(x, y);
                r > 200 && g > 120 && b < 120
            })
            .count();
        assert!(warm > 100, "only {warm} warm pixels");
        // Cool lanes (the cyan and blue sines) light rows in the lower half.
        let cool_rows = (height / 2..height)
            .filter(|&y| (0..width).any(|x| at(x, y)[2] > 200))
            .count();
        assert!(cool_rows > 4, "only {cool_rows} rows of cool lanes");
    }

    /// The brightest green anywhere off the middle band, where the graticule's
    /// axis would otherwise count.
    fn peak_green(picture: &[[u8; 3]], width: u32, height: u32) -> u8 {
        (0..height)
            .filter(|y| y.abs_diff(height / 2) > height / 10)
            .flat_map(|y| (20..width - 20).map(move |x| (x, y)))
            .map(|(x, y)| picture[(y * width + x) as usize][1])
            .max()
            .unwrap_or(0)
    }

    #[test]
    fn the_afterglow_fades_once_the_music_stops() {
        let (width, height) = (400, 300);
        let (Some(playing), Some(silent)) = (
            draw(width, height, 2, 30),
            draw_then(width, height, 2, 30, 60),
        ) else {
            return;
        };
        let before = peak_green(&playing, width, height);
        let after = peak_green(&silent, width, height);
        // A glow that stuck on a stale picture would keep the old trace lit.
        assert!(before > 200, "the trace shows {before}");
        assert!(
            after < 90,
            "the afterglow still shows {after} a second later"
        );
    }
}
