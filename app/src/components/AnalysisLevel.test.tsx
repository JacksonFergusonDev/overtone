import { render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MusicMap } from "../lib/types";
import { useApple } from "../store/apple";
import {
  ensureMusicMap,
  musicMapOf,
  resetMusicMaps,
  useMusicMaps,
} from "../store/musicMaps";
import { backend, resetBackend } from "../test/backendMock";
import { AnalysisLevel, deckAnalysisLevel } from "./AnalysisLevel";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const MAP: MusicMap = {
  duration_sec: 180,
  bpm: 174,
  beats: [],
  bars: [],
  sections: [],
  segment_starts: [],
  phrase_starts: [],
  curve_start_sec: 0,
  curve_interval_sec: 0.05,
  instruments: [],
  loudness: [],
  integrated_lufs: null,
};

describe("analysis levels", () => {
  beforeEach(() => {
    resetBackend();
    resetMusicMaps();
    useApple.setState({
      features: {
        music_understanding: { state: "unsupported", message: null },
        foundation_models: { state: "unsupported", message: null },
      },
    });
  });

  it("ranks a Quick Double deck by what found its drops", () => {
    const deck = (has_music_map: boolean, beats_estimated: boolean) =>
      deckAnalysisLevel({ has_music_map, beats_estimated });
    expect(deck(true, false)).toBeNull();
    expect(deck(false, false)).toBe("basic");
    expect(deck(true, true)).toBe("minimal");
    expect(deck(false, true)).toBe("minimal");
  });

  it("names the level and explains it", () => {
    render(<AnalysisLevel level="reduced" />);
    expect(screen.getByText("Reduced analysis")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: "What reduced analysis misses" }),
    ).toBeInTheDocument();
  });

  it("remembers what made each track's map", async () => {
    backend.trackMusicMap.mockResolvedValueOnce({
      source: "overtone",
      map: MAP,
    });
    await ensureMusicMap(1);
    expect(musicMapOf(1)).toEqual(MAP);
    expect(useMusicMaps.getState().sources.get(1)).toBe("overtone");

    backend.trackMusicMap.mockResolvedValueOnce(null);
    await ensureMusicMap(2);
    expect(useMusicMaps.getState().maps.get(2)).toBeNull();
    expect(useMusicMaps.getState().sources.has(2)).toBe(false);
  });
});
