import { create } from "zustand";
import type { DeckMove } from "../bindings/DeckMove";
import type { SkippedMove } from "../bindings/SkippedMove";
import { backend, errorMessage, isCommandError } from "../lib/backend";
import { PlaybackClock, TransportPoller } from "../lib/playbackClock";
import {
  isSkipped,
  loopRange,
  mainSkippable,
  moveKey,
  stepFrom,
  currentStop,
  stopsOf,
  stopTargetSec,
  withoutText,
  type Timing,
} from "../lib/deckCaptions";
import {
  TRANSITION_PRESET_ORDER,
  defaultTransitionConfig,
  rankDeckBCandidates,
  type CandidateFilters,
  type CandidateMatch,
} from "../lib/quickDouble";
import type {
  DeckSide,
  DoubleLiveControls,
  DoublePlan,
  DoublePlaybackState,
  DoublePrepareRequest,
  DoubleSessionSnapshot,
  DoubleStretchMode,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
  TrackId,
} from "../lib/types";
import { clampTime } from "../lib/waveform";
import { loadWaveform, useLibrary } from "./library";
import { ensureMusicMap, refreshChangedMusicMaps } from "./musicMaps";
import {
  pauseForQuickDouble,
  registerDoubleTransport,
  unplayableReason,
  usePlayer,
} from "./player";
import { notify, notifyError } from "./toasts";
import { useUi } from "./ui";

export interface QuickDoubleStore {
  trackAId: TrackId | null;
  trackBId: TrackId | null;
  anchorAId: string | null;
  anchorBId: string | null;
  preRollBars: number;
  postDropBars: 32 | 48;
  stretchMode: DoubleStretchMode;
  transition: DoubleTransitionConfig;
  bassOwner: DeckSide;
  solo: DeckSide | null;
  barOffsetB: number;
  nudgeMs: number;
  /** True while decoding / time-stretching a new pair or anchor off-thread. */
  loading: boolean;
  plan: DoublePlan | null;
  playing: boolean;
  position: number;
  duration: number;
  dropSec: number;
  error: string | null;
  filters: CandidateFilters;
  /** Whether the phone layout's controls sheet is expanded. */
  sheetOpen: boolean;
  /** Whether Tune, with the transition's details, is showing. */
  tuneOpen: boolean;
  /** Whether the deck view takes the candidate list's place. */
  deckOpen: boolean;
  /** Why the deck view couldn't be drawn, which brings the list back. */
  deckFailure: string | null;
  /** The moves the loaded pair's controls make, from Rust. */
  deckMoves: DeckMove[];
  /** Whether Rust has answered for this pair, and why it couldn't. */
  deckMovesLoaded: boolean;
  deckMovesError: string | null;
  /** Whether the deck view has captions, and whether they say why. */
  captionsOn: boolean;
  captionsWhy: boolean;
  /** Whether playing pauses as each move begins. */
  holdAtMoves: boolean;
  /** The stop you stepped to, until you seek some other way. */
  steppedStop: number | null;
  /** The stop whose captions go first: the one a step button went to. */
  focusStop: number | null;
  /** The stop Loop move repeats, if it is on. */
  loopStop: number | null;
  /** Whether the list of moves is showing. */
  movesOpen: boolean;
  /**
   * The move you are listening without, only while Loop move repeats its
   * stop. Nothing saves it.
   */
  without: SkippedMove | null;
  /** What to announce when a move is left out or put back. */
  withoutStatus: string;
}

const NO_FILTERS: CandidateFilters = {
  harmonicOnly: false,
  withinSixPct: false,
  query: "",
};

const initialState: QuickDoubleStore = {
  trackAId: null,
  trackBId: null,
  anchorAId: null,
  anchorBId: null,
  preRollBars: 16,
  postDropBars: 32,
  stretchMode: "master_tempo",
  transition: defaultTransitionConfig("double_drop"),
  bassOwner: "a",
  solo: null,
  barOffsetB: 0,
  nudgeMs: 0,
  loading: false,
  plan: null,
  playing: false,
  position: 0,
  duration: 0,
  dropSec: 0,
  error: null,
  filters: NO_FILTERS,
  sheetOpen: false,
  tuneOpen: false,
  deckOpen: false,
  deckFailure: null,
  deckMoves: [],
  deckMovesLoaded: false,
  deckMovesError: null,
  focusStop: null,
  captionsOn: true,
  captionsWhy: true,
  holdAtMoves: false,
  steppedStop: null,
  loopStop: null,
  movesOpen: false,
  without: null,
  withoutStatus: "",
};

export const useQuickDouble = create<QuickDoubleStore>(() => initialState);

const doubleClock = new PlaybackClock();
let prepareSeq = 0;
let transportSeq = 0;
/** Counts changes to the live controls, so a load knows if it missed one. */
let controlSeq = 0;
/** Whether you paused since the current load began, which stops its autoplay. */
let pausedDuringLoad = false;
/**
 * Whether the engine doesn't hold the double: the library player took it, or
 * was playing when the double was prepared. The engine plays one source at a
 * time, so play has to prepare the double again.
 */
