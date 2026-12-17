import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import { boundaries, nextBoundary, type Boundary } from "../lib/arrangement";
import { trackTitle } from "../lib/format";
import type { MediaCommand } from "../bindings/MediaCommand";
import { isDesktopTrack } from "../lib/companion";
import type { CheckedFile, PlaybackState, Track, TrackId } from "../lib/types";
import { clampTime } from "../lib/waveform";
import { useCheck } from "./check";
import { useLibrary } from "./library";
import { musicMapOf } from "./musicMaps";
import { currentVisibleIds } from "./selectors";
import { notifyError } from "./toasts";
import { activeTable, useUi } from "./ui";

export interface PlayerState {
  currentId: TrackId | null;
  /** Active ad-hoc checked item when playing a file from Check view. */
  currentCheckId: number | null;
  currentCheckTitle: string | null;
  currentCheckSubtitle: string | null;
  playing: boolean;
  /** Seconds; synced from the native Rust audio engine. */
  position: number;
  duration: number;
  volume: number;
  /** Whether the current track is downloading from a paired desktop. */
  downloading: boolean;
  /** Why the current track can't play, if it can't. */
  error: string | null;
}

const DEFAULT_VOLUME = 0.8;
const VOLUME_KEY = "overtone.volume";
const UNMUTED_VOLUME_KEY = "overtone.volume.unmuted";

function clampVolume(volume: number): number {
  return Math.min(1, Math.max(0, volume));
}

/** A volume saved by an earlier session, or `fallback`. */
function savedVolume(key: string, fallback: number): number {
  try {
    const raw = localStorage.getItem(key);
    const value = raw === null ? Number.NaN : Number(raw);
    return Number.isFinite(value) ? clampVolume(value) : fallback;
  } catch {
    return fallback;
  }
}

function saveVolume(key: string, volume: number): void {
  try {
    localStorage.setItem(key, String(volume));
  } catch {
    // Without storage the volume just isn't remembered.
  }
}

/** The volume to go back to when unmuting. */
let unmutedVolume = savedVolume(UNMUTED_VOLUME_KEY, DEFAULT_VOLUME);

const initialState: PlayerState = {
  currentId: null,
  currentCheckId: null,
  currentCheckTitle: null,
  currentCheckSubtitle: null,
  playing: false,
  position: 0,
  duration: 0,
  volume: savedVolume(VOLUME_KEY, DEFAULT_VOLUME),
  downloading: false,
  error: null,
};

export const usePlayer = create<PlayerState>(() => initialState);

/**
 * High-resolution clock anchor synced from Rust so the waveform scrubber and
 * 3D visualizer can read sub-frame playback time inside `requestAnimationFrame`
 * without triggering React or Zustand re-renders.
 */
let anchorPosition = 0;
let anchorTimeMs = 0;
let anchorDuration = 0;
let anchorPlaying = false;
let pollTimer: ReturnType<typeof setInterval> | null = null;
let transport = Promise.resolve();
let transportRevision = 0;
let transportPending = false;
/** Counts track changes, so a download knows if its track is still wanted. */
let loadRevision = 0;
/**
 * Whether Quick Double holds the audio engine. The engine plays one source
 * at a time, so loading a double drops the library track. The store keeps
 * that track and its position, and loads it again when you press play.
 */
let lentToDouble = false;

/**
 * Quick Double's transport, which media keys, Control Center, and Android
 * audio focus drive while its screen is open. Quick Double registers it, so
 * this store doesn't import that one.
 */
export interface DoubleTransport {
  /** Whether the Quick Double screen is open. */
  active(): boolean;
  /** Whether a double is loaded that play could resume. */
  loaded(): boolean;
  playing(): boolean;
  togglePlay(): void;
  seek(seconds: number): void;
  /** Steps to the next (1) or previous (-1) Deck B candidate. */
  step(direction: 1 | -1): void;
  subscribe(listener: () => void): () => void;
}

