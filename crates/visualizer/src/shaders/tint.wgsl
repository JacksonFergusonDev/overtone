// Turns each hue of a finished picture toward one hue in OKLab, keeping
// lightness and chroma. OKLab is by Björn Ottosson (public domain).

@group(0) @binding(0) var<uniform> lean: vec4f;
@group(0) @binding(1) var picture: texture_2d<f32>;

@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  let rgb = textureLoad(picture, vec2i(corner.place.xy), 0).rgb;
  let lms = vec3f(
    dot(rgb, vec3f(0.41222147, 0.53633255, 0.05144599)),
    dot(rgb, vec3f(0.21190350, 0.68069950, 0.10739696)),
    dot(rgb, vec3f(0.08830246, 0.28171885, 0.62997870)));
  let root = sign(lms) * pow(abs(lms), vec3f(1.0 / 3.0));
  let lightness = dot(root, vec3f(0.21045426, 0.79361780, -0.00407205));
  let a = dot(root, vec3f(1.97799850, -2.42859220, 0.45059370));
  let b = dot(root, vec3f(0.02590404, 0.78277177, -0.80867577));
  // The cross product is the sine of the arc, so nothing turns past the hue
  // and nothing jumps at the one opposite.
  let angle = (a * lean.y - b * lean.x) / max(length(vec2f(a, b)), 1e-6);
  let turned = vec2f(a * cos(angle) - b * sin(angle), a * sin(angle) + b * cos(angle));
  let back = vec3f(
    lightness + 0.39633778 * turned.x + 0.21580376 * turned.y,
    lightness - 0.10556135 * turned.x - 0.06385417 * turned.y,
    lightness - 0.08948418 * turned.x - 1.29148550 * turned.y);
  let cubed = back * back * back;
  return vec4f(max(vec3f(
    dot(cubed, vec3f(4.07674170, -3.30771160, 0.23096993)),
    dot(cubed, vec3f(-1.26843800, 2.60975740, -0.34131940)),
    dot(cubed, vec3f(-0.00419609, -0.70341860, 1.70761470))), vec3f(0.0)), 1.0);
}
