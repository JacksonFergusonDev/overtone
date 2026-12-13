// Chaos-game compute shader for the 3D Flame Fractal.
// Each thread advances a persistent 3D walker through the 6 interpolated IFS
// transforms, applies symmetry, shutter-time motion blur, and bokeh depth of
// field, and atomically splats HDR RGB samples into the screen histogram.

@group(0) @binding(1) var<storage, read_write> points: array<vec4f>;
@group(0) @binding(2) var<storage, read_write> specks: array<atomic<u32>>;

fn apply_variations(p: vec3f, v0: vec4f, v1: vec4f, julia_pow: f32, state: ptr<function, u32>) -> vec3f {
  let r2 = dot(p, p);
  let r = sqrt(r2 + 1e-6);
  var out = vec3f(0.0);

  // 0: Linear
  if (v0.x > 0.001) {
    out += v0.x * p;
  }
  // 1: Spherical inversion (softened core prevents infinity blowup)
  if (v0.y > 0.001) {
    out += v0.y * (p / (r2 + 0.14));
  }
  // 2: Swirl3D
  if (v0.z > 0.001) {
    let s = sin(r2 * 1.15);
    let c = cos(r2 * 1.15);
    out += v0.z * vec3f(p.x * s - p.z * c, p.y * 0.88 + 0.12 * sin(r2 * 1.4), p.x * c + p.z * s);
  }
  // 3: Sinusoidal3D
  if (v0.w > 0.001) {
    out += v0.w * (sin(p * 1.42) * 1.22);
  }
  // 4: Julia3D (Apophysis-style crisp 3D curved filaments)
  if (v1.x > 0.001) {
    let r2d = length(p.xz) + 1e-5;
    let coin = select(0.0, PI, rand01(state) < 0.5);
    let half_a = 0.5 * atan2(p.z, p.x) + coin;
    let inv_blend = smoothstep(1.0, -1.0, julia_pow);
    let rn_pos = sqrt(r);
    let rn_neg = 1.0 / sqrt(r + 0.12);
    let rn = mix(rn_pos, rn_neg, inv_blend);
    let y_sign = mix(1.0, -1.0, inv_blend);
    let radial = rn * (r2d / r);
    out += v1.x * vec3f(radial * cos(half_a), y_sign * rn * (p.y / r), radial * sin(half_a));
  }
  // 5: Bubble / Hemispherical chalice
  if (v1.y > 0.001) {
    let b = 2.6 / (r2 + 1.8);
    out += v1.y * vec3f(p.x * b, (p.y + 0.32) * b * 0.92, p.z * b);
  }
  // 6: Spiral3D
  if (v1.z > 0.001) {
    let rho = length(p.xz) + 1e-4;
    let th = atan2(p.z, p.x);
    let inv_rho = 1.0 / (rho + 0.42);
    out += v1.z * vec3f(
      (cos(th) + sin(rho * 1.3)) * inv_rho,
      p.y * 0.82 + 0.22 * cos(th * 2.0),
      (sin(th) - cos(rho * 1.3)) * inv_rho,
    );
  }
  // 7: Fold3D (crystalline octahedral facets)
  if (v1.w > 0.001) {
    let f = abs(p) - vec3f(0.42, 0.34, 0.42);
    out += v1.w * (f * 1.18);
  }
  return out;
}

