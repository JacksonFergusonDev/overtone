import { describe, expect, it } from "vitest";
import {
  CRITICAL_B,
  IMAGE_ANGLES,
  IMAGE_DEPTHS,
  MAX_B,
  RAY_ANGLE,
  RAY_STEPS,
  rowToB,
  solveLightPaths,
  traceRay,
} from "./lightPaths";

describe("light paths around a black hole", () => {
  it("spaces rows from the center to the widest ray, densest at the edge", () => {
    expect(rowToB(0)).toBeCloseTo(0);
    expect(rowToB(0.35)).toBeCloseTo(CRITICAL_B);
    expect(rowToB(1)).toBeCloseTo(MAX_B);
  });

  it("captures rays inside the critical one and lets wider rays go", () => {
    expect(traceRay(CRITICAL_B * 0.995).at(-1)).toBe(1);
    expect(traceRay(CRITICAL_B * 1.005).at(-1)).toBeLessThan(0);
  });

  it("turns each ray around at the exact closest approach", () => {
    for (const b of [5.3, 8, 15, 30]) {
      const nearest = 1 / Math.max(...traceRay(b, 4096));
      // Schwarzschild: b^2 = r^3 / (r - 2) at the turning point.
      expect(Math.sqrt(nearest ** 3 / (nearest - 2))).toBeCloseTo(b, 3);
    }
  });

  it("finds the ray that reaches a point, in front and around the back", () => {
    const { rays, images } = solveLightPaths();
    expect(rays.every(Number.isFinite)).toBe(true);
    expect(images.every(Number.isFinite)).toBe(true);
    for (const [a, d] of [
      [90, 140],
      [120, 100],
      [160, 120],
      [200, 90],
    ]) {
      const u = (d / (IMAGE_DEPTHS - 1)) ** 2 / 2;
      const b = images[d * IMAGE_ANGLES + a] / u;
      const path = traceRay(b);
      const at = ((a / (IMAGE_ANGLES - 1)) * 2 * Math.PI) / RAY_ANGLE;
      const step = at * (RAY_STEPS - 1);
      const low = Math.floor(step);
      const found = path[low] + (path[low + 1] - path[low]) * (step - low);
      expect(found).toBeCloseTo(u, 2);
    }
  });
});
