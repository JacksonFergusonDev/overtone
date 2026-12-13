import * as THREE from "three";
import { GPUComputationRenderer } from "three/examples/jsm/misc/GPUComputationRenderer.js";
import type { SceneContext, VisualizerSceneModule } from "./scene";

/** 256 x 256 = 65,536 particles, simulated entirely on the GPU. */
const SIZE = 256;
/** Simulated seconds run before the first frame, so the cloud opens already folded. */
const PREWARM_SECONDS = 4;
const PREWARM_STEP = 1 / 30;

const simulationCommon = /* glsl */ `
  uniform float uDelta;
  uniform float uTime;
  uniform float uLoudness;
  uniform float uBass;
  uniform float uKick;
  uniform float uMids;
  uniform float uHighs;
  uniform vec3 uVariants;

  float hash(vec2 p) {
    vec3 p3 = fract(vec3(p.xyx) * 0.1031);
    p3 += dot(p3, p3.yzx + 33.33);
    return fract((p3.x + p3.y) * p3.z);
  }

  float lifespan(vec2 uv) {
    return 4.0 + 8.0 * hash(uv * 311.7);
  }

  float shellRadius() {
    return 2.5 + uLoudness * 1.15 + uBass * 0.85;
  }

  vec3 spawn(vec2 uv) {
    float seed = uTime * 13.17;
    float z = hash(uv + seed) * 2.0 - 1.0;
    float a = hash(uv * 1.71 + seed + 4.3) * 6.2831853;
    float r = shellRadius() * (0.92 + 0.16 * hash(uv * 2.3 + seed));
    return vec3(sqrt(1.0 - z * z) * vec2(cos(a), sin(a)), z) * r;
  }
`;

const velocityShader = /* glsl */ `
  ${simulationCommon}

  // Every component ignores its own axis, so the field is divergence free:
  // particles swirl and fold without bunching into clumps or voids.
  vec3 flow(vec3 p, float t) {
    vec3 q = p * 0.55;
    vec3 coarse = vec3(
      sin(q.y * 1.7 + t * 0.31) + cos(q.z * 2.3 - t * 0.23),
      sin(q.z * 1.9 + t * 0.27) + cos(q.x * 2.1 + t * 0.19),
      sin(q.x * 1.6 - t * 0.29) + cos(q.y * 2.4 + t * 0.21));
    vec3 fine = vec3(
      sin(q.z * 4.3 - t * 0.53) * cos(q.y * 3.7 + t * 0.41),
      sin(q.x * 3.9 + t * 0.47) * cos(q.z * 4.1 - t * 0.37),
      sin(q.y * 4.6 - t * 0.43) * cos(q.x * 3.3 + t * 0.59));
    return coarse + fine * (0.35 + uHighs * 0.9);
  }

  void main() {
    vec2 uv = gl_FragCoord.xy / resolution.xy;
    vec4 position = texture2D(texturePosition, uv);
    vec3 velocity = texture2D(textureVelocity, uv).xyz;
    if (position.w - uDelta / lifespan(uv) <= 0.0) {
      gl_FragColor = vec4(0.0, 0.0, 0.0, 1.0);
      return;
    }
    vec3 p = position.xyz;
    float r = max(length(p), 0.001);
    vec3 outward = p / r;
    // Looks pull the cloud onto a sphere shell, a torus, or a flat galaxy disk.
    float shell = shellRadius();
    vec3 ring = normalize(vec3(p.x, 0.0, p.z) + vec3(0.0001, 0.0, 0.0)) * shell;
    vec3 aroundRing = p - ring;
    vec3 torus = ring + normalize(aroundRing + vec3(0.0, 0.0001, 0.0)) * (0.7 + uLoudness * 0.3);
    float diskRadius = length(p.xz);
    vec3 disk = vec3(p.x, 0.0, p.z) * min(1.0, shell * 1.4 / max(diskRadius, 0.001));
    vec3 target = outward * shell * uVariants.x + torus * uVariants.y + disk * uVariants.z;
    // Subtracting the field at the center (a constant, so still divergence
    // free) stops the whole cloud drifting off screen.
    float t = uTime * 1.6;
    vec3 force = (flow(p, t) - flow(vec3(0.0), t)) * (0.40 + uMids * 2.2 + uLoudness * 1.4);
    vec3 toTarget = target - p;
    float stray = length(toTarget);
    // Soft near the shape, stiffening farther out so bursts always return.
    // Torus and disk need a firmer pull, and calmer flow, to keep their shape.
    float shaped = uVariants.y + uVariants.z;
    force *= 1.0 - 0.50 * shaped;
    force += toTarget * (0.95 + 1.35 * stray) * (1.0 + 1.8 * shaped);
    // The galaxy disk spins faster near its core and surges with loudness/bass.
    float swirl = (0.08 + uLoudness * 0.42 + uBass * 0.35) * (1.0 + uVariants.z * 2.6 / (1.0 + diskRadius * 0.5));
    force += cross(vec3(0.0, 1.0, 0.0), p) * swirl;
    // Strong radial kick burst so drum hits visibly expand the cloud.
    force += outward * uKick * (14.0 + 16.0 * hash(uv * 7.9));
    velocity += force * uDelta;
    velocity *= exp(-uDelta * 1.7);
    gl_FragColor = vec4(velocity, 1.0);
  }
`;

