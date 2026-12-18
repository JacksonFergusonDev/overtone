import { describe, expect, it } from "vitest";
import { BarCadence, SceneShuffle } from "./sceneMotion";

describe("bar-based scene changes", () => {
  it.each([8, 16] as const)(
    "changes at the start of each %i-bar phrase",
    (bars) => {
      const cadence = new BarCadence();
      for (let bar = 1; bar <= bars * 2 + 1; bar += 1) {
        const clock = { bar, playbackRevision: 1 };
        expect(cadence.advance(clock, bars)).toBe(
          bar > 1 && (bar - 1) % bars === 0,
        );
        expect(cadence.advance(clock, bars)).toBe(false);
      }
    },
  );

  it("waits for a grid and skips past boundaries on a seek", () => {
    const cadence = new BarCadence();
    expect(cadence.advance(null, 8)).toBe(false);
    expect(cadence.advance({ bar: 8, playbackRevision: 1 }, 8)).toBe(false);
    expect(cadence.advance({ bar: 9, playbackRevision: 2 }, 8)).toBe(false);
    expect(cadence.advance({ bar: 16, playbackRevision: 2 }, 8)).toBe(false);
    expect(cadence.advance({ bar: 17, playbackRevision: 2 }, 8)).toBe(true);
  });

  it("changes when a new section starts and counts phrases from it", () => {
    const cadence = new BarCadence();
    // Intro from bar 1, drop from bar 13 (not on an 8-bar phrase).
    const clockAt = (bar: number, position: "early" | "late" = "late") => {
      const inDrop = bar > 13 || (bar === 13 && position === "late");
      return {
        bar,
        playbackRevision: 1,
        sectionStartBar: inDrop ? 13 : 1,
        nextSectionStartBar: inDrop ? null : 13,
      };
    };
    const fired: number[] = [];
    for (let bar = 1; bar <= 30; bar += 1) {
      // The section switches a frame after the bar does, as at a real boundary.
      if (cadence.advance(clockAt(bar, "early"), 8)) fired.push(bar);
      if (cadence.advance(clockAt(bar), 8)) fired.push(bar);
    }
    expect(fired).toEqual([9, 13, 21, 29]);
  });

  it("skips a phrase change just before a new section", () => {
    const cadence = new BarCadence();
    const fired: number[] = [];
    for (let bar = 1; bar <= 12; bar += 1) {
      const clock = {
        bar,
        playbackRevision: 1,
        sectionStartBar: bar >= 11 ? 11 : 1,
        nextSectionStartBar: bar >= 11 ? null : 11,
      };
      if (cadence.advance(clock, 8)) fired.push(bar);
    }
    // Bar 9 would be a phrase change two bars before the section at bar 11.
    expect(fired).toEqual([11]);
  });

  it("doesn't treat a seek into another section as a section change", () => {
    const cadence = new BarCadence();
    const clock = (bar: number, sectionStartBar: number, revision = 1) => ({
      bar,
      playbackRevision: revision,
      sectionStartBar,
      nextSectionStartBar: null,
    });
    expect(cadence.advance(clock(5, 1), 8)).toBe(false);
    expect(cadence.advance(clock(40, 33, 2), 8)).toBe(false);
    expect(cadence.advance(clock(40, 33, 2), 8)).toBe(false);
    expect(cadence.advance(clock(41, 33, 2), 8)).toBe(true);
  });

  it("uses each shuffled scene once before repeating", () => {
    const scenes = ["core", "pulsar", "fractal"];
    const shuffle = new SceneShuffle(scenes);
    let current = "core";
    for (let cycle = 0; cycle < 4; cycle += 1) {
      const seen = new Set();
      for (let i = 0; i < scenes.length; i += 1) {
        const next = shuffle.next(current);
        expect(next).not.toBe(current);
        seen.add(next);
        current = next;
      }
      expect(seen).toEqual(new Set(scenes));
    }
  });

  it("skips scenes that can't be shown while others can", () => {
    const scenes = ["particles", "pulsar", "fractal"];
    const shuffle = new SceneShuffle(scenes);
    const usable = (scene: string) => scene !== "particles";
    let current = "pulsar";
    for (let i = 0; i < 12; i += 1) {
      current = shuffle.next(current, usable);
      expect(current).not.toBe("particles");
    }
    // With nothing usable, it still picks something.
    expect(scenes).toContain(shuffle.next("pulsar", () => false));
  });
});
