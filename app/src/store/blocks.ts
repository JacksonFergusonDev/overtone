import { create } from "zustand";
import { backend, errorMessage } from "../lib/backend";
import type { PlannedTrack } from "../lib/energy";
import { trackTitle } from "../lib/format";
import { isAndroid } from "../lib/platform";
import type {
  Block,
  BlockId,
  BlockTrack,
  DoubleAnchor,
  DoubleTransitionConfig,
  MixPoint,
  SavedTransition,
  SaveTarget,
  SetPlan,
  SetPlanId,
  Track,
  TrackId,
  TransitionId,
  TransitionSettings,
} from "../lib/types";
import { confirmAction } from "./confirm";
import { openContextMenu } from "./contextMenu";
import { useLibrary } from "./library";
import {
  confirmDiscard,
  currentSetup,
  hasUnsavedChanges,
  keepWork,
  loadDoublePair,
  patchTransition,
  useQuickDouble,
  type Origin,
  type Work,
} from "./quickDouble";
import { notify, notifyError } from "./toasts";
import { setView, useUi } from "./ui";

interface BlocksState {
  loaded: boolean;
  error: string | null;
  /** Sorted by name. */
  blocks: readonly Block[];
  /** Newest first. */
  transitions: readonly SavedTransition[];
  /** The block that is shown, or else `selectedPlan`. */
  selected: BlockId | null;
  /** A block that was just made, whose name is ready to be typed over. */
  naming: BlockId | null;
  /** Planned sets, sorted by name. */
  plans: readonly SetPlan[];
  selectedPlan: SetPlanId | null;
  namingPlan: SetPlanId | null;
  /** Whether Quick Double's transition is being saved. */
  saving: boolean;
}

const initialState: BlocksState = {
  loaded: false,
  error: null,
  blocks: [],
  transitions: [],
  selected: null,
  naming: null,
  plans: [],
  selectedPlan: null,
  namingPlan: null,
  saving: false,
};

export const useBlocks = create<BlocksState>(() => initialState);

/** Edits run one at a time, so the last one made is the one that stays. */
let queue: Promise<unknown> = Promise.resolve();
/** Counts edits, so an answer doesn't undo one made while it was under way. */
let edits = 0;

export function resetBlocks(): void {
  queue = Promise.resolve();
  edits = 0;
  useBlocks.setState(initialState, true);
}

export async function loadBlocks(): Promise<void> {
  if (isAndroid()) return;
  const before = edits;
  try {
    const [blocks, transitions, plans] = await Promise.all([
      backend.listBlocks(),
      backend.listTransitions(),
      backend.listSetPlans(),
    ]);
    if (edits !== before) return;
    useBlocks.setState({
      loaded: true,
      error: null,
      blocks,
      transitions,
      plans,
    });
  } catch (error) {
    useBlocks.setState({ error: errorMessage(error) });
  }
}

export const byName = (a: { name: string }, b: { name: string }) =>
  a.name.localeCompare(b.name, undefined, { sensitivity: "base" });

function putBlock(block: Block): void {
  useBlocks.setState(({ blocks }) => ({
    blocks: [...blocks.filter(({ id }) => id !== block.id), block].sort(byName),
  }));
}

function putTransition(saved: SavedTransition): void {
  useBlocks.setState(({ transitions }) => ({
    transitions: transitions.some(({ id }) => id === saved.id)
      ? transitions.map((old) => (old.id === saved.id ? saved : old))
      : [saved, ...transitions],
  }));
}

/** Runs an edit after the ones before it. */
export function edit<T>(run: () => Promise<T>): Promise<T> {
  edits += 1;
  const result = queue.then(run);
  queue = result.catch(() => {});
  return result;
}

const blockOf = (id: BlockId): Block | undefined =>
  useBlocks.getState().blocks.find((block) => block.id === id);

export function selectBlock(id: BlockId | null): void {
  useBlocks.setState({ selected: id, selectedPlan: null });
}

export function openBlock(id: BlockId): void {
  selectBlock(id);
  setView("blocks");
}