let engineLost = false;

/** Sub-frame interpolated clock for the dual drop-locked `rAF` waveform renderers. */
export function doublePlaybackClock(): { position: number; duration: number } {
  const { position, duration, playing } = useQuickDouble.getState();
  return doubleClock.read({ position, duration, playing });
}

const doublePoller = new TransportPoller(120, () => {
  if (!useQuickDouble.getState().playing) {
    doublePoller.stop();
    return;
  }
  const seq = transportSeq;
  void backend
    .doubleState()
    .then((native) => {
      if (seq === transportSeq && native) {
        applyDoublePlaybackState(native);
      }
    })
    .catch(() => {
      // Ignore transient poll errors.
    });
});

function applyDoublePlaybackState(native: DoublePlaybackState): void {
  if (!native.active && useQuickDouble.getState().plan !== null) {
    // The engine no longer holds the double: keep where it was paused.
    engineLost = true;
    doublePoller.stop();
    // Nothing is playing with a move left out any more.
    restoreFullTransition();
    const position = doublePlaybackClock().position;
    doubleClock.sync(position, useQuickDouble.getState().duration, false);
    useQuickDouble.setState({ playing: false, position, error: native.error });
    return;
  }
  const playing = native.active && native.playing && !native.ended;
  const duration =
    native.duration_sec > 0
      ? native.duration_sec
      : useQuickDouble.getState().duration;
  doubleClock.sync(native.position_sec, duration, playing);
  useQuickDouble.setState({
    playing,
    position: native.position_sec,
    duration,
    dropSec:
      native.drop_sec > 0 ? native.drop_sec : useQuickDouble.getState().dropSec,
    transition: native.transition,
    bassOwner: native.bass_owner,
    solo: native.solo,
    nudgeMs: native.nudge_ms,
    barOffsetB: native.bar_offset_b,
    error: native.error,
  });
  if (playing) doublePoller.start();
  else doublePoller.stop();
}

// Playing a library track or checked file is what stops the double. The
// engine hands over to it, so prepare the double again on the next play.
usePlayer.subscribe((state, prev) => {
  if (!state.playing || prev.playing) return;
  if (useQuickDouble.getState().plan !== null) engineLost = true;
  restoreFullTransition();
  if (useQuickDouble.getState().playing) {
    transportSeq += 1;
    const pos = doublePlaybackClock().position;
    doublePoller.stop();
    doubleClock.sync(pos, useQuickDouble.getState().duration, false);
    useQuickDouble.setState({ playing: false, position: pos });
    // A track still downloading from a paired desktop hasn't replaced the
    // double in the engine yet.
    void backend.doublePause().catch(() => {});
  }
});

export function resetQuickDouble(): void {
  controlsSent = null;
  engineLost = false;
  prepareSeq += 1;
  transportSeq += 1;
  doublePoller.stop();
  doubleClock.reset();
  useQuickDouble.setState(initialState, true);
}

/** Expands or collapses the controls sheet in the phone layout. */
export function setDoubleSheetOpen(open: boolean): void {
  useQuickDouble.setState({ sheetOpen: open });
}

export function toggleTune(): void {
  useQuickDouble.setState((s) => ({ tuneOpen: !s.tuneOpen }));
}

export function toggleDeck(): void {
  restoreFullTransition();
  useQuickDouble.setState((s) => ({
    deckOpen: !s.deckOpen,
    deckFailure: null,
    steppedStop: null,
    focusStop: null,
    loopStop: null,
    movesOpen: false,
  }));
}

export function toggleCaptions(): void {
  useQuickDouble.setState((s) => ({ captionsOn: !s.captionsOn }));
}

export function toggleCaptionsWhy(): void {
  useQuickDouble.setState((s) => ({ captionsWhy: !s.captionsWhy }));
}

export function toggleHoldAtMoves(): void {
  useQuickDouble.setState((s) => ({ holdAtMoves: !s.holdAtMoves }));
}

export function setMovesOpen(movesOpen: boolean): void {
  useQuickDouble.setState({ movesOpen });
}

/** Puts a move that was left out back, so the whole transition plays. */
export function restoreFullTransition(): void {
  if (useQuickDouble.getState().without === null) return;
  useQuickDouble.setState({
    withoutStatus: "Full transition, with every move.",
  });
  pushLiveControls({ ...currentControls(), without: null });
}

/**
 * Hears the transition without move `index`, looping its stop, or with it
 * again in the same loop.
 */
export function toggleWithout(index: number): void {
  const now = stepping();
  const move = now?.s.deckMoves[index];
  if (!now || !move) return;
  if (isSkipped(move, now.s.without)) {
    restoreFullTransition();
    return;
  }
  const text = withoutText(move, now.s.deckMoves);
  const stop = now.stops.findIndex((s) => s.moves.includes(index));
  if (!text || stop < 0 || now.s.loading) return;
  const { start, end } = loopRange(now.stops[stop], now.timing);
  // The engine works the move out on the pair it holds, so load it first.
  if (engineLost) {
    void reloadThenLeaveOut(move, start);
    return;
  }
  const looping = now.s.loopStop === stop;
  useQuickDouble.setState({
    loopStop: stop,
    steppedStop: stop,
    focusStop: stop,
    // The words say what to listen for.
    captionsOn: true,
    withoutStatus: `${text.what}. ${text.listen}`,
  });
  pushLiveControls({
    ...currentControls(),
    without: { kind: move.kind, deck: move.deck, nth: move.nth },
  });
  if (!looping || now.position < start || now.position >= end) {
    seekWithin(start);
  }
  if (!useQuickDouble.getState().playing) toggleDoublePlay();
}

