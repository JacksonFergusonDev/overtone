// Thin gas in the star's light, marched along each ray at low resolution.

const STEPS = 22;

// Light inside the cones along an axis, with the downbeat running up them.
fn cones(p: vec3f, axis: vec3f) -> f32 {
  let flare = scene.mood.y;
  let flare_age = scene.mood.z;
  let along = dot(p, axis);
  let reach = abs(along);
  let across = length(p - axis * along);
  let width = 0.016 + reach * (0.085 + flare * 0.06);
  let body = exp(-across * across / (width * width));
  let pulse = exp(-sq((reach - flare_age * 2.1) * 4.5) - flare_age * 1.6);
  return body * exp(-reach * 1.7) * (0.22 + energy() * 0.15 + flare * 1.4 + pulse * flare * 1.8) / (0.25 + reach);
}

@fragment
fn fog(corner: Corner) -> @location(0) vec4f {
  let ray = view_ray(corner.at);
  let eye = vec3f(0.0, 0.0, CAMERA);
  let cool = cool_tone();
  let hot = hot_tone();
  let pale = pale_tone();
  let star = star_radius();
  let glow = 0.18 + energy() * 0.14 + kick_glow() * 0.6 + swell() * 0.35 + tension() * 0.15;
  let over = crossed();
  let second = normalize(cross(scene.spin.xyz, scene.magnetic.xyz));
  let shell = drop_shell();
  let shell_fade = drop_shell_fade();
  let ember = scene.drop.y * exp(-scene.drop.x / 3.0);
  let singing = voice();
  let flame = mix(cool, hot, clamp(kick_glow() * 0.6 + tension() * 0.7 + ember * 0.8, 0.0, 0.9));

  // Stop at the star's surface where the ray hits it.
  let b = dot(eye, ray);
  let hit = b * b - dot(eye, eye) + star * star;
  let far = select(2.6, -b - sqrt(max(hit, 0.0)), hit > 0.0);
  let start = 0.55;
  let stride = (2.6 - start) / f32(STEPS);
  var light = vec3f(0.0);
  for (var i = 0; i < STEPS; i++) {
    let t = start + (f32(i) + 0.5) * stride;
    if (t > far) {
      break;
    }
    let p = eye + ray * t;
    let r = length(p);
    let q = p * 0.42 + vec3f(rig.time * 0.006, -rig.time * 0.004, 0.0);
    let gas = noise3(q) * 0.60 + noise3(q * 2.7 + 0.3) * 0.28 + noise3(q * 6.1) * 0.12;
    let density = smoothstep(0.42, 0.85, gas) * 1.5 + 0.03;
    let fall = 1.0 / (0.05 + r * r * 5.0);
    var lit = flame * fall * glow * 0.045;
    lit += mix(cool, pale, 0.45) * cones(p, scene.magnetic.xyz) * 0.42;
    if (over > 0.02) {
      lit += hot * cones(p, second) * over * 0.36;
    }
    lit += cool * (0.004 + singing * 0.055) * ease(1.4, 0.3, r);
    lit += mix(hot, pale, 0.2) * exp(-sq((r - shell) * 6.0)) * shell_fade * 0.045;
    light += lit * density * stride;
  }
  return vec4f(light, 1.0);
}