let doubleTransport: DoubleTransport | null = null;

export function registerDoubleTransport(transport: DoubleTransport): void {
  doubleTransport = transport;
}

/** Whether the library player has handed the engine to Quick Double. */
export function isLentToDouble(): boolean {
  return lentToDouble;
}

export function playbackReadRevision(): number | null {
  // While a track downloads, the engine still holds the previous one.
  const stale = transportPending || usePlayer.getState().downloading;
  return stale ? null : transportRevision;
}

export function isCurrentPlaybackRead(revision: number | null): boolean {
  return revision !== null && revision === playbackReadRevision();
}

function nowMs(): number {
  return typeof performance !== "undefined" ? performance.now() : Date.now();
}

function setClockAnchor(
  position: number,
  duration: number,
  playing: boolean,
): void {
  anchorPosition = position;
  anchorDuration = duration;
  anchorPlaying = playing;
  anchorTimeMs = nowMs();
}

/** Updates the live clock directly from a binary visualizer frame (60-120 fps). */
export function syncClockFromFrame(
  position: number,
  duration: number,
  playing: boolean,
  ended: boolean,
): void {
  const state = usePlayer.getState();
  if (state.currentId === null && state.currentCheckId === null) return;
  const wasPlaying = state.playing;
  playing = playing && !ended;
  setClockAnchor(position, duration, playing);
  if (
    Math.abs(state.position - position) >= 0.25 ||
    (duration > 0 && Math.abs(state.duration - duration) >= 0.5) ||
    state.playing !== playing
  ) {
    usePlayer.setState({
      position,
      duration: duration > 0 ? duration : state.duration,
      playing,
    });
  }
  if (wasPlaying && ended) {
    stopPolling();
    skip(1);
  }
}

/** Current interpolated playback position and duration (for `rAF` loops). */
export function playbackClock(): { position: number; duration: number } {
  const { position, duration, playing, downloading } = usePlayer.getState();
  const dur = anchorDuration > 0 ? anchorDuration : duration;
  if ((!playing && !anchorPlaying) || downloading) {
    return { position, duration: dur };
  }
  const elapsed = Math.max(0, (nowMs() - anchorTimeMs) / 1000);
  const interpolated = anchorPosition + elapsed;
  return {
    position: dur > 0 ? Math.min(dur, interpolated) : interpolated,
    duration: dur,
  };
}

function applyNativeState(native: PlaybackState): void {
  const prev = usePlayer.getState();
  const duration =
    native.duration_sec > 0 ? native.duration_sec : prev.duration;
  const playing = native.ended ? false : native.playing;
  setClockAnchor(native.position_sec, duration, playing);
  usePlayer.setState({
    playing,
    position: native.position_sec,
    duration,
    error: native.error,
  });
  if (playing) startPolling();
  else stopPolling();
  if (prev.playing && native.ended && prev.currentId !== null) {
    skip(1);
  }
}

function queueTransport(command: () => Promise<PlaybackState | null>): void {
  const revision = ++transportRevision;
  transportPending = true;
  // Keep load, seek and rapid play/pause clicks in the order they were issued.
  transport = transport.then(async () => {
    try {
      const native = await command();
      if (revision === transportRevision && native) applyNativeState(native);
    } catch (error) {
      if (revision !== transportRevision) return;
      const native = await backend.playerState().catch(() => null);
      if (revision !== transportRevision) return;
      if (native) applyNativeState(native);
      usePlayer.setState({ error: errorMessage(error) });
    } finally {
      if (revision === transportRevision) transportPending = false;
    }
  });
}

/** Forgets a download in progress, so it won't start playing when it lands. */
function abandonDownload(): void {
  loadRevision += 1;
  if (usePlayer.getState().downloading) {
    usePlayer.setState({ downloading: false });
  }
}

