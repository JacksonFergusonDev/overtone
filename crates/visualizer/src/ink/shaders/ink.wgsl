// Carries the ink and adds fresh ink. A cell doesn't hold a color: it holds
// when its ink was poured, which voice it belongs to, and how much there is.
// Those stay smooth however far the ink is drawn out, and the picture finds
// its lines in them at full sharpness. Packed as age, then voice and amount.

@group(0) @binding(1) var current: texture_2d<f32>;
@group(0) @binding(2) var smooth_clamp: sampler;
@group(0) @binding(3) var before: texture_2d<f32>;
@group(0) @binding(4) var after: texture_storage_2d<rg32float, write>;

// The ink at `p` a frame ago: a cubic through 16 cells, kept between the
// nearest four so that edges don't ring. Ink folded finer than the cells
// evens out a little each frame, so it turns back into broad lines instead of
// a grey mash.
fn ink_at(p: vec2f, heal: f32) -> vec3f {
  let size = vec2i(textureDimensions(before));
  let at = to_uv(p) * vec2f(size) - 0.5;
  let f = fract(at);
  let base = vec2i(floor(at));
  let f2 = f * f;
  let f3 = f2 * f;
  var x = array<f32, 4>(-0.5 * f.x + f2.x - 0.5 * f3.x, 1.0 - 2.5 * f2.x + 1.5 * f3.x, 0.5 * f.x + 2.0 * f2.x - 1.5 * f3.x, -0.5 * f2.x + 0.5 * f3.x);
  var y = array<f32, 4>(-0.5 * f.y + f2.y - 0.5 * f3.y, 1.0 - 2.5 * f2.y + 1.5 * f3.y, 0.5 * f.y + 2.0 * f2.y - 1.5 * f3.y, -0.5 * f2.y + 0.5 * f3.y);
  let g = 1.0 - f;
  let g3 = g * g * g;
  var sx = array<f32, 4>(g3.x / 6.0, (4.0 - 6.0 * f2.x + 3.0 * f3.x) / 6.0, (4.0 - 6.0 * g.x * g.x + 3.0 * g3.x) / 6.0, f3.x / 6.0);
  var sy = array<f32, 4>(g3.y / 6.0, (4.0 - 6.0 * f2.y + 3.0 * f3.y) / 6.0, (4.0 - 6.0 * g.y * g.y + 3.0 * g3.y) / 6.0, f3.y / 6.0);
  var sum = vec3f(0.0);
  var soft = vec2f(0.0);
  var low = vec3f(1e9);
  var high = vec3f(-1e9);
  for (var j = 0; j < 4; j++) {
    for (var i = 0; i < 4; i++) {
      let v = unpack_ink(textureLoad(before, clamp(base + vec2i(i, j) - 1, vec2i(0), size - 1), 0));
      sum += v * x[i] * y[j];
      soft += v.xy * sx[i] * sy[j];
      if ((i == 1 || i == 2) && (j == 1 || j == 2)) {
        low = min(low, v);
        high = max(high, v);
      }
    }
  }
  let sharp = clamp(sum, low, high);
  let folded = heal * smoothstep(0.03, 0.16, high.x - low.x);
  return vec3f(mix(sharp.xy, soft, folded), sharp.z);
}

fn pour(ink: vec3f, amount: f32, age: f32, voice: f32) -> vec3f {
  return mix(ink, vec3f(age, voice, 1.0), clamp(amount, 0.0, 1.0));
}