/** `word` with the first number that isn't taken, such as "Block 1". */
export function freeName(
  word: string,
  items: readonly { name: string }[],
): string {
  const taken = new Set(items.map(({ name }) => name.toLowerCase()));
  let n = 1;
  while (taken.has(`${word} ${n}`.toLowerCase())) n += 1;
  return `${word} ${n}`;
}

/** Makes a block and shows it, ready to be named. */
export async function newBlock(
  trackIds: readonly TrackId[] = [],
): Promise<BlockId | null> {
  try {
    const block = await edit(() =>
      backend.createBlock(freeName("Block", useBlocks.getState().blocks), [
        ...trackIds,
      ]),
    );
    putBlock(block);
    useBlocks.setState({ naming: block.id });
    openBlock(block.id);
    return block.id;
  } catch (error) {
    notifyError(`Couldn't create the block: ${errorMessage(error)}`);
    return null;
  }
}

export function doneNaming(): void {
  useBlocks.setState({ naming: null });
}

/**
 * Resolves the name as saved. Rejects with what is wrong with it, for its
 * field to show.
 */
export async function renameBlock(id: BlockId, name: string): Promise<string> {
  const renamed = await edit(() => backend.renameBlock(id, name));
  // Keep the tracks an edit made meanwhile.
  const current = blockOf(id);
  if (current) putBlock({ ...current, name: renamed.name });
  return renamed.name;
}

export async function saveBlockNotes(
  id: BlockId,
  notes: string,
): Promise<boolean> {
  try {
    const saved = await edit(() => backend.setBlockNotes(id, notes));
    const current = blockOf(id);
    if (current) putBlock({ ...current, notes: saved.notes });
    return true;
  } catch (error) {
    notifyError(`Couldn't save the notes: ${errorMessage(error)}`);
    return false;
  }
}

/** Shows the new tracks at once, and the saved ones again if that fails. */
async function setTracks(id: BlockId, tracks: BlockTrack[]): Promise<boolean> {
  const block = blockOf(id);
  if (!block) return false;
  putBlock({ ...block, tracks });
  const saving = edit(() => backend.setBlockTracks(id, tracks));
  const mine = edits;
  try {
    const saved = await saving;
    const current = blockOf(id);
    if (current && edits === mine)
      putBlock({ ...current, tracks: saved.tracks });
    return true;
  } catch (error) {
    notifyError(`Couldn't change the block: ${errorMessage(error)}`);
    await loadBlocks();
    return false;
  }
}

const unchosen = (track_id: TrackId): BlockTrack => ({
  track_id,
  transition_id: null,
});

/** Adds tracks at the end, and says so unless the block is in view. */
export async function addToBlock(
  id: BlockId,
  trackIds: readonly TrackId[],
): Promise<void> {
  const block = blockOf(id);
  if (!block) return;
  const added = await setTracks(id, [
    ...block.tracks,
    ...trackIds.map(unchosen),
  ]);
  if (!added || useUi.getState().view === "blocks") return;
  const only =
    trackIds.length === 1
      ? useLibrary.getState().tracks.get(trackIds[0])
      : undefined;
  const what = only ? `“${trackTitle(only)}”` : `${trackIds.length} tracks`;
  notify(`Added ${what} to “${block.name}”`, {
    label: "Open",
    onSelect: () => openBlock(id),
  });
}

export function moveBlockTrack(id: BlockId, from: number, to: number): void {
  const block = blockOf(id);
  if (!block || to < 0 || to >= block.tracks.length || from === to) return;
  const tracks = [...block.tracks];
  tracks.splice(to, 0, ...tracks.splice(from, 1));
  void setTracks(id, tracks);
}

export function removeBlockTrack(id: BlockId, index: number): void {
  const block = blockOf(id);
  const entry = block?.tracks[index];
  if (!block || !entry) return;
  void setTracks(
    id,
    block.tracks.filter((_, at) => at !== index),
  );
  const track = useLibrary.getState().tracks.get(entry.track_id);
  notify(
    `Removed “${track ? trackTitle(track) : "a track"}” from “${block.name}”`,
    {
      label: "Undo",
      onSelect: () => {
        const now = blockOf(id);
        if (!now) return;
        void setTracks(id, [
          ...now.tracks.slice(0, index),
          entry,
          ...now.tracks.slice(index),
        ]);
      },
    },
  );
}

