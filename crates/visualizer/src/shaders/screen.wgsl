// What the last step of every visualizer needs: a triangle that covers the
// screen, and film's answer to bright light.

struct Corner {
  @builtin(position) place: vec4f,
  @location(0) at: vec2f,
}

@vertex
fn corners(@builtin(vertex_index) i: u32) -> Corner {
  let at = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
  return Corner(vec4f(at * 2.0 - 1.0, 0.0, 1.0), vec2f(at.x, 1.0 - at.y));
}

// AgX by Troy Sobotka, in Benjamin Wrensch's polynomial fit (MIT). Bright
// colors lose saturation the way film does instead of clipping to neon.
// `headroom` is how far past SDR white the display can go right now: 1 on an
// ordinary surface, more on an extended range one (see `pace::Level`).
fn agx(light: vec3f, headroom: f32) -> vec3f {
  return agx_look(light, 1.6, 1.65, headroom);
}

// AgX with its own contrast and saturation after the curve.
fn agx_look(light: vec3f, contrast: f32, saturation: f32, headroom: f32) -> vec3f {
  let inset = mat3x3f(
    0.842479062253094, 0.0423282422610123, 0.0423756549057051,
    0.0784335999999992, 0.878468636469772, 0.0784336,
    0.0792237451477643, 0.0791661274605434, 0.879142973793104);
  let outset = mat3x3f(
    1.19687900512017, -0.0528968517574562, -0.0529716355144438,
    -0.0980208811401368, 1.15190312990417, -0.0980434501171241,
    -0.0990297440797205, -0.0989611768448433, 1.15107367264116);
  var v = clamp((log2(max(inset * light, vec3f(1e-10))) + 12.47393) / 16.5, vec3f(0.0), vec3f(1.0));
  let v2 = v * v;
  let v4 = v2 * v2;
  v = 15.5 * v4 * v2 - 40.14 * v4 * v + 31.96 * v4 - 6.868 * v2 * v + 0.4298 * v2 + 0.1191 * v - 0.00232;
  // A steeper, richer look than AgX's flat default.
  v = pow(max(v, vec3f(0.0)), vec3f(contrast));
  let grey = dot(v, vec3f(0.2126, 0.7152, 0.0722));
  v = mix(vec3f(grey), v, saturation);
  // Past 1 an ordinary surface would clip it, so an extended one has to too,
  // or the display's limit would cut one channel and not the others.
  let shown = min(pow(max(outset * v, vec3f(0.0)), vec3f(2.2)), vec3f(1.0));
  // Only light past 1 reaches into the headroom, so glints and cores go past
  // white and everything else is as it was.
  let peak = max(light.r, max(light.g, light.b));
  return shown * (1.0 + (headroom - 1.0) * smoothstep(1.0, 6.0, peak));
}
