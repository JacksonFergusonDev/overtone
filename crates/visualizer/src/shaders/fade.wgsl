// Turns one visualizer into the next when you switch: the last picture of
// the one you left gives way to the new one's live pictures. Both are sRGB
// textures, so they load as linear light and mix without a dip in brightness.

@group(0) @binding(0) var leaving: texture_2d<f32>;
@group(0) @binding(1) var arriving: texture_2d<f32>;
@group(0) @binding(2) var<uniform> weight: vec4f;

@fragment
fn develop(corner: Corner) -> @location(0) vec4f {
  let at = vec2i(corner.place.xy);
  return mix(textureLoad(leaving, at, 0), textureLoad(arriving, at, 0), weight.x);
}