// The fresh ink of one look.
fn fresh(look: u32, p: vec2f, ink: vec3f, part: f32) -> vec3f {
  var out = ink;
  switch look {
    case 0u: {
      for (var i = 0u; i < 8u; i++) {
        let well = params.wells[i];
        if (well.z <= 0.0) { continue; }
        let r = distance(p, well.xy);
        out = pour(out, part * (1.0 - smoothstep(0.02, 0.035, r)), r * r * 0.5 / (well.z * params.change.w), well.w);
      }
    }
    case 1u: {
      let row = rows(p);
      let voice = 1.0;
      out = pour(out, part * (1.0 - smoothstep(0.012, 0.03, row.along)), row.along / (params.marble.z * params.change.w), voice);
    }
    case 2u: {
      let cell = cell_at(p);
      let r = length(cell.middle);
      out = pour(out, part * (1.0 - smoothstep(0.015, 0.03, r)), r / (params.foam.z * params.change.w), floor(cell.id.x * 3.99));
      // Cells whose middle lies past the tank's edge are fed from there.
      let rim = min(tank().x - abs(p.x), tank().y - abs(p.y));
      let inward = dot(cell.middle, -p);
      if (rim < 0.02 && inward > 0.0) {
        out = pour(out, part, r * 1.6 / (params.foam.z * params.change.w), floor(cell.id.x * 3.99));
      }
      // Paint that a moving wall has swept closes up again behind it.
      let dome = 0.56 + 0.44 * smoothstep(0.0, 0.16, cell.wall);
      out.z = mix(out.z, dome, part * smoothstep(0.010, 0.02, cell.wall) * (1.0 - exp(-params.time.y * 6.0)));
      // Paint sinks into the walls and leaves a dark web there.
      let wall = 1.0 - smoothstep(0.002, 0.010, cell.wall);
      out.z = mix(out.z, 0.0, part * wall * (1.0 - exp(-params.time.y * 14.0)));
    }
    case 3u: {
      out = pour(out, part * (1.0 - smoothstep(0.02, 0.035, length(p))), length(p) / (params.mandala.w * params.change.w), 0.0);
    }
    default: {
      for (var i = 0u; i < 7u; i++) {
        let nib = params.nibs[i];
        var hair = params.hairs[i];
        // Through a change the stroke itself is thinner where there is less of
        // this look. Blending it in would leave a screen of dots.
        hair.x *= smoothstep(0.1, 0.8, weight_of(BRUSH, share(nib.xy)));
        if (hair.x < 0.004 || distance(p, nib.xy) > hair.x * 1.15 + distance(nib.xy, nib.zw)) { continue; }
        // Where along this frame's bit of stroke we are, from 0 to 1.
        let l = max(distance(nib.xy, nib.zw), 1e-4);
        var t = 0.5;
        var across = 0.0;
        var speed = l;
        for (var k = 0; k < 4; k++) {
          let a = mix(hair.z, hair.w, clamp(t, 0.0, 1.0));
          let way = vec2f(cos(a), sin(a));
          let d = p - mix(nib.zw, nib.xy, t);
          across = dot(d, crossed(way)) / hair.x;
          // A flat brush with a rounded tip, which trails its middle.
          // In a turn the outer bristles travel further than the middle.
          speed = l - across * hair.x * (hair.w - hair.z);
          t += (dot(d, way) + hair.x * 0.35 * across * across) / max(speed, l * 0.3);
        }
        let r = abs(across);
        // On the inside of a tight turn the bristles would move backwards.
        if (speed < l * 0.1) { continue; }
        let a = mix(hair.z, hair.w, clamp(t, 0.0, 1.0));
        let miss = p - mix(nib.zw, nib.xy, t) - crossed(vec2f(cos(a), sin(a))) * across * hair.x;
        // Reaches back over the seam with the last frame's stroke.
        if (r > 1.0 || t < -0.009 / l || t > 1.0 || dot(miss, miss) > 0.0025) { continue; }
        // Bristles carry uneven amounts of ink, least at the edges.
        let seed = f32(i) * 3.7;
        let bristle = 0.5 + 0.5 * sin(across * 47.0 + seed) * sin(across * 23.0 - seed * 1.7);
        let load = clamp(1.0 - smoothstep(0.72, 1.0, r) * (0.25 + bristle), 0.0, 1.0);
        if (load < 0.5) { continue; }
        let age = (1.0 - t) * params.time.y + (across * 0.5 + 0.5) * 2.4;
        out = vec3f(age, hair.y, max(load, 0.7));
      }
      out.z -= part * params.time.y / 26.0;
    }
  }
  return out;
}

// The ink there would be had the look been running for a while.
fn first(look: u32, p: vec2f) -> vec3f {
  switch look {
    case 0u: {
      var near = 1e9;
      var voice = 0.0;
      for (var i = 0u; i < 8u; i++) {
        let d = p - params.wells[i].xy;
        if (dot(d, d) < near) { near = dot(d, d); voice = params.wells[i].w; }
      }
      return vec3f(min(near * 0.5 / params.wells[0].z, 20.0), voice, 1.0);
    }
    case 1u: { return vec3f(min(rows(p).along / params.marble.z, 20.0), 1.0, 1.0); }
    case 2u: {
      let cell = cell_at(p);
      return vec3f(length(cell.middle) * 1.6 / params.foam.z, floor(cell.id.x * 3.99), 0.56 + 0.44 * smoothstep(0.0, 0.16, cell.wall));
    }
    case 3u: { return vec3f(min(length(p) / params.mandala.w, 20.0), 0.0, 1.0); }
    // Old broad strokes for the brushes to paint over.
    default: {
      let across = p.y + 0.35 * p.x + 0.12 * sin(p.x * 2.3 + 0.7);
      return vec3f(12.0 + 2.4 * across, 1.0, 0.8);
    }
  }
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3u) {
  let size = vec2f(textureDimensions(before));
  let h = 2.0 * tank().y / size.y;
  let p = (vec2f(id.xy) + 0.5) * h - tank();
  let dt = params.time.y;
  if (params.time.z < 1.0) {
    textureStore(after, id.xy, pack_ink(first(u32(params.change.y), p)));
    return;
  }
  // Step back along the flow, in two halves.
  let mid = p - textureSampleLevel(current, smooth_clamp, to_uv(p), 0.0).xy * dt * 0.5;
  let from_p = p - textureSampleLevel(current, smooth_clamp, to_uv(mid), 0.0).xy * dt;
  let part = share(p);
  var ink = ink_at(from_p, mix(1.0, 0.4, weight_of(BRUSH, part)));
  ink.x = min(ink.x + dt, 33.0);
  // Very old ink dries up.
  ink.z = mix(ink.z, 0.0, smoothstep(22.0, 32.0, ink.x) * dt);

  if (part > 0.0) { ink = fresh(u32(params.change.y), p, ink, part); }
  if (part < 1.0) { ink = fresh(u32(params.change.x), p, ink, 1.0 - part); }
  if (params.drop.z > 0.05) {
    ink = pour(ink, 1.0 - smoothstep(0.06, 0.10, distance(p, params.focus.xy)), 0.0, ink.y);
  }
  ink.z = clamp(ink.z, 0.0, 1.0);
  textureStore(after, id.xy, pack_ink(ink));
}