/** Chooses which saved transition leads out of the track at `index`. */
export function chooseTransition(
  id: BlockId,
  index: number,
  transition: TransitionId,
): void {
  const block = blockOf(id);
  if (!block) return;
  void setTracks(
    id,
    block.tracks.map((entry, at) =>
      at === index ? { ...entry, transition_id: transition } : entry,
    ),
  );
}

export async function deleteBlockWithConfirm(id: BlockId): Promise<void> {
  const block = blockOf(id);
  if (!block) return;
  const ok = await confirmAction({
    title: `Delete “${block.name}”?`,
    body: "Its tracks and the transitions between them stay. It's also taken out of your planned sets. The next sync removes its crate or playlist from your DJ software.",
    confirmLabel: "Delete block",
    danger: true,
  });
  if (!ok) return;
  try {
    await edit(() => backend.deleteBlock(id));
    useBlocks.setState(({ blocks, plans, selected }) => ({
      plans: plans.map((plan) => ({
        ...plan,
        blocks: plan.blocks.filter((other) => other !== id),
      })),
      blocks: blocks.filter((other) => other.id !== id),
      selected: selected === id ? null : selected,
    }));
  } catch (error) {
    notifyError(`Couldn't delete the block: ${errorMessage(error)}`);
  }
}

/** Offers the blocks to add tracks to, in a menu at a point. */
export function openBlockMenu(
  trackIds: readonly TrackId[],
  x: number,
  y: number,
): void {
  const { blocks } = useBlocks.getState();
  openContextMenu(x, y, [
    { label: "New Block", onSelect: () => void newBlock(trackIds) },
    ...(blocks.length > 0 ? [{ type: "separator" as const }] : []),
    ...blocks.map(({ id, name }) => ({
      label: name,
      onSelect: () => void addToBlock(id, trackIds),
    })),
  ]);
}

/** The saved transitions from one track into another, newest first. */
export function transitionsBetween(
  transitions: readonly SavedTransition[],
  a: TrackId,
  b: TrackId,
): SavedTransition[] {
  return transitions.filter(
    ({ track_a, track_b }) => track_a === a && track_b === b,
  );
}

/**
 * The transition that counts between two tracks: the one picked, or else the
 * newest.
 */
export function transitionFor(
  transitions: readonly SavedTransition[],
  a: TrackId,
  b: TrackId,
  chosen: TransitionId | null = null,
): SavedTransition | undefined {
  const saved = transitionsBetween(transitions, a, b);
  return saved.find(({ id }) => id === chosen) ?? saved.at(0);
}

/** Tracks in order, each with the saved setup for the mix into the next. */
export function plannedTracks(
  entries: readonly BlockTrack[],
  tracks: ReadonlyMap<TrackId, Track>,
  transitions: readonly SavedTransition[],
): PlannedTrack[] {
  return entries.flatMap(({ track_id, transition_id }, index) => {
    const track = tracks.get(track_id);
    const next = entries.at(index + 1);
    if (!track) return [];
    const into =
      next &&
      transitionFor(transitions, track_id, next.track_id, transition_id);
    return { track, into: into?.settings ?? null };
  });
}

const point = (anchor: DoubleAnchor): MixPoint => ({
  anchor_id: anchor.id,
  label: anchor.label,
  position_sec: anchor.snapped_sec,
});