const positionShader = /* glsl */ `
  ${simulationCommon}

  void main() {
    vec2 uv = gl_FragCoord.xy / resolution.xy;
    vec4 position = texture2D(texturePosition, uv);
    vec3 velocity = texture2D(textureVelocity, uv).xyz;
    float life = position.w - uDelta / lifespan(uv);
    gl_FragColor = life <= 0.0
      ? vec4(spawn(uv), 1.0)
      : vec4(position.xyz + velocity * uDelta, life);
  }
`;

const pointVertex = /* glsl */ `
  uniform sampler2D uPositions;
  uniform sampler2D uVelocities;
  uniform sampler2D uSpectrum;
  uniform float uPixelRatio;
  uniform float uKick;
  uniform float uHiHat;
  attribute vec2 reference;
  varying float vLife;
  varying float vSignal;
  varying float vSpeed;
  varying float vBand;

  void main() {
    vec4 state = texture2D(uPositions, reference);
    vec3 velocity = texture2D(uVelocities, reference).xyz;
    vec4 view = modelViewMatrix * vec4(state.xyz, 1.0);
    vBand = fract(reference.x * 7.31 + reference.y * 3.17);
    vSignal = texture2D(uSpectrum, vec2(0.04 + vBand * 0.8, 0.5)).r;
    vLife = state.w;
    vSpeed = length(velocity);
    gl_PointSize = uPixelRatio * (1.0 + vSignal * 3.4 + uKick * 1.6 + uHiHat * smoothstep(0.65, 0.95, vBand) * 2.4) * (9.0 / -view.z);
    gl_Position = projectionMatrix * view;
  }
`;

const pointFragment = /* glsl */ `
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;
  uniform float uLoudness;
  uniform float uKick;
  varying float vLife;
  varying float vSignal;
  varying float vSpeed;
  varying float vBand;

  void main() {
    vec2 c = gl_PointCoord - 0.5;
    float falloff = exp(-dot(c, c) * 18.0);
    // Fade in after spawning and out before dying so respawns never pop.
    float fade = smoothstep(0.0, 0.12, vLife) * smoothstep(1.0, 0.9, vLife);
    vec3 cool = mix(uSecondary, uPrimary, vBand);
    vec3 hot = mix(vec3(1.0, 0.36, 0.12), vec3(1.0, 0.1, 0.42), vBand);
    vec3 tint = mix(cool, hot, smoothstep(0.30, 0.92, uLoudness + uKick * 0.35) * 0.80);
    tint = mix(tint, uAccent, smoothstep(1.2, 4.8, vSpeed) * 0.65);
    float energy = 0.08 + vSignal * 0.52 + uKick * 0.24 + smoothstep(0.5, 4.5, vSpeed) * 0.36;
    gl_FragColor = vec4(tint * falloff * fade * energy, 1.0);
    #include <colorspace_fragment>
  }
`;

function seedPositions(texture: THREE.DataTexture): void {
  const data = texture.image.data as Float32Array;
  for (let i = 0; i < data.length; i += 4) {
    const z = Math.random() * 2 - 1;
    const angle = Math.random() * Math.PI * 2;
    const radius = 3 * (0.9 + Math.random() * 0.2);
    const ring = Math.sqrt(1 - z * z) * radius;
    data[i] = Math.cos(angle) * ring;
    data[i + 1] = Math.sin(angle) * ring;
    data[i + 2] = z * radius;
    // Stagger lives so particles do not all respawn together.
    data[i + 3] = Math.random();
  }
}

