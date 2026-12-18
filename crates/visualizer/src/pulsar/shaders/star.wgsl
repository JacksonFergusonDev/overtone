// The star itself over the fog: a dark body, a thin rim, and glowing faults.

@group(3) @binding(0) var fog_light: texture_2d<f32>;

@fragment
fn star(corner: Corner) -> @location(0) vec4f {
  var light = textureSampleLevel(fog_light, smooth_clamp, corner.at, 0.0).rgb;
  let ray = view_ray(corner.at);
  let eye = vec3f(0.0, 0.0, CAMERA);
  let radius = star_radius();
  let b = dot(eye, ray);
  let miss = sqrt(max(dot(eye, eye) - b * b, 0.0));
  let pixel = CAMERA / (min(rig.resolution.x, rig.resolution.y) * zoom());
  let cover = 1.0 - smoothstep(radius - pixel, radius + pixel, miss);
  let cool = cool_tone();
  let hot = hot_tone();
  let pale = pale_tone();
  let kick = kick_glow();
  let quake = scene.pulse.z;
  let spin_axis = scene.spin.xyz;
  let turns = scene.spin.w;

  if (cover > 0.0) {
    let depth = sqrt(max(radius * radius - miss * miss, 0.0));
    let n = normalize(eye + ray * (-b - depth));
    let m = scene.magnetic.xyz;
    let a = normalize(cross(spin_axis, m));
    let crust = vec3f(dot(n, a), dot(n, cross(m, a)), dot(n, m));
    let facing = max(dot(n, -ray), 0.0);
    let rim = pow(1.0 - facing, 4.5);

    let rough = noise3(crust * 0.21 + 0.2) * 0.6 + noise3(crust * 0.63) * 0.4;
    // Bend the lookup, or the cracks follow the noise's own grid.
    var bent = crust.yzx * 0.15 + crust * 0.06 + scene.shards[0].x * 0.01;
    bent += (vec3f(noise3(crust * 0.31 + 0.1), noise3(crust * 0.31 + 0.4), noise3(crust * 0.31 + 0.7)) - 0.5) * 0.16;
    let fault = abs(noise3(bent) - 0.5);
    let seams = exp(-fault * 150.0) + exp(-fault * 22.0) * 0.07;
    let polar = 1.0 - abs(crust.z);
    let poles = exp(-polar * 90.0) + exp(-polar * 14.0) * 0.16;

    var surface = cool * (0.004 + rough * rough * 0.018);
    surface += mix(cool, pale, 0.5) * rim * (0.9 + swell() * 0.9 + kick * 0.9);
    surface += mix(hot, pale, 0.15 + quake * 0.5) * seams * (0.03 + quake * 2.6 + kick * 0.15 + tension() * 1.8);
    surface += pale * poles * (1.0 + energy() * 0.5 + scene.mood.y * 2.6);
    surface += hot * (kick * 0.05 + tension() * tension() * 0.35) * rough;
    light = mix(light, surface, cover);
  }
  // A hairline of light hugging the limb, standing taller on loud bands.
  let limb = max(miss - radius, 0.0);
  let angle = atan2(ray.y, ray.x + 1e-5) / TAU;
  let band = 0.10 + 0.70 * abs(fract(angle - turns + 0.5) * 2.0 - 1.0);
  // Averaged over neighboring bands, whose steps would show as wedges. Past
  // the glow's reach nothing shows, so the nine reads are skipped there.
  var tone = 0.0;
  if (limb < 0.3) {
    for (var i = -4; i <= 4; i++) {
      tone += spectrum(band + f32(i) * 0.022) * (5.0 - abs(f32(i))) / 25.0;
    }
  }
  let reach = 0.0035 + tone * tone * 0.020;
  light += mix(mix(cool, pale, 0.5), hot, clamp(kick + tension() * 0.6, 0.0, 0.8))
    * exp(-limb / reach) * (1.0 - cover) * (0.35 + tone * 0.9 + kick * 1.0);
  return vec4f(light, 1.0);
}
