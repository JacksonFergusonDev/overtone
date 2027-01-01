import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS } from "../test/fixtures";
import { openTracksInQuickDouble } from "./actions";
import { useLibrary } from "./library";
import { playTrack, resetPlayer, seek, togglePlay, usePlayer } from "./player";
import {
  loadDoublePair,
  replaceQuickDoubleDeck,
  resetQuickDouble,
  setCandidateFilters,
  stepCandidateB,
  toggleDoublePlay,
  useQuickDouble,
} from "./quickDouble";
import { useToasts } from "./toasts";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const [a, b, c, d] = TRACKS.map((track, index) => ({
  ...track,
  id: index + 1,
  missing_since: null,
  path: `/music/${index}.flac`,
}));
const settle = () => vi.advanceTimersByTimeAsync(0);

/** Holds the next prepare until released. */
function holdPrepare() {
  const real = backend.doublePrepare.getMockImplementation() as (
    request: unknown,
  ) => Promise<unknown>;
  let release!: () => void;
  let fail!: (error: unknown) => void;
  backend.doublePrepare.mockImplementationOnce(
    (request: unknown) =>
      new Promise((resolve, reject) => {
        release = () => resolve(real(request));
        fail = reject;
      }),
  );
  return { release: () => release(), fail: (error: unknown) => fail(error) };
}

beforeEach(() => {
  vi.useFakeTimers();
  resetBackend();
  resetPlayer();
  resetQuickDouble();
  useToasts.setState({ toasts: [] });
  useLibrary.setState({
    tracks: new Map([a, b, c, d].map((track) => [track.id, track])),
    order: [a.id, b.id, c.id, d.id],
  });
});

afterEach(() => {
  resetPlayer();
  resetQuickDouble();
  vi.useRealTimers();
});

describe("a pair that fails to load", () => {
  it("goes back to the pair that is still playing", async () => {
    await loadDoublePair(a.id, b.id);
    expect(useQuickDouble.getState().playing).toBe(true);
    backend.doublePrepare.mockRejectedValueOnce(new Error("can't decode"));
    await loadDoublePair(a.id, c.id, { stretchMode: "repitch" });

    expect(useQuickDouble.getState()).toMatchObject({
      trackAId: a.id,
      trackBId: b.id,
      stretchMode: "master_tempo",
      loading: false,
      playing: true,
    });
    expect(useToasts.getState().toasts).toHaveLength(1);
    toggleDoublePlay();
    await settle();
    expect(backend.doublePause).toHaveBeenCalledOnce();
  });

  it("keeps the requested pair when nothing was loaded before", async () => {
    backend.doublePrepare.mockRejectedValueOnce(new Error("can't decode"));
    await loadDoublePair(a.id, b.id);
    expect(useQuickDouble.getState()).toMatchObject({
      trackAId: a.id,
      trackBId: b.id,
      playing: false,
      error: "can't decode",
    });
  });
});

describe("pairing one track", () => {
  const messages = () => useToasts.getState().toasts.map((t) => t.message);

  it("pairs it whatever the candidate list is filtered to", async () => {
    setCandidateFilters({ query: "matches nothing" });
    openTracksInQuickDouble([a.id]);
    await settle();
    const { trackAId, trackBId } = useQuickDouble.getState();
    expect(trackAId).toBe(a.id);
    expect(trackBId).not.toBeNull();

    // Stepping follows the filters, so there is nothing to step to.
    stepCandidateB(1);
    expect(useQuickDouble.getState().trackBId).toBe(trackBId);
    expect(backend.doublePrepare).toHaveBeenCalledOnce();
  });

  it("asks for a second track only when there is none to pair with", () => {
    useLibrary.setState({
      tracks: new Map(
        [a, { ...b, missing_since: 1 }].map((track) => [track.id, track]),
      ),
      order: [a.id, b.id],
    });
    const needsTwo =
      "Quick Double needs at least two playable tracks in your library.";
    openTracksInQuickDouble([a.id]);
    replaceQuickDoubleDeck("a", a.id);
    replaceQuickDoubleDeck("b", a.id);
    expect(messages()).toEqual([needsTwo, needsTwo, needsTwo]);
    expect(backend.doublePrepare).not.toHaveBeenCalled();
  });

  it.each(["a", "b"] as const)(
    "says a track dropped on Deck %s has left the library, not that there are too few",
    (side) => {
      replaceQuickDoubleDeck(side, 99);
      expect(messages()).toEqual(["This track is no longer in the library."]);
    },
  );
});

it("tries again when a library track change superseded the prepare", async () => {
  backend.doublePrepare.mockRejectedValueOnce({
    code: "superseded",
    message: "Superseded by a newer playback request.",
  });
  await loadDoublePair(a.id, b.id);
  expect(backend.doublePrepare).toHaveBeenCalledTimes(2);
  expect(useQuickDouble.getState().plan?.deck_b.track_id).toBe(b.id);
  expect(useToasts.getState().toasts).toHaveLength(0);
});

it("stays paused when you pause while the next pair loads", async () => {
  await loadDoublePair(a.id, b.id);
  const held = holdPrepare();
  const loading = loadDoublePair(a.id, c.id, { nudgeMs: 7 });
  toggleDoublePlay();
  await settle();
  held.release();
  await loading;
  await settle();
  expect(backend.doublePause).toHaveBeenCalledTimes(2);
  expect(useQuickDouble.getState()).toMatchObject({
    trackBId: c.id,
    playing: false,
    nudgeMs: 7,
  });
});

it("loads the library track again after a double took the engine from it paused", async () => {
  playTrack(d.id);
  await settle();
  seek(40);
  await settle();
  const held = holdPrepare();
  const loading = loadDoublePair(a.id, b.id);
  togglePlay();
  await settle();
  held.release();
  await loading;
  const kept = usePlayer.getState().position;
  backend.playerLoad.mockClear();
  backend.playerSeek.mockClear();

  togglePlay();
  await settle();
  expect(backend.playerLoad).toHaveBeenCalledExactlyOnceWith(d.id, true);
  expect(backend.playerSeek).toHaveBeenCalledExactlyOnceWith(kept);
  expect(kept).toBeGreaterThanOrEqual(40);
});
