// Resolves the atomic RGB histogram into an HDR picture using Scott Draves'
// log-density tone mapping, then blends temporally with the previous frame so
// Monte Carlo noise vanishes while transients stay crisp.

@group(0) @binding(1) var<storage, read> specks: array<u32>;
@group(0) @binding(2) var before: texture_2d<f32>;
@group(0) @binding(3) var smooth_clamp: sampler;
@group(0) @binding(4) var picture: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(params.size.xy);
  if (any(id.xy >= size)) { return; }

  let cell = 3u * (id.x + id.y * size.x);
  let raw = vec3f(
    f32(specks[cell]),
    f32(specks[cell + 1u]),
    f32(specks[cell + 2u]),
  ) / 1024.0;

  // Log-density compression preserves hue while revealing both gossamer outer
  // filaments and razor-sharp incandescent caustic ridges.
  let lum = dot(raw, vec3f(0.2126, 0.7152, 0.0722));
  var fresh = vec3f(0.0);
  if (lum > 1e-6) {
    let gain = 1.65;
    let log_d = log2(1.0 + lum * gain);
    // Density gamma keeps velvety black negative space and jewel-like saturated filaments.
    let mapped = pow(log_d, 1.42) * 0.24;
    fresh = raw * (mapped / lum);
  }

  let uv = (vec2f(id.xy) + 0.5) / params.size.xy;
  let old = textureSampleLevel(before, smooth_clamp, uv, 0.0).rgb;
  // Frame-rate independent temporal accumulation (matches Particles' ~0.58 at 60 fps).
  let keep = select(pow(0.56, params.time.y * 60.0), 0.0, params.time.z < 1.0);
  textureStore(picture, id.xy, vec4f(mix(fresh, old, keep), 1.0));
}
