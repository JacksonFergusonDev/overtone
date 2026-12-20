//! A quiet pull of a picture's hues toward the playing track's artwork, with
//! its musical key as a small bias.
//!
//! Only those two technical facts set it: nothing here judges the music's
//! mood. Together they give one hue, and each pixel of the finished picture
//! turns in `OKLab` the short way round toward it. Lightness and chroma stay
//! as they were, and no color moves away from that hue. It costs nothing while
//! there is no hue to lean toward.

use glam::{Vec2, Vec3};

use crate::gpu::{self, shader};

/// Linear sRGB to OKLab (Ottosson, public domain).
pub fn to_oklab(rgb: Vec3) -> Vec3 {
    let l = (0.412_221_47 * rgb.x + 0.536_332_55 * rgb.y + 0.051_445_995 * rgb.z).cbrt();
    let m = (0.211_903_5 * rgb.x + 0.680_699_5 * rgb.y + 0.107_396_96 * rgb.z).cbrt();
    let s = (0.088_302_46 * rgb.x + 0.281_718_85 * rgb.y + 0.629_978_7 * rgb.z).cbrt();
    Vec3::new(
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.040_45 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The artwork's dominant hue in radians, from 8-bit sRGB pixels (about 64 by
/// 64 is plenty): median cut in OKLab into eight boxes, then the box with the
/// most population times chroma squared, ignoring near-grey, near-black and
/// near-white boxes. `None` for artwork with no clear color.
pub fn dominant_hue(pixels: &[[u8; 3]]) -> Option<f32> {
    let mut parts: Vec<Vec<Vec3>> = vec![
        pixels
            .iter()
            .map(|p| {
                to_oklab(Vec3::new(
                    srgb_to_linear(p[0]),
                    srgb_to_linear(p[1]),
                    srgb_to_linear(p[2]),
                ))
            })
            .collect(),
    ];
    while parts.len() < 8 {
        let mut best = (0, 0, 0.0_f32);
        for (i, part) in parts.iter().enumerate().filter(|(_, p)| p.len() > 1) {
            for axis in 0..3 {
                let (low, high) = part.iter().fold((f32::MAX, f32::MIN), |(l, h), c| {
                    (l.min(c[axis]), h.max(c[axis]))
                });
                let range = (high - low) * if axis == 0 { 0.5 } else { 1.0 };
                if range > best.2 {
                    best = (i, axis, range);
                }
            }
        }
        if best.2 <= 0.0 {
            break;
        }
        let mut part = parts.swap_remove(best.0);
        part.sort_by(|a, b| a[best.1].total_cmp(&b[best.1]));
        let upper = part.split_off(part.len() / 2);
        parts.push(part);
        parts.push(upper);
    }
    let total = pixels.len().max(1) as f32;
    parts
        .iter()
        .filter(|p| !p.is_empty())
        .filter_map(|p| {
            let mean = p.iter().copied().sum::<Vec3>() / p.len() as f32;
            let chroma = mean.y.hypot(mean.z);
            if chroma < 0.04 || !(0.2..=0.95).contains(&mean.x) {
                return None;
            }
            Some((
                mean.z.atan2(mean.y),
                p.len() as f32 / total * chroma * chroma,
            ))
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(hue, _)| hue)
}

/// The hue of a Camelot number (1 to 12), spread evenly around the wheel.
pub fn key_hue(camelot_number: u8) -> f32 {
    (f32::from(camelot_number.clamp(1, 12)) - 1.0) / 12.0 * std::f32::consts::TAU
}

/// The most a hue turns, in radians (25 degrees). It turns by this times the
/// sine of the arc to the artwork's hue: most for one a quarter of the wheel
/// away, and less toward both ends. Near the artwork's hue there is little left
/// to do, and near the opposite one the two ways round meet, so a jump between
/// them would show as a seam.
const MOST: f32 = 0.436;

/// The signed way from one hue to another, the short way round.
pub(crate) fn arc(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d - std::f32::consts::TAU
    } else {
        d
    }
}

/// The hue to lean toward, in radians, from the artwork's hue and the key's
/// Camelot number, either of which may be missing. The artwork leads and the
/// key pulls a fifth of the way toward its own hue.
pub fn leaning(art_hue: Option<f32>, camelot: Option<u8>) -> Option<f32> {
    match (art_hue, camelot.map(key_hue)) {
        (Some(art), Some(key)) => Some(art + arc(art, key) * 0.2),
        (art, key) => art.or(key),
    }
}

const SHADER: &str = shader!("shaders/screen.wgsl", "shaders/tint.wgsl");

/// The pass that tints a finished picture, and the picture it reads.
#[derive(Debug)]
pub(crate) struct Tinter {
    pipeline: wgpu::RenderPipeline,
    lean: wgpu::Buffer,
    /// What the visualizer draws into while there is a tint.
    picture: Option<wgpu::Texture>,
}

impl Tinter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            pipeline: gpu::grade_pipeline(device, format, SHADER),
            lean: gpu::uniform_buffer::<glam::Vec4>(device, "tint"),
            picture: None,
        }
    }

    /// Where to draw a picture of `size` that [`Self::draw`] will tint.
    pub fn target(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        format: wgpu::TextureFormat,
    ) -> wgpu::TextureView {
        let fits = self
            .picture
            .as_ref()
            .is_some_and(|p| (p.width(), p.height()) == size);
        if !fits {
            self.picture = None;
        }
        self.picture
            .get_or_insert_with(|| {
                device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("tinted picture"),
                    size: wgpu::Extent3d {
                        width: size.0,
                        height: size.1,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                        | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                })
            })
            .create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Draws the picture into `into`, its hues pulled along `lean`: toward its
    /// direction in `OKLab`'s a and b, and by its length, from 0 to 1.
    pub fn draw(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        picture: &wgpu::TextureView,
        into: &wgpu::TextureView,
        lean: Vec2,
    ) {
        gpu::write_uniform(queue, &self.lean, &(lean * MOST).extend(0.0).extend(0.0));
        let bind = gpu::bind(
            device,
            &self.pipeline.get_bind_group_layout(0),
            0,
            &[self.lean.as_entire_binding(), gpu::view(picture)],
        );
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("tint"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: into,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind, &[]);
        pass.draw(0..3, 0..1);
    }

    /// Lets go of the picture.
    pub fn rest(&mut self) {
        self.picture = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_artwork_has_no_hue() {
        assert_eq!(dominant_hue(&[[128, 128, 128]; 100]), None);
    }

    #[test]
    fn red_artwork_is_red() {
        let hue = dominant_hue(&[[200, 30, 30]; 100]).expect("a hue");
        assert!(arc(hue, 0.5).abs() < 0.4);
    }

    #[test]
    fn the_artwork_leads_and_the_key_nudges() {
        let art = dominant_hue(&[[200, 30, 30]; 100]);
        assert_eq!(leaning(art, None), art);
        assert_eq!(leaning(None, Some(4)), Some(key_hue(4)));
        assert_eq!(leaning(None, None), None);
        let (art, both) = (art.unwrap(), leaning(art, Some(9)).unwrap());
        let (pull, whole) = (arc(art, both), arc(art, key_hue(9)));
        assert!((pull - whole * 0.2).abs() < 1e-5, "{pull} of {whole}");
    }
}
