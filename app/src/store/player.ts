import { create } from "zustand";
import type { DjSet } from "../bindings/DjSet";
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
import {
  isPlayable,
  nextQueued,
  removeQueued,
  sourceFor,
  stepInSource,
  tableSource,
  useQueue,
  type PlaySource,
} from "./queue";
import { currentVisibleIds } from "./selectors";
import { chaptersOf, notesFor, updateSetNotes, useSets } from "./sets";
import { notifyError } from "./toasts";
import { activeTable, useUi, type TableKey } from "./ui";

export interface PlayerState {
  currentId: TrackId | null;
  currentSet: DjSet | null;
  artwork: string | null;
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

/** `currentCheckId` of a file whose check was cleared or replaced. */
const PAST_CHECK_ID = -1;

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
  currentSet: null,
  artwork: null,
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
 * Whether the engine doesn't hold the current item, because Quick Double took
 * the engine or because the item failed to load. The engine then holds
 * something else, so its state and transport aren't the current item's. The
 * store keeps the item and its position, and loads it again when you press
 * play.
 */
let needsLoad = false;
/**
 * The set the engine holds, or null while `currentSet` is still loading or
 * failed to load. Until then the engine reports the previous source, whose
 * position must not be saved as the set's.
 */
let loadedSet: { path: string; ended: boolean } | null = null;

/**
 * Quick Double registers its transport so system media controls can drive it
 * while it has the audio.
 */
export interface DoubleTransport {
  /** Whether media commands are Quick Double's, not the library player's. */
  active(): boolean;
  playing(): boolean;
  togglePlay(): void;
  seek(seconds: number): void;
  /** Steps to the next (1) or previous (-1) Deck B candidate. */
  step(direction: 1 | -1): void;
}

let doubleTransport: DoubleTransport | null = null;

export function registerDoubleTransport(transport: DoubleTransport): void {
  doubleTransport = transport;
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
  if (
    prev.currentSet &&
    loadedSet?.path === prev.currentSet.path &&
    !native.error
  ) {
    const path = prev.currentSet.path;
    loadedSet.ended = native.ended;
    const last = notesFor(path).position;
    if (native.ended || !playing || Math.abs(last - native.position_sec) >= 5) {
      updateSetNotes(path, {
        position: native.ended ? 0 : native.position_sec,
      });
    }
  }
  if (playing) startPolling();
  else stopPolling();
  if (prev.playing && native.ended && prev.currentId !== null) {
    advance();
  }
}

/** Puts the player at rest on the current item, which has to load again. */
function stopUnloaded(error: unknown): void {
  const { position, duration } = usePlayer.getState();
  needsLoad = true;
  stopPolling();
  setClockAnchor(position, duration, false);
  usePlayer.setState({
    downloading: false,
    playing: false,
    error: errorMessage(error),
  });
}

/** Queues loading the current item, whose failure leaves another one loaded. */
function queueLoad(load: () => Promise<PlaybackState>): void {
  const revision = loadRevision;
  queueTransport(async () => {
    try {
      return await load();
    } catch (error) {
      if (revision !== loadRevision) return null;
      stopUnloaded(error);
      // The previous item may still be playing.
      await backend.playerPause().catch(() => null);
      return null;
    }
  });
}

/** Queues a command meant for the current item, unless it failed to load. */
function queueForCurrent(command: () => Promise<PlaybackState>): void {
  queueTransport(async () => (needsLoad ? null : command()));
}

function queueTransport(command: () => Promise<PlaybackState | null>): void {
  const revision = ++transportRevision;
  transportPending = true;
  // Keep load, seek and rapid play/pause clicks in the order they were issued.
  transport = transport.then(async () => {
    try {
      const native = await command();
      if (revision === transportRevision && native && !needsLoad) {
        applyNativeState(native);
      }
    } catch (error) {
      if (revision !== transportRevision || needsLoad) return;
      const native = await backend.playerState().catch(() => null);
      if (revision !== transportRevision || needsLoad) return;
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
  needsLoad = false;
  abandonDownload();
  const revision = loadRevision;
  const load = () => {
    const { playing, position } = usePlayer.getState();
    queueLoad(async () => {
      const loaded = await backend.playerLoad(track.id, playing);
      if (
        revision === loadRevision &&
        usePlayer.getState().currentId === track.id
      ) {
        usePlayer.setState({ artwork: loaded.artwork ?? null });
      }
      return position > 0 ? backend.playerSeek(position) : loaded;
    });
  };
  if (!isDesktopTrack(track)) {
    load();
    return;
  }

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
      if (revision === loadRevision) stopUnloaded(error);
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
  needsLoad = false;
  loadedSet = null;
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
 * Resolves once the engine has paused.
 */
export function pauseForQuickDouble(): Promise<void> {
  needsLoad = true;
  abandonDownload();
  const { playing, duration } = usePlayer.getState();
  const pos = playbackClock().position;
  saveCurrentSetPosition();
  transportRevision += 1;
  transportPending = false;
  stopPolling();
  setClockAnchor(pos, duration, false);
  if (playing) {
    usePlayer.setState({ playing: false, position: pos });
    queueTransport(async () => {
      await backend.playerPause();
      return null; // The position is already kept.
    });
  }
  return transport;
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

function saveCurrentSetPosition(): void {
  const player = usePlayer.getState();
  if (
    !player.currentSet ||
    player.error ||
    // Loading again or finished: the saved position is already right.
    loadedSet?.path !== player.currentSet.path ||
    loadedSet.ended ||
    (player.position >= player.duration && player.duration > 0)
  )
    return;
  updateSetNotes(player.currentSet.path, {
    position: playbackClock().position,
  });
}

export function playSet(
  set: DjSet,
  seconds = notesFor(set.path).position,
): void {
  saveCurrentSetPosition();
  loadedSet = null;
  needsLoad = false;
  abandonDownload();
  const revision = loadRevision;
  const duration = (set.properties.duration_ms ?? 0) / 1000;
  const position =
    duration > 0 && seconds >= duration - 1 ? 0 : Math.max(0, seconds);
  updateSetNotes(set.path, { playedAt: Date.now(), position });
  setClockAnchor(position, duration, true);
  usePlayer.setState({
    currentId: null,
    currentSet: set,
    currentCheckId: null,
    currentCheckTitle: null,
    currentCheckSubtitle: null,
    artwork: null,
    playing: true,
    duration,
    position,
    error: null,
  });
  queueLoad(async () => {
    const native = await backend.setPlay(set.path, position);
    if (revision === loadRevision) {
      loadedSet = { path: set.path, ended: native.ended };
      usePlayer.setState({ artwork: native.artwork ?? null });
    }
    return native;
  });
}

// A refresh can replace the playing set's record, such as after its tags change.
useSets.subscribe((state, before) => {
  const { currentSet } = usePlayer.getState();
  if (!currentSet || state.catalog === before.catalog) return;
  const fresh = state.catalog?.recordings.find(
    (set) => set.path === currentSet.path,
  );
  if (fresh && fresh !== currentSet) usePlayer.setState({ currentSet: fresh });
});

// Every check numbers its files from 1, so a file still playing from an
// earlier check must not match a new one.
useCheck.subscribe((state, before) => {
  if (state.session === before.session) return;
  if (usePlayer.getState().currentCheckId !== null) {
    usePlayer.setState({ currentCheckId: PAST_CHECK_ID });
  }
});

/** The track, if it can be played. Shows why if it can't. */
function playableTrack(trackId: TrackId): Track | undefined {
  const reason = unplayableReason(trackId);
  if (reason) {
    notifyError(reason);
    return undefined;
  }
  return useLibrary.getState().tracks.get(trackId);
}

/** Makes `track` the current one and plays it from `seconds`. */
function startTrack(track: Track, seconds = 0): void {
  const duration = (track.properties.duration_ms ?? 0) / 1000;
  const position =
    duration > 0 ? clampTime(seconds, duration) : Math.max(0, seconds);
  saveCurrentSetPosition();
  setClockAnchor(position, duration, true);
  usePlayer.setState({
    currentId: track.id,
    currentSet: null,
    artwork: null,
    currentCheckId: null,
    currentCheckTitle: null,
    currentCheckSubtitle: null,
    playing: true,
    position,
    duration,
    error: null,
  });
  loadCurrentTrack(track);
}

/**
 * Plays a track now. The list it is in, `table` or else the one on screen,
 * is what playback goes on with. The queue stays as it is.
 */
export function playTrack(trackId: TrackId, table?: TableKey): void {
  const track = playableTrack(trackId);
  if (!track) return;
  useQueue.setState({ source: sourceFor(trackId, table) });
  startTrack(track);
}

/** Plays a queued track now and takes it out of the queue. */
export function playQueued(key: number): void {
  const entry = useQueue.getState().entries.find((e) => e.key === key);
  const track = entry && playableTrack(entry.trackId);
  if (!track) return;
  removeQueued(key);
  startTrack(track);
}

/** Plays the track at `index` in `source`, and goes on from there. */
function playInSource(source: PlaySource, index: number): void {
  const track = playableTrack(source.ids[index]);
  if (!track) return;
  useQueue.setState({ source: { ...source, index } });
  startTrack(track);
}

/** Jumps to the track at `index` in the list that is playing. */
export function playFromSource(index: number): void {
  const { source } = useQueue.getState();
  if (source) playInSource(source, index);
}

export function playCheckedItem(item: CheckedFile): void {
  needsLoad = false;
  abandonDownload();
  const duration = (item.duration_ms ?? 0) / 1000;
  saveCurrentSetPosition();
  setClockAnchor(0, duration, true);
  usePlayer.setState({
    currentId: null,
    currentSet: null,
    artwork: null,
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
  queueLoad(() => backend.checkPlay(item.id, true));
}

export function playCheckedItemAt(item: CheckedFile, seconds: number): void {
  if (usePlayer.getState().currentCheckId === item.id) {
    seek(seconds);
    return;
  }
  needsLoad = false;
  abandonDownload();
  const duration = (item.duration_ms ?? 0) / 1000;
  const target =
    duration > 0 ? clampTime(seconds, duration) : Math.max(0, seconds);
  saveCurrentSetPosition();
  setClockAnchor(target, duration, true);
  usePlayer.setState({
    currentId: null,
    currentSet: null,
    artwork: null,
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
  queueLoad(async () => {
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
  const track = playableTrack(trackId);
  if (!track) return;
  useQueue.setState({ source: sourceFor(trackId) });
  startTrack(track, seconds);
}

export function togglePlay(): void {
  const {
    currentId,
    currentCheckId,
    currentSet,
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
  if (currentId === null && currentCheckId === null && currentSet === null) {
    // Nothing loaded yet: play the inspected track, or the queue, or the
    // focused row, or the first one.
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
    const queued = nextQueued();
    if (queued) {
      playQueued(queued.key);
      return;
    }
    // Views without a table, such as Vibes, play from the library.
    const key = activeTable() ?? "library";
    const ids = currentVisibleIds(key);
    const target = ui.tables[key].selection.cursor ?? ids[0];
    if (target !== undefined) playTrack(target, key);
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
    if (needsLoad) {
      loadAgain(position);
      return;
    }
    queueForCurrent(() => backend.playerPlay());
  }
}

/** Loads the current item again and plays it from where it was paused. */
function loadAgain(position: number): void {
  const { currentId, currentCheckId, currentSet } = usePlayer.getState();
  if (currentSet) {
    playSet(currentSet, position);
    return;
  }
  if (currentId !== null) {
    const track = useLibrary.getState().tracks.get(currentId);
    if (track) loadCurrentTrack(track);
    return;
  }
  if (currentCheckId !== null) {
    if (currentCheckId === PAST_CHECK_ID) {
      stopUnloaded("Check this file again to play it.");
      return;
    }
    needsLoad = false;
    loadRevision += 1;
    queueLoad(async () => {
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
  // It starts from there once it has arrived or loaded again.
  if (downloading || needsLoad) return;
  queueForCurrent(() => backend.playerSeek(target));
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
 * Plays the next (1) or previous (-1) track, skipping missing files. Next
 * takes from the queue first, then goes on with the list you started from.
 * Previous goes back through that list only. During a queued track, that
 * means the track it came after. During a DJ set, both move by chapter and the
 * queue waits.
 */
export function skip(direction: 1 | -1): void {
  const set = usePlayer.getState().currentSet;
  if (set) {
    const chapters = chaptersOf(set);
    const position = playbackClock().position;
    const chapter =
      direction === 1
        ? chapters.find((entry) => entry.start_sec > position + 0.25)
        : chapters
            .slice()
            .reverse()
            .find((entry) => entry.start_sec < position - 2);
    if (chapter) seek(chapter.start_sec);
    else seekBy(direction === 1 ? 30 : -15);
    return;
  }
  const queued = direction > 0 ? nextQueued() : undefined;
  if (queued) {
    playQueued(queued.key);
    return;
  }
  const { currentId } = usePlayer.getState();
  let { source } = useQueue.getState();
  if (source === null) {
    // Nothing has played from a list yet: start from the focused row.
    const key = activeTable() ?? "library";
    const { cursor } = useUi.getState().tables[key].selection;
    source = tableSource(key, cursor);
  } else if (
    direction < 0 &&
    source.index >= 0 &&
    source.ids[source.index] !== currentId &&
    isPlayable(source.ids[source.index])
  ) {
    playInSource(source, source.index);
    return;
  }
  const target = stepInSource(source, direction);
  if (target !== null) playInSource(source, target);
}

/**
 * Goes on after a track ends. If only queued tracks have played, there is
 * no list to go on with, so playback stops with the queue.
 */
function advance(): void {
  if (nextQueued() || useQueue.getState().source !== null) skip(1);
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
 * queue and the list you started from.
 */
export function handleMediaCommand(command: MediaCommand): void {
  if (doubleTransport?.active()) {
    handleDoubleMediaCommand(doubleTransport, command);
    return;
  }
  const { currentId, currentCheckId, currentSet, playing } =
    usePlayer.getState();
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
      if (currentId !== null || currentCheckId !== null || currentSet !== null)
        seek(command.position_sec);
      break;
  }
}

/** Sends a media command to Quick Double while it has the audio. */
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

/** Starts receiving system media commands. Call once at startup. */
export function subscribeMediaCommands(): void {
  window.addEventListener("pagehide", saveCurrentSetPosition);
  void backend.mediaSubscribe(handleMediaCommand).catch(() => {
    // Media keys are a convenience; playback works without them.
  });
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
