// Grades the HDR picture for the screen. Needs film.wgsl first.

@fragment
fn grade(corner: Corner) -> @location(0) vec4f {
  let side = min(rig.resolution.x, rig.resolution.y);
  // Up is +y here, as in the view, and flips back where the picture is read.
  let uv = vec2f(corner.at.x, 1.0 - corner.at.y);
  let c = (uv - 0.5) * rig.resolution / side;
  let r = length(c);
  let outward = c / max(r, 1e-4) * side / rig.resolution;
  // The drop's front bends the picture as it crosses it.
  let front = (r - drop_shell() * zoom()) * 9.0;
  let bend = exp(-front * front) * drop_shell_fade() * 0.030;
  let at = uv - outward * bend;
  // Lenses split color a little toward the edge, and more under the blast.
  let split = outward * (r * r * 0.0016 + bend * 0.07);
  let flip = vec2f(1.0, -1.0);
  let base = vec2f(0.0, 1.0);
  let red = at - split;
  let blue = at + split;
  var light = vec3f(
    picture_at(base + flip * red).r,
    picture_at(base + flip * at).g,
    picture_at(base + flip * blue).b);
  light += bloom_at(base + flip * at);
  light += mix(hot_tone(), pale_tone(), 0.15) * scene.drop.y * exp(-scene.drop.x * 5.0) * exp(-r * r * 14.0) * 1.0;

  // A build closes the view in around the star.
  light *= 1.0 - tension() * 0.72 * smoothstep(0.28, 0.95, r);
  light *= 1.0 - 0.45 * smoothstep(0.35, 1.15, r);
  return vec4f(develop(light * 1.4, corner.place.xy), 1.0);
}