/**
 * Loads the current track into the engine and plays it from its position. A
 * track from a paired desktop is downloaded first, outside the transport
 * queue, so pausing, seeking, or picking another track doesn't wait for it.
 */
function loadCurrentTrack(track: Track): void {
  lentToDouble = false;
  abandonDownload();
  const load = () => {
    const { playing, position } = usePlayer.getState();
    queueTransport(async () => {
      const loaded = await backend.playerLoad(track.id, playing);
      return position > 0 ? backend.playerSeek(position) : loaded;
    });
  };
  if (!isDesktopTrack(track)) {
    load();
    return;
  }

  const revision = loadRevision;
  usePlayer.setState({ downloading: true });
  queueTransport(async () => {
    await backend.playerPause();
    return null; // This is the previous track's state.
  });
  backend.companionPrepareTrack(track.id).then(
    () => {
      if (revision !== loadRevision) return;
      usePlayer.setState({ downloading: false });
      const { playing, position, duration } = usePlayer.getState();
      setClockAnchor(position, duration, playing);
      load();
    },
    (error: unknown) => {
      if (revision !== loadRevision) return;
      const { position, duration } = usePlayer.getState();
      setClockAnchor(position, duration, false);
      usePlayer.setState({
        downloading: false,
        playing: false,
        error: errorMessage(error),
      });
    },
  );
}

function startPolling(): void {
  if (pollTimer !== null) return;
  pollTimer = setInterval(() => {
    if (!usePlayer.getState().playing) {
      stopPolling();
      return;
    }
    const revision = playbackReadRevision();
    if (revision === null) return;
    void backend
      .playerState()
      .then((native) => {
        if (native && isCurrentPlaybackRead(revision)) applyNativeState(native);
      })
      .catch(() => {
        // Ignore transient poll errors.
      });
  }, 150);
}

function stopPolling(): void {
  if (pollTimer !== null) {
    clearInterval(pollTimer);
    pollTimer = null;
  }
}

export function resetPlayer(): void {
  lentToDouble = false;
  loadRevision += 1;
  transportRevision += 1;
  transportPending = false;
  stopPolling();
  setClockAnchor(0, 0, false);
  usePlayer.setState(
    { ...initialState, volume: usePlayer.getState().volume },
    true,
  );
}

/**
 * Pauses the library player when Quick Double takes over the shared audio
 * engine, keeping the track and its position for when you press play again.
 */
export function pauseForQuickDouble(): void {
  lentToDouble = true;
  abandonDownload();
  const { playing, duration } = usePlayer.getState();
  const pos = playbackClock().position;
  transportRevision += 1;
  transportPending = false;
  stopPolling();
  setClockAnchor(pos, duration, false);
  if (playing) {
    usePlayer.setState({ playing: false, position: pos });
  }
}

/** Why a track can't be played, or null if it can. */
export function unplayableReason(trackId: TrackId): string | null {
  const track = useLibrary.getState().tracks.get(trackId);
  if (!track) return "This track is no longer in the library.";
  if (track.missing_since !== null) {
    return `The file for “${trackTitle(track)}” is missing. Reconnect its drive or rescan.`;
  }
  return null;
}

export function playTrack(trackId: TrackId): void {
  const reason = unplayableReason(trackId);
  if (reason) {
    notifyError(reason);
    return;
  }
  const track = useLibrary.getState().tracks.get(trackId);
  if (!track) return;
  const duration = (track.properties.duration_ms ?? 0) / 1000;
  setClockAnchor(0, duration, true);
  usePlayer.setState({
    currentId: trackId,
    currentCheckId: null,
    currentCheckTitle: null,
    currentCheckSubtitle: null,
    playing: true,
    position: 0,
    duration,
    error: null,
  });
  loadCurrentTrack(track);
}

