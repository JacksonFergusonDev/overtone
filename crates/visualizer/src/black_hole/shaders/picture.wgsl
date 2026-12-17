// The picture before its glow: the gas at full size with the ring of light at
// the shadow's edge, then every particle added on top as a soft dot.

@group(1) @binding(0) var gas: texture_2d<f32>;

// The y of a texture coordinate runs down; view space runs up.
fn up_uv(at: vec2f) -> vec2f {
  return vec2f(at.x, 1.0 - at.y);
}

@fragment
fn ring(corner: Corner) -> @location(0) vec4f {
  let seen = textureSampleLevel(gas, smooth_clamp, corner.at, 0.0);
  let slope = length(view_at(up_uv(corner.at)));
  let off = MAX_B * slope / sqrt(1.0 + slope * slope) - CRITICAL;
  // Light that circled the hole before getting out.
  let halo = exp(-abs(off) * select(26.0, 7.0, off > 0.0)) * seen.a * seen.a
    * (0.16 + params.glow.y * 0.75 + params.mood.w * 0.9 + params.glow.x * 0.8 + drop_fade());
  return vec4f(seen.rgb + pale_tone() * halo, 1.0);
}

struct Point {
  @builtin(position) place: vec4f,
  @location(0) light: vec3f,
  @location(1) bokeh: f32,
  // -1 to 1 across the dot.
  @location(2) spot: vec2f,
}

@group(1) @binding(1) var<storage, read> placed: array<Dot>;

// Draws particle `i` as a square around where its light arrives.
@vertex
fn place(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Point {
  let dot_ = placed[i];
  if (dot_.size <= 0.0) {
    return Point(vec4f(2.0, 2.0, 2.0, 1.0), vec3f(0.0), 0.0, vec2f(0.0));
  }
  let spot = vec2f(f32(v & 1u), f32(v >> 1u)) * 2.0 - 1.0;
  return Point(vec4f(dot_.middle + spot * dot_.size / params.size.xy, 0.0, 1.0), dot_.light, dot_.bokeh, spot);
}

// A particle: a soft dot in focus, widening to an even disc out of focus.
@fragment
fn speck(point: Point) -> @location(0) vec4f {
  let r = length(point.spot);
  let soft = exp(-r * r * 3.2) * 1.9 * (1.0 - smoothstep(0.8, 1.0, r));
  let disc = (1.0 - smoothstep(0.86, 1.0, r)) * (0.75 + 0.25 * r * r);
  return vec4f(point.light * mix(soft, disc, point.bokeh), 1.0);
}
