// The beam alone, in linear HDR, inside the glass. Needs common.wgsl first.

const PI = 3.14159265;

fn read_wave(x: f32, row: u32) -> f32 {
  let at = clamp(x, 0.0, 1.0) * f32(SAMPLES - 1u);
  let lo = u32(floor(at));
  let hi = min(lo + 1u, SAMPLES - 1u);
  return mix(waves[row * SAMPLES + lo], waves[row * SAMPLES + hi], at - floor(at));
}

// The row at `x` from 0 to 1, with light smoothing across neighboring
// samples that keeps the beam silky and its transients crisp. The weights
// add up to 1, so the rows stand as tall as the analytic sines do. (The
// page's kernel added up to 0.72; `draw_beam`'s `amp` carries that factor.)
fn sample_wave(x: f32, row: u32) -> f32 {
  let s = 0.008;
  let w0 = read_wave(x, row);
  let w1 = (read_wave(x - s, row) + read_wave(x + s, row)) * 0.5;
  let w2 = (read_wave(x - 2.0 * s, row) + read_wave(x + 2.0 * s, row)) * 0.5;
  return w0 * 0.44 + w1 * 0.44 + w2 * 0.12;
}

// Light at distance `dist` from the beam's center line, where the trace has
// slope factor `norm`. The core is far brighter than 1, a little halation
// spreads in the glass, and the bloom does the rest. A beam that sweeps fast
// leaves less light per unit of length, as on a real tube.
fn beam_light(dist: f32, norm: f32, width: f32) -> f32 {
  let core = exp(-dist * dist / (width * width));
  let halation = exp(-dist / (width * 3.5)) * 0.09;
  return (core * 3.6 + halation) / pow(norm, 0.45);
}

// Beyond this distance from a trace's widest swing its light is negligible.
const MARGIN = 0.05;

fn wave_beam(q: vec2f, row: u32, reach: f32, amplitude: f32, y_offset: f32, width: f32) -> f32 {
  if (abs(q.y - y_offset) > reach * amplitude + MARGIN) {
    return 0.0;
  }
  let x = q.x * 0.5 + 0.5;
  let dx = 0.004;
  let y = sample_wave(x, row) * amplitude + y_offset;
  let y_prev = sample_wave(x - dx, row) * amplitude + y_offset;
  let y_next = sample_wave(x + dx, row) * amplitude + y_offset;
  // Slope in screen units, so the beam keeps an even thickness on steep edges.
  let slope = (y_next - y_prev) / (4.0 * dx);
  let norm = sqrt(1.0 + slope * slope);
  return beam_light(abs(q.y - y) / norm, norm, width);
}

// One band lane, which turns from the band's waveform into its pure partial.
fn lane_beam(
  q: vec2f,
  row: u32,
  reach: f32,
  band_amp: f32,
  partial: vec3f,
  partial_amp: f32,
  morph: f32,
  y_offset: f32,
  width: f32,
) -> f32 {
  var bound = 0.0;
  if (morph < 0.999) {
    bound = reach * band_amp;
  }
  if (morph > 0.001) {
    bound = max(bound, partial.y * partial_amp);
  }
  if (abs(q.y - y_offset) > bound + MARGIN) {
    return 0.0;
  }
  let x = q.x * 0.5 + 0.5;
  var wave = 0.0;
  var wave_slope = 0.0;
  if (morph < 0.999) {
    let dx = 0.004;
    wave = sample_wave(x, row) * band_amp;
    wave_slope = (sample_wave(x + dx, row) - sample_wave(x - dx, row)) * band_amp / (4.0 * dx);
  }
  var sine = 0.0;
  var sine_slope = 0.0;
  if (morph > 0.001) {
    let theta = partial.z + TAU * partial.x * x;
    let a = partial.y * partial_amp;
    sine = a * cos(theta);
    // Exact derivative in scope units (dq.x = 2 dx).
    sine_slope = -a * partial.x * PI * sin(theta);
  }
  let y = mix(wave, sine, morph) + y_offset;
  let slope = mix(wave_slope, sine_slope, morph);
  let norm = sqrt(1.0 + slope * slope);
  return beam_light(abs(q.y - y) / norm, norm, width);
}

fn sine_beam(q: vec2f, partial: vec3f, amplitude: f32, y_offset: f32, width: f32) -> f32 {
  if (abs(q.y - y_offset) > partial.y * amplitude + MARGIN) {
    return 0.0;
  }
  let x = q.x * 0.5 + 0.5;
  let theta = partial.z + TAU * partial.x * x;
  let a = partial.y * amplitude;
  let y = a * cos(theta) + y_offset;
  let slope = -a * partial.x * PI * sin(theta);
  let norm = sqrt(1.0 + slope * slope);
  return beam_light(abs(q.y - y) / norm, norm, width);
}

// The sum of the five partials: how close they come to the real waveform.
fn partial_sum_beam(q: vec2f, amplitude: f32, y_offset: f32, width: f32) -> f32 {
  var bound = 0.0;
  for (var i = 0; i < 5; i++) {
    bound += scope.partials[i].y;
  }
  if (abs(q.y - y_offset) > bound * amplitude + MARGIN) {
    return 0.0;
  }
  let x = q.x * 0.5 + 0.5;
  var y = y_offset;
  var slope = 0.0;
  for (var i = 0; i < 5; i++) {
    let p = scope.partials[i].xyz;
    let theta = p.z + TAU * p.x * x;
    let a = p.y * amplitude;
    y += a * cos(theta);
    slope += -a * p.x * PI * sin(theta);
  }
  let norm = sqrt(1.0 + slope * slope);
  return beam_light(abs(q.y - y) / norm, norm, width);
}

