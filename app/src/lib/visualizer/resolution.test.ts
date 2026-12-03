import { describe, expect, it } from "vitest";
import { RESOLUTION_STEPS, ResolutionGovernor } from "./resolution";

/** Feeds frames for `seconds`, or until the first change when `untilChange`. */
function run(
  governor: ResolutionGovernor,
  frameSec: number,
  seconds: number,
  untilChange = false,
) {
  for (let t = 0; t < seconds; t += frameSec) {
    if (governor.observe(frameSec) && untilChange) return;
  }
}

describe("resolution governor", () => {
  it("keeps full resolution while frames keep up at 60 or 120 fps", () => {
    const governor = new ResolutionGovernor();
    run(governor, 1 / 120, 30);
    run(governor, 1 / 60, 30);
    expect(governor.level).toBe(0);
  });

  it("steps down one level per slow second, to the lowest step", () => {
    const governor = new ResolutionGovernor();
    run(governor, 1 / 30, 1.05);
    expect(governor.level).toBe(1);
    run(governor, 1 / 30, 10);
    expect(governor.level).toBe(RESOLUTION_STEPS.length - 1);
  });

  it("ignores stalls such as a hidden window or a shader build", () => {
    const governor = new ResolutionGovernor();
    for (let i = 0; i < 10; i += 1) {
      governor.observe(1 / 120);
      governor.observe(0.5);
    }
    expect(governor.level).toBe(0);
  });

  it("tries a sharper step after a steady stretch and backs off if it fails", () => {
    const governor = new ResolutionGovernor();
    run(governor, 1 / 30, 1.05);
    expect(governor.level).toBe(1);
    run(governor, 1 / 60, 10.5);
    expect(governor.level).toBe(0);
    // Too slow at full resolution again: return to the step that held.
    run(governor, 1 / 30, 2, true);
    expect(governor.level).toBe(1);
    // The next try waits twice as long.
    run(governor, 1 / 60, 12);
    expect(governor.level).toBe(1);
    run(governor, 1 / 60, 10);
    expect(governor.level).toBe(0);
  });
});
