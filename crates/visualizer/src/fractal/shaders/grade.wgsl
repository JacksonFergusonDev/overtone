// Grades the HDR picture for the screen: a little color split toward the
// edge, the bloom, a build's dimming of the rim, and the film look.

@fragment
fn finish(corner: Corner) -> @location(0) vec4f {
  let size = rig.resolution;
  let side = min(size.x, size.y);
  let at = corner.at;
  let c = (at - 0.5) * size / side;
  let r = length(c);
  let outward = c / max(r, 1e-4) * side / size;
  // Lenses split color a little toward the edge.
  let split = outward * r * r * 0.0016;
  var light = vec3f(
    picture_at(at - split).r,
    picture_at(at).g,
    picture_at(at + split).b);
  light += bloom_at(at);
  light *= 1.0 - scene.tension * 0.4 * smoothstep(0.25, 0.9, r);
  light *= 1.0 - 0.45 * smoothstep(0.35, 1.15, r);
  return vec4f(develop(light * 1.4, corner.place.xy), 1.0);
}