@fragment
fn draw_beam(corner: Corner) -> @location(0) vec4f {
  let uv = vec2f(corner.at.x, 1.0 - corner.at.y);
  let curved = curved_at(uv);
  let edge = glass_edge(curved);
  if (edge > 0.02) {
    return vec4f(0.0, 0.0, 0.0, 1.0);
  }
  let inside = 1.0 - smoothstep(-0.008, 0.012, edge);
  let q = scope_at(curved);
  let px = 2.0 / max(rig.resolution.y, 1.0);

  // Looks, which turn into each other rather than fading:
  // x: the waveform peels apart into four IFFT bands (Sub, Bass, Mids, Highs).
  // y: each band becomes its strongest pure sine, and a fifth splits out of
  //    the Highs, with the partials' sum drawn over the real waveform.
  // z: the bands fold back into one classic trace on the 0 V axis.
  let decon_amount = clamp(scope.variants.x + scope.variants.y, 0.0, 1.0);
  var morph = 0.0;
  if (decon_amount > 0.0001) {
    morph = clamp(scope.variants.y / decon_amount, 0.0, 1.0);
  }
  let spread = scope.trace.x * decon_amount;

  // A fixed gain, like a scope's volts per division: 0.62 as the page had it,
  // times the 0.72 its beam kernel took off the rows, so that rows and
  // sines are the same height and the picture's height stays as it was.
  let amp = 0.62 * 0.72;
  let width = max(0.0046, px * 1.15);

  let comp_y = mix(0.62, 0.64, morph) * spread;
  let comp_amp = mix(amp, amp * mix(0.46, 0.44, morph), spread);
  var light = phosphor() * wave_beam(q, 0u, scope.reach[0].x, comp_amp, comp_y, width);

  // The partials' sum, in the look's one warm accent.
  let recon = morph * smoothstep(0.05, 0.35, spread);
  if (recon > 0.001) {
    light += vec3f(1.0, 0.70, 0.30) * partial_sum_beam(q, comp_amp, comp_y, width * 0.85) * 0.30 * recon;
  }

  let lanes_on = smoothstep(0.0, 0.22, spread);
  if (lanes_on > 0.001) {
    // A dashed divider under the composite trace.
    let divider_y = mix(0.28, 0.32, morph) * spread;
    let divider = (1.0 - smoothstep(0.0, px * 1.6, abs(q.y - divider_y)))
      * smoothstep(0.2, 0.5, fract(q.x * 18.0)) * spread;
    light += phosphor() * divider * 0.12;

    let band_amp = mix(amp * 0.65, amp * 0.46, spread);
    let partial_amp = mix(amp * 0.55, amp * 0.42, spread);
    let lane_width = width * mix(0.92, 0.86, morph);

    // Lanes from the top: Highs, Mids, Bass, Sub, each turning into
    // partials 3 to 0.
    let y3 = mix(0.08, -0.06, morph) * spread;
    let y2 = mix(-0.18, -0.28, morph) * spread;
    let y1 = mix(-0.44, -0.50, morph) * spread;
    let y0 = mix(-0.70, -0.72, morph) * spread;
    let l3 = lane_beam(q, 5u, scope.reach[1].y, band_amp * 1.15, scope.partials[3].xyz, partial_amp * 1.15, morph, y3, lane_width);
    let l2 = lane_beam(q, 4u, scope.reach[1].x, band_amp * 1.05, scope.partials[2].xyz, partial_amp * 1.05, morph, y2, lane_width);
    let l1 = lane_beam(q, 3u, scope.reach[0].w, band_amp * 0.95, scope.partials[1].xyz, partial_amp * 0.95, morph, y1, lane_width);
    let l0 = lane_beam(q, 2u, scope.reach[0].z, band_amp * 0.85, scope.partials[0].xyz, partial_amp * 0.85, morph, y0, lane_width);

    // One palette per look, from its phosphor's cool side to its warm side,
    // with the lowest lane in the accent.
    let c3 = mix(vec3f(0.26, 0.95, 0.88), vec3f(0.32, 0.62, 1.0), morph);
    let c2 = mix(vec3f(0.24, 1.0, 0.52), vec3f(0.22, 0.82, 1.0), morph);
    let c1 = mix(vec3f(0.62, 1.0, 0.30), vec3f(0.28, 1.0, 0.86), morph);
    let c0 = mix(vec3f(1.0, 0.66, 0.24), vec3f(1.0, 0.70, 0.30), morph);
    var lanes = c3 * l3 + c2 * l2 + c1 * l1 + c0 * l0;

    // The fifth partial splits up out of the Highs as the sines take over.
    let split = smoothstep(0.0, 0.35, morph);
    if (split > 0.001) {
      let y4 = mix(0.08, 0.16, morph) * spread;
      let l4 = sine_beam(q, scope.partials[4].xyz, partial_amp * 1.25 * morph, y4, lane_width);
      lanes += vec3f(0.48, 0.56, 1.0) * l4 * split;
    }
    light += lanes * lanes_on;
  }

  return vec4f(light * inside, 1.0);
}
