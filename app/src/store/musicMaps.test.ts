import { afterEach, describe, expect, it, vi } from "vitest";
import type { MusicMap } from "../lib/types";
import { backend } from "../test/backendMock";
import { useApple } from "./apple";
import {
  ensureMusicMap,
  refreshChangedMusicMaps,
  resetMusicMaps,
  useMusicMaps,
} from "./musicMaps";

vi.mock("../lib/backend", () => import("../test/backendMock"));

function map(bpm: number): MusicMap {
  return {
    duration_sec: 180,
    bpm,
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
}

afterEach(() => {
  resetMusicMaps();
  useApple.setState({ features: null });
  vi.clearAllMocks();
});

describe("refreshChangedMusicMaps", () => {
  it("replaces a shown map once a paired desktop's map replaced it", async () => {
    useApple.setState({
      features: {
        music_understanding: { state: "unsupported", message: null },
        foundation_models: { state: "unsupported", message: null },
      },
    });
    backend.trackMusicMap.mockResolvedValueOnce({
      source: "overtone",
      map: map(87),
    });
    await ensureMusicMap(1);
    await ensureMusicMap(2);
    expect(useMusicMaps.getState().maps.get(1)?.bpm).toBe(87);

    backend.companionChangedMusicMaps.mockResolvedValueOnce([1, 9]);
    backend.trackMusicMap.mockResolvedValueOnce({
      source: "music_understanding",
      map: map(174),
    });
    await refreshChangedMusicMaps();

    expect(backend.companionChangedMusicMaps).toHaveBeenCalledWith([1, 2]);
    // Only the loaded track that changed is asked for again.
    expect(backend.trackMusicMap).toHaveBeenCalledTimes(3);
    expect(backend.trackMusicMap).toHaveBeenLastCalledWith(1);
    expect(useMusicMaps.getState().maps.get(1)?.bpm).toBe(174);
    // Its label follows: the Mac's map isn't reduced analysis.
    expect(useMusicMaps.getState().sources.get(1)).toBe("music_understanding");
    expect(useMusicMaps.getState().maps.has(9)).toBe(false);
  });
});
