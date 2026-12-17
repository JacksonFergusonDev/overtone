// The gas and the hole. Each ray's plane cuts the disk's plane along a line
// through the hole, so the ray crosses the disk at known angles: once in front
// or behind, again after bending around the back, and a third time in the thin
// ring at the shadow's edge. Around each crossing a few samples integrate the
// gas through the disk's thickness.

@group(1) @binding(0) var gas_out: texture_storage_2d<rgba16float, write>;

const SLICES: i32 = 7;

// Streaks in the gas, sheared by its own orbit. Two copies of the pattern
// take turns, each starting over before it winds too tight to draw.
fn streaks(r: f32, around: f32, height: f32) -> f32 {
  let rate = orbit_rate(r);
  let inward = log(r) * 1.15 + params.mood.x;
  let flow = params.axis.w;
  // Shear only winds the pattern up. Unwinding it would look like the disk
  // was running backward, with every band sliding in toward the hole.
  var sum = 0.0;
  for (var i = 0; i < 2; i++) {
    let turn = flow / GAS_CYCLE + 0.5 * f32(i);
    let phase = fract(turn);
    let spun = around - rate * phase * GAS_CYCLE - flow * 0.18;
    let ring = vec2f(cos(spun), sin(spun));
    let at = vec3f(ring * 0.30, inward + height * 0.05 + floor(turn) * 0.37 + f32(i) * 0.5);
    let gas = noise3(at) * 0.42 + noise3(vec3f(ring * 0.55, inward * 3.3 + height * 0.11 + 0.3)) * 0.36
      + noise3(vec3f(ring * 1.30, inward * 8.5 + height * 0.2 + 0.7)) * 0.22;
    sum += gas * (1.0 - abs(phase * 2.0 - 1.0));
  }
  return sum;
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2u(params.size.zw);
  if (any(id.xy >= size)) { return; }
  let uv = vec2f((f32(id.x) + 0.5) / params.size.z, 1.0 - (f32(id.y) + 0.5) / params.size.w);
  let at = view_at(uv);
  let slope = max(length(at), 1e-5);
  let b = MAX_B * slope / sqrt(1.0 + slope * slope);
  let row = row_of(b);
  let away = vec3f(at / slope, 0.0);
  let axis = params.axis.xyz;
  let a = disk_a();
  let c = disk_c();
  let flow = params.axis.w;
  let drive = params.mood.z;
  let mids = params.looks.w;
  let drain = params.glow.x;
  let swell = params.glow.y;

  var light = vec3f(0.0);
  var through = 1.0;
  let rise = axis.z;
  let lean = dot(away, axis);
  let steep = max(length(vec2f(rise, lean)), 1e-3);
  var crossing = atan2(select(-rise, rise, lean < 0.0), abs(lean) + 1e-6);
  if (crossing < 0.0) { crossing += 0.5 * TAU; }

  let reach = OUTER * (1.0 - drain * 0.52);
  for (var k = 0; k < 3; k++) {
    let angle = crossing + f32(k) * 0.5 * TAU;
    let u = ray_at(row, angle);
    if (u >= 0.5) { break; }
    let r0 = 1.0 / max(u, 1e-3);
    let thick0 = 0.055 * min(r0, OUTER) * (0.75 + bass_at(r0).x * 0.7);
    // Angle over which the ray is inside the gas; long for grazing rays.
    let span = min(2.6 * (thick0 + 0.5) / (min(r0, OUTER) * steep), 0.75);
    if (u < 1.0 / (OUTER + 9.0) && ray_at(row, max(angle - span, 0.0)) < 1.0 / OUTER
      && ray_at(row, angle + span) < 1.0 / OUTER) { continue; }

    var last = vec3f(0.0);
    for (var i = 0; i <= SLICES; i++) {
      let phi = angle + span * (f32(i) / f32(SLICES) * 2.0 - 1.0);
      let v = ray_at(row, max(phi, 0.0));
      let r = 1.0 / max(v, 0.02);
      let p = r * (cos(phi) * vec3f(0.0, 0.0, 1.0) + sin(phi) * away);
      let stride = p - last;
      last = p;
      if (i == 0 || v >= 0.49 || r > OUTER + 2.0 || r < 2.6) { continue; }

      let height = dot(p, axis);
      let around = atan2(dot(p, c), dot(p, a));
      let hit = shock(r, around);
      let crest = hit.crest;
      let bass = bass_at(r);
      let thick = 0.030 * r * (0.8 + bass.x * 0.8) + 0.05;
      let layer = (height - hit.height) / thick;
      var density = exp(-layer * layer);
      if (density < 0.01) { continue; }

      let gas = streaks(r, around, height);
      let arms = 0.5 + 0.5 * cos(2.0 * (around - flow * 0.16) + log(r) * 5.5);
      var contrast = pow(smoothstep(0.33, 0.70, gas), 1.5);
      contrast *= mix(1.0, 0.30 + 1.25 * arms * arms, 0.25 + 0.6 * params.looks.z);
      let edge = smoothstep(2.8, INNER + 0.9, r) * (1.0 - smoothstep(reach * 0.50, reach, r));
      density *= edge * (0.035 + 1.45 * contrast * (1.0 - 0.5 * min(crest.z, 1.0)) + crest.x * 0.9);

      // Ripples stay clear of the kicks' rings.
      let ripple = bass.y * (1.0 - min(crest.x * 2.0 + crest.z, 1.0));
      var heat = pow(INNER / max(r, INNER), 0.95);

      // Gas coming toward the viewer looks brighter and hotter.
      let along = normalize(cross(axis, p));
      let speed = min(1.0 / sqrt(max(r - 2.0, 1.5)), 0.62);
      let toward = -dot(along, normalize(stride)) * speed;
      let shift = sqrt(max(1.0 - 2.4 / r, 0.04)) / (1.0 - toward * 0.82);
      heat *= shift;

      var level = heat * heat * shift * 1.5 * (0.46 + drive * 0.35 + mids * 0.45);
      level *= 1.0 - 0.35 * min(crest.z, 1.0);
      level *= 1.0 + swell * 0.15 + bass.x * 0.45 + ripple * 0.45;
      heat += ripple * 0.08;
      // A build takes the light from the outside in.
      level *= 1.0 - drain * (0.78 + 0.17 * smoothstep(5.0, 11.0, r));
      let front = exp(-square((r - drop_front()) * 0.28)) * drop_fade();
      level += crest.x * (3.4 + 1.0 * contrast) * (0.45 + 0.55 * shift) + front * 1.1;
      heat = max(heat, crest.x * 0.45 + crest.y * 0.45 + 0.38 * min(crest.x * 4.0, 1.0)) + front * 0.5;
      heat += params.drop.y * exp(-params.drop.x * 1.6) * 0.16;

      let depth = density * length(stride) * 0.34;
      light += through * glow(heat) * level * depth * 1.5;
      through *= exp(-depth * 1.9);
    }
    if (through < 0.02) { break; }
  }

  // Behind everything: faint gas, bent around the hole like the rest.
  let shadow = smoothstep(CRITICAL - 0.01, CRITICAL + 0.05, b);
  if (shadow > 0.0 && through > 0.05) {
    var turn = 1.2;
    for (var i = 0; i < 5; i++) {
      if (ray_at(row, turn) < 0.012) { break; }
      turn += 0.42;
    }
    let sky = cos(turn) * vec3f(0.0, 0.0, 1.0) + sin(turn) * away;
    let voice = max(params.primary.w * 0.85, mids * (1.0 - drive) * 0.6);
    var cloud = noise3(sky * 0.33 + vec3f(params.time.x * 0.002, 0.0, 0.2)) * 0.65 + noise3(sky * 0.9 + 0.4) * 0.35;
    cloud = smoothstep(0.46, 0.92, cloud);
    light += mix(deep_tone(), params.secondary.rgb, 0.25) * cloud * (0.010 + voice * 0.085) * shadow * through;
  }

  textureStore(gas_out, id.xy, vec4f(light, through));
}
