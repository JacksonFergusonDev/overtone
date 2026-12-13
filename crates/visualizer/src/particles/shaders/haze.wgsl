// The glow between the particles: dust too fine to see one by one.

@group(0) @binding(1) var light: texture_3d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var haze: texture_storage_2d<rgba16float, write>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = params.size.zw;
  if (any(vec2f(id.xy) >= size)) { return; }
  tint = array<f32, 5>(params.looks.x, params.looks.y, params.looks.z, params.forms.x, params.forms.y);
  let uv = (vec2f(id.xy) + 0.5) / size;
  let at = vec2f(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0) / vec2f(params.right.w, params.up.w);
  let dir = normalize(params.forward.xyz + params.right.xyz * at.x + params.up.xyz * at.y);
  let middle = -dot(params.eye.xyz, dir);
  const STEPS: i32 = 36;
  let stride = 2.0 * SPAN / f32(STEPS);
  let start = fract(52.9829189 * fract(dot(vec2f(id.xy) + 5.588 * (params.time.z % 64.0), vec2f(0.06711056, 0.00583715))));
  var sum = vec3f(0.0);
  var clear = 1.0;
  for (var i = 0; i < STEPS; i++) {
    let p = params.eye.xyz + dir * (middle - SPAN + stride * (f32(i) + start));
    if (any(abs(p) > vec3f(SPAN))) { continue; }
    let lit = textureSampleLevel(light, smooth_clamp, to_uvw(p), 0.0);
    if (lit.w < 0.002) { continue; }
    let tone = dye(length(p) * 0.35 + params.flow.w * 0.33 + 0.12);
    var glow = tone * (core_light() * lit.x * 0.8 + key_light() * lit.y * 0.5 + vec3f(0.02));
    // Late in a build the haze stops showing dye and glows with the core.
    let hot = params.mood.y * params.mood.y;
    glow = glow * (1.0 - 0.8 * hot) + ember(1.6 * hot) * exp(-dot(p, p) * 9.0) * 1.5;
    // Structured looks need dark gaps between their lines.
    sum += clear * lit.w * stride * glow * (1.0 - 0.7 * params.pattern.z);
    clear *= exp(-lit.w * stride * 0.9);
  }
  textureStore(haze, id.xy, vec4f(sum, clear));
}