/** What Quick Double is set to now, or null while nothing is loaded. */
function loadedSetup(): {
  a: TrackId;
  b: TrackId;
  settings: TransitionSettings;
} | null {
  const s = useQuickDouble.getState();
  if (!s.plan || s.loading) return null;
  const { deck_a, deck_b } = s.plan;
  const a = deck_a.anchors.find(({ id }) => id === deck_a.selected_anchor_id);
  const b = deck_b.anchors.find(({ id }) => id === deck_b.selected_anchor_id);
  if (!a || !b) return null;
  return {
    a: deck_a.track_id,
    b: deck_b.track_id,
    settings: {
      point_a: point(a),
      point_b: point(b),
      transition: s.transition,
      bass_owner: s.bassOwner,
      stretch_mode: s.stretchMode,
      bar_offset_b: s.barOffsetB,
      nudge_ms: s.nudgeMs,
      post_drop_bars: s.postDropBars,
    },
  };
}

/** The saved transition the loaded pair is an edit of, if it still exists. */
export function editedTransition(
  transitions: readonly SavedTransition[],
  work: Work | null,
  a: TrackId,
  b: TrackId,
): TransitionId | null {
  if (work?.a !== a || work.b !== b) return null;
  return transitions.some(({ id }) => id === work.editing)
    ? work.editing
    : null;
}

/** Makes a transition saved from a block that block's choice. */
function chooseForOrigin(saved: SavedTransition, origin: Origin | null): void {
  if (origin?.kind !== "block") return;
  const tracks = blockOf(origin.id)?.tracks ?? [];
  const leads = (index: number) =>
    tracks[index]?.track_id === saved.track_a &&
    tracks[index + 1]?.track_id === saved.track_b;
  // The block may have been reordered since you left it.
  const index = leads(origin.index)
    ? origin.index
    : tracks.findIndex((_, at) => leads(at));
  if (index >= 0 && tracks[index].transition_id !== saved.id) {
    chooseTransition(origin.id, index, saved.id);
  }
}

/**
 * Saves the transition in Quick Double: over the one being edited, or the one
 * for the same places, or beside them `asNew`.
 */
export async function saveDouble(
  asNew = false,
): Promise<SavedTransition | null> {
  const setup = loadedSetup();
  if (!setup || useBlocks.getState().saving) return null;
  const s = useQuickDouble.getState();
  const editing = editedTransition(
    useBlocks.getState().transitions,
    s.work,
    setup.a,
    setup.b,
  );
  const target: SaveTarget = asNew
    ? "new"
    : editing === null
      ? "same_places"
      : { transition: editing };
  const origin = s.work?.origin ?? null;
  const baseline = currentSetup(s);
  useBlocks.setState({ saving: true });
  try {
    const saved = await edit(() =>
      backend.saveTransition(setup.a, setup.b, setup.settings, target),
    );
    putTransition(saved);
    const now = useQuickDouble.getState();
    if (now.trackAId === setup.a && now.trackBId === setup.b) {
      useQuickDouble.setState({
        work: {
          a: setup.a,
          b: setup.b,
          editing: saved.id,
          origin,
          baseline,
        },
      });
    }
    chooseForOrigin(saved, origin);
    return saved;
  } catch (error) {
    notifyError(`Couldn't save the transition: ${errorMessage(error)}`);
    return null;
  } finally {
    useBlocks.setState({ saving: false });
  }
}

/**
 * Changes the kind or length of a saved transition where it is listed. Quick
 * Double follows if it has that one open with nothing changed; changes you
 * haven't saved there are left alone. Returns what puts the old settings back.
 */
export async function reshapeTransition(
  id: TransitionId,
  change: (config: DoubleTransitionConfig) => DoubleTransitionConfig,
): Promise<(() => void) | null> {
  try {
    return await edit(async () => {
      // Read here, so that two changes in a row don't undo each other.
      const saved = useBlocks
        .getState()
        .transitions.find((other) => other.id === id);
      if (!saved?.settings) return null;
      const old = saved.settings.transition;
      await storeShape(saved, change(old));
      return () => void reshapeTransition(id, () => old);
    });
  } catch (error) {
    notifyError(`Couldn't save the transition: ${errorMessage(error)}`);
    return null;
  }
}

