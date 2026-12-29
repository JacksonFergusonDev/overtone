import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { keepDisplayAwake } from "../lib/platform";
import type { CheckedFile, PlaybackState } from "../lib/types";
import { backend } from "../test/backendMock";
import { TRACKS } from "../test/fixtures";
import { resetCheck } from "./check";
import { useLibrary } from "./library";
import { resetMusicMaps, useMusicMaps } from "./musicMaps";
import { currentVisibleIds } from "./selectors";
import {
  activeCheckId,
  handleMediaCommand,
  isCurrentPlaybackRead,
  jumpTo,
  playbackClock,
  playbackReadRevision,
  playingCheck,
  playingTrackId,
  pauseForQuickDouble,
  playCheckedItem,
  playCheckedItemAt,
  playTrack,
  resetPlayer,
  seek,
  setVolume,
  subscribeMediaCommands,
  toggleMute,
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
  resetMusicMaps();
  vi.useRealTimers();
  vi.clearAllMocks();
});

describe("player transport", () => {
  it("clears the cover immediately when moving to a track without artwork", async () => {
    vi.useFakeTimers();
    const [first, second] = TRACKS;
    useLibrary.setState({
      tracks: new Map(TRACKS.map((track) => [track.id, track])),
    });
    const withCover = { ...playing, artwork: "/cache/now-playing/1.jpg" };
    backend.playerLoad
      .mockResolvedValueOnce(withCover)
      .mockResolvedValueOnce(playing);
    playTrack(first.id);
    await vi.advanceTimersByTimeAsync(0);
    expect(usePlayer.getState().artwork).toBe(withCover.artwork);
    playTrack(second.id);
    expect(usePlayer.getState().artwork).toBeNull();
    await vi.advanceTimersByTimeAsync(0);
    expect(usePlayer.getState().artwork).toBeNull();
  });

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
    usePlayer.setState({
      source: { kind: "track", id: TRACKS[0].id },
      playing: true,
    });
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

describe("tracks from a paired desktop", () => {
  const remote = { ...TRACKS[0], path: "companion://mac/7/a.flac" };
  const local = TRACKS[1];
  let arrive!: () => void;
  let fail!: (error: unknown) => void;

  beforeEach(() => {
    vi.useFakeTimers();
    useLibrary.setState({
      tracks: new Map([
        [remote.id, remote],
        [local.id, local],
      ]),
    });
    backend.companionPrepareTrack.mockImplementationOnce(
      () =>
        new Promise<void>((resolve, reject) => {
          arrive = resolve;
          fail = reject;
        }),
    );
  });
  const settle = () => vi.advanceTimersByTimeAsync(0);

  it("plays another track at once while one downloads", async () => {
    playTrack(remote.id);
    await settle();
    expect(usePlayer.getState().downloading).toBe(true);
    expect(backend.playerPause).toHaveBeenCalledOnce();
    expect(backend.playerLoad).not.toHaveBeenCalled();

    playTrack(local.id);
    await settle();
    expect(backend.playerLoad).toHaveBeenCalledExactlyOnceWith(local.id, true);

    arrive();
    await settle();
    expect(backend.playerLoad).toHaveBeenCalledOnce();
    expect(playingTrackId(usePlayer.getState())).toBe(local.id);
  });

  it("holds the clock, then starts from where the DJ left it", async () => {
    playTrack(remote.id);
    await vi.advanceTimersByTimeAsync(3000);
    expect(playbackClock().position).toBe(0);
    expect(playbackReadRevision()).toBeNull();
    seek(42);
    togglePlay();
    expect(backend.playerSeek).not.toHaveBeenCalled();

    arrive();
    await settle();
    expect(backend.playerLoad).toHaveBeenCalledExactlyOnceWith(
      remote.id,
      false,
    );
    expect(backend.playerSeek).toHaveBeenCalledExactlyOnceWith(42);
    expect(usePlayer.getState().downloading).toBe(false);
  });

  it("stops and shows why a download failed", async () => {
    playTrack(remote.id);
    fail(new Error("Mac is asleep"));
    await settle();
    expect(usePlayer.getState()).toMatchObject({
      playing: false,
      downloading: false,
      error: "Mac is asleep",
    });
  });
});

describe("a track that fails to load", () => {
  const [first, second] = TRACKS;
  const remote = { ...second, path: "companion://mac/7/a.flac" };
  const settle = () => vi.advanceTimersByTimeAsync(0);

  beforeEach(() => {
    vi.useFakeTimers();
    useLibrary.setState({
      tracks: new Map([
        [first.id, first],
        [remote.id, remote],
      ]),
    });
  });

  it("downloads again on play instead of resuming the previous track", async () => {
    playTrack(first.id);
    await settle();
    backend.companionPrepareTrack.mockRejectedValueOnce(new Error("asleep"));
    playTrack(remote.id);
    await settle();
    backend.playerLoad.mockClear();

    seek(42);
    await settle();
    expect(backend.playerSeek).not.toHaveBeenCalled();

    backend.companionPrepareTrack.mockResolvedValueOnce(undefined);
    togglePlay();
    await settle();
    expect(backend.playerPlay).not.toHaveBeenCalled();
    expect(backend.playerLoad).toHaveBeenCalledExactlyOnceWith(remote.id, true);
    expect(backend.playerSeek).toHaveBeenCalledExactlyOnceWith(42);
    expect(usePlayer.getState().error).toBeNull();
  });

  it("silences the previous track and keeps the error", async () => {
    useLibrary.setState({
      tracks: new Map([
        [first.id, first],
        [second.id, second],
      ]),
    });
    playTrack(first.id);
    await settle();
    backend.playerLoad.mockRejectedValueOnce(new Error("no such file"));
    playTrack(second.id);
    await vi.advanceTimersByTimeAsync(1000);
    expect(usePlayer.getState()).toMatchObject({
      source: { kind: "track", id: second.id },
      playing: false,
      position: 0,
      error: "no such file",
    });
    expect(backend.playerPause).toHaveBeenCalled();

    togglePlay();
    await settle();
    expect(backend.playerPlay).not.toHaveBeenCalled();
    expect(backend.playerLoad).toHaveBeenLastCalledWith(second.id, true);
  });

  it("doesn't resume the previous track from clicks made during the load", async () => {
    useLibrary.setState({
      tracks: new Map([
        [first.id, first],
        [second.id, second],
      ]),
    });
    playTrack(first.id);
    await settle();
    let fail!: (error: Error) => void;
    backend.playerLoad.mockImplementationOnce(
      () =>
        new Promise((_, reject) => {
          fail = reject;
        }),
    );
    playTrack(second.id);
    await settle();
    togglePlay();
    togglePlay();
    seek(30);
    fail(new Error("no such file"));
    await settle();
    expect(backend.playerPlay).not.toHaveBeenCalled();
    expect(backend.playerSeek).not.toHaveBeenCalled();
    expect(usePlayer.getState()).toMatchObject({
      playing: false,
      position: 30,
      error: "no such file",
    });
  });
});

describe("a file playing from Check", () => {
  const item = {
    id: 1,
    display_path: "old.flac",
    duration_ms: 60_000,
  } as CheckedFile;

  it("isn't mistaken for the same number in the next check", async () => {
    vi.useFakeTimers();
    backend.checkPlay.mockResolvedValue({ ...playing, position_sec: 0 });
    playCheckedItem(item);
    await vi.advanceTimersByTimeAsync(0);
    resetCheck();
    expect(playingCheck(usePlayer.getState())?.title).toBe("old.flac");
    expect(playingCheck(usePlayer.getState())?.expired).toBe(true);
    expect(activeCheckId(usePlayer.getState())).toBeNull();

    backend.checkPlay.mockClear();
    playCheckedItemAt({ ...item, display_path: "new.flac" }, 12);
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.checkPlay).toHaveBeenCalledExactlyOnceWith(1, true);
    expect(playingCheck(usePlayer.getState())?.title).toBe("new.flac");
    expect(activeCheckId(usePlayer.getState())).toBe(1);
  });

  it("says so when Quick Double had the engine and the check is gone", async () => {
    vi.useFakeTimers();
    backend.checkPlay.mockResolvedValue({ ...playing, position_sec: 0 });
    playCheckedItem(item);
    await vi.advanceTimersByTimeAsync(0);
    await pauseForQuickDouble();
    resetCheck();
    backend.checkPlay.mockClear();
    togglePlay();
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.checkPlay).not.toHaveBeenCalled();
    expect(usePlayer.getState()).toMatchObject({
      playing: false,
      error: "Check this file again to play it.",
    });
  });
});