/**
 * Prepares the double again, then leaves `move` out if you are still asking
 * about it: the same move of the same pair and transition, in Quick Double.
 */
async function reloadThenLeaveOut(
  move: DeckMove,
  position: number,
): Promise<void> {
  const asked = () => {
    const s = useQuickDouble.getState();
    // The engine echoes the settings back as `f32`, in its own key order.
    const transition = Object.entries(s.transition)
      .map(([key, value]) => [
        key,
        typeof value === "number" ? Math.fround(value) : value,
      ])
      .sort();
    return JSON.stringify([s.trackAId, s.trackBId, transition, s.bassOwner]);
  };
  const before = asked();
  await pauseForQuickDouble();
  await resumeLostDouble(position);
  if (engineLost || asked() !== before) return;
  if (useUi.getState().view !== "double") return;
  const moves = useQuickDouble.getState().deckMoves;
  const index = moves.findIndex((m) =>
    isSkipped(m, { kind: move.kind, deck: move.deck, nth: move.nth }),
  );
  if (index >= 0 && useQuickDouble.getState().without === null) {
    toggleWithout(index);
  }
}

/**
 * Leaves out the current stop's most instructive move, or puts the one left
 * out back.
 */
export function toggleWithoutCurrent(): void {
  const now = stepping();
  if (!now) return;
  if (now.s.without !== null) {
    restoreFullTransition();
    return;
  }
  const stop =
    now.stops[
      Math.max(
        0,
        currentStop(
          now.stops,
          now.timing,
          now.position,
          now.s.steppedStop,
          now.s.loopStop,
        ),
      )
    ];
  const index = mainSkippable(now.s.deckMoves, stop);
  if (index !== null) toggleWithout(index);
}

/** New moves end a loop: it was around a move that may be gone. */
export function setDeckMoves(deckMoves: DeckMove[]): void {
  const key = (moves: DeckMove[]) =>
    moves.map((m) => `${moveKey(m)}@${m.start_bar}-${m.end_bar}`).join();
  const loaded = { deckMoves, deckMovesLoaded: true, deckMovesError: null };
  if (key(deckMoves) === key(useQuickDouble.getState().deckMoves)) {
    useQuickDouble.setState(loaded);
    return;
  }
  restoreFullTransition();
  useQuickDouble.setState({
    ...loaded,
    steppedStop: null,
    focusStop: null,
    loopStop: null,
  });
}

/** The moves couldn't be listed, which is not the same as there being none. */
export function setDeckMovesError(message: string): void {
  setDeckMoves([]);
  useQuickDouble.setState({ deckMovesError: message });
}

/** The loaded pair's timing, for captions and stepping. */
export function doubleTiming(plan: DoublePlan): Timing {
  return {
    dropSec: plan.drop_timeline_sec,
    barSec: plan.bar_duration_sec,
    durationSec: plan.timeline_duration_sec,
  };
}

/**
 * What stepping works on while the deck view is open: its stops, the timing,
 * and where playback is.
 */
function stepping() {
  const s = useQuickDouble.getState();
  if (!s.plan || !s.deckOpen) return null;
  const stops = stopsOf(s.deckMoves);
  if (stops.length === 0) return null;
  const position = s.playing ? doublePlaybackClock().position : s.position;
  return { s, stops, timing: doubleTiming(s.plan), position };
}

/** Jumps to a bar before stop `index`, keeping a loop going around it. */
export function goToStop(index: number): void {
  const now = stepping();
  if (!now || index < 0 || index >= now.stops.length) return;
  const skipped = now.s.deckMoves.findIndex((m) => isSkipped(m, now.s.without));
  if (skipped >= 0 && !now.stops[index].moves.includes(skipped)) {
    restoreFullTransition();
  }
  useQuickDouble.setState({
    steppedStop: index,
    focusStop: index,
    loopStop: now.s.loopStop === null ? null : index,
  });
  seekWithin(stopTargetSec(now.stops[index], now.timing));
}

/** Previous (`-1`) or next (`1`) move. Does nothing at either end. */
export function stepMove(direction: 1 | -1): void {
  const now = stepping();
  if (!now) return;
  const index = stepFrom(
    now.stops,
    now.timing,
    now.position,
    now.s.steppedStop,
    direction,
    now.s.loopStop,
  );
  if (index !== null) goToStop(index);
}

