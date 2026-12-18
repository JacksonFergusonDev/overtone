// The finished picture: the face and its bloom, graded like film. Needs
// film.wgsl first.

@fragment
fn draw_frame(corner: Corner) -> @location(0) vec4f {
  let at = corner.at;
  let light = picture_at(at) + bloom_at(at);
  let c = (vec2f(at.x, 1.0 - at.y) - 0.5) * vec2f(rig.resolution.x / max(rig.resolution.y, 1.0), 1.0);
  let vignetted = light * (1.0 - 0.3 * smoothstep(0.45, 1.1, length(c)));
  return vec4f(develop(vignetted, corner.place.xy), 1.0);
}
