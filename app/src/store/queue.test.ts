import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PlaybackState, TrackId } from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import { quality, track, VIBES } from "../test/fixtures";
import { resetStores } from "../test/resetStores";
import { queueSelection, queueTracks, reviewTrack } from "./actions";
import { useLibrary } from "./library";
import {
  playCheckedItem,
  playFromSource,
  playingTrackId,
  playQueued,
  playTrack,
  seek,
  skip,
  togglePlay,
  usePlayer,
} from "./player";
import {
  clearQueue,
  enqueue,
  moveUpcoming,
  removeQueued,
  removeUpcoming,
  restoreQueue,
  useQueue,
} from "./queue";
import { useToasts } from "./toasts";
import {
  dispatchSelection,
  setInspectorOpen,
  setQueueOpen,
  setView,
  showVibe,
  updateTable,
  useUi,
} from "./ui";

vi.mock("../lib/backend", () => import("../test/backendMock"));

/** Six tracks in artist order. 1 to 3 are in Dubs, 4 to 6 in Warmup; 5 is missing. */
const LIST = [1, 2, 3, 4, 5, 6].map((id) =>
  track(id, { vibes: [id <= 3 ? 1 : 3], missing: id === 5 }),
);
const DUBS = 1;
const WARMUP = 3;

function setTracks(list = LIST): void {
  useLibrary.setState({
    load: "ready",
    tracks: new Map(list.map((t) => [t.id, t])),
    order: list.map((t) => t.id),
    vibes: VIBES,
  });
}

const current = () => playingTrackId(usePlayer.getState());
const queued = (): TrackId[] =>
  useQueue.getState().entries.map((entry) => entry.trackId);
const keyOf = (id: TrackId): number =>
  useQueue.getState().entries.find((entry) => entry.trackId === id)!.key;
const lastToast = () => useToasts.getState().toasts.at(-1);

beforeEach(() => {
  vi.useFakeTimers();
  resetBackend();
  resetStores();
  setTracks();
  setView("library");
});

afterEach(() => {
  resetStores();
  vi.useRealTimers();
});

/** Plays to the end of the current track, as the engine reports it. */
async function finishTrack(): Promise<void> {
  const ended: PlaybackState = {
    playing: false,
    position_sec: 300,
    duration_sec: 300,
    volume: 0.8,
    ended: true,
    error: null,
  };
  await vi.advanceTimersByTimeAsync(0);
  usePlayer.setState({ playing: true });
  backend.playerSeek.mockResolvedValueOnce(ended);
  seek(300);
  await vi.advanceTimersByTimeAsync(0);
}

describe("the list playback goes on with", () => {
  it("stays the one you started from while you browse, search, and sort", () => {
    showVibe(DUBS);
    playTrack(1);
    showVibe(WARMUP);
    updateTable("library", {
      query: "nothing",
      sort: { key: "title", dir: "desc" },
    });
    skip(1);
    expect(current()).toBe(2);
    setView("settings");
    skip(1);
    expect(current()).toBe(3);
    // The end of Dubs, not the start of another list.
    skip(1);
    expect(current()).toBe(3);
    skip(-1);
    expect(current()).toBe(2);
    expect(useQueue.getState().source?.label).toBe("Dubs");
  });

  it("changes when you play from another one", () => {
    showVibe(DUBS);
    playTrack(1);
    showVibe(WARMUP);
    updateTable("library", { query: "track" });
    playTrack(4);
    expect(useQueue.getState().source?.label).toBe("Warmup (filtered)");
    // 5 is missing.
    skip(1);
    expect(current()).toBe(6);
  });

  it("is All Tracks for a track that isn't in the table", () => {
    showVibe(DUBS);
    playTrack(4);
    expect(useQueue.getState().source).toMatchObject({
      label: "All Tracks",
      ids: [1, 2, 3, 4, 5, 6],
      index: 3,
    });
  });

  it("starts from the focused row when nothing has played", () => {
    dispatchSelection("library", { type: "select", id: 2 });
    skip(1);
    expect(current()).toBe(3);
  });
});