async function storeShape(
  { id, track_a, track_b, settings }: SavedTransition,
  transition: DoubleTransitionConfig,
): Promise<void> {
  if (!settings) return;
  const updated = await backend.saveTransition(
    track_a,
    track_b,
    { ...settings, transition },
    { transition: id },
  );
  putTransition(updated);
  const s = useQuickDouble.getState();
  const { work } = s;
  if (work?.editing !== id || hasUnsavedChanges(s)) return;
  if (s.trackAId !== track_a || s.trackBId !== track_b) return;
  useQuickDouble.setState({
    work: { ...work, baseline: { ...work.baseline, transition } },
  });
  patchTransition(transition);
}

/**
 * Saves the transition in Quick Double and puts it in a block: after Deck A's
 * track if the block ends with it, or else with both tracks at the end.
 */
async function addDoubleToBlock(id: BlockId): Promise<void> {
  const saved = await saveDouble();
  const block = blockOf(id);
  if (!saved || !block) return;
  const before =
    block.tracks.at(-1)?.track_id === saved.track_a
      ? block.tracks.slice(0, -1)
      : block.tracks;
  const added = await setTracks(id, [
    ...before,
    { track_id: saved.track_a, transition_id: saved.id },
    unchosen(saved.track_b),
  ]);
  if (!added) return;
  notify(`Added the transition to “${block.name}”`, {
    label: "Open",
    onSelect: () => openBlock(id),
  });
}

async function newBlockFromDouble(): Promise<void> {
  const saved = await saveDouble();
  if (!saved) return;
  const id = await newBlock([saved.track_a, saved.track_b]);
  if (id !== null) chooseTransition(id, 0, saved.id);
}

/** Offers the blocks to add Quick Double's transition to. */
export function openDoubleBlockMenu(x: number, y: number): void {
  const { blocks } = useBlocks.getState();
  openContextMenu(x, y, [
    {
      label: "New Block",
      onSelect: () => void newBlockFromDouble(),
    },
    ...(blocks.length > 0 ? [{ type: "separator" as const }] : []),
    ...blocks.map(({ id, name }) => ({
      label: name,
      onSelect: () => void addDoubleToBlock(id),
    })),
  ]);
}

/**
 * Changes the notes on one track into another: on the transition `id`, or on
 * the pair itself while nothing is saved for it yet.
 */
export async function annotatePair(
  a: TrackId,
  b: TrackId,
  id: TransitionId | undefined,
  patch: Partial<Pick<SavedTransition, "notes" | "practiced">>,
): Promise<boolean> {
  try {
    await edit(async () => {
      // Read and stored here, so that two edits in a row don't undo each other.
      const saved = transitionsBetween(useBlocks.getState().transitions, a, b);
      const old = saved.find((other) => other.id === id) ?? saved.at(0);
      const notes = patch.notes ?? old?.notes ?? "";
      const practiced = patch.practiced ?? old?.practiced ?? false;
      putTransition(
        old
          ? await backend.annotateTransition(old.id, notes, practiced)
          : await backend.noteTransition(a, b, notes, practiced),
      );
    });
    return true;
  } catch (error) {
    notifyError(`Couldn't save your notes: ${errorMessage(error)}`);
    return false;
  }
}

export async function deleteTransitionWithConfirm(
  saved: SavedTransition,
): Promise<void> {
  const ok = await confirmAction({
    title: "Delete this saved transition?",
    body: "Its Quick Double setup and notes are deleted. Both tracks stay in your blocks.",
    confirmLabel: "Delete transition",
    danger: true,
  });
  if (!ok) return;
  try {
    await edit(() => backend.deleteTransition(saved.id));
    useBlocks.setState(({ blocks, transitions }) => ({
      transitions: transitions.filter(({ id }) => id !== saved.id),
      blocks: blocks.map((block) => ({
        ...block,
        tracks: block.tracks.map((entry) =>
          entry.transition_id === saved.id ? unchosen(entry.track_id) : entry,
        ),
      })),
    }));
  } catch (error) {
    notifyError(`Couldn't delete the transition: ${errorMessage(error)}`);
  }
}

/** How far a drop may have moved and still be the same one. */
const SAME_PLACE_SEC = 0.25;

