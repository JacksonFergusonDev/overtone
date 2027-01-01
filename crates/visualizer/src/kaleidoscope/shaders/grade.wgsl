// Grades the HDR picture for the screen: edges smoothed, a little color split
// toward the rim, the bloom, and the film look.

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

@fragment
fn finish(corner: Corner) -> @location(0) vec4f {
  let size = rig.resolution;
  let side = min(size.x, size.y);
  let at = corner.at;
  let c = (at - 0.5) * size / side;
  let r = length(c);
  let split = c * r * 0.0014 * side / size;
  var light = smoothed(at);
  light.r = mix(light.r, picture_at(at - split).r, 0.5);
  light.b = mix(light.b, picture_at(at + split).b, 0.5);
  light += bloom_at(at);
  light *= 1.0 - 0.4 * smoothstep(0.35, 1.1, r);
  return vec4f(develop(light * 1.5, corner.place.xy), 1.0);
}
