// Grades the HDR picture for the screen: edges smoothed, a shallow depth of
// field, shafts of light from the heart, the bloom, and the film look.

fn weight(light: vec3f) -> f32 {
  let y = dot(light, vec3f(0.2126, 0.7152, 0.0722));
  return y / (1.0 + y);
}

// The picture at `at`, blended along the edge that runs through it. The
// blocks' edges are found one ray at a time, so they come out jagged: this is
// the short form of FXAA (Timothy Lottes, public domain) on weighted light.
fn smoothed(at: vec2f) -> vec3f {
  let texel = 1.0 / rig.resolution;
  let middle = picture_at(at);
  let m = weight(middle);
  let nw = weight(picture_at(at + vec2f(-1.0, -1.0) * texel));
  let ne = weight(picture_at(at + vec2f(1.0, -1.0) * texel));
  let sw = weight(picture_at(at + vec2f(-1.0, 1.0) * texel));
  let se = weight(picture_at(at + vec2f(1.0, 1.0) * texel));
  let low = min(m, min(min(nw, ne), min(sw, se)));
  let high = max(m, max(max(nw, ne), max(sw, se)));
  if (high - low < max(0.01, high * 0.08)) {
    return middle;
  }
  var along = vec2f(sw + se - nw - ne, nw + sw - ne - se);
  let least = 1.0 / (min(abs(along.x), abs(along.y)) + max((nw + ne + sw + se) * 0.03, 0.004));
  along = clamp(along * least, vec2f(-6.0), vec2f(6.0)) * texel;
  let near = 0.5 * (picture_at(at - along / 6.0) + picture_at(at + along / 6.0));
  let far = near * 0.5 + 0.25 * (picture_at(at - along * 0.5) + picture_at(at + along * 0.5));
  let w = weight(far);
  return select(far, near, w < low || w > high);
}

// How far out of focus the machine is at `at`, as a radius in pixels. The
// machine is nearly flat, so how far the plane through its middle is from the
// point in focus says enough, and it changes so smoothly that no edge shows.
fn out_of_focus(at: vec2f) -> f32 {
  let ray = look_through(at);
  let middle = vec3f(0.0, 0.0, scene.focus) - scene.eye;
  let far = scene.lens * middle.z / min(ray.z, -1e-3);
  let sharp = length(middle);
  let side = min(rig.resolution.x, rig.resolution.y);
  return clamp(abs(far - sharp) / max(far, 0.5) - 0.07, 0.0, 0.35) * 0.019 * side;
}

// Where the middle of the heart is on screen.
fn heart_at() -> vec2f {
  let v = vec3f(0.0, 0.0, ring_at(0.0).x) - scene.eye;
  let size = rig.resolution;
  let c = vec2f(dot(v, scene.right), dot(v, scene.up)) * scene.lens / dot(v, scene.ahead);
  return vec2f(0.5, 0.5) + c * vec2f(0.5, -0.5) * min(size.x, size.y) / size;
}

@fragment
fn finish(corner: Corner) -> @location(0) vec4f {
  let size = rig.resolution;
  let side = min(size.x, size.y);
  let at = corner.at;
  let c = (at - 0.5) * size / side;
  let r = length(c);

  let blur = out_of_focus(at);
  var light = smoothed(at);
  if (blur > 0.6) {
    // A disc of samples, a golden angle apart.
    var sum = light;
    let turn = grain(corner.place.xy) * TAU;
    for (var i = 1; i < 12; i++) {
      let a = f32(i) * 2.39996 + turn;
      sum += picture_at(at + vec2f(cos(a), sin(a)) * sqrt(f32(i) / 11.0) * blur / size);
    }
    light = mix(light, sum / 12.0, smoothstep(0.6, 1.6, blur));
  }

  light += bloom_at(at);
  // Light from the heart hangs in the air between the blocks.
  let to_heart = heart_at() - at;
  var shafts = vec3f(0.0);
  let jitter = grain(corner.place.xy + 17.0);
  for (var i = 0; i < 6; i++) {
    let t = (f32(i) + jitter) / 6.0;
    shafts += bloom_at(at + to_heart * t * 0.85) * (1.0 - t * 0.6);
  }
  light += shafts / 6.0 * (0.06 + 0.22 * min(scene.beam.x, 1.2));
  light *= 1.0 - 0.45 * smoothstep(0.35, 1.1, r);
  return vec4f(develop(light * 1.5, corner.place.xy), 1.0);
}