@compute @workgroup_size(256)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let idx = id.x;
  let count = u32(params.eye.w);
  if (idx >= count) { return; }

  let frame = u32(params.time.z);
  var state = scramble((idx * 1664525u + 1013904223u) ^ (frame * 374761393u));

  var pt = points[idx];
  var p = pt.xyz;
  var c = pt.w;
  var warmup = 0u;

  // Re-seed on first frame, if escaped, or rarely to keep walkers fresh.
  let len2 = dot(p, p);
  if (frame == 0u || !(len2 < 36.0) || len2 < 1e-10 || rand01(&state) < 0.005) {
    p = vec3f(rand01(&state), rand01(&state), rand01(&state)) * 2.0 - 1.0;
    c = rand01(&state);
    warmup = 14u;
  }

  let iters = u32(params.size.z);
  let total_steps = iters + warmup;
  let screen_size = params.size.xy;
  let short_side = min(screen_size.x, screen_size.y);
  let lens = vec2f(params.right.w, params.up.w);
  let focus_dist = params.forward.w;
  let aperture = params.size.w;
  let global_scale = params.motion.x;
  let shutter_spin = params.motion.y;
  let bass = params.motion.z;
  let highs = params.music.y;
  let drain = params.env.x;
  let drop_bloom = params.env.y;
  let beat = params.env.z;
  let shimmer_phase = params.env.w;

  let from_folds = params.sym_a.x;
  let to_folds = params.sym_a.y;
  let morph = params.sym_a.z;
  let mirror_x = params.sym_a.w;
  let mirror_y = params.sym_b.x;
  let twist_y = params.sym_b.y;
  let melt = params.sym_b.z;
  let activity = params.sym_b.w;

  for (var step = 0u; step < total_steps; step++) {
    // Pick one of the 6 IFS transforms by CDF.
    let u = rand01(&state);
    var k = 5u;
    for (var j = 0u; j < 6u; j++) {
      if (u <= params.xforms[j].info.x) {
        k = j;
        break;
      }
    }
    let xf = params.xforms[k];
    let ap = vec3f(
      dot(xf.m0.xyz, p) + xf.m0.w,
      dot(xf.m1.xyz, p) + xf.m1.w,
      dot(xf.m2.xyz, p) + xf.m2.w,
    );
    p = apply_variations(ap, xf.v0, xf.v1, xf.info.z, &state);
    c = mix(c, xf.info.y, 0.5);

    // Keep walkers bounded so NaNs or infinities can never enter the histogram.
    let r2_now = dot(p, p);
    if (!(r2_now < 48.0)) {
      p = vec3f(rand01(&state), rand01(&state), rand01(&state)) * 1.4 - 0.7;
      c = rand01(&state);
      continue;
    }

    if (step < warmup) {
      continue;
    }

    // Apply smooth rotational + mirror symmetry for plotting.
    var q = p;
    let u_sym = rand01(&state);
    let a_from = floor(u_sym * from_folds) * (TAU / max(from_folds, 1.0));
    let a_to = floor(u_sym * to_folds) * (TAU / max(to_folds, 1.0));
    let sym_angle = mix(a_from, a_to, morph);
    q = rot_y(q, sym_angle);
    if (twist_y > 0.001) {
      q = rot_y(q, q.y * twist_y);
    }
    if (mirror_x > 0.01 && rand01(&state) < 0.5 * mirror_x) {
      q.x = -q.x;
    }
    if (mirror_y > 0.01 && rand01(&state) < 0.5 * mirror_y) {
      q.y = -q.y;
    }

    // Global scale & gentle shutter-time rotational motion blur.
    q *= global_scale;
    let shutter = (rand01(&state) - 0.5) * shutter_spin * 0.08;
    q = rot_y(q, shutter);

    let r = length(q);
    // Soft radial fade past radius 3.4 so stray outer points never hit a hard border.
    let edge_fade = 1.0 - smoothstep(2.4, 3.6, r);
    if (edge_fade <= 0.001) { continue; }

    // Camera projection.
    let from_eye = q - params.eye.xyz;
    let depth = dot(from_eye, params.forward.xyz);
    if (depth < 0.25) { continue; }
    let ndc = vec2f(
      dot(from_eye, params.right.xyz),
      dot(from_eye, params.up.xyz),
    ) * lens / depth;

    // Free depth-of-field bokeh jitter per sample.
    let coc = abs(1.0 - focus_dist / depth) * aperture * short_side + 0.40;
    let bokeh_a = rand01(&state) * TAU;
    let bokeh_r = sqrt(rand01(&state)) * coc;
    let pixel_f = vec2f(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * screen_size
      + vec2f(cos(bokeh_a), sin(bokeh_a)) * bokeh_r;
    let pixel = vec2i(floor(pixel_f));
    if (any(pixel < vec2i(0)) || any(pixel >= vec2i(screen_size))) { continue; }

    // Cohesive palette shading with radial depth & accent branch contrast.
    let radial_t = clamp(c * 0.80 + (1.0 - smoothstep(0.15, 2.4, r)) * 0.20, 0.0, 1.0);
    var color = palette_color(radial_t);

    // Subtle accent touches on role-3 crystalline tips (~10% of outer filigree).
    let role = xf.info.w;
    if (role > 2.5) {
      color = mix(color, params.pal_accent.rgb, 0.65);
    }

    // Subtle core warmth from sustained bass and build tension (never washes out filaments).
    let core_prox = exp(-r * r * 1.8);
    color += params.pal_mid.rgb * core_prox * (0.04 + bass * 0.18 + drain * 0.42 + drop_bloom * 0.24);

    // Build drains outer light into the dense glowing core; drop floods it back out.
    let outer_atten = mix(1.0, 0.28 + 0.72 * core_prox, drain * 0.85);
    color *= outer_atten;

    // Downbeat: gentle luminous pulse along the central vertical symmetry axis.
    if (beat > 0.01) {
      let axis_dist = length(q.xz);
      let axis_glow = exp(-axis_dist * axis_dist * 6.5) * beat;
      color += (params.pal_bright.rgb * 0.7 + params.pal_accent.rgb * 0.3) * axis_glow * 0.65;
    }

    // Kick: localized outward-traveling 3D shockwave shell that flares filaments as it passes.
    for (var w = 0u; w < 6u; w++) {
      let wave = params.waves[w];
      if (wave.z < 0.01) { continue; }
      let d = q - params.wave_origins[w].xyz;
      let x = length(d) - wave.x;
      if (x > 0.22 || x < -0.28) { continue; }
      let shell = exp(-x * x / select(0.016, 0.006, x > 0.0));
      let rim = 1.0 - abs(dot(normalize(d + vec3f(1e-5)), normalize(from_eye)));
      color += (params.pal_bright.rgb * 1.2 + params.pal_mid.rgb * 0.8) * shell * wave.z * (0.45 + 1.8 * rim * rim);
    }

    // Snare/clap: crisp localized crystalline flash on the targeted secondary/accent branch.
    for (var s = 0u; s < 3u; s++) {
      let sp = params.sparks[s];
      if (sp.y < 0.01) { continue; }
      let branch_match = 1.0 - clamp(abs(f32(k) - sp.x), 0.0, 1.0);
      if (branch_match > 0.5 || role > 2.5) {
        let spark_w = max(branch_match, select(0.0, 0.65, role > 2.5));
        color += (params.pal_accent.rgb * 1.5 + vec3f(0.45, 0.42, 0.38)) * sp.y * spark_w * 1.65;
      }
    }

    // Hi-hats / highs: delicate specular glints along outer tendrils.
    if (r > 0.65) {
      let outer_w = smoothstep(0.65, 1.45, r);
      for (var g = 0u; g < 4u; g++) {
        let glint = params.glints[g];
        if (glint.y > 0.01 && hash1(f32((idx + step * 131u) % 65521u) * 0.017 + glint.x) > 0.988) {
          color += (vec3f(0.95, 0.96, 1.0) * 0.8 + params.pal_accent.rgb * 0.6) * glint.y * outer_w * 4.5;
        }
      }
      // Subtle continuous high-frequency shimmer on outer filament tips.
      let shimmer = 0.5 + 0.5 * sin(shimmer_phase + r * 5.0 + c * 9.0);
      color += params.pal_bright.rgb * highs * outer_w * shimmer * 0.16;
    }

    // Subtle molten glow while morphing between two looks.
    if (melt > 0.01) {
      color = color * (1.0 + 0.25 * melt) + params.pal_accent.rgb * 0.08 * melt;
    }

    // Overall presence: quiet/paused stays dimly luminous and contemplative; active music shines.
    let presence = 0.62 + 0.38 * activity + 0.28 * drop_bloom;
    color *= edge_fade * presence * params.time.w;

    // Stochastic fixed-point rounding to atomic<u32> RGB histogram.
    let scaled = min(color, vec3f(2400.0)) * 1024.0;
    let sum = vec3u(scaled + vec3f(rand01(&state), rand01(&state), rand01(&state)));
    let cell = 3u * (u32(pixel.x) + u32(pixel.y) * u32(screen_size.x));
    if (sum.x > 0u) { atomicAdd(&specks[cell], sum.x); }
    if (sum.y > 0u) { atomicAdd(&specks[cell + 1u], sum.y); }
    if (sum.z > 0u) { atomicAdd(&specks[cell + 2u], sum.z); }
  }

  points[idx] = vec4f(p, c);
}
