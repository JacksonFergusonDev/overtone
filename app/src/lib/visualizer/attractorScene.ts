import * as THREE from "three";
import type { SceneContext, VisualizerSceneModule } from "./scene";

const POINTS = 52_000;
const STEP = 0.065;
const DAMPING = 0.1998;
type Point = [number, number, number];

function slope([x, y, z]: Point): Point {
  return [
    Math.sin(y) - DAMPING * x,
    Math.sin(z) - DAMPING * y,
    Math.sin(x) - DAMPING * z,
  ];
}

function advance([x, y, z]: Point): Point {
  const [ax, ay, az] = slope([x, y, z]);
  const half = STEP * 0.5;
  const [bx, by, bz] = slope([x + half * ax, y + half * ay, z + half * az]);
  const [cx, cy, cz] = slope([x + half * bx, y + half * by, z + half * bz]);
  const [dx, dy, dz] = slope([x + STEP * cx, y + STEP * cy, z + STEP * cz]);
  const sixth = STEP / 6;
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
    vec3 tint = mix(copper, violet, smoothstep(0.16, 0.90, chroma));
    vLight = mix(tint, gold, crest * 0.72) * (0.13 + 0.20 * depth)
      * (0.65 + crest * (0.64 + 0.42 * uBeat) + band * 0.42);
    gl_PointSize = uPixelRatio * (1.35 + 1.10 * depth + crest * (0.65 + uHighs));
    gl_Position = projectionMatrix * view;
  }
`;

const fragment = /* glsl */ `
  varying vec3 vLight;

  void main() {
    vec2 p = gl_PointCoord * 2.0 - 1.0;
    float r2 = dot(p, p);
    float alpha = exp(-r2 * 3.6) * (1.0 - smoothstep(0.58, 1.0, r2));
    gl_FragColor = vec4(vLight, alpha);
  }
`;

/** Thomas' cyclically symmetric attractor, rendered as a pulsing particle cloud. */
export function createAttractorScene(ctx: SceneContext): VisualizerSceneModule {
  const group = new THREE.Group();
  const geometry = new THREE.BufferGeometry();
  const positions = new Float32Array(POINTS * 3);
  const orbit = new Float32Array(POINTS);
  let point: Point = [1, 0, 1];
  for (let i = 0; i < 3_000; i += 1) point = advance(point);
  for (let i = 0; i < POINTS; i += 1) {
    point = advance(point);
    positions.set(point, i * 3);
    orbit[i] = i / POINTS;
  }
  geometry.setAttribute("position", new THREE.BufferAttribute(positions, 3));
  geometry.setAttribute("aOrbit", new THREE.BufferAttribute(orbit, 1));
  const uniforms = {
    uPhase: { value: 0 },
    uTime: { value: 0 },
    uBeat: { value: 0 },
    uHighs: { value: 0 },
    uPixelRatio: { value: Math.min(window.devicePixelRatio || 1, 2) },
    uSpectrum: { value: ctx.spectrumTexture },
  };
  const material = new THREE.ShaderMaterial({
    vertexShader: vertex,
    fragmentShader: fragment,
    uniforms,
    blending: THREE.AdditiveBlending,
    transparent: true,
    depthWrite: false,
    toneMapped: false,
  });
  group.add(new THREE.Points(geometry, material));

  return {
    group,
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
      geometry.dispose();
      material.dispose();
    },
  };
}
