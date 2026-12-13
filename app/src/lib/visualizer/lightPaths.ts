/**
 * Light around a black hole, solved once. A ray near a non-spinning hole stays
 * in a plane and follows u'' = 3u^2 - u, where u is 1 / distance and the
 * derivative is by angle around the hole (distances in units where the horizon
 * is at 2). The camera's distance is fixed, so its closest-approach parameter
 * `b` alone picks the ray, and two small tables answer both questions a
 * renderer has: where does this pixel's ray go, and which pixel shows this
 * particle?
 */

/** Camera distance from the hole. */
export const CAMERA_DISTANCE = 34;
/** Rays with a smaller `b` than this fall in. */
export const CRITICAL_B = Math.sqrt(27);
/** Largest `b`: a ray leaving the camera at right angles. */
export const MAX_B = CAMERA_DISTANCE / Math.sqrt(1 - 2 / CAMERA_DISTANCE);
/** Angle around the hole covered by the tables: one and a half turns. */
export const RAY_ANGLE = Math.PI * 3;
export const RAY_ROWS = 512;
export const RAY_STEPS = 512;
export const IMAGE_ANGLES = 256;
export const IMAGE_DEPTHS = 256;
/** Share of the ray rows spent on rays that fall in. */
export const CAPTURED_SHARE = 0.35;

/** `b` for a row position from 0 to 1, densest around the critical ray. */
export function rowToB(row: number): number {
  if (row < CAPTURED_SHARE) {
    return CRITICAL_B * (1 - (1 - row / CAPTURED_SHARE) ** 3);
  }
  const t = (row - CAPTURED_SHARE) / (1 - CAPTURED_SHARE);
  return CRITICAL_B + (MAX_B - CRITICAL_B) * t ** 3;
}

/**
 * u along one ray at `steps` even angles from the camera. Below 0 the ray has
 * escaped; from 0.5 up it is inside the hole.
 */
export function traceRay(b: number, steps = RAY_STEPS): Float32Array {
  const path = new Float32Array(steps);
  const start = 1 / CAMERA_DISTANCE;
  const bend = (u: number) => 3 * u * u - u;
  let u = start;
  let du = Math.sqrt(
    Math.max(0, 1 / Math.max(b, 1e-4) ** 2 - u * u * (1 - 2 * u)),
  );
  const substeps = 4;
  const h = RAY_ANGLE / (steps - 1) / substeps;
  for (let i = 0; i < steps; i += 1) {
    path[i] = Math.max(-1, Math.min(1, u));
    for (let k = 0; k < substeps; k += 1) {
      if (u >= 1) {
        u = 1;
      } else if (u <= 0) {
        // Straight on to infinity, so the table blends across the edge.
        u += h * Math.min(du, 0);
      } else {
        const k1 = du;
        const l1 = bend(u);
        const k2 = du + (h / 2) * l1;
        const l2 = bend(u + (h / 2) * k1);
        const k3 = du + (h / 2) * l2;
        const l3 = bend(u + (h / 2) * k2);
        const k4 = du + h * l3;
        const l4 = bend(u + h * k3);
        u += (h / 6) * (k1 + 2 * k2 + 2 * k3 + k4);
        du += (h / 6) * (l1 + 2 * l2 + 2 * l3 + l4);
      }
    }
  }
  return path;
}

/** The `b` at which a straight ray would pass a point. */
function straightB(r: number, angle: number): number {
  const d = CAMERA_DISTANCE;
  return (
    (d * r * Math.sin(angle)) /
    Math.sqrt(d * d + r * r - 2 * d * r * Math.cos(angle))
  );
}

export interface LightPaths {
  /** u by angle (columns) and `b` (rows, spaced by `rowToB`). */
  rays: Float32Array;
  /**
   * b / r of the ray from the camera to a point, by its angle from the
   * camera's direction, 0 to a full turn (columns), and sqrt(2 / r) (rows).
   * Past half a turn this is the second image, seen around the far side.
   */
  images: Float32Array;
}

export function solveLightPaths(): LightPaths {
  const rays = new Float32Array(RAY_ROWS * RAY_STEPS);
  const rowB = new Float32Array(RAY_ROWS);
  for (let row = 0; row < RAY_ROWS; row += 1) {
    rowB[row] = rowToB(row / (RAY_ROWS - 1));
    rays.set(traceRay(rowB[row]), row * RAY_STEPS);
  }
  const images = new Float32Array(IMAGE_ANGLES * IMAGE_DEPTHS);
  for (let a = 0; a < IMAGE_ANGLES; a += 1) {
    const angle = (a / (IMAGE_ANGLES - 1)) * Math.PI * 2;
    const at = (angle / RAY_ANGLE) * (RAY_STEPS - 1);
    const column = Math.min(RAY_STEPS - 2, Math.floor(at));
    const blend = at - column;
    const u = (row: number) => {
      const i = row * RAY_STEPS + column;
      return rays[i] * (1 - blend) + rays[i + 1] * blend;
    };
    for (let d = 0; d < IMAGE_DEPTHS; d += 1) {
      const root = Math.max(d, 0.5) / (IMAGE_DEPTHS - 1);
      const target = (root * root) / 2;
      // At a given angle, wider rays are always farther out.
      let low = 0;
      let high = RAY_ROWS - 1;
      while (high - low > 1) {
        const middle = (low + high) >> 1;
        if (u(middle) > target) low = middle;
        else high = middle;
      }
      const uLow = u(low);
      const uHigh = u(high);
      const t =
        uLow === uHigh
          ? 0
          : Math.max(0, Math.min(1, (uLow - target) / (uLow - uHigh)));
      let b = rowB[low] + (rowB[high] - rowB[low]) * t;
      if (a === 0) b = straightB(1 / target, 1e-4);
      images[d * IMAGE_ANGLES + a] = b * target;
    }
  }
  return { rays, images };
}
