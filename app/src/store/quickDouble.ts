import { create } from "zustand";
import { backend, errorMessage, isCommandError } from "../lib/backend";
import { PlaybackClock, TransportPoller } from "../lib/playbackClock";
import type { Snap } from "../lib/pointGrid";
import {
  TRANSITION_PRESET_ORDER,
  bassDeck,
  defaultTransitionConfig,
  rankDeckBCandidates,
  transitionWindowBars,
  withPreset,
  type CandidateFilters,
  type CandidateMatch,
} from "../lib/quickDouble";
import type {
  BlockId,
  DeckSide,
  DoubleLiveControls,
  DoublePlan,
  DoublePlaybackState,
  DoublePrepareRequest,
  DoubleSessionSnapshot,
  DoubleStretchMode,
  DoubleTransitionConfig,
  DoubleTransitionPreset,
  SetPlanId,
  TrackId,
  TransitionId,
} from "../lib/types";
import { clampTime } from "../lib/waveform";
import { confirmAction } from "./confirm";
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

/** The parts of the setup that saving keeps. */
export interface Setup {
  anchorAId: string | null;
  anchorBId: string | null;
  transition: DoubleTransitionConfig;
  bassOwner: DeckSide;
  stretchMode: DoubleStretchMode;
  barOffsetB: number;
  nudgeMs: number;
  postDropBars: 32 | 48;
}

/** Where the editor was opened from, to go back to. */
export type Origin =
  | { kind: "block"; id: BlockId; index: number }
  | { kind: "plan"; id: SetPlanId };

export interface Work {
  a: TrackId;
  b: TrackId;
  /** The saved transition that saving updates. */
  editing: TransitionId | null;
  origin: Origin | null;
  /** The setup as it was opened or last saved. */
  baseline: Setup;
}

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
  /** What a point chosen in a track's overview moves to. */
  snap: Snap;
  /** What is being worked on, for the pair it was made for. */
  work: Work | null;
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
  snap: "bar",
  work: null,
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

export function currentSetup(s: QuickDoubleStore): Setup {
  return {
    anchorAId: s.anchorAId,
    anchorBId: s.anchorBId,
    transition: s.transition,
    bassOwner: s.bassOwner,
    stretchMode: s.stretchMode,
    barOffsetB: s.barOffsetB,
    nudgeMs: s.nudgeMs,
    postDropBars: s.postDropBars,
  };
}

/** `setup` with the tracks trading places, as Swap does it. */
function swapped(setup: Setup): Setup {
  return {
    ...setup,
    anchorAId: setup.anchorBId,
    anchorBId: setup.anchorAId,
    bassOwner: setup.bassOwner === "a" ? "b" : "a",
    barOffsetB: -setup.barOffsetB || 0,
    nudgeMs: -setup.nudgeMs || 0,
  };
}

/** Whether `work` was made for the loaded pair, either way round. */
function workFor(s: QuickDoubleStore): "same" | "swapped" | null {
  const { work } = s;
  if (work?.a === s.trackAId && work?.b === s.trackBId) return "same";
  if (work?.a === s.trackBId && work?.b === s.trackAId) return "swapped";
  return null;
}

const sameFields = <T extends object>(a: T, b: T) =>
  (Object.keys(a) as (keyof T)[]).every((key) => a[key] === b[key]);

/**
 * Whether a transition opened from a block, or saved before, has changes that
 * loading another one would lose. A pair you are only trying out never does.
 */
export function hasUnsavedChanges(s: QuickDoubleStore): boolean {
  const { work } = s;
  const way = workFor(s);
  if (!work || !way) return false;
  if (work.editing === null && work.origin === null) return false;
  const current = currentSetup(s);
  const { transition, ...rest } = way === "same" ? current : swapped(current);
  const { transition: saved, ...before } = work.baseline;
  return !sameFields(rest, before) || !sameFields(transition, saved);
}

/** Asks before unsaved changes are thrown away. */
export function confirmDiscard(): Promise<boolean> {
  if (!hasUnsavedChanges(useQuickDouble.getState())) {
    return Promise.resolve(true);
  }
  return confirmAction({
    title: "Discard your changes to this transition?",
    body: "You haven't saved them. Choose Cancel to go back and save.",
    confirmLabel: "Discard changes",
    danger: true,
  });
}