/** Repeats the current move with a bar of context, or stops repeating it. */
export function toggleLoopMove(): void {
  const now = stepping();
  if (!now) return;
  if (now.s.loopStop !== null) {
    restoreFullTransition();
    useQuickDouble.setState({ loopStop: null });
    return;
  }
  const index = Math.max(
    0,
    currentStop(now.stops, now.timing, now.position, now.s.steppedStop),
  );
  useQuickDouble.setState({ loopStop: index, steppedStop: index });
  const { start, end } = loopRange(now.stops[index], now.timing);
  if (now.position < start || now.position >= end) seekWithin(start);
}

export function setDeckFailure(deckFailure: string | null): void {
  if (deckFailure !== null) restoreFullTransition();
  useQuickDouble.setState({ deckFailure });
}

export function setCandidateFilters(patch: Partial<CandidateFilters>): void {
  useQuickDouble.setState((s) => ({
    filters: { ...s.filters, ...patch },
  }));
}

/** Ranked Deck B candidates for a Deck A track. */
function candidatesForDeckA(
  trackAId: TrackId,
  filters: CandidateFilters,
): CandidateMatch[] {
  const lib = useLibrary.getState();
  const trackA = lib.tracks.get(trackAId);
  if (!trackA) return [];
  const plan = useQuickDouble.getState().plan;
  const resolvedBpmA =
    plan && plan.deck_a.track_id === trackAId ? plan.deck_a.bpm : null;
  return rankDeckBCandidates(
    trackA,
    lib.tracks,
    lib.order,
    lib.music,
    filters,
    resolvedBpmA,
    lib.vibes,
  );
}

/**
 * The track to pair with one that has no partner yet: its best match, whatever
 * the candidate list's filters say, or any other playable track. Says so and
 * returns null when there is none.
 */
export function findPartner(trackId: TrackId): TrackId | null {
  const partner =
    candidatesForDeckA(trackId, NO_FILTERS)[0]?.track.id ??
    useLibrary
      .getState()
      .order.find((id) => id !== trackId && unplayableReason(id) === null) ??
    null;
  if (partner === null) {
    notify("Quick Double needs at least two playable tracks in your library.");
  }
  return partner;
}

interface PrepareOverrides {
  anchorAId?: string | null;
  anchorBId?: string | null;
  postDropBars?: 32 | 48;
  stretchMode?: DoubleStretchMode;
  transition?: DoubleTransitionConfig;
  bassOwner?: DeckSide;
  barOffsetB?: number;
  nudgeMs?: number | null;
  autoplay?: boolean;
}

/** How often to prepare again after a library track change interrupted it. */
const SUPERSEDED_RETRIES = 3;

/** Prepares a pair, trying again when a library track change superseded it. */
async function prepareDouble(
  request: DoublePrepareRequest,
  current: () => boolean,
): Promise<DoubleSessionSnapshot> {
  for (let retries = SUPERSEDED_RETRIES; ; retries -= 1) {
    try {
      return await backend.doublePrepare({
        ...request,
        autoplay: request.autoplay && !usePlayer.getState().playing,
      });
    } catch (error) {
      const superseded = isCommandError(error) && error.code === "superseded";
      if (!superseded || retries === 0 || !current()) throw error;
    }
  }
}

/**
 * Shows the pair in `plan` again after another one failed to load, in the
 * state the engine has it in.
 */
async function restoreDouble(plan: DoublePlan): Promise<void> {
  useQuickDouble.setState({
    // A new copy, so the deck view lists this pair's moves again.
    plan: { ...plan },
    trackAId: plan.deck_a.track_id,
    trackBId: plan.deck_b.track_id,
    anchorAId: plan.deck_a.selected_anchor_id,
    anchorBId: plan.deck_b.selected_anchor_id,
    postDropBars: plan.post_drop_bars === 48 ? 48 : 32,
    stretchMode: plan.stretch_mode,
    transition: plan.transition,
    bassOwner: plan.bass_owner,
    nudgeMs: plan.nudge_ms,
    barOffsetB: plan.bar_offset_b,
    loading: false,
  });
  const seq = ++transportSeq;
  const native = await backend.doubleState().catch(() => null);
  if (seq !== transportSeq) return;
  if (native) {
    engineLost = !native.active;
    applyDoublePlaybackState(native);
  } else {
    useQuickDouble.setState({ playing: false });
  }
}

