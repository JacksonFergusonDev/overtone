//! Runs the Pulsar shaders through the rig: the particles placed once per
//! frame, the fog and the star, the bloom, and the grade.

use encase::ShaderType;
use wgpu::util::{BufferInitDescriptor, DeviceExt};

use super::Quality;
use super::motion::{HATS, KICKS, Motion, SNARES};
use crate::frame::{SPECTRUM_BINS, WAVEFORM_SAMPLES};
use crate::gpu::{self, Vec4, shader, uniform_buffer, write_uniform};
use crate::pace::Level;
use crate::rig::{self, Dots, MAX_PARTICLES, Rig};

/// Most pixels on the picture's short side.
const PICTURE_SIDE: u32 = 2160;
/// Particles in all layers together on the page.
pub const PAGE_PARTICLES: u32 = 496_000;
const SIGNALS: usize = SPECTRUM_BINS + WAVEFORM_SAMPLES * KICKS;

/// Matches `Scene` in `shaders/common.wgsl`.
#[derive(ShaderType)]
struct Params {
    looks: Vec4,
    primary: Vec4,
    secondary: Vec4,
    spin: Vec4,
    magnetic: Vec4,
    facing: Vec4,
    pulse: Vec4,
    drop: Vec4,
    mood: Vec4,
    bass: Vec4,
    extra: Vec4,
    rings: [Vec4; KICKS],
    shards: [Vec4; SNARES],
    glints: [Vec4; HATS],
}

pub const FIELD: &str = shader!("shaders/common.wgsl", "shaders/field.wgsl");
pub const DISK: &str = shader!("shaders/common.wgsl", "shaders/disk.wgsl");
pub const BEAM: &str = shader!("shaders/common.wgsl", "shaders/beam.wgsl");
pub const QUAKE: &str = shader!("shaders/common.wgsl", "shaders/quake.wgsl");
pub const BLAST: &str = shader!("shaders/common.wgsl", "shaders/blast.wgsl");
pub const DUST: &str = shader!("shaders/common.wgsl", "shaders/dust.wgsl");
pub const FOG: &str = shader!("shaders/common.wgsl", "shaders/fog.wgsl");
pub const STAR: &str = shader!("shaders/common.wgsl", "shaders/star.wgsl");
pub const GRADE: &str = shader!("shaders/common.wgsl", "shaders/grade.wgsl");

/// Each layer of particles: its name, its shader, and how many it has on the
/// page.
const LAYERS: [(&str, &str, u32); 6] = [
    ("field", FIELD, 105_000),
    ("disk", DISK, 145_000),
    ("beam", BEAM, 60_000),
    ("quake", QUAKE, 42_000),
    ("blast", BLAST, 130_000),
    ("dust", DUST, 14_000),
];
/// The most particles any layer has on the page.
const MOST_ON_PAGE: u32 = 145_000;
const QUAKE_LAYER: usize = 3;
const BLAST_LAYER: usize = 4;

/// The fog, which the star draws over.
#[derive(Debug)]
struct Fog {
    size: [u32; 2],
    view: wgpu::TextureView,
    bind: wgpu::BindGroup,
}

#[derive(Debug)]
pub struct Gpu {
    quality: Quality,
    level: Level,
    target: [u32; 2],
    queue: wgpu::Queue,
    rig: Rig,
    params: wgpu::Buffer,
    signals: wgpu::Buffer,
    scene: wgpu::BindGroup,
    fog_layout: wgpu::BindGroupLayout,
    layers: Vec<Dots>,
    /// Which of each kick's waveforms the GPU has: `Motion::shape_versions`.
    shapes_sent: [u32; KICKS],
    fog_pass: wgpu::RenderPipeline,
    star_pass: wgpu::RenderPipeline,
    grade: wgpu::RenderPipeline,
    fog: Option<Fog>,
    /// How much brighter each particle is, to make up for the ones left out.
    thin: f32,
}

fn storage_type() -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: true },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