describe("volume", () => {
  afterEach(() => localStorage.clear());

  it("remembers the volume and unmutes to it", () => {
    setVolume(0.35);
    expect(localStorage.getItem("overtone.volume")).toBe("0.35");
    expect(backend.playerSetVolume).toHaveBeenLastCalledWith(0.35);

    toggleMute();
    expect(usePlayer.getState().volume).toBe(0);
    expect(localStorage.getItem("overtone.volume")).toBe("0");
    toggleMute();
    expect(usePlayer.getState().volume).toBe(0.35);
  });

  it("keeps the volume when the player resets", () => {
    setVolume(0.5);
    resetPlayer();
    expect(usePlayer.getState().volume).toBe(0.5);
  });

  it("ignores the engine's volume in playback snapshots", async () => {
    vi.useFakeTimers();
    setVolume(0.2);
    vi.mocked(backend.playerPlay).mockResolvedValueOnce({
      ...playing,
      volume: 0.8,
    });
    usePlayer.setState({
      source: { kind: "track", id: TRACKS[0].id },
      playing: false,
    });
    togglePlay();
    await vi.advanceTimersByTimeAsync(0);
    expect(usePlayer.getState().volume).toBe(0.2);
  });
});

describe("system media commands", () => {
  it("plays and pauses only when that changes something", async () => {
    vi.useFakeTimers();
    usePlayer.setState({
      source: { kind: "track", id: TRACKS[0].id },
      playing: true,
    });
    handleMediaCommand({ kind: "play" });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPlay).not.toHaveBeenCalled();

    handleMediaCommand({ kind: "pause" });
    expect(usePlayer.getState().playing).toBe(false);
    handleMediaCommand({ kind: "pause" });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPause).toHaveBeenCalledOnce();

    handleMediaCommand({ kind: "toggle_play_pause" });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerPlay).toHaveBeenCalledOnce();
  });

  it("seeks the loaded track and ignores seeks with nothing loaded", async () => {
    vi.useFakeTimers();
    handleMediaCommand({ kind: "seek", position_sec: 30 });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerSeek).not.toHaveBeenCalled();

    usePlayer.setState({
      source: { kind: "track", id: TRACKS[0].id },
      duration: 210,
    });
    handleMediaCommand({ kind: "seek", position_sec: 30 });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerSeek).toHaveBeenCalledWith(30);
  });

  it("seeks a file playing from Check through the system controls", async () => {
    vi.useFakeTimers();
    usePlayer.setState({
      source: {
        kind: "check",
        id: 1,
        title: "dub.flac",
        subtitle: "Quality check",
      },
      duration: 120,
      playing: true,
    });
    handleMediaCommand({ kind: "seek", position_sec: 45 });
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerSeek).toHaveBeenCalledWith(45);
  });

  it("jumps by phrase and section with a track map, and not without", async () => {
    vi.useFakeTimers();
    const id = TRACKS[0].id;
    usePlayer.setState({ source: { kind: "track", id }, duration: 64 });
    jumpTo("section", 1);
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerSeek).not.toHaveBeenCalled();

    useMusicMaps.setState({
      maps: new Map([
        [
          id,
          {
            duration_sec: 64,
            bpm: 120,
            beats: [],
            bars: [],
            sections: [
              { start_sec: 0, end_sec: 16, kind: "intro", energy: 0.2 },
              { start_sec: 16, end_sec: 64, kind: "drop", energy: 1 },
            ],
            segment_starts: [],
            phrase_starts: [0, 4, 8, 12, 16],
            curve_start_sec: 0,
            curve_interval_sec: 0.1,
            instruments: [],
            loudness: [],
            integrated_lufs: null,
          },
        ],
      ]),
    });
    jumpTo("section", 1);
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerSeek).toHaveBeenLastCalledWith(16);
    jumpTo("phrase", -1);
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerSeek).toHaveBeenLastCalledWith(12);
  });

  it("follows the list order for next and previous", async () => {
    vi.useFakeTimers();
    useLibrary.setState({
      tracks: new Map(TRACKS.map((track) => [track.id, track])),
      order: TRACKS.map((track) => track.id),
    });
    // Missing files are skipped, as with the player bar's buttons.
    const [first, second] = currentVisibleIds("library").filter(
      (id) => TRACKS.find((track) => track.id === id)?.missing_since === null,
    );
    playTrack(first);
    handleMediaCommand({ kind: "next_track" });
    expect(playingTrackId(usePlayer.getState())).toBe(second);
    handleMediaCommand({ kind: "previous_track" });
    expect(playingTrackId(usePlayer.getState())).toBe(first);
    await vi.advanceTimersByTimeAsync(0);
    expect(backend.playerLoad).toHaveBeenCalledTimes(3);
  });

  it("asks to keep the display awake only when that changes", () => {
    keepDisplayAwake(true);
    keepDisplayAwake(true);
    keepDisplayAwake(false);
    keepDisplayAwake(false);
    expect(backend.setKeepDisplayAwake.mock.calls).toEqual([[true], [false]]);
  });

  it("registers pagehide idempotently and cleans it up on unsubscribe", () => {
    const addSpy = vi.spyOn(window, "addEventListener");
    const removeSpy = vi.spyOn(window, "removeEventListener");

    const stopFirst = subscribeMediaCommands();
    const stopSecond = subscribeMediaCommands();
    expect(
      addSpy.mock.calls.filter(([event]) => event === "pagehide"),
    ).toHaveLength(1);

    stopFirst();
    stopSecond();
    expect(
      removeSpy.mock.calls.filter(([event]) => event === "pagehide"),
    ).toHaveLength(1);

    addSpy.mockRestore();
    removeSpy.mockRestore();
  });
});