/** Prepares and loads a Track A + Track B pair into Quick Double. */
export async function loadDoublePair(
  trackAId: TrackId,
  trackBId: TrackId,
  overrides: PrepareOverrides = {},
): Promise<void> {
  if (trackAId === trackBId) {
    notify("Choose two different tracks for Deck A and Deck B.");
    return;
  }
  for (const id of [trackAId, trackBId]) {
    const reason = unplayableReason(id);
    if (reason) {
      notifyError(reason);
      return;
    }
  }

  // Before loading begins, so the pair you have gets its move back even if
  // the new one fails.
  restoreFullTransition();

  const prev = useQuickDouble.getState();
  const sameA = prev.trackAId === trackAId;
  const sameB = prev.trackBId === trackBId;
  const anchorAId =
    overrides.anchorAId !== undefined
      ? overrides.anchorAId
      : sameA
        ? prev.anchorAId
        : null;
  const anchorBId =
    overrides.anchorBId !== undefined
      ? overrides.anchorBId
      : sameB
        ? prev.anchorBId
        : null;
  const postDropBars = overrides.postDropBars ?? prev.postDropBars;
  const stretchMode = overrides.stretchMode ?? prev.stretchMode;
  const transition = overrides.transition ?? prev.transition;
  const bassOwner = overrides.bassOwner ?? prev.bassOwner;
  const barOffsetB =
    overrides.barOffsetB !== undefined
      ? overrides.barOffsetB
      : sameB
        ? prev.barOffsetB
        : 0;
  const nudgeMs =
    overrides.nudgeMs !== undefined
      ? overrides.nudgeMs
      : sameA &&
          sameB &&
          anchorAId === prev.anchorAId &&
          anchorBId === prev.anchorBId
        ? prev.nudgeMs
        : null;
  // Loading decks isn't pressing play: a library track that is playing
  // carries on, and the engine keeps it until you play the double.
  const libraryPlaying = usePlayer.getState().playing;
  const autoplay = !libraryPlaying && (overrides.autoplay ?? true);
  if (!libraryPlaying) void pauseForQuickDouble();
  engineLost = libraryPlaying;

  // Warm waveforms and existing music maps in parallel with audio preparation.
  void loadWaveform(trackAId);
  void loadWaveform(trackBId);
  const libMusic = useLibrary.getState().music;
  if (libMusic.has(trackAId)) void ensureMusicMap(trackAId);
  if (libMusic.has(trackBId)) void ensureMusicMap(trackBId);

  const seq = ++prepareSeq;
  const prepareControlSeq = controlSeq;
  transportSeq += 1;
  pausedDuringLoad = false;
  doublePoller.stop();
  useQuickDouble.setState({
    trackAId,
    trackBId,
    anchorAId,
    anchorBId,
    postDropBars,
    stretchMode,
    transition,
    bassOwner,
    solo: null,
    barOffsetB,
    loading: true,
    error: null,
    steppedStop: null,
    focusStop: null,
    loopStop: null,
    // Another pair's moves say nothing about this one.
    ...(sameA && sameB
      ? {}
      : { deckMoves: [], deckMovesLoaded: false, deckMovesError: null }),
  });

  try {
    const snapshot = await prepareDouble(
      {
        track_a: trackAId,
        track_b: trackBId,
        anchor_a_id: anchorAId,
        anchor_b_id: anchorBId,
        pre_roll_bars: prev.preRollBars,
        post_drop_bars: postDropBars,
        transition,
        bass_owner: bassOwner,
        stretch_mode: stretchMode,
        bar_offset_b: barOffsetB,
        nudge_ms: nudgeMs,
        autoplay,
      },
      () => seq === prepareSeq,
    );
    // Preparing may have analyzed a deck with Music Understanding or fetched
    // a paired desktop's map for either deck.
    if (snapshot.plan.deck_a.has_music_map) void ensureMusicMap(trackAId);
    if (snapshot.plan.deck_b.has_music_map) void ensureMusicMap(trackBId);
    void refreshChangedMusicMaps();
    if (seq !== prepareSeq) return;
    const controlsChangedDuringLoad = controlSeq !== prepareControlSeq;
    // Answers to transport commands sent before now are about the old pair.
    transportSeq += 1;
    const latest = useQuickDouble.getState();
    useQuickDouble.setState({
      loading: false,
      plan: snapshot.plan,
      anchorAId: snapshot.plan.deck_a.selected_anchor_id,
      anchorBId: snapshot.plan.deck_b.selected_anchor_id,
      nudgeMs: controlsChangedDuringLoad
        ? latest.nudgeMs
        : snapshot.plan.nudge_ms,
      barOffsetB: controlsChangedDuringLoad
        ? latest.barOffsetB
        : snapshot.plan.bar_offset_b,
      dropSec: snapshot.plan.drop_timeline_sec,
      duration: snapshot.plan.timeline_duration_sec,
    });
    const libraryStarted = usePlayer.getState().playing;
    engineLost = !snapshot.state.active || libraryStarted;
    // Pausing the library during the load let the double take the engine.
    if (snapshot.state.active && !libraryStarted) void pauseForQuickDouble();
    if (engineLost) {
      doubleClock.sync(
        snapshot.state.position_sec,
        snapshot.plan.timeline_duration_sec,
        false,
      );
      useQuickDouble.setState({
        playing: false,
        position: snapshot.state.position_sec,
      });
    } else {
      applyDoublePlaybackState(snapshot.state);
    }
    if (controlsChangedDuringLoad) {
      pushLiveControls({
        transition: latest.transition,
        bass_owner: latest.bassOwner,
        solo: latest.solo,
        nudge_ms: latest.nudgeMs,
        bar_offset_b: latest.barOffsetB,
        without: null,
      });
    }
    if (pausedDuringLoad && useQuickDouble.getState().playing) {
      toggleDoublePlay();
    }
  } catch (err) {
    if (seq !== prepareSeq) return;
    const msg = errorMessage(err);
    const { plan } = useQuickDouble.getState();
    if (plan) {
      await restoreDouble(plan);
      if (seq !== prepareSeq) return;
      useQuickDouble.setState({ error: msg });
    } else {
      useQuickDouble.setState({ loading: false, playing: false, error: msg });
    }
    notifyError(`Couldn't prepare Quick Double: ${msg}`);
  }
}