impl Gpu {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        output: wgpu::TextureFormat,
        quality: Quality,
    ) -> Self {
        let quality = Quality {
            particles: quality.particles.clamp(1_000, 4_000_000),
            fog_side: quality.fog_side.clamp(64, 2160),
        };
        let rig = Rig::new(device, queue);
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let scene_layout = layout(
            "pulsar",
            &[
                rig::entry(0, rig::uniform_type()),
                rig::entry(1, storage_type()),
            ],
        );
        let fog_layout = layout(
            "pulsar fog",
            &[rig::entry(
                0,
                rig::texture_type(wgpu::TextureViewDimension::D2),
            )],
        );

        let params = uniform_buffer::<Params>(device, "pulsar scene");
        let signals = device.create_buffer_init(&BufferInitDescriptor {
            label: Some("pulsar signals"),
            contents: &[0; SIGNALS * 4],
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        });
        let scene = gpu::bind(
            device,
            &scene_layout,
            0,
            &[params.as_entire_binding(), signals.as_entire_binding()],
        );

        // One factor scales every layer, so that the biggest still fits.
        let factor = (f64::from(quality.particles) / f64::from(PAGE_PARTICLES))
            .min(f64::from(MAX_PARTICLES) / f64::from(MOST_ON_PAGE));
        let layers = LAYERS
            .iter()
            .map(|&(name, source, page)| {
                // A share of the page's count, which fits in 32 bits.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let count = (f64::from(page) * factor).round() as u32;
                rig.dots(device, &scene_layout, name, source, count.max(1))
            })
            .collect();
        let fog_pass = rig.light(device, &scene_layout, None, "pulsar fog", FOG, "fog");
        let star_pass = rig.light(
            device,
            &scene_layout,
            Some(&fog_layout),
            "pulsar star",
            STAR,
            "star",
        );
        let grade = rig.grade(device, &scene_layout, None, GRADE, "grade", output);
        Self {
            quality,
            level: Level::default(),
            target: [1; 2],
            queue: queue.clone(),
            rig,
            params,
            signals,
            scene,
            fog_layout,
            layers,
            shapes_sent: [0; KICKS],
            fog_pass,
            star_pass,
            grade,
            fog: None,
            thin: 1.0,
        }
    }

    /// Lets go of the picture until the next `resize`.
    pub fn rest(&mut self) {
        self.rig.rest();
        self.fog = None;
    }

    pub fn resize(&mut self, device: &wgpu::Device, width: u32, height: u32) {
        self.target = [width.max(1), height.max(1)];
        self.fit(device);
    }

    pub fn set_level(&mut self, device: &wgpu::Device, level: Level) {
        self.level = level;
        self.rig.set_headroom(level.headroom);
        if self.fog.is_some() {
            self.fit(device);
        }
        self.thin_out();
    }

    /// Draws a share of each layer's particles, and lights the rest more.
    fn thin_out(&mut self) {
        let share = self.level.detail.clamp(0.02, 1.0);
        let mut kept = 0.0;
        let mut all = 0.0;
        for layer in &mut self.layers {
            // A share of a count that fits in 32 bits.
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            layer.set_shown((layer.capacity() as f32 * share).round() as u32);
            kept += layer.count() as f32;
            all += layer.capacity() as f32;
        }
        self.thin = all / kept;
    }

    /// Makes the picture and the fog the size they should be.
    fn fit(&mut self, device: &wgpu::Device) {
        let size = self.level.picture(self.target, PICTURE_SIDE);
        self.rig.resize(device, &self.queue, size[0], size[1]);
        let size = {
            let (w, h) = self.rig.size();
            [w, h]
        };
        if self.fog.as_ref().is_none_or(|fog| fog.size != size) {
            let short = size[0].min(size[1]).max(1) as f32;
            let scale = (self.quality.fog_side as f32 / short).min(1.0);
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let side = |length: u32| ((length as f32 * scale).round() as u32).max(2);
            let view = rig::target(device, "pulsar fog", side(size[0]), side(size[1]));
            let bind = gpu::bind(device, &self.fog_layout, 0, &[gpu::view(&view)]);
            self.fog = Some(Fog { size, view, bind });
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
        let Some(fog) = &self.fog else {
            return;
        };
        self.rig.set_time(queue, motion.time, dt);
        write_uniform(queue, &self.params, &params(motion, self.thin));
        // The spectrum every frame, and a kick's waveform only when it is new.
        queue.write_buffer(&self.signals, 0, bytemuck::cast_slice(&motion.spectrum));
        for (row, (sent, &version)) in self
            .shapes_sent
            .iter_mut()
            .zip(&motion.shape_versions)
            .enumerate()
        {
            if *sent != version {
                *sent = version;
                let at = (SPECTRUM_BINS + row * WAVEFORM_SAMPLES) * 4;
                queue.write_buffer(
                    &self.signals,
                    at as u64,
                    bytemuck::cast_slice(&motion.shapes[row]),
                );
            }
        }

        // A layer with nothing to show is left out of both passes.
        let mut shown: [&Dots; LAYERS.len()] = [&self.layers[0]; LAYERS.len()];
        let mut placing: [(&Dots, &wgpu::BindGroup); LAYERS.len()] =
            [(&self.layers[0], &self.scene); LAYERS.len()];
        let mut count = 0;
        for (i, dots) in self.layers.iter().enumerate() {
            let visible = match i {
                QUAKE_LAYER => motion.quaking(),
                BLAST_LAYER => motion.exploding(),
                _ => true,
            };
            if visible {
                shown[count] = dots;
                placing[count] = (dots, &self.scene);
                count += 1;
            }
        }
        self.rig.place(encoder, &placing[..count]);

        {
            let mut pass = rig::begin(encoder, "pulsar fog", &fog.view);
            pass.set_pipeline(&self.fog_pass);
            pass.set_bind_group(0, self.rig.shared(), &[]);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.draw(0..3, 0..1);
        }
        {
            let mut pass = self.rig.draw(encoder);
            pass.set_pipeline(&self.star_pass);
            pass.set_bind_group(1, &self.scene, &[]);
            pass.set_bind_group(3, &fog.bind, &[]);
            pass.draw(0..3, 0..1);
            for dots in &shown[..count] {
                self.rig.draw_dots(&mut pass, dots);
            }
        }
        self.rig.bloom(encoder);
        let mut pass = rig::begin(encoder, "pulsar grade", target);
        pass.set_pipeline(&self.grade);
        pass.set_bind_group(0, self.rig.shared(), &[]);
        pass.set_bind_group(1, &self.scene, &[]);
        pass.set_bind_group(2, self.rig.developed(), &[]);
        pass.draw(0..3, 0..1);
    }
}