describe("auto-advance on track end", () => {
  it("plays the next playable track when polling reports the current track ended", async () => {
    vi.useFakeTimers();
    useLibrary.setState({
      tracks: new Map(TRACKS.map((track) => [track.id, track])),
      order: TRACKS.map((track) => track.id),
    });
    const playable = currentVisibleIds("library").filter(
      (id) => TRACKS.find((track) => track.id === id)?.missing_since === null,
    );
    const [first, second] = playable;
    backend.playerLoad.mockResolvedValueOnce(playing);
    backend.playerState.mockResolvedValueOnce({
      ...playing,
      playing: false,
      ended: true,
      position_sec: playing.duration_sec,
    });
    backend.playerLoad.mockResolvedValueOnce({ ...playing, position_sec: 0 });

    playTrack(first);
    await vi.advanceTimersByTimeAsync(150);
    expect(playingTrackId(usePlayer.getState())).toBe(second);
    expect(usePlayer.getState().playing).toBe(true);
    expect(backend.playerLoad).toHaveBeenLastCalledWith(second, true);
  });

  it("stops cleanly when the last playable track ends", async () => {
    vi.useFakeTimers();
    useLibrary.setState({
      tracks: new Map(TRACKS.map((track) => [track.id, track])),
      order: TRACKS.map((track) => track.id),
    });
    const playable = currentVisibleIds("library").filter(
      (id) => TRACKS.find((track) => track.id === id)?.missing_since === null,
    );
    const last = playable[playable.length - 1];
    backend.playerLoad.mockResolvedValueOnce(playing);
    backend.playerState.mockResolvedValueOnce({
      ...playing,
      playing: false,
      ended: true,
      position_sec: playing.duration_sec,
    });

    playTrack(last);
    await vi.advanceTimersByTimeAsync(0);
    await vi.advanceTimersByTimeAsync(150);
    expect(playingTrackId(usePlayer.getState())).toBe(last);
    expect(usePlayer.getState().playing).toBe(false);
    expect(backend.playerLoad).toHaveBeenCalledOnce();
  });
});