/** Loads two tracks from the start, keeping no anchor, bar shift or nudge. */
export function loadNewPair(
  trackAId: TrackId,
  trackBId: TrackId,
  autoplay: boolean,
): void {
  void loadDoublePair(trackAId, trackBId, {
    anchorAId: null,
    anchorBId: null,
    barOffsetB: 0,
    nudgeMs: null,
    autoplay,
  });
}

/** The last controls sent, while the engine hasn't answered. */
let controlsSent: Promise<void> | null = null;

/** Sends controls one at a time, so they can't arrive out of order. */
function sendControls(next: DoubleLiveControls): Promise<DoublePlaybackState> {
  const send = () => backend.doubleSetControls(next);
  const call = controlsSent ? controlsSent.then(send) : send();
  const done = call.then(
    () => {},
    () => {},
  );
  controlsSent = done;
  void done.then(() => {
    if (controlsSent === done) controlsSent = null;
  });
  return call;
}

function pushLiveControls(requested: DoubleLiveControls): void {
  const seq = ++transportSeq;
  const control = ++controlSeq;
  const was = useQuickDouble.getState();
  // A move is left out of one transition: changing it plays all of it.
  const changed =
    was.without !== null &&
    requested.without !== null &&
    (requested.transition !== was.transition ||
      requested.bass_owner !== was.bassOwner ||
      requested.solo !== was.solo);
  const next = changed ? { ...requested, without: null } : requested;
  if (changed) {
    useQuickDouble.setState({
      withoutStatus: "Full transition, with every move.",
    });
  }
  useQuickDouble.setState((s) => ({
    without: next.without,
    transition: next.transition,
    bassOwner: next.bass_owner,
    solo: next.solo,
    nudgeMs: next.nudge_ms,
    barOffsetB: next.bar_offset_b,
    plan: s.plan
      ? {
          ...s.plan,
          transition: next.transition,
          bass_owner: next.bass_owner,
          nudge_ms: next.nudge_ms,
          bar_offset_b: next.bar_offset_b,
        }
      : null,
  }));
  const current = useQuickDouble.getState();
  if (!current.plan || current.loading) return;
  void sendControls(next)
    .then((state) => {
      if (seq === transportSeq) applyDoublePlaybackState(state);
      // The engine doesn't make that move, so say you hear all of them.
      if (
        control === controlSeq &&
        next.without !== null &&
        state.active &&
        state.without === null
      ) {
        useQuickDouble.setState({
          without: null,
          withoutStatus:
            "That move isn't in this transition, so you hear all of it.",
        });
      }
    })
    .catch((err) => {
      if (seq === transportSeq) {
        useQuickDouble.setState({ error: errorMessage(err) });
      }
    });
}

function currentControls(): DoubleLiveControls {
  const s = useQuickDouble.getState();
  return {
    transition: s.transition,
    bass_owner: s.bassOwner,
    solo: s.solo,
    nudge_ms: s.nudgeMs,
    bar_offset_b: s.barOffsetB,
    without: s.without,
  };
}

export function flipBassOwner(): void {
  const cur = currentControls();
  pushLiveControls({
    ...cur,
    bass_owner: cur.bass_owner === "a" ? "b" : "a",
  });
}

export function toggleDeckSolo(side: DeckSide): void {
  const cur = currentControls();
  pushLiveControls({
    ...cur,
    solo: cur.solo === side ? null : side,
  });
}

export function setTransitionPreset(preset: DoubleTransitionPreset): void {
  const cur = currentControls();
  pushLiveControls({
    ...cur,
    transition: {
      ...defaultTransitionConfig(preset),
      vocal_ducking: cur.transition.vocal_ducking,
    },
  });
}

export function cycleTransitionPreset(): void {
  const cur = currentControls();
  const idx = TRANSITION_PRESET_ORDER.indexOf(cur.transition.preset);
  const next =
    TRANSITION_PRESET_ORDER[(idx + 1) % TRANSITION_PRESET_ORDER.length];
  setTransitionPreset(next);
}

export function patchTransition(patch: Partial<DoubleTransitionConfig>): void {
  const cur = currentControls();
  pushLiveControls({
    ...cur,
    transition: {
      ...cur.transition,
      ...patch,
    },
  });
}

export function toggleVocalDucking(): void {
  const cur = currentControls();
  patchTransition({ vocal_ducking: !cur.transition.vocal_ducking });
}

export function resetTransitionToPreset(): void {
  const cur = currentControls();
  pushLiveControls({
    ...cur,
    transition: {
      ...defaultTransitionConfig(cur.transition.preset),
      vocal_ducking: cur.transition.vocal_ducking,
    },
  });
}

export function nudgeDeckB(deltaMs: number): void {
  const cur = currentControls();
  const clamped = Math.max(
    -150,
    Math.min(150, Math.round((cur.nudge_ms + deltaMs) * 10) / 10),
  );
  pushLiveControls({ ...cur, nudge_ms: clamped });
}