export function playCheckedItem(item: CheckedFile): void {
  lentToDouble = false;
  abandonDownload();
  const duration = (item.duration_ms ?? 0) / 1000;
  setClockAnchor(0, duration, true);
  usePlayer.setState({
    currentId: null,
    currentCheckId: item.id,
    currentCheckTitle: item.display_path,
    currentCheckSubtitle: item.archive_entry
      ? "Archive check"
      : "Quality check",
    playing: true,
    position: 0,
    duration,
    error: null,
  });
  queueTransport(() => backend.checkPlay(item.id, true));
}

export function playCheckedItemAt(item: CheckedFile, seconds: number): void {
  if (usePlayer.getState().currentCheckId === item.id) {
    seek(seconds);
    return;
  }
  lentToDouble = false;
  abandonDownload();
  const duration = (item.duration_ms ?? 0) / 1000;
  const target =
    duration > 0 ? clampTime(seconds, duration) : Math.max(0, seconds);
  setClockAnchor(target, duration, true);
  usePlayer.setState({
    currentId: null,
    currentCheckId: item.id,
    currentCheckTitle: item.display_path,
    currentCheckSubtitle: item.archive_entry
      ? "Archive check"
      : "Quality check",
    playing: true,
    position: target,
    duration,
    error: null,
  });
  queueTransport(async () => {
    const loaded = await backend.checkPlay(item.id, true);
    if (target > 0) {
      return backend.playerSeek(target);
    }
    return loaded;
  });
}

/**
 * Seeks within `trackId` if it is already loaded, or starts playing `trackId`
 * from `seconds` if another track (or nothing) is loaded.
 */
export function playTrackAt(trackId: TrackId, seconds: number): void {
  if (usePlayer.getState().currentId === trackId) {
    seek(seconds);
    return;
  }
  const reason = unplayableReason(trackId);
  if (reason) {
    notifyError(reason);
    return;
  }
  const track = useLibrary.getState().tracks.get(trackId);
  if (!track) return;
  const duration = (track.properties.duration_ms ?? 0) / 1000;
  const target =
    duration > 0 ? clampTime(seconds, duration) : Math.max(0, seconds);
  setClockAnchor(target, duration, true);
  usePlayer.setState({
    currentId: trackId,
    currentCheckId: null,
    currentCheckTitle: null,
    currentCheckSubtitle: null,
    playing: true,
    position: target,
    duration,
    error: null,
  });
  loadCurrentTrack(track);
}

export function togglePlay(): void {
  const {
    currentId,
    currentCheckId,
    playing,
    position,
    duration,
    downloading,
  } = usePlayer.getState();
  if (downloading) {
    // Decides whether the track starts once it has arrived.
    usePlayer.setState({ playing: !playing });
    return;
  }
  if (currentId === null && currentCheckId === null) {
    // Nothing loaded yet: play the inspected track, or the focused row, or the first one.
    const ui = useUi.getState();
    if (ui.view === "check") {
      const check = useCheck.getState();
      const target =
        check.items.find((i) => i.id === check.inspectedId) ?? check.items[0];
      if (target) playCheckedItem(target);
      return;
    }
    if (ui.view === "inspect" && ui.inspectedTrackId !== null) {
      playTrack(ui.inspectedTrackId);
      return;
    }
    const key = activeTable();
    if (!key) return;
    const ids = currentVisibleIds(key);
    const target = ui.tables[key].selection.cursor ?? ids[0];
    if (target !== undefined) playTrack(target);
    return;
  }
  if (playing) {
    const now = playbackClock().position;
    stopPolling();
    setClockAnchor(now, duration, false);
    usePlayer.setState({ playing: false, position: now });
    queueTransport(() => backend.playerPause());
  } else {
    setClockAnchor(position, duration, true);
    usePlayer.setState({ playing: true, error: null });
    if (lentToDouble) {
      reclaimFromDouble(position);
      return;
    }
    queueTransport(() => backend.playerPlay());
  }
}

/**
 * Loads the library track or checked file again after Quick Double had the
 * engine, and plays it from where it was paused.
 */
