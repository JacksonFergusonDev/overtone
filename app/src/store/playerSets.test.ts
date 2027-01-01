import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { DjSet } from "../bindings/DjSet";
import type { TrackTags } from "../bindings/TrackTags";
import type { PlaybackState } from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS } from "../test/fixtures";
import { useLibrary } from "./library";
import {
  playingSet,
  playQueued,
  playSet,
  playTrack,
  resetPlayer,
  skip,
  togglePlay,
  usePlayer,
} from "./player";
import { enqueue, resetQueue, useQueue } from "./queue";
import { notesFor, updateSetNotes, useSets } from "./sets";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const set: DjSet = {
  path: "/sets/Mix.opus",
  folder: "/sets",
  relative_path: "Mix.opus",
  title: "Mix",
  properties: {
    format: "opus",
    sample_rate_hz: 48000,
    bit_depth: null,
    channels: 2,
    bitrate_kbps: 158,
    duration_ms: 3600000,
  },
  tags: {} as TrackTags,
  added_at: 1,
  modified_at: 1,
  revision: "v1",
  chapters: [],
  chapters_from_cue: false,
  source_url: null,
  description: null,
};

const state = (patch: Partial<PlaybackState>) => ({
  playing: true,
  position_sec: 0,
  duration_sec: 3600,
  volume: 0.8,
  ended: false,
  error: null,
  artwork: null,
  ...patch,
});

beforeEach(() => {
  vi.useFakeTimers();
  resetBackend();
  localStorage.clear();
  useSets.setState({ catalog: null, notes: new Map(), analyses: new Map() });
  useLibrary.setState({
    tracks: new Map(TRACKS.map((track) => [track.id, track])),
  });
});

afterEach(() => {
  resetPlayer();
  resetQueue();
  vi.useRealTimers();
  vi.clearAllMocks();
});

it("keeps the resume position when a set fails to load, and loads it on play", async () => {
  updateSetNotes(set.path, { position: 1800 });
  backend.setPlay.mockRejectedValueOnce(new Error("The drive is gone"));
  // The engine still holds what played before.
  backend.playerState.mockResolvedValue(
    state({ playing: false, position_sec: 42, duration_sec: 200 }),
  );
  playSet(set);
  await vi.advanceTimersByTimeAsync(0);
  expect(usePlayer.getState().error).not.toBeNull();
  expect(notesFor(set.path).position).toBe(1800);

  backend.setPlay.mockResolvedValueOnce(state({ position_sec: 1800 }));
  togglePlay();
  await vi.advanceTimersByTimeAsync(0);
  expect(backend.setPlay).toHaveBeenLastCalledWith(set.path, 1800);
  expect(backend.playerPlay).not.toHaveBeenCalled();
  expect(usePlayer.getState().error).toBeNull();
});

it("doesn't save a position for a set that finished", async () => {
  backend.setPlay.mockResolvedValueOnce(state({ position_sec: 3590 }));
  playSet(set, 3590);
  await vi.advanceTimersByTimeAsync(0);
  expect(notesFor(set.path).position).toBe(3590);
  // The last frame can fall just short of the rounded duration.
  backend.playerState.mockResolvedValue(
    state({ playing: false, ended: true, position_sec: 3599.9997 }),
  );
  await vi.advanceTimersByTimeAsync(200);
  expect(notesFor(set.path).position).toBe(0);
  playTrack(TRACKS[0].id);
  expect(notesFor(set.path).position).toBe(0);
});

it("saves the position when another track replaces a playing set", async () => {
  backend.setPlay.mockResolvedValueOnce(state({ position_sec: 600 }));
  playSet(set, 600);
  await vi.advanceTimersByTimeAsync(0);
  await vi.advanceTimersByTimeAsync(100);
  playTrack(TRACKS[0].id);
  expect(notesFor(set.path).position).toBeCloseTo(600.1);
});

it("follows the playing set when a refresh changes its record", async () => {
  backend.setPlay.mockResolvedValueOnce(state({}));
  playSet(set);
  await vi.advanceTimersByTimeAsync(0);
  const fresh = { ...set, revision: "v2", title: "Renamed" };
  useSets.setState({
    catalog: { folders: ["/sets"], recordings: [fresh], unavailable: [] },
  });
  expect(playingSet(usePlayer.getState())).toBe(fresh);
});

it("moves by chapter in a set and leaves the queue for later", async () => {
  playTrack(TRACKS[0].id);
  const { source } = useQueue.getState();
  enqueue([TRACKS[1].id], "last");
  backend.setPlay.mockResolvedValueOnce(state({}));
  const chapters = [
    { start_sec: 0, title: "One" },
    { start_sec: 600, title: "Two" },
  ];
  playSet({ ...set, chapters } as DjSet, 0);
  await vi.advanceTimersByTimeAsync(0);
  backend.playerSeek.mockResolvedValueOnce(state({ position_sec: 600 }));
  skip(1);
  await vi.advanceTimersByTimeAsync(0);
  expect(backend.playerSeek).toHaveBeenLastCalledWith(600);
  expect(playingSet(usePlayer.getState())?.path).toBe(set.path);
  expect(useQueue.getState().entries).toHaveLength(1);
  expect(useQueue.getState().source).toBe(source);

  playQueued(useQueue.getState().entries[0].key);
  expect(usePlayer.getState().source).toEqual({
    kind: "track",
    id: TRACKS[1].id,
  });
  expect(notesFor(set.path).position).toBeCloseTo(600);
  expect(useQueue.getState().entries).toHaveLength(0);
});