/** Notes what is loaded now as opened or saved. */
export function keepWork(
  editing: TransitionId | null,
  origin: Origin | null,
): void {
  const s = useQuickDouble.getState();
  if (s.trackAId === null || s.trackBId === null) return;
  useQuickDouble.setState({
    work: {
      a: s.trackAId,
      b: s.trackBId,
      editing,
      origin,
      baseline: currentSetup(s),
    },
  });
}

export function setSnap(snap: Snap): void {
  useQuickDouble.setState({ snap });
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
  /** Set once you agreed to lose unsaved changes. */
  discard?: boolean;
  /** The loaded tracks trading places, which loses nothing. */
  swap?: boolean;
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
async function restoreDouble(
  plan: DoublePlan,
  postDropBars: 32 | 48,
): Promise<void> {
  useQuickDouble.setState({
    trackAId: plan.deck_a.track_id,
    trackBId: plan.deck_b.track_id,
    anchorAId: plan.deck_a.selected_anchor_id,
    anchorBId: plan.deck_b.selected_anchor_id,
    // A long window decodes more than you chose to listen to.
    postDropBars,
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

  const prev = useQuickDouble.getState();
  const sameA = prev.trackAId === trackAId;
  const sameB = prev.trackBId === trackBId;
  if (
    !(sameA && sameB) &&
    !overrides.swap &&
    !overrides.discard &&
    hasUnsavedChanges(prev)
  ) {
    if (await confirmDiscard()) {
      await loadDoublePair(trackAId, trackBId, {
        ...overrides,
        discard: true,
      });
    }
    return;
  }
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
  // A moved window and a bass swap belong to the pair they were set for.
  const transition =
    overrides.transition ??
    ((sameA && sameB) || overrides.swap
      ? prev.transition
      : { ...prev.transition, offset_bars: 0, bass_swap_bar: null });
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
      });
    }
    // Another pair starts afresh. A swap keeps the work, to swap back to.
    const loaded = useQuickDouble.getState();
    if ((!(sameA && sameB) && !overrides.swap) || workFor(loaded) === null) {
      keepWork(null, null);
    }
    if (pausedDuringLoad && useQuickDouble.getState().playing) {
      toggleDoublePlay();
    }
  } catch (err) {
    if (seq !== prepareSeq) return;
    const msg = errorMessage(err);
    const { plan } = useQuickDouble.getState();
    if (plan) {
      await restoreDouble(plan, prev.postDropBars);
      if (seq !== prepareSeq) return;
      useQuickDouble.setState({ error: msg });
    } else {
      useQuickDouble.setState({ loading: false, playing: false, error: msg });
    }
    notifyError(`Couldn't prepare Quick Double: ${msg}`);
  }
}

/**
 * Loads two tracks from the start, keeping no anchor, bar shift or nudge. A
 * pair that is already loaded stays as it is.
 */
export function loadNewPair(
  trackAId: TrackId,
  trackBId: TrackId,
  autoplay: boolean,
): void {
  const s = useQuickDouble.getState();
  if (s.plan && s.trackAId === trackAId && s.trackBId === trackBId) {
    if (autoplay && !s.playing && !s.loading) toggleDoublePlay();
    return;
  }
  void loadDoublePair(trackAId, trackBId, {
    anchorAId: null,
    anchorBId: null,
    barOffsetB: 0,
    nudgeMs: null,
    autoplay,
  });
}

