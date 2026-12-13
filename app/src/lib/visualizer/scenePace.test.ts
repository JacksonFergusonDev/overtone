import { describe, expect, it, vi } from "vitest";
import { ScenePaces, type AskPace } from "./scenePace";

function paces() {
  const ask = vi.fn<AskPace>(async (scene) =>
    scene === "fractal" ? { pixels: 0.7, every: 2 } : { pixels: 1, every: 1 },
  );
  return { ask, paces: new ScenePaces(ask) };
}

describe("ScenePaces", () => {
  it("draws everything until it hears otherwise", () => {
    const { paces: p } = paces();
    expect(p.current).toEqual({ pixels: 1, every: 1 });
    expect([p.skips(), p.skips()]).toEqual([false, false]);
  });

  it("sends half a second of frames at a time", () => {
    const { ask, paces: p } = paces();
    p.start("nebula");
    expect(ask).toHaveBeenLastCalledWith("nebula", [], true);
    for (let i = 0; i < 4; i += 1) p.observe(0.125);
    expect(ask).toHaveBeenCalledTimes(2);
    expect(ask).toHaveBeenLastCalledWith(
      "nebula",
      [0.125, 0.125, 0.125, 0.125],
      false,
    );
  });

  it("keeps each scene's own pace, and skips frames evenly", async () => {
    const { paces: p } = paces();
    p.start("fractal");
    await vi.waitFor(() => expect(p.current.pixels).toBe(0.7));
    expect([1, 2, 3, 4].map(() => p.skips())).toEqual([
      true,
      false,
      true,
      false,
    ]);
    p.start("nebula");
    expect(p.current.pixels).toBe(1);
    p.start("fractal");
    expect(p.current.pixels).toBe(0.7);
  });
});
