import { beforeEach, describe, expect, it, vi } from "vitest";
import type { Track } from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import { quality, TRACKS } from "../test/fixtures";
import { resetStores } from "../test/resetStores";
import { addVibeToTracks, reviewTrack } from "./actions";
import { loadLibrary, reloadTracks, useLibrary } from "./library";
import { undoLatest } from "./toasts";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const base = TRACKS[0];
const stored = () => useLibrary.getState().tracks.get(base.id);

/** Starts a reload whose read is `stale`, and lets the test finish it. */
function startReload(stale: Track) {
  let release!: (tracks: Track[]) => void;
  backend.listTracks.mockImplementationOnce(
    () => new Promise<Track[]>((resolve) => (release = resolve)),
  );
  const reload = reloadTracks();
  return async () => {
    release([stale]);
    await reload;
  };
}

describe("Undo during a reload", () => {
  it("keeps a dropped vibe off", async () => {
    const plain = { ...base, vibes: [] };
    const tagged = { ...base, vibes: [1] };
    backend.listTracks.mockResolvedValueOnce([plain]);
    await loadLibrary();
    await addVibeToTracks([base.id], 1);
    expect(stored()?.vibes).toEqual([1]);

    const finish = startReload(tagged);
    undoLatest();
    await vi.waitFor(() =>
      expect(backend.unassignVibe).toHaveBeenCalledWith([base.id], 1),
    );
    backend.listTracks.mockResolvedValueOnce([plain]);
    await finish();
    expect(stored()?.vibes).toEqual([]);
  });

  it("keeps the earlier review", async () => {
    const before = {
      ...base,
      quality: quality({ verdict: "suspect", review: "unreviewed" }),
    };
    const reviewed = {
      ...base,
      quality: quality({ verdict: "suspect", review: "verified_ok" }),
    };
    backend.listTracks.mockResolvedValueOnce([before]);
    await loadLibrary();
    backend.setReview.mockResolvedValueOnce(reviewed);
    await reviewTrack("review", base.id, "verified_ok");
    expect(stored()?.quality?.review).toBe("verified_ok");

    const finish = startReload(reviewed);
    backend.setReview.mockResolvedValueOnce(before);
    undoLatest();
    await vi.waitFor(() =>
      expect(stored()?.quality?.review).toBe("unreviewed"),
    );
    backend.listTracks.mockResolvedValueOnce([before]);
    await finish();
    expect(stored()?.quality?.review).toBe("unreviewed");
  });
});
