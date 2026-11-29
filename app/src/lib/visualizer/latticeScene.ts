import * as THREE from "three";
import type { SceneContext, VisualizerSceneModule } from "./scene";

/** Cells per side; about 40% of the 19³ grid is occupied. */
const SIDE = 19;
const SPACING = 1;
const HALF = ((SIDE - 1) * SPACING) / 2;
const MAX_RADIUS = Math.sqrt(3) * HALF;
const SHOCK_SPEED = 15;
const SHOCK_TRIGGER = 0.78;

const vertex = /* glsl */ `
  uniform sampler2D uSpectrum;
  uniform float uShockRadius;
  uniform float uShockStrength;
  uniform float uMaxRadius;
  uniform float uTime;
  uniform vec3 uVariants;
  uniform float uBass;
  varying vec3 vLocal;
  varying float vEnergy;
  varying float vShell;
  varying float vDepth;

  void main() {
    vec3 cell = (instanceMatrix * vec4(0.0, 0.0, 0.0, 1.0)).xyz;
    float distanceFromCore = length(cell);
    // Bass at the core, treble at the corners.
    vShell = distanceFromCore / uMaxRadius;
    float band = texture2D(uSpectrum, vec2(0.03 + vShell * 0.86, 0.5)).r;
    float shock = uShockStrength * exp(-abs(distanceFromCore - uShockRadius) * 1.1);
    float drift = 0.04 * sin(uTime * 1.3 + dot(cell, vec3(0.7, 1.3, 0.9)));
    vEnergy = band + shock;
    float size = 0.1 + pow(band, 1.4) * 0.75 + shock * 0.5 + drift;
    // Shell look: only a hollow sphere that breathes with the loudness remains.
    float shellRadius = uMaxRadius * (0.42 + uBass * 0.12);
    float onShell = exp(-pow((distanceFromCore - shellRadius) * 0.9, 2.0));
    size *= mix(1.0, onShell * 1.5, uVariants.y);
    // Wave look: only the cubes near a rippling sheet remain, and bass lifts it.
    float sheet = sin(length(cell.xz) * 0.55 - uTime * 1.6) * (1.5 + uBass * 3.0);
    float onSheet = exp(-pow(cell.y - sheet, 2.0) * 0.7);
    size *= mix(1.0, onSheet * 1.4, uVariants.z);
    vLocal = position;
    vec4 view = modelViewMatrix * vec4(cell + position * size, 1.0);
    vDepth = -view.z;
    gl_Position = projectionMatrix * view;
  }
`;

const fragment = /* glsl */ `
  uniform vec3 uPrimary;
  uniform vec3 uSecondary;
  uniform vec3 uAccent;
  uniform float uLoudness;
  varying vec3 vLocal;
  varying float vEnergy;
  varying float vShell;
  varying float vDepth;

  void main() {
    // Distance to the nearest cube edge: bright frames, dim faces.
    vec3 a = abs(vLocal) * 2.0;
    float second = max(min(a.x, a.y), min(max(a.x, a.y), a.z));
    float edge = smoothstep(0.78, 0.98, second);
    vec3 cool = mix(uSecondary, uPrimary, vShell);
    vec3 hot = mix(vec3(1.0, 0.32, 0.1), vec3(1.0, 0.12, 0.45), vShell);
    vec3 tint = mix(cool, hot, smoothstep(0.4, 1.0, uLoudness) * 0.75);
    tint = mix(tint, uAccent, smoothstep(0.7, 1.3, vEnergy) * 0.6);
    float fog = exp(-max(vDepth - 12.0, 0.0) * 0.06);
    float glow = (0.03 + vEnergy * 0.14) + edge * (0.16 + vEnergy * 1.1);
    gl_FragColor = vec4(tint * glow * fog, 1.0);
    #include <colorspace_fragment>
  }
`;

/** A 3D field of glowing cubes: each shell follows one band, and kicks send shockwaves outward. */
export function createLatticeScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();
  const uniforms = {
    uSpectrum: { value: ctx.spectrumTexture },
    uShockRadius: { value: 100 },
    uShockStrength: { value: 0 },
    uMaxRadius: { value: MAX_RADIUS },
    uTime: { value: 0 },
    uLoudness: { value: 0 },
    uVariants: { value: ctx.variants },
    uBass: { value: 0 },
    uPrimary: { value: ctx.primaryColor },
    uSecondary: { value: ctx.secondaryColor },
    uAccent: { value: ctx.accentColor },
  };
  const geometry = new THREE.BoxGeometry(1, 1, 1);
  const material = new THREE.ShaderMaterial({
    vertexShader: vertex,
    fragmentShader: fragment,
    uniforms,
    blending: THREE.AdditiveBlending,
    transparent: true,
    depthWrite: false,
    toneMapped: false,
  });

  // A fixed pseudo-random pattern keeps the lattice sparse and identical each run.
  const cells: THREE.Vector3[] = [];
  let seed = 7;
  const random = () => {
    seed = (seed * 16807) % 2147483647;
    return seed / 2147483647;
  };
  for (let x = 0; x < SIDE; x += 1) {
    for (let y = 0; y < SIDE; y += 1) {
      for (let z = 0; z < SIDE; z += 1) {
        if (random() < 0.4) {
          cells.push(
            new THREE.Vector3(
              x * SPACING - HALF,
              y * SPACING - HALF,
              z * SPACING - HALF,
            ),
          );
        }
      }
    }
  }
  const mesh = new THREE.InstancedMesh(geometry, material, cells.length);
  const matrix = new THREE.Matrix4();
  for (const [index, cell] of cells.entries()) {
    mesh.setMatrixAt(index, matrix.makeTranslation(cell));
  }
  mesh.instanceMatrix.needsUpdate = true;
  mesh.frustumCulled = false;
  group.add(mesh);

  let lastBass = 0;

  return {
    group,
    update(dt, elapsed, _intensity, frame) {
      const bass = frame.playing ? ctx.levels.bass : 0;
      if (
        bass >= SHOCK_TRIGGER &&
        lastBass < SHOCK_TRIGGER &&
        uniforms.uShockRadius.value > 3
      ) {
        uniforms.uShockRadius.value = 0;
        uniforms.uShockStrength.value = 0.7 + bass * 0.5;
      }
      lastBass = bass;
      uniforms.uShockRadius.value += dt * SHOCK_SPEED;
      uniforms.uShockStrength.value *= Math.exp(-dt * 2.2);
      uniforms.uTime.value = elapsed;
      uniforms.uLoudness.value = ctx.levels.loudness;
      uniforms.uBass.value = THREE.MathUtils.damp(
        uniforms.uBass.value,
        frame.playing ? ctx.levels.bass : 0,
        6,
        dt,
      );

      group.rotation.y += dt * (0.05 + ctx.levels.loudness * 0.06);
      // Start off-axis so the grid reads as depth rather than a flat square.
      group.rotation.x = 0.42 + Math.sin(elapsed * 0.07) * 0.25;
      const distance = 23 * Math.max(1, 1.25 / ctx.camera.aspect);
      const yaw = 0.7 + elapsed * 0.04;
      ctx.camera.position.set(
        Math.sin(yaw) * distance,
        Math.sin(elapsed * 0.11) * 6,
        Math.cos(yaw) * distance,
      );
      ctx.camera.lookAt(0, 0, 0);
    },
    dispose() {
      geometry.dispose();
      material.dispose();
      mesh.dispose();
    },
  };
}