/** A GPU particle cloud that swirls through a flow field and bursts on bass. */
export function createParticleScene(
  renderer: THREE.WebGLRenderer,
  ctx: SceneContext,
): VisualizerSceneModule {
  const group = new THREE.Group();
  const compute = new GPUComputationRenderer(SIZE, SIZE, renderer);
  // Half floats quantize slow motion visibly, so prefer full floats.
  if (!renderer.extensions.has("EXT_color_buffer_float")) {
    compute.setDataType(THREE.HalfFloatType);
  }
  const initialPositions = compute.createTexture();
  seedPositions(initialPositions);
  const positions = compute.addVariable(
    "texturePosition",
    positionShader,
    initialPositions,
  );
  const velocities = compute.addVariable(
    "textureVelocity",
    velocityShader,
    compute.createTexture(),
  );
  compute.setVariableDependencies(positions, [positions, velocities]);
  compute.setVariableDependencies(velocities, [positions, velocities]);
  const simulation = {
    uDelta: { value: 0 },
    uTime: { value: 0 },
    uLoudness: { value: 0 },
    uBass: { value: 0 },
    uKick: { value: 0 },
    uMids: { value: 0 },
    uHighs: { value: 0 },
    uVariants: { value: ctx.variants },
  };
  // Both passes share the same uniform objects, so one write updates both.
  Object.assign(positions.material.uniforms, simulation);
  Object.assign(velocities.material.uniforms, simulation);
  const error = compute.init();
  if (error !== null) console.error(`Particle simulation: ${error}`);

  const references = new Float32Array(SIZE * SIZE * 2);
  for (let y = 0; y < SIZE; y += 1) {
    for (let x = 0; x < SIZE; x += 1) {
      const i = (y * SIZE + x) * 2;
      references[i] = (x + 0.5) / SIZE;
      references[i + 1] = (y + 0.5) / SIZE;
    }
  }
  const geometry = new THREE.BufferGeometry();
  geometry.setAttribute(
    "position",
    new THREE.BufferAttribute(new Float32Array(SIZE * SIZE * 3), 3),
  );
  geometry.setAttribute("reference", new THREE.BufferAttribute(references, 2));
  const material = new THREE.ShaderMaterial({
    vertexShader: pointVertex,
    fragmentShader: pointFragment,
    uniforms: {
      uPositions: { value: null as THREE.Texture | null },
      uVelocities: { value: null as THREE.Texture | null },
      uSpectrum: { value: ctx.spectrumTexture },
      uPixelRatio: { value: 1 },
      uKick: simulation.uKick,
      uHiHat: ctx.audioUniforms.uHiHat,
      uLoudness: simulation.uLoudness,
      uPrimary: { value: ctx.primaryColor },
      uSecondary: { value: ctx.secondaryColor },
      uAccent: { value: ctx.accentColor },
    },
    blending: THREE.AdditiveBlending,
    transparent: true,
    depthWrite: false,
    toneMapped: false,
  });
  const points = new THREE.Points(geometry, material);
  points.frustumCulled = false;
  group.add(points);

  let warmed = false;

  return {
    group,
    update(dt, elapsed) {
      if (!warmed) {
        warmed = true;
        simulation.uDelta.value = PREWARM_STEP;
        for (let t = 0; t < PREWARM_SECONDS; t += PREWARM_STEP) {
          simulation.uTime.value = t - PREWARM_SECONDS;
          compute.compute();
        }
      }
      material.uniforms.uPixelRatio.value = renderer.getPixelRatio();
      simulation.uDelta.value = dt;
      simulation.uTime.value = elapsed;
      simulation.uLoudness.value = ctx.levels.loudness;
      simulation.uBass.value = ctx.levels.bass;
      simulation.uKick.value = ctx.levels.kick;
      simulation.uMids.value = ctx.levels.mids;
      simulation.uHighs.value = ctx.levels.highs;
      compute.compute();
      material.uniforms.uPositions.value =
        compute.getCurrentRenderTarget(positions).texture;
      material.uniforms.uVelocities.value =
        compute.getCurrentRenderTarget(velocities).texture;

      const yaw = elapsed * 0.09;
      const distance = 11.5 * Math.max(1, 1.2 / ctx.camera.aspect);
      ctx.camera.position.set(
        Math.sin(yaw) * distance,
        2.4 + Math.sin(elapsed * 0.13) * 1.6,
        Math.cos(yaw) * distance,
      );
      ctx.camera.lookAt(0, 0, 0);
    },
    dispose() {
      compute.dispose();
      geometry.dispose();
      material.dispose();
    },
  };
}