describe("the queue", () => {
  it("plays before the list, which then goes on where it left off", async () => {
    showVibe(DUBS);
    playTrack(1);
    queueTracks([4, 6], "last");
    await finishTrack();
    expect(current()).toBe(4);
    await finishTrack();
    expect(current()).toBe(6);
    expect(queued()).toEqual([]);
    await finishTrack();
    expect(current()).toBe(2);
  });

  it("puts Play Next ahead of what is queued, in table order", () => {
    queueTracks([1], "last");
    queueTracks([2, 3], "next");
    queueTracks([4], "last");
    expect(queued()).toEqual([2, 3, 1, 4]);
  });

  it("goes back to the list's track from a queued one", () => {
    playTrack(2);
    queueTracks([6], "last");
    skip(1);
    expect(current()).toBe(6);
    skip(-1);
    expect(current()).toBe(2);
    skip(-1);
    expect(current()).toBe(1);
  });

  it("goes back to the list's track from a checked file", () => {
    playTrack(2);
    playCheckedItem({
      id: 9,
      display_path: "/a.flac",
      archive_entry: null,
      duration_ms: 1000,
    } as Parameters<typeof playCheckedItem>[0]);
    expect(current()).toBeNull();
    skip(-1);
    expect(current()).toBe(2);
  });

  it("survives playing something else", () => {
    playTrack(1);
    queueTracks([6], "last");
    playTrack(3);
    expect(queued()).toEqual([6]);
    skip(1);
    expect(current()).toBe(6);
    skip(1);
    expect(current()).toBe(4);
  });

  it("stops at its end if no list was playing", async () => {
    queueTracks([4], "last");
    togglePlay();
    expect(current()).toBe(4);
    await finishTrack();
    expect(current()).toBe(4);
    expect(usePlayer.getState().playing).toBe(false);
  });

  it("plays an entry out of turn and keeps the rest", () => {
    playTrack(1);
    queueTracks([2, 3, 4], "last");
    playQueued(keyOf(3));
    expect(current()).toBe(3);
    expect(queued()).toEqual([2, 4]);
  });

  it("stays when you jump ahead in the list", () => {
    playTrack(1);
    queueTracks([2], "last");
    playFromSource(3);
    expect(current()).toBe(4);
    expect(queued()).toEqual([2]);
    expect(useQueue.getState().source?.index).toBe(3);
  });

  it("keeps an entry whose file went missing, and plays the one after", () => {
    playTrack(1);
    queueTracks([2, 3], "last");
    setTracks(LIST.map((t) => (t.id === 2 ? track(2, { missing: true }) : t)));
    skip(1);
    expect(current()).toBe(3);
    expect(queued()).toEqual([2]);
    setTracks();
    skip(1);
    expect(current()).toBe(2);
  });

  it("drops tracks that leave the library", () => {
    queueTracks([1, 2, 3], "last");
    setTracks(LIST.filter((t) => t.id !== 2));
    expect(queued()).toEqual([1, 3]);
  });

  it("takes the same track twice, and removes one at a time", () => {
    enqueue([1, 1, 2], "last");
    removeQueued(keyOf(1));
    expect(queued()).toEqual([1, 2]);
  });

  it("is there after a restart, without playing", () => {
    enqueue([3, 1], "last");
    useQueue.setState({ entries: [] });
    restoreQueue();
    expect(queued()).toEqual([3, 1]);
    expect(current()).toBeNull();
    clearQueue();
    restoreQueue();
    expect(queued()).toEqual([]);
  });

  it("starts empty if what was saved is unreadable", () => {
    for (const saved of ["{", '{"a":1}', '["x",null,1.5]']) {
      localStorage.setItem("overtone.queue", saved);
      restoreQueue();
      expect(queued()).toEqual([]);
    }
  });
});

