import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as platform from "../lib/platform";
import { backend, resetBackend } from "../test/backendMock";
import type { Track, WaveformPeaks } from "../lib/types";
import { TRACKS } from "../test/fixtures";
import {
  importKeyBpm,
  loadLibrary,
  loadWaveform,
  reloadTracks,
  resetLibrary,
  setReview,
  toggleVibe,
  useLibrary,
} from "./library";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(resetBackend);

afterEach(() => {
  resetLibrary();
  vi.restoreAllMocks();
  vi.clearAllMocks();
});

describe("importKeyBpm", () => {
  it("skips DJ software import on Android", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(true);

    await importKeyBpm();

    expect(backend.importKeyBpm).not.toHaveBeenCalled();
  });

  it("calls the backend on desktop", async () => {
    vi.spyOn(platform, "isAndroid").mockReturnValue(false);

    await importKeyBpm();

    expect(backend.importKeyBpm).toHaveBeenCalledOnce();
  });
});

/** Holds the next track list until released. */
function holdTracks() {
  let release!: (tracks: Track[]) => void;
  backend.listTracks.mockImplementationOnce(
    () =>
      new Promise<Track[]>((resolve) => {
        release = resolve;
      }),
  );
  return (tracks: Track[]) => release(tracks);
}

describe("reloadTracks", () => {
  const track = { ...TRACKS[0], vibes: [] };
  const tagged = { ...track, vibes: [1] };

  it("keeps a vibe added while it was reading", async () => {
    await loadLibrary();
    useLibrary.setState({ tracks: new Map([[track.id, track]]) });
    const release = holdTracks();
    const reload = reloadTracks();
    await toggleVibe([track.id], 1);
    backend.listTracks.mockResolvedValueOnce([tagged]);
    release([track]);
    await reload;
    expect(useLibrary.getState().tracks.get(track.id)?.vibes).toEqual([1]);
  });

  it("keeps a review saved while it was reading", async () => {
    await loadLibrary();
    const reviewed = { ...track, album: "reviewed" } as Track;
    const release = holdTracks();
    const reload = reloadTracks();
    backend.setReview.mockResolvedValueOnce(reviewed);
    await setReview(track.id, "approved" as never);
    backend.listTracks.mockResolvedValueOnce([reviewed]);
    release([track]);
    await reload;
    expect(useLibrary.getState().tracks.get(track.id)).toBe(reviewed);
  });

  it("ignores an older read that finishes last", async () => {
    await loadLibrary();
    const release = holdTracks();
    const older = reloadTracks();
    backend.listTracks.mockResolvedValueOnce([tagged]);
    await reloadTracks();
    release([track]);
    await older;
    expect(useLibrary.getState().tracks.get(track.id)).toBe(tagged);
  });
});

describe("loadWaveform", () => {
  const peaks = { buckets: [] } as unknown as WaveformPeaks;

  it("asks again after a failure", async () => {
    backend.trackWaveform.mockRejectedValueOnce(new Error("offline"));
    expect(await loadWaveform(1)).toBeNull();
    backend.trackWaveform.mockResolvedValueOnce(peaks);
    expect(await loadWaveform(1)).toBe(peaks);
  });

  it("asks again after a reload when there was no waveform yet", async () => {
    backend.trackWaveform.mockResolvedValueOnce(null);
    await loadWaveform(1);
    await loadWaveform(1);
    expect(backend.trackWaveform).toHaveBeenCalledOnce();
    await reloadTracks();
    backend.trackWaveform.mockResolvedValueOnce(peaks);
    expect(await loadWaveform(1)).toBe(peaks);
  });
});