function pushLiveControls(next: DoubleLiveControls, dragging = false): void {
  const seq = ++transportSeq;
  controlSeq += 1;
  useQuickDouble.setState((s) => ({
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
  if (!dragging) void fitAudition();
  void backend
    .doubleSetControls(next)
    .then((state) => {
      if (seq === transportSeq) applyDoublePlaybackState(state);
    })
    .catch((err) => {
      if (seq === transportSeq) {
        useQuickDouble.setState({ error: errorMessage(err) });
      }
    });
}

/** The one load that is bringing in more audio, if any. */
let fitting: Promise<void> | null = null;

/** Whether the decoded audio reaches as far as the window does. */
function windowFits({ plan, transition }: QuickDoubleStore): boolean {
  if (!plan) return true;
  const [start, end] = transitionWindowBars(transition);
  return start >= -plan.pre_roll_bars && end <= plan.post_drop_bars;
}

/**
 * Prepares the pair again when the window reaches past the decoded audio, and
 * carries on from the same place.
 */
export function fitAudition(): Promise<void> {
  const s = useQuickDouble.getState();
  if (!fitting && !s.loading && !windowFits(s)) {
    fitting = growAudition().finally(() => {
      fitting = null;
    });
  }
  return fitting ?? Promise.resolve();
}

async function growAudition(): Promise<void> {
  const first = useQuickDouble.getState();
  const { plan, trackAId, trackBId, playing } = first;
  if (!plan || trackAId === null || trackBId === null) return;
  // Taken once: changes made while loading find the decks stopped.
  const fromPoint = doublePlaybackClock().position - plan.drop_timeline_sec;
  const since = performance.now();
  let s = first;
  do {
    const asked = s.transition;
    await loadDoublePair(trackAId, trackBId, { autoplay: false });
    s = useQuickDouble.getState();
    if (!s.plan || s.loading || s.error !== null) return;
    if (s.trackAId !== trackAId || s.trackBId !== trackBId) return;
    // Stops if the same window still doesn't fit.
    if (s.transition === asked) break;
  } while (!windowFits(s));
  if (engineLost) return;
  const passed = playing ? (performance.now() - since) / 1000 : 0;
  seekDouble(s.plan.drop_timeline_sec + fromPoint + passed);
  if (playing && !pausedDuringLoad && !s.playing) toggleDoublePlay();
}

function currentControls(): DoubleLiveControls {
  const s = useQuickDouble.getState();
  return {
    transition: s.transition,
    bass_owner: s.bassOwner,
    solo: s.solo,
    nudge_ms: s.nudgeMs,
    bar_offset_b: s.barOffsetB,
  };
}

export function flipBassOwner(): void {
  const { transition, bass_owner } = currentControls();
  setBassOwner(bassDeck(transition, bass_owner) === "a" ? "b" : "a");
}

/** Gives a deck the bass, dropping a swap set by hand. */
export function setBassOwner(side: DeckSide): void {
  const cur = currentControls();
  pushLiveControls({
    ...cur,
    bass_owner: side,
    transition: { ...cur.transition, bass_swap_bar: null },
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
    transition: withPreset(cur.transition, preset),
  });
}

export function cycleTransitionPreset(): void {
  const cur = currentControls();
  const idx = TRANSITION_PRESET_ORDER.indexOf(cur.transition.preset);
  const next =
    TRANSITION_PRESET_ORDER[(idx + 1) % TRANSITION_PRESET_ORDER.length];
  setTransitionPreset(next);
}

/**
 * Changes the transition while it plays. During a drag (`dragging`), a window
 * outside what is decoded waits for the release.
 */
export function patchTransition(
  patch: Partial<DoubleTransitionConfig>,
  dragging = false,
): void {
  const cur = currentControls();
  pushLiveControls(
    { ...cur, transition: { ...cur.transition, ...patch } },
    dragging,
  );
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

export function seekDouble(seconds: number): void {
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

/**
 * The tracks trade places. The window and the bass swap describe the handover
 * from the outgoing track to the incoming one, so they stay as they are, and
 * the alignment turns round. Swapping again restores everything.
 */
export function swapDoubleDecks(): void {
  const s = useQuickDouble.getState();
  if (s.trackAId === null || s.trackBId === null) return;
  const next = swapped(currentSetup(s));
  void loadDoublePair(s.trackBId, s.trackAId, {
    anchorAId: next.anchorAId,
    anchorBId: next.anchorBId,
    bassOwner: next.bassOwner,
    barOffsetB: next.barOffsetB,
    nudgeMs: next.nudgeMs,
    autoplay: s.playing,
    swap: true,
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