describe("rearranging what plays next", () => {
  const inQueue = (index: number) => ({ list: "queue", index }) as const;
  const inSource = (index: number) => ({ list: "source", index }) as const;
  const sourceIds = () => useQueue.getState().source?.ids;

  it("moves queued tracks, stopping at the ends", () => {
    enqueue([1, 2, 3], "last");
    moveUpcoming(inQueue(2), inQueue(0));
    expect(queued()).toEqual([3, 1, 2]);
    moveUpcoming(inQueue(0), inQueue(9));
    expect(queued()).toEqual([1, 2, 3]);
    moveUpcoming(inQueue(9), inQueue(0));
    expect(queued()).toEqual([1, 2, 3]);
  });

  it("moves tracks of the list for this playback, not in the table", () => {
    playTrack(1);
    moveUpcoming(inSource(5), inSource(1));
    expect(sourceIds()).toEqual([1, 6, 2, 3, 4, 5]);
    skip(1);
    expect(current()).toBe(6);
    skip(1);
    expect(current()).toBe(2);
    skip(-1);
    expect(current()).toBe(6);
    playTrack(1);
    expect(sourceIds()).toEqual([1, 2, 3, 4, 5, 6]);
  });

  it("moves tracks between the queue and the list", () => {
    playTrack(1);
    enqueue([6, 6], "last");
    moveUpcoming(inSource(2), inQueue(1));
    expect(queued()).toEqual([6, 3, 6]);
    expect(sourceIds()).toEqual([1, 2, 4, 5, 6]);
    // The list can then hold a track twice, and still goes through in order.
    moveUpcoming(inQueue(0), inSource(1));
    clearQueue();
    expect(sourceIds()).toEqual([1, 6, 2, 4, 5, 6]);
    const played = [6, 2, 4, 6].map(() => {
      skip(1);
      return current();
    });
    expect(played).toEqual([6, 2, 4, 6]);
  });

  it("removes a track from either", () => {
    playTrack(1);
    enqueue([4, 6], "last");
    removeUpcoming(inQueue(0));
    removeUpcoming(inSource(1));
    expect(queued()).toEqual([6]);
    skip(1);
    skip(1);
    expect(current()).toBe(3);
    expect(useLibrary.getState().order).toEqual([1, 2, 3, 4, 5, 6]);
  });

  it("leaves what already played alone", () => {
    playTrack(3);
    removeUpcoming(inSource(2));
    moveUpcoming(inSource(0), inSource(4));
    expect(sourceIds()).toEqual([1, 2, 3, 4, 5, 6]);
    moveUpcoming(inSource(5), inSource(0));
    expect(sourceIds()).toEqual([1, 2, 3, 6, 4, 5]);
  });
});

describe("adding to the queue", () => {
  it("queues the selection and says so", () => {
    dispatchSelection("library", { type: "select", id: 2 });
    queueSelection("last");
    expect(lastToast()?.message).toBe("Added “Track 2” to the queue");
    dispatchSelection("library", {
      type: "all",
      order: [1, 2, 3, 4, 5, 6],
    });
    queueSelection("next");
    expect(queued()).toEqual([1, 2, 3, 4, 6, 2]);
    expect(lastToast()?.message).toBe(
      "Playing 5 tracks next. Left out 1 with a missing file.",
    );
  });

  it("explains why nothing was queued", () => {
    queueSelection("last");
    expect(lastToast()?.message).toBe(
      "Select one or more tracks to queue them.",
    );
    queueTracks([5], "last");
    expect(lastToast()).toMatchObject({
      kind: "error",
      message: expect.stringContaining("“Track 5” is missing"),
    });
    expect(queued()).toEqual([]);
  });
});

describe("reviewing while you listen", () => {
  it("goes on with what is left to review", async () => {
    const suspect = (id: TrackId) =>
      track(id, { quality: quality({ verdict: "suspect" }) });
    setTracks([suspect(1), suspect(2), track(3), suspect(4)]);
    setView("review");
    playTrack(1);
    backend.setReview.mockResolvedValueOnce(
      track(1, {
        quality: quality({ verdict: "suspect", review: "verified_ok" }),
      }),
    );
    await reviewTrack("review", 1, "verified_ok");
    expect(current()).toBe(2);
    expect(useQueue.getState().source).toEqual({
      label: "Needs review",
      ids: [2, 4],
      index: 0,
    });
    setView("library");
    skip(1);
    expect(current()).toBe(4);
  });
});

describe("the queue panel's place", () => {
  it("is shared with the inspector", () => {
    setQueueOpen(true);
    setInspectorOpen(true);
    expect(useUi.getState()).toMatchObject({
      queueOpen: false,
      inspectorOpen: true,
    });
    setQueueOpen(true);
    // Needs review is worked from the inspector.
    setView("review");
    expect(useUi.getState()).toMatchObject({
      queueOpen: false,
      inspectorOpen: true,
    });
  });
});
