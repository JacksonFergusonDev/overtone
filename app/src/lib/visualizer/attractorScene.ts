import * as THREE from "three";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const POINTS = 52_000;
const DAMPING = 0.1998;
type Point = [number, number, number];

function thomas([x, y, z]: Point): Point {
  return [
    Math.sin(y) - DAMPING * x,
    Math.sin(z) - DAMPING * y,
    Math.sin(x) - DAMPING * z,
  ];
}

function lorenz([x, y, z]: Point): Point {
  return [10 * (y - x), x * (28 - z) - y, x * y - (8 / 3) * z];
}

function rossler([x, y, z]: Point): Point {
  return [-y - z, x + 0.2 * y, 0.2 + z * (x - 5.7)];
}

const SYSTEMS = [
  { slope: thomas, step: 0.065, seed: [1, 0, 1] as Point },
  { slope: lorenz, step: 0.006, seed: [1, 1, 1] as Point },
  { slope: rossler, step: 0.032, seed: [-9, 0, 0] as Point },
];

function advance(
  [x, y, z]: Point,
  { slope, step }: (typeof SYSTEMS)[number],
): Point {
  const [ax, ay, az] = slope([x, y, z]);
  const half = step * 0.5;
  const [bx, by, bz] = slope([x + half * ax, y + half * ay, z + half * az]);
  const [cx, cy, cz] = slope([x + half * bx, y + half * by, z + half * bz]);
  const [dx, dy, dz] = slope([x + step * cx, y + step * cy, z + step * cz]);
  const sixth = step / 6;
  return [
    x + sixth * (ax + 2 * bx + 2 * cx + dx),
    y + sixth * (ay + 2 * by + 2 * cy + dy),
    z + sixth * (az + 2 * bz + 2 * cz + dz),
  ];
}

const vertex = /* glsl */ `
  attribute float aOrbit;
  uniform float uPhase;
  uniform float uTime;
  uniform float uBeat;
  uniform float uHighs;
  uniform float uPixelRatio;
  uniform float uLook;
  uniform sampler2D uSpectrum;
  varying vec3 vLight;

  void main() {
    // Uneven, low-frequency deformation of the cloud itself.
    vec3 p = position;
    float t = uTime * 0.33;
    p *= vec3(1.0 + 0.19 * sin(t), 1.0 + 0.16 * cos(t * 0.73), 1.0 + 0.22 * sin(t * 0.89 + 1.7));
    p += vec3(
      sin(position.y * 0.93 + t) * (0.40 + 0.29 * sin(t * 0.62)),
      sin(position.z * 0.86 - t * 1.13) * 0.51,
      sin(position.x * 0.78 + t * 0.81) * (0.42 + 0.23 * cos(t))
    );
    vec4 view = modelViewMatrix * vec4(p, 1.0);
    float lane = fract(aOrbit * 14.0);
    float band = texture2D(uSpectrum, vec2(lane, 0.5)).r;
    float wave = 0.5 + 0.5 * cos(6.2831853 * (aOrbit * 8.0 - uPhase));
    float crest = pow(wave, 12.0);
    float depth = clamp((22.0 + view.z) / 12.0, 0.0, 1.0);
    float chroma = 0.5 + 0.5 * sin(dot(position, vec3(0.73, -0.48, 0.32)));
    vec3 copper = vec3(0.95, 0.38, 0.10);
    vec3 violet = vec3(0.52, 0.32, 0.92);
    vec3 gold = vec3(1.0, 0.80, 0.44);
    if (uLook > 1.5) {
      copper = vec3(0.04, 0.66, 0.39);
      violet = vec3(0.06, 0.25, 0.92);
      gold = vec3(0.55, 0.96, 0.74);
    } else if (uLook > 0.5) {
      copper = vec3(0.10, 0.38, 0.98);
      violet = vec3(0.82, 0.16, 0.54);
      gold = vec3(0.65, 0.85, 1.0);
    }
    vec3 tint = mix(copper, violet, smoothstep(0.16, 0.90, chroma));
    vLight = mix(tint, gold, crest * 0.72) * (0.13 + 0.20 * depth)
      * (0.65 + crest * (0.64 + 0.42 * uBeat) + band * 0.42);
    gl_PointSize = uPixelRatio * (1.35 + 1.10 * depth + crest * (0.65 + uHighs));
    gl_Position = projectionMatrix * view;
  }
`;

