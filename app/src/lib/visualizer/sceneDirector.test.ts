import { describe, expect, it } from "vitest";
import type { VisualizerScene } from "../../store/visualizer";
import { SceneDirector } from "./sceneDirector";

const SCENES: VisualizerScene[] = ["particles", "pulsar", "ink"];

/** Plays bars `from` to `to`, and returns the bars on which a look was due. */
function play(director: SceneDirector, from: number, to: number): number[] {
  const due: number[] = [];
  for (let bar = from; bar <= to; bar += 1) {
    if (director.advance({ bar, playbackRevision: 1 })) due.push(bar);
  }
  return due;
}

describe("SceneDirector", () => {
  it("keeps the chosen visualizer and changes its look each phrase", () => {
    const director = new SceneDirector(SCENES);
    director.setScene("ink");
    expect(play(director, 1, 17)).toEqual([9, 17]);
    expect(director.currentScene).toBe("ink");
  });

  it("changes visualizer each phrase in Shuffle", () => {
    const director = new SceneDirector(SCENES);
    director.setScene("shuffle");
    const first = director.currentScene;
    expect(play(director, 1, 8)).toEqual([]);
    expect(director.currentScene).toBe(first);
    expect(play(director, 9, 9)).toEqual([9]);
    expect(director.currentScene).not.toBe(first);
  });

  it("stays on the shuffled visualizer when it is then chosen", () => {
    const director = new SceneDirector(SCENES);
    director.setScene("shuffle");
    const shown = director.currentScene;
    director.setScene(shown);
    play(director, 1, 17);
    expect(director.currentScene).toBe(shown);
  });

  it("says when Shuffle, rather than a click, chose the visualizer", () => {
    const director = new SceneDirector(SCENES);
    director.setScene("shuffle");
    expect(director.shuffled).toBe(false);
    play(director, 1, 9);
    expect(director.shuffled).toBe(true);
    // A look changing within the same visualizer does not clear it, but
    // choosing a visualizer does.
    director.setScene("ink");
    expect(director.shuffled).toBe(false);
    play(director, 1, 9);
    expect(director.shuffled).toBe(false);
    director.setScene("shuffle");
    play(director, 1, 9);
    expect(director.shuffled).toBe(true);
    director.setScene("particles");
    expect(director.shuffled).toBe(false);
  });

  it("skips visualizers that can't be shown in Shuffle", () => {
    const director = new SceneDirector(SCENES, (scene) => scene !== "ink");
    director.setScene("shuffle");
    for (let phrase = 0; phrase < 12; phrase += 1) {
      expect(director.currentScene).not.toBe("ink");
      play(director, phrase * 8 + 1, phrase * 8 + 8);
    }
  });

  it("counts phrases afresh when the interval changes", () => {
    const director = new SceneDirector(SCENES);
    director.setScene("ink");
    play(director, 1, 8);
    director.setSceneBars(16);
    expect(play(director, 9, 33)).toEqual([17, 33]);
  });
});