export function resetDeckBNudge(): void {
  const auto = useQuickDouble.getState().plan?.auto_micro_offset_ms ?? 0;
  const cur = currentControls();
  pushLiveControls({ ...cur, nudge_ms: auto });
}

export function shiftDeckBBars(deltaBars: number): void {
  const cur = currentControls();
  const clamped = Math.max(-8, Math.min(8, cur.bar_offset_b + deltaBars));
  pushLiveControls({ ...cur, bar_offset_b: clamped });
}

export function resetDeckBBars(): void {
  const cur = currentControls();
  pushLiveControls({ ...cur, bar_offset_b: 0 });
}

export function toggleDoublePlay(): void {
  const s = useQuickDouble.getState();
  if (!s.plan) {
    const { trackAId, trackBId } = s;
    if (trackAId !== null && trackBId !== null && !s.loading) {
      void pauseForQuickDouble().then(() =>
        loadDoublePair(trackAId, trackBId, { autoplay: true }),
      );
    }
    return;
  }
  if (engineLost && !s.playing) {
    void pauseForQuickDouble().then(() => resumeLostDouble(s.position));
    return;
  }
  const seq = ++transportSeq;
  pausedDuringLoad = s.playing;
  if (s.playing) {
    const pos = doublePlaybackClock().position;
    doublePoller.stop();
    doubleClock.sync(pos, s.duration, false);
    useQuickDouble.setState({ playing: false, position: pos });
    void backend
      .doublePause()
      .then((native) => {
        if (seq === transportSeq) applyDoublePlaybackState(native);
      })
      .catch((err) => {
        if (seq === transportSeq) {
          doublePoller.stop();
          useQuickDouble.setState({
            playing: false,
            error: errorMessage(err),
          });
        }
      });
  } else {
    void pauseForQuickDouble();
    doubleClock.sync(s.position, s.duration, true);
    useQuickDouble.setState({ playing: true, error: null });
    doublePoller.start();
    void backend
      .doublePlay()
      .then((native) => {
        if (seq === transportSeq) applyDoublePlaybackState(native);
      })
      .catch((err) => {
        if (seq === transportSeq) {
          doublePoller.stop();
          doubleClock.sync(s.position, s.duration, false);
          useQuickDouble.setState({
            playing: false,
            error: errorMessage(err),
          });
        }
      });
  }
}

/**
 * Prepares the double again after the library player took the engine, and
 * plays it from where it was paused. Deck analysis is cached, so this only
 * repeats the time-stretch.
 */
async function resumeLostDouble(position: number): Promise<void> {
  const { trackAId, trackBId } = useQuickDouble.getState();
  if (trackAId === null || trackBId === null) return;
  await loadDoublePair(trackAId, trackBId, { autoplay: false });
  const s = useQuickDouble.getState();
  if (!s.plan || s.error !== null || engineLost) return;
  if (position > 0) seekDouble(position);
  toggleDoublePlay();
}

/** Seeks by hand, which leaves a loop and forgets the move stepped to. */
export function seekDouble(seconds: number): void {
  restoreFullTransition();
  useQuickDouble.setState({
    steppedStop: null,
    focusStop: null,
    loopStop: null,
  });
  seekWithin(seconds);
}

/**
 * Stops playback at `seconds`: the pause first, then the seek, so the engine
 * can't take them the other way round.
 */
export async function pauseDoubleAt(seconds: number): Promise<void> {
  const s = useQuickDouble.getState();
  if (!s.plan) return;
  const seq = ++transportSeq;
  const target = clampTime(seconds, s.duration);
  doublePoller.stop();
  doubleClock.sync(target, s.duration, false);
  useQuickDouble.setState({ playing: false, position: target });
  try {
    await backend.doublePause();
    // Something else was asked for meanwhile, such as Play.
    if (seq !== transportSeq) return;
    const native = await backend.doubleSeek(target);
    if (seq === transportSeq) applyDoublePlaybackState(native);
  } catch (err) {
    if (seq === transportSeq) {
      useQuickDouble.setState({ error: errorMessage(err) });
    }
  }
}

/** Seeks for stepping or looping, which stay as they are. */
export function seekWithin(seconds: number): void {
  const s = useQuickDouble.getState();
  if (!s.plan) return;
  const target = clampTime(seconds, s.duration);
  doubleClock.sync(target, s.duration, s.playing);
  useQuickDouble.setState({ position: target });
  // Play prepares the double again and starts from here.
  if (engineLost) return;
  const seq = ++transportSeq;
  void backend
    .doubleSeek(target)
    .then((native) => {
      if (seq === transportSeq) applyDoublePlaybackState(native);
    })
    .catch((err) => {
      if (seq === transportSeq) {
        useQuickDouble.setState({ error: errorMessage(err) });
      }
    });
}

export function seekDoubleBy(deltaSec: number): void {
  seekDouble(doublePlaybackClock().position + deltaSec);
}