function reclaimFromDouble(position: number): void {
  const { currentId, currentCheckId } = usePlayer.getState();
  if (currentId !== null) {
    const track = useLibrary.getState().tracks.get(currentId);
    if (track) loadCurrentTrack(track);
    return;
  }
  if (currentCheckId !== null) {
    lentToDouble = false;
    queueTransport(async () => {
      const loaded = await backend.checkPlay(currentCheckId, true);
      return position > 0 ? backend.playerSeek(position) : loaded;
    });
  }
}

export function seek(seconds: number): void {
  const { duration, playing, downloading } = usePlayer.getState();
  const length = anchorDuration > 0 ? anchorDuration : duration;
  const target = clampTime(seconds, length);
  setClockAnchor(target, length, playing);
  usePlayer.setState({ position: target });
  // It starts from there once it has arrived, or once Quick Double gives
  // the engine back.
  if (downloading || lentToDouble) return;
  queueTransport(() => backend.playerSeek(target));
}

export function seekBy(delta: number): void {
  const now = playbackClock().position;
  seek(now + delta);
}

/**
 * Jumps to the next (`dir` 1) or previous (-1) phrase or section start in
 * the playing track's music map. Does nothing without a map.
 */
export function jumpTo(level: Boundary, dir: 1 | -1): void {
  const map = musicMapOf(usePlayer.getState().currentId);
  if (!map) return;
  const target = nextBoundary(
    boundaries(map, level),
    playbackClock().position,
    dir,
  );
  if (target !== null) seek(target);
}

export function seekFraction(fraction: number): void {
  const { duration } = usePlayer.getState();
  const length = anchorDuration > 0 ? anchorDuration : duration;
  seek(length * fraction);
}

/**
 * Plays the next (+1) or previous (-1) playable track in the current table
 * order, skipping missing files. Starts from the focused row if nothing has
 * played yet.
 */
export function skip(direction: 1 | -1): void {
  const key = activeTable() ?? "library";
  const ids = currentVisibleIds(key);
  if (ids.length === 0) return;
  const { currentId } = usePlayer.getState();
  const from = currentId ?? useUi.getState().tables[key].selection.cursor;
  let index = from === null ? -1 : ids.indexOf(from);
  if (index < 0 && direction < 0) index = ids.length;
  const tracks = useLibrary.getState().tracks;
  for (let i = index + direction; i >= 0 && i < ids.length; i += direction) {
    if (tracks.get(ids[i])?.missing_since === null) {
      playTrack(ids[i]);
      return;
    }
  }
}

/**
 * Sets the volume slider's value, remembered across launches. The engine
 * turns it into gain on a cubic curve, so each step sounds like the same
 * change in loudness.
 */
export function setVolume(volume: number): void {
  const value = clampVolume(volume);
  usePlayer.setState({ volume: value });
  saveVolume(VOLUME_KEY, value);
  if (value > 0) {
    unmutedVolume = value;
    saveVolume(UNMUTED_VOLUME_KEY, value);
  }
  void backend.playerSetVolume(value).catch(() => {
    // Ignore errors in mock environments.
  });
}

/** Mutes, or goes back to the volume from before muting. */
export function toggleMute(): void {
  const { volume } = usePlayer.getState();
  setVolume(volume > 0 ? 0 : unmutedVolume || DEFAULT_VOLUME);
}

/** Gives the engine the remembered volume. Call once at startup. */
export function restoreVolume(): void {
  void backend.playerSetVolume(usePlayer.getState().volume).catch(() => {
    // Ignore errors in mock environments.
  });
}

/**
 * Carries out a command from media keys, Control Center, or AirPods the
 * same way the player bar's buttons do, so next and previous follow the
 * current table order.
 */