fn params(motion: &Motion, thin: f32) -> Params {
    let m = motion;
    let axis = |axis: crate::gpu::Vec3, w: f32| axis.extend(w);
    Params {
        looks: m.blend.weights.extend(0.0),
        primary: m.primary.extend(0.0),
        secondary: m.secondary.extend(0.0),
        spin: axis(m.spin_axis, m.turns),
        magnetic: axis(m.magnetic_axis, m.disk_turns),
        facing: axis(m.facing, m.zoom),
        pulse: Vec4::new(m.kick.x, m.kick.y, m.quake, m.energy),
        drop: Vec4::new(m.drop.x, m.drop.y, m.drop.z, m.drive),
        mood: Vec4::new(m.tension, m.flare, m.flare_age, m.swell),
        bass: Vec4::new(
            m.bass_phase,
            m.bass_lobes,
            m.infall,
            // Breakdowns open the aperture; a build pulls everything into focus.
            0.01 + (1.0 - m.drive) * 0.007 - m.tension * 0.006,
        ),
        extra: Vec4::new(m.mids, thin, m.vocal, 0.0),
        rings: m.rings,
        shards: m.shards,
        glints: m.glints,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::testing::check_shader;

    const PLACE: &str = shader!("../shaders/dots_place.wgsl");

    #[test]
    fn shaders_are_valid() {
        for (name, source, _) in LAYERS {
            check_shader(name, &format!("{}\n{PLACE}", rig::light_source(source)));
        }
        check_shader("fog", &rig::light_source(FOG));
        check_shader("star", &rig::light_source(STAR));
        check_shader("grade", &rig::grade_source(GRADE));
    }

    #[test]
    fn the_layers_add_up_to_the_page() {
        let total: u32 = LAYERS.iter().map(|&(_, _, count)| count).sum();
        assert_eq!(total, PAGE_PARTICLES);
        assert!(LAYERS.iter().all(|&(_, _, count)| count <= MAX_PARTICLES));
        assert_eq!(
            LAYERS.iter().map(|&(_, _, count)| count).max(),
            Some(MOST_ON_PAGE)
        );
    }

    #[test]
    fn the_sample_counts_match_the_shaders() {
        // `SAMPLES` in common.wgsl is the length of the spectrum and of each
        // kick's waveform, as both are laid out in `signals`.
        assert!(
            include_str!("shaders/common.wgsl").contains("const SAMPLES = 128u;"),
            "common.wgsl's SAMPLES changed"
        );
        assert_eq!(SPECTRUM_BINS, 128);
        assert_eq!(WAVEFORM_SAMPLES, 128);
        assert_eq!(SIGNALS, 128 * (1 + KICKS));
    }

    #[test]
    fn the_scene_values_fill_their_uniform() {
        use encase::ShaderSize;
        // Eleven vectors, then 13 more in arrays.
        assert_eq!(Params::SHADER_SIZE.get(), 24 * 16);
    }
}