const fragment = /* glsl */ `
  varying vec3 vLight;
  uniform float uWeight;

  void main() {
    vec2 p = gl_PointCoord * 2.0 - 1.0;
    float r2 = dot(p, p);
    float alpha = exp(-r2 * 3.6) * (1.0 - smoothstep(0.58, 1.0, r2));
    gl_FragColor = vec4(vLight, alpha * uWeight);
  }
`;

function pointsFor(system: (typeof SYSTEMS)[number], index: number) {
  const geometry = new THREE.BufferGeometry();
  const positions = new Float32Array(POINTS * 3);
  const orbit = new Float32Array(POINTS);
  let point = system.seed;
  for (let i = 0; i < 3_000; i += 1) point = advance(point, system);
  for (let i = 0; i < POINTS; i += 1) {
    point = advance(point, system);
    if (index === 0) positions.set(point, i * 3);
    else {
      // Orient the wings and spiral upright before the display rotation.
      const [x, y, z] = point;
      positions.set(
        [x, index === 1 ? z : y, index === 1 ? y : z * 0.52],
        i * 3,
      );
    }
    orbit[i] = i / POINTS;
  }
  geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
  geometry.setAttribute("aOrbit", new THREE.BufferAttribute(orbit, 1));
  geometry.center();
  geometry.computeBoundingSphere();
  const radius = geometry.boundingSphere?.radius ?? 1;
  geometry.scale(6.6 / radius, 6.6 / radius, 6.6 / radius);
  return geometry;
}

export function createAttractorScene(
  ctx: SceneContext,
): VisualizerSceneModule & {
  setVariation(current: number, next: number, blend: number): void;
} {
  const group = new THREE.Group();
  const uniforms = {
    uPhase: { value: 0 },
    uTime: { value: 0 },
    uBeat: { value: 0 },
    uHighs: { value: 0 },
    uPixelRatio: { value: Math.min(window.devicePixelRatio || 1, 2) },
    uSpectrum: { value: ctx.spectrumTexture },
  };
  const clouds = SYSTEMS.map((system, index) => {
    const material = new THREE.ShaderMaterial({
      vertexShader: vertex,
      fragmentShader: fragment,
      uniforms: {
        ...uniforms,
        uLook: { value: index },
        uWeight: { value: index === 0 ? 1 : 0 },
      },
      blending: THREE.AdditiveBlending,
      transparent: true,
      depthWrite: false,
      toneMapped: false,
    });
    const cloud = new THREE.Points(pointsFor(system, index), material);
    cloud.rotation.y = index === 0 ? 0 : 0.68;
    cloud.visible = index === 0;
    cloud.frustumCulled = false;
    group.add(cloud);
    return cloud;
  });

  return {
    group,
    setVariation(current, next, blend) {
      for (const [index, cloud] of clouds.entries()) {
        const alpha =
          index === current ? 1 - blend : index === next ? blend : 0;
        cloud.visible = alpha > 0;
        cloud.material.uniforms.uWeight.value = alpha;
      }
    },
    update(dt, elapsed, _intensity, frame, beat) {
      uniforms.uTime.value = elapsed;
      const bass = frame.playing ? frame.subBass : 0;
      uniforms.uPhase.value =
        (uniforms.uPhase.value + dt * (0.18 + bass * 0.29)) % 1;
      uniforms.uBeat.value = frame.playing ? beat.beatPulse : 0;
      uniforms.uHighs.value = THREE.MathUtils.damp(
        uniforms.uHighs.value,
        frame.playing ? frame.highs : 0,
        11,
        dt,
      );

      const yaw = 0.76 + elapsed * 0.13;
      const framing = 1.29 * Math.max(1, 1.25 / ctx.camera.aspect);
      ctx.camera.position.set(
        Math.sin(yaw) * framing * 8.9,
        framing * (6.2 + Math.sin(elapsed * 0.16) * 1.3),
        Math.cos(yaw) * framing * 8.9,
      );
      ctx.camera.lookAt(0, 0, 0);
    },
    dispose() {
      for (const cloud of clouds) {
        cloud.geometry.dispose();
        cloud.material.dispose();
      }
    },
  };
}