export function handleMediaCommand(command: MediaCommand): void {
  if (doubleTransport?.active()) {
    handleDoubleMediaCommand(doubleTransport, command);
    return;
  }
  const { currentId, playing } = usePlayer.getState();
  switch (command.kind) {
    case "play":
      if (!playing) togglePlay();
      break;
    case "pause":
      if (playing) togglePlay();
      break;
    case "toggle_play_pause":
      togglePlay();
      break;
    case "next_track":
      skip(1);
      break;
    case "previous_track":
      skip(-1);
      break;
    case "seek":
      if (currentId !== null) seek(command.position_sec);
      break;
  }
}

/** Sends a media command to Quick Double while its screen is open. */
function handleDoubleMediaCommand(
  double: DoubleTransport,
  command: MediaCommand,
): void {
  switch (command.kind) {
    case "play":
      if (!double.playing()) double.togglePlay();
      break;
    case "pause":
      if (double.playing()) double.togglePlay();
      break;
    case "toggle_play_pause":
      double.togglePlay();
      break;
    case "next_track":
      double.step(1);
      break;
    case "previous_track":
      double.step(-1);
      break;
    case "seek":
      double.seek(command.position_sec);
      break;
  }
}

/** Whether either the library player or Quick Double is playing. */
function anyPlaying(): boolean {
  return usePlayer.getState().playing || (doubleTransport?.playing() ?? false);
}

/** Starts receiving system media commands. Call once at startup. */
export function subscribeMediaCommands(): void {
  void backend.mediaSubscribe(handleMediaCommand).catch(() => {
    // Media keys are a convenience; playback works without them.
  });
}

/** How long playback must stay stopped before Overtone gives up audio focus. */
const FOCUS_RELEASE_MS = 300;

/**
 * Shares audio with other apps on Android: playing takes audio focus, which
 * pauses SoundCloud or Spotify, and another app taking it pauses Overtone.
 * Call once at startup. Returns a function that stops.
 */
export function shareAudioFocus(): () => void {
  const bridge = window.OvertoneAndroid;
  const setPlaying = bridge?.setPlaying;
  if (typeof setPlaying !== "function") return () => {};
  const report = (playing: boolean) => setPlaying.call(bridge, playing);
  let release: ReturnType<typeof setTimeout> | null = null;
  const cancelRelease = () => {
    if (release !== null) clearTimeout(release);
    release = null;
  };
  let wasPlaying = anyPlaying();
  const onChange = () => {
    const playing = anyPlaying();
    if (playing === wasPlaying) return;
    wasPlaying = playing;
    cancelRelease();
    if (playing) {
      report(true);
    } else {
      // Moving on to the next track stops for a moment: keep focus over it.
      release = setTimeout(() => {
        release = null;
        report(false);
      }, FOCUS_RELEASE_MS);
    }
  };
  const unsubscribePlayer = usePlayer.subscribe(onChange);
  const unsubscribeDouble = doubleTransport?.subscribe(onChange) ?? (() => {});
  window.__overtoneAudioFocus = (command) => {
    const { currentId, currentCheckId } = usePlayer.getState();
    const double = doubleTransport?.active() ? doubleTransport : null;
    if (command === "pause") {
      handleMediaCommand({ kind: "pause" });
      // The shell waits for this, even if playback had already stopped.
      cancelRelease();
      report(false);
    } else if (
      double ? double.loaded() : currentId !== null || currentCheckId !== null
    ) {
      // Resume what was playing; never start a track nobody chose.
      handleMediaCommand({ kind: "play" });
    }
  };
  return () => {
    cancelRelease();
    unsubscribePlayer();
    unsubscribeDouble();
    delete window.__overtoneAudioFocus;
  };
}

/** Whether a call to keep the display awake is in effect. */
let displayAwake = false;

/** Keeps the display awake while `awake`; repeated calls are free. */
export function keepDisplayAwake(awake: boolean): void {
  if (awake === displayAwake) return;
  displayAwake = awake;
  void backend.setKeepDisplayAwake(awake).catch(() => {
    displayAwake = false;
  });
}