/** Jumps `barsBeforeDrop` bars before the drop (`0` jumps straight to the drop downbeat). */
export function jumpDoublePreRoll(barsBeforeDrop = 8): void {
  const plan = useQuickDouble.getState().plan;
  if (!plan) return;
  const target = Math.max(
    0,
    plan.drop_timeline_sec - barsBeforeDrop * plan.bar_duration_sec,
  );
  seekDouble(target);
}

export function selectDeckAnchor(side: DeckSide, anchorId: string): void {
  const s = useQuickDouble.getState();
  if (s.trackAId === null || s.trackBId === null) return;
  void loadDoublePair(s.trackAId, s.trackBId, {
    anchorAId: side === "a" ? anchorId : s.anchorAId,
    anchorBId: side === "b" ? anchorId : s.anchorBId,
    nudgeMs: null,
    autoplay: s.playing,
  });
}

export function setDoubleStretchMode(mode: DoubleStretchMode): void {
  const s = useQuickDouble.getState();
  useQuickDouble.setState({ stretchMode: mode });
  if (s.trackAId !== null && s.trackBId !== null) {
    void loadDoublePair(s.trackAId, s.trackBId, {
      stretchMode: mode,
      autoplay: s.playing,
    });
  }
}

/** Switches between Master Tempo and Repitch. */
export function toggleStretchMode(): void {
  setDoubleStretchMode(
    useQuickDouble.getState().stretchMode === "master_tempo"
      ? "repitch"
      : "master_tempo",
  );
}

export function setDoublePostDropBars(bars: 32 | 48): void {
  const s = useQuickDouble.getState();
  useQuickDouble.setState({ postDropBars: bars });
  if (s.trackAId !== null && s.trackBId !== null) {
    void loadDoublePair(s.trackAId, s.trackBId, {
      postDropBars: bars,
      autoplay: s.playing,
    });
  }
}

export function swapDoubleDecks(): void {
  const s = useQuickDouble.getState();
  if (s.trackAId === null || s.trackBId === null) return;
  void loadDoublePair(s.trackBId, s.trackAId, {
    anchorAId: s.anchorBId,
    anchorBId: s.anchorAId,
    bassOwner: s.bassOwner === "a" ? "b" : "a",
    barOffsetB: -s.barOffsetB,
    nudgeMs: null,
    autoplay: s.playing,
  });
}

/** Replaces Deck A or Deck B with `trackId`, swapping decks if it is already loaded on the other side. */
export function replaceQuickDoubleDeck(
  side: DeckSide,
  trackId: TrackId,
  autoplay = true,
): void {
  const s = useQuickDouble.getState();
  if (side === "a") {
    if (s.trackAId === trackId) return;
    if (s.trackBId === trackId) {
      swapDoubleDecks();
      return;
    }
    const other = s.trackBId ?? findPartner(trackId);
    if (other === null) return;
    void loadDoublePair(trackId, other, {
      anchorAId: null,
      barOffsetB: 0,
      nudgeMs: null,
      autoplay,
    });
    return;
  }

  if (s.trackBId === trackId) return;
  if (s.trackAId === trackId) {
    swapDoubleDecks();
    return;
  }
  const other = s.trackAId ?? findPartner(trackId);
  if (other === null) return;
  void loadDoublePair(other, trackId, {
    anchorBId: null,
    barOffsetB: 0,
    nudgeMs: null,
    autoplay,
  });
}

/** Steps Deck B to the next (+1) or previous (-1) candidate in the ranked candidate list. */
export function stepCandidateB(direction: 1 | -1): void {
  const s = useQuickDouble.getState();
  if (s.trackAId === null) return;
  const candidates = candidatesForDeckA(s.trackAId, s.filters);
  if (candidates.length === 0) return;
  const currentIdx =
    s.trackBId === null
      ? -1
      : candidates.findIndex((c) => c.track.id === s.trackBId);
  let nextIdx: number;
  if (currentIdx < 0) {
    nextIdx = direction > 0 ? 0 : candidates.length - 1;
  } else {
    nextIdx = Math.max(
      0,
      Math.min(candidates.length - 1, currentIdx + direction),
    );
  }
  const next = candidates[nextIdx];
  if (next && next.track.id !== s.trackBId) {
    void loadDoublePair(s.trackAId, next.track.id, {
      anchorBId: null,
      barOffsetB: 0,
      nudgeMs: null,
      autoplay: true,
    });
  }
}

// Leaving Quick Double plays the whole transition again.
useUi.subscribe((state, prev) => {
  if (state.view !== "double" && prev.view === "double") {
    restoreFullTransition();
  }
});

registerDoubleTransport({
  // Media keys follow what you can hear, then whatever the engine holds (as
  // Now Playing does), then the screen you are on.
  active: () => {
    const double = useQuickDouble.getState();
    const player = usePlayer.getState();
    if (double.playing) return true;
    if (player.playing) return false;
    if (double.plan !== null && !engineLost) return true;
    return useUi.getState().view === "double" && player.source === null;
  },
  playing: () => useQuickDouble.getState().playing,
  togglePlay: toggleDoublePlay,
  seek: seekDouble,
  step: stepCandidateB,
});
