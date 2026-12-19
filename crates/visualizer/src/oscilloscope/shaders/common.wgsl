// Oscilloscope's values and the shape of its glass. Needs rig.wgsl first.
// The screen is a CRT face filling the window: curved glass with an internal
// graticule, inside a bezel. Positions here are the page's `vUv`, from 0 to 1
// with y pointing up, which is `vec2f(at.x, 1.0 - at.y)`.

struct Scope {
  // The weights of the three looks, adding up to 1: the waveform peeled into
  // four bands, the bands as pure sines, and one classic trace.
  variants: vec4f,
  // How far the bands have peeled apart, the share of the glow that stays
  // on the glass each frame, and how bright the afterglow is.
  trace: vec4f,
  // Cycles, amplitude, and phase of each of the five Fourier partials.
  partials: array<vec4f, 5>,
  // How far each of the six rows swings from 0 V: rows 0 to 3, then 4 and 5.
  reach: array<vec4f, 2>,
}

@group(1) @binding(0) var<uniform> scope: Scope;
// Six rows of 128 samples, each from -1 to 1: the composite, its trail, and
// the bands from sub-bass to highs.
@group(1) @binding(1) var<storage, read> waves: array<f32>;

const SAMPLES = 128u;

fn by_look(a: vec3f, b: vec3f, c: vec3f) -> vec3f {
  return a * scope.variants.x + b * scope.variants.y + c * scope.variants.z;
}

// The tube's faceplate bulges a little, so lines bow toward the corners.
fn curved_at(uv: vec2f) -> vec2f {
  let centered = uv * 2.0 - 1.0;
  return centered * (1.0 + 0.055 * dot(centered, centered));
}

// Signed distance to the edge of the rounded glass opening; negative inside.
fn glass_edge(curved: vec2f) -> f32 {
  let rim = abs(curved) - vec2f(0.955, 0.935);
  return length(max(rim, vec2f(0.0))) + min(max(rim.x, rim.y), 0.0) - 0.045;
}

// The glass mapped onto the 10-by-8 division graticule, -1 to 1 each way.
fn scope_at(curved: vec2f) -> vec2f {
  return curved / vec2f(0.94, 0.91);
}

// Each look is one phosphor: classic green, lab cyan, and green again.
fn phosphor() -> vec3f {
  return by_look(vec3f(0.18, 0.96, 0.52), vec3f(0.20, 0.78, 1.0), vec3f(0.16, 1.0, 0.44));
}