/**
 * The anchor at a saved place. A new analysis can number the drops
 * differently, so the time counts, not the id.
 */
function anchorAt(
  anchors: readonly DoubleAnchor[],
  saved: MixPoint,
): DoubleAnchor | undefined {
  const near = (anchor: DoubleAnchor) =>
    Math.abs(anchor.snapped_sec - saved.position_sec) <= SAME_PLACE_SEC;
  return (
    anchors.find((anchor) => anchor.id === saved.anchor_id && near(anchor)) ??
    anchors.find(near)
  );
}

/** Whether Quick Double has this pair loaded. */
function isLoaded(a: TrackId, b: TrackId): boolean {
  const { plan, trackAId, trackBId } = useQuickDouble.getState();
  return plan !== null && trackAId === a && trackBId === b;
}

/** Opens a saved transition in Quick Double as it was saved. */
export async function openTransition(
  saved: SavedTransition,
  origin: Origin | null = null,
): Promise<void> {
  const { settings } = saved;
  if (!settings) return;
  const state = useQuickDouble.getState();
  // Changes you haven't saved to this very one are still there.
  if (
    isLoaded(saved.track_a, saved.track_b) &&
    state.work?.editing === saved.id &&
    hasUnsavedChanges(state)
  ) {
    useQuickDouble.setState({ work: { ...state.work, origin } });
    setView("double");
    return;
  }
  if (!(await confirmDiscard())) return;
  const load = (anchorAId: string, anchorBId: string) =>
    loadDoublePair(saved.track_a, saved.track_b, {
      anchorAId,
      anchorBId,
      transition: settings.transition,
      bassOwner: settings.bass_owner,
      stretchMode: settings.stretch_mode,
      barOffsetB: settings.bar_offset_b,
      nudgeMs: settings.nudge_ms,
      postDropBars: settings.post_drop_bars === 48 ? 48 : 32,
      autoplay: false,
      discard: true,
    });
  const shown = () => {
    const { plan, loading, error } = useQuickDouble.getState();
    return !loading &&
      error === null &&
      plan?.deck_a.track_id === saved.track_a &&
      plan.deck_b.track_id === saved.track_b
      ? plan
      : null;
  };
  setView("double");
  await load(settings.point_a.anchor_id, settings.point_b.anchor_id);
  const plan = shown();
  if (!plan) return;
  const a = anchorAt(plan.deck_a.anchors, settings.point_a);
  const b = anchorAt(plan.deck_b.anchors, settings.point_b);
  if (!a || !b) {
    keepWork(saved.id, origin);
    const moved = a ? settings.point_b : settings.point_a;
    notifyError(
      `“${moved.label}” isn't where it was when you saved this transition. Choose the drop or cue again, then save.`,
    );
    return;
  }
  if (
    a.id !== plan.deck_a.selected_anchor_id ||
    b.id !== plan.deck_b.selected_anchor_id
  )
    await load(a.id, b.id);
  if (shown()) keepWork(saved.id, origin);
}

/**
 * Opens the editor on the mix between two tracks: its saved transition, or a
 * fresh start when there is none.
 */
export async function editTransition(
  a: TrackId,
  b: TrackId,
  saved: SavedTransition | undefined,
  origin: Origin,
): Promise<void> {
  if (saved?.settings) {
    await openTransition(saved, origin);
    return;
  }
  const { work } = useQuickDouble.getState();
  // A pair already being tried out carries on as it is, and what was opened or
  // saved stays what its changes are measured from.
  if (isLoaded(a, b)) {
    setView("double");
    if (work?.a === a && work.b === b) {
      useQuickDouble.setState({ work: { ...work, origin } });
    } else {
      keepWork(null, origin);
    }
    return;
  }
  if (!(await confirmDiscard())) return;
  setView("double");
  await loadDoublePair(a, b, {
    anchorAId: null,
    anchorBId: null,
    barOffsetB: 0,
    nudgeMs: null,
    autoplay: false,
    discard: true,
  });
  if (isLoaded(a, b)) keepWork(null, origin);
}
