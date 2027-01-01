import { afterEach, describe, expect, it, vi } from "vitest";
import type { MusicMap } from "../lib/types";
import { backend } from "../test/backendMock";
import { useApple } from "./apple";
import { useLibrary } from "./library";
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
  useLibrary.setState({ music: new Map() });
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
    backend.musicSummaries.mockClear();
    await refreshChangedMusicMaps();

    expect(backend.companionChangedMusicMaps).toHaveBeenCalledWith([1, 2]);
    // Only the loaded track that changed is asked for again.
    expect(backend.trackMusicMap).toHaveBeenCalledTimes(3);
    expect(backend.trackMusicMap).toHaveBeenLastCalledWith(1);
    expect(useMusicMaps.getState().maps.get(1)?.bpm).toBe(174);
    // Its label follows: the Mac's map isn't reduced analysis.
    expect(useMusicMaps.getState().sources.get(1)).toBe("music_understanding");
    expect(useMusicMaps.getState().maps.has(9)).toBe(false);
    expect(backend.musicSummaries).toHaveBeenCalledOnce();
  });
});

describe("Music Understanding reanalysis on play", () => {
  it("upgrades a cached Overtone map when Music Understanding is ready", async () => {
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
    expect(useMusicMaps.getState().sources.get(1)).toBe("overtone");
    expect(useMusicMaps.getState().maps.get(1)?.bpm).toBe(87);

    // Music Understanding becomes ready; next ensureMusicMap reanalyzes and replaces it.
    useApple.setState({
      features: {
        music_understanding: { state: "ready", message: null },
        foundation_models: { state: "unsupported", message: null },
      },
    });
    backend.trackMusicMap.mockResolvedValueOnce({
      source: "music_understanding",
      map: map(174),
    });
    await ensureMusicMap(1);
    expect(useMusicMaps.getState().sources.get(1)).toBe("music_understanding");
    expect(useMusicMaps.getState().maps.get(1)?.bpm).toBe(174);

    // Already upgraded: subsequent calls don't re-fetch.
    await ensureMusicMap(1);
    expect(backend.trackMusicMap).toHaveBeenCalledTimes(2);
  });

  it("retries tracks that had no map once Music Understanding becomes ready", async () => {
    useApple.setState({
      features: {
        music_understanding: { state: "unsupported", message: null },
        foundation_models: { state: "unsupported", message: null },
      },
    });
    backend.trackMusicMap.mockResolvedValueOnce(null);
    await ensureMusicMap(3);
    expect(useMusicMaps.getState().maps.get(3)).toBeNull();

    useApple.setState({
      features: {
        music_understanding: { state: "ready", message: null },
        foundation_models: { state: "unsupported", message: null },
      },
    });
    expect(useMusicMaps.getState().maps.has(3)).toBe(false);

    backend.trackMusicMap.mockResolvedValueOnce({
      source: "music_understanding",
      map: map(128),
    });
    await ensureMusicMap(3);
    expect(useMusicMaps.getState().maps.get(3)?.bpm).toBe(128);
    expect(useMusicMaps.getState().sources.get(3)).toBe("music_understanding");
  });

  it("skips reloading summaries on a normal cache hit and reloads when an Overtone map is cleared", async () => {
    useApple.setState({
      features: {
        music_understanding: { state: "ready", message: null },
        foundation_models: { state: "unsupported", message: null },
      },
    });
    useLibrary.setState({
      music: new Map([
        [
          1,
          {
            bpm: 174,
            sections: 0,
            vocal_free_intro_bars: 0,
            vocal_free_outro_bars: 0,
            drumless_intro_bars: 0,
            drumless_outro_bars: 0,
            instrumental: false,
            variable_tempo: false,
          },
        ],
        [
          2,
          {
            bpm: 87,
            sections: 0,
            vocal_free_intro_bars: 0,
            vocal_free_outro_bars: 0,
            drumless_intro_bars: 0,
            drumless_outro_bars: 0,
            instrumental: false,
            variable_tempo: false,
          },
        ],
      ]),
    });

    // Track 1 already has a matching summary in useLibrary.music: no summary reload.
    backend.trackMusicMap.mockResolvedValueOnce({
      source: "music_understanding",
      map: map(174),
    });
    await ensureMusicMap(1);
    expect(backend.musicSummaries).not.toHaveBeenCalled();

    // Track 2 had a local summary, and Music Understanding replaced it with null: reload summaries.
    backend.trackMusicMap.mockResolvedValueOnce(null);
    await ensureMusicMap(2);
    expect(backend.musicSummaries).toHaveBeenCalledOnce();
  });
});
