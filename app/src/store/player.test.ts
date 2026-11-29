import { afterEach, describe, expect, it, vi } from "vitest";
import type { PlaybackState } from "../lib/types";
import { backend } from "../test/backendMock";
import { TRACKS } from "../test/fixtures";
import { useLibrary } from "./library";
import {
  isCurrentPlaybackRead,
  playbackReadRevision,
  playTrack,
  resetPlayer,
  togglePlay,
  usePlayer,
} from "./player";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const playing: PlaybackState = {
  playing: true,
  position_sec: 6,
  duration_sec: 210,
  volume: 0.8,
  ended: false,
  error: null,
};

afterEach(() => {
  resetPlayer();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("player transport", () => {
  it("ignores a playing snapshot requested before pausing", async () => {
    vi.useFakeTimers();
    const track = TRACKS[0];
    useLibrary.setState({ tracks: new Map([[track.id, track]]) });
    backend.playerLoad.mockResolvedValueOnce(playing);
    let finishPoll!: (state: PlaybackState) => void;
    backend.playerState.mockImplementationOnce(
      () =>
        new Promise<PlaybackState>((resolve) => {
          finishPoll = resolve;
        }),
    );
    backend.playerPause.mockResolvedValueOnce({ ...playing, playing: false });

    playTrack(track.id);
    await vi.advanceTimersByTimeAsync(150);
    expect(backend.playerState).toHaveBeenCalledOnce();
    const frameRevision = playbackReadRevision();

    togglePlay();
    expect(usePlayer.getState().playing).toBe(false);
    expect(playbackReadRevision()).toBeNull();
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPause).toHaveBeenCalledOnce();

    finishPoll(playing);
    await vi.advanceTimersByTimeAsync(0);
    expect(isCurrentPlaybackRead(frameRevision)).toBe(false);
    expect(usePlayer.getState().playing).toBe(false);

    backend.playerPlay.mockResolvedValueOnce(playing);
    togglePlay();
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPlay).toHaveBeenCalledOnce();
    expect(usePlayer.getState().playing).toBe(true);
  });

  it("queues resume behind pause when clicked rapidly", async () => {
    vi.useFakeTimers();
    usePlayer.setState({ currentId: TRACKS[0].id, playing: true });
    let finishPause!: (state: PlaybackState) => void;
    backend.playerPause.mockImplementationOnce(
      () =>
        new Promise<PlaybackState>((resolve) => {
          finishPause = resolve;
        }),
    );
    backend.playerPlay.mockResolvedValueOnce(playing);

    togglePlay();
    togglePlay();
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPause).toHaveBeenCalledOnce();
    expect(backend.playerPlay).not.toHaveBeenCalled();

    finishPause({ ...playing, playing: false });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPlay).toHaveBeenCalledOnce();
    expect(usePlayer.getState().playing).toBe(true);
  });
});
