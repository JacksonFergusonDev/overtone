/**
 * What each command of the macOS menu bar does, and when it's available. The
 * functions are the ones the app's own buttons and keys call, and they still
 * show their previews and confirmations. Elsewhere than on the Mac, the page
 * takes its ⌘ (Ctrl) shortcuts from this table too.
 */
import type { HistoryTable } from "../bindings/HistoryTable";
import { useFileDialog } from "../lib/fileDialog";
import { isAndroid, isMac } from "../lib/platform";
import { nextSort, type SortDirection, type SortKey } from "../lib/sort";
import type {
  QualityVerdict,
  ReviewStatus,
  Track,
  TrackId,
} from "../lib/types";
import type { MusicFilter } from "../lib/filter";
import {
  focusSearch,
  goTo,
  openPalette,
  openTable,
  openTracksInQuickDouble,
  playPause,
  queueTracks,
  reviewTrack,
  seekPlaybackBy,
  selectedTrackIds,
  stepInspectedTrack,
  stepPlayback,
  toggleInspectPlaying,
} from "../store/actions";
import { MAP_MODELS_SIZE, useApple } from "../store/apple";
import {
  cancelCheck,
  chooseCheckFiles,
  chooseCheckFolders,
  filteredCheckItems,
  revealCheckFile,
  stepCheckInspect,
  useCheck,
} from "../store/check";
import { closeContextMenu } from "../store/contextMenu";
import {
  cancelBackground,
  convertAllWithConfirm,
  convertWithConfirm,
  discardCopyWithConfirm,
  exportCopy,
  isConvertible,
  repairWithConfirm,
  restoreTagsWithConfirm,
  runIntegrity,
  runLookup,
  runMusicMap,
  useDetails,
  writeTagsWithConfirm,
  type ExportPreset,
} from "../store/details";
import {
  cancelDuplicates,
  findDuplicates,
  useDuplicates,
} from "../store/duplicates";
import {
  exportHistory,
  importHistory,
  openHistoryExport,
  openTrackHistory,
  setPlaysColumn,
  useHistory,
} from "../store/history";
import { cancelAudit, runAudit, runScan, useJobs } from "../store/jobs";
import { useLibrary } from "../store/library";
import {
  addLibraryFolder,
  auditAll,
  auditPending,
} from "../store/libraryTasks";
import { musicMapOf } from "../store/musicMaps";
import {
  jumpTo,
  playTrack,
  setVolume,
  toggleMute,
  usePlayer,
} from "../store/player";
import { clearQueue, useQueue } from "../store/queue";
import {
  cycleTransitionPreset,
  flipBassOwner,
  jumpDoublePreRoll,
  nudgeDeckB,
  shiftDeckBBars,
  swapDoubleDecks,
  toggleDeckSolo,
  toggleStretchMode,
  toggleTune,
  toggleVocalDucking,
  useQuickDouble,
} from "../store/quickDouble";
import { currentVisibleIds } from "../store/selectors";
import { chooseSetsFolder, refreshSets, useSets } from "../store/sets";
import {
  COMMENT_TAGS,
  REKORDBOX_TAGS,
  REKORDBOX_XML,
  restoreCommentsWithConfirm,
  SERATO,
  TRAKTOR,
} from "../store/syncPlans";
import { useSyncRecovery } from "../store/syncRecovery";
import { refreshSyncStatus } from "../store/syncStatus";
import { setTheme, useTheme, type Theme } from "../store/theme";
import { canUndo, undoLatest } from "../store/toasts";
import {
  activeTable,
  clearFilters,
  dispatchSelection,
  hasFilters,
  navView,
  openModal,
  openTrackInspect,
  setQueueOpen,
  setView,
  toggleDirectOnly,
  toggleFilter,
  toggleInspector,
  toggleMusicFilter,
  toggleVerdictFilter,
  updateTable,
  useUi,
  type TableKey,
  type TableState,
  type View,
} from "../store/ui";
import {
  deleteVibeWithConfirm,
  startMovingVibe,
  startNewVibe,
  startRenamingVibe,
} from "../store/vibeEditor";
import {
  setSceneBars,
  setVisualizerCoverTint,
  setVisualizerHdr,
  setVisualizerScene,
  useVisualizer,
  type VisualizerScene,
} from "../store/visualizer";
import { VIEW_COMMAND_IDS, viewCommand, type ViewCommandId } from "./registry";
import { MENU_COMMANDS } from "./spec";

export interface Command {
  run: () => void;
  /** Always available without one. */
  enabled?: () => boolean;
  checked?: () => boolean;
  /** Replaces the title in the menu. */
  title?: () => string | undefined;
}

const ui = () => useUi.getState();
const player = () => usePlayer.getState();
const double = () => useQuickDouble.getState();
const visualizer = () => useVisualizer.getState();
const showing = (view: View) => ui().view === view;

/** An audit, lookup, conversion, or other job that uses the files. */
const busy = () => {
  const { audit, background } = useJobs.getState();
  return audit.running || background.running;
};
const idle = () => !busy();

/** The sidebar is hidden while the Visualizer fills the screen. */
const immersive = () => showing("visualizer") && visualizer().fullscreen;

// ---- Views ----

function view(name: View, open: () => void = () => goTo(name)): Command {
  return {
    run: open,
    checked: () =>
      navView(ui()) === name &&
      (name !== "library" || ui().vibeFilter === null),
  };
}

// ---- Tables ----

/** A command on the table that's showing. */
function onTable(
  run: (key: TableKey, table: TableState) => void,
  options: {
    enabled?: (key: TableKey, table: TableState) => boolean;
    checked?: (key: TableKey, table: TableState) => boolean;
  } = {},
): Command {
  const { enabled, checked } = options;
  const test =
    (check: (key: TableKey, table: TableState) => boolean) => (): boolean => {
      const key = activeTable();
      return key !== null && check(key, ui().tables[key]);
    };
  return {
    run: () => {
      const key = activeTable();
      if (key) run(key, ui().tables[key]);
    },
    enabled: test(enabled ?? (() => true)),
    checked: checked && test(checked),
  };
}

function sortBy(sortKey: SortKey): Command {
  return onTable(
    (key, { sort }) => {
      // Ascending and Descending are items of their own.
      if (sort.key !== sortKey)
        updateTable(key, { sort: nextSort(sort, sortKey) });
    },
    {
      enabled: () => {
        if (sortKey !== "plays") return true;
        const { playsColumn, played } = useHistory.getState();
        return playsColumn && (played?.size ?? 0) > 0;
      },
      checked: (_, { sort }) => sort.key === sortKey,
    },
  );
}

const sortDirection = (dir: SortDirection): Command =>
  onTable((key, { sort }) => updateTable(key, { sort: { ...sort, dir } }), {
    checked: (_, { sort }) => sort.dir === dir,
  });

const verdictFilter = (verdict: QualityVerdict): Command =>
  onTable((key) => toggleVerdictFilter(key, verdict), {
    enabled: (key) => key === "library",
    checked: (_, { verdicts }) => verdicts.includes(verdict),
  });

/** Like its button, there while it would find something or is on. */
const musicFilter = (music: Exclude<MusicFilter, "any">): Command =>
  onTable((key) => toggleMusicFilter(key, music), {
    enabled: (_, table) =>
      useLibrary.getState().music.size > 0 || table.music !== "any",
    checked: (_, table) => table.music === music,
  });

function someGridReview(): boolean {
  for (const track of useLibrary.getState().tracks.values()) {
    if (track.key_bpm.bpm_review) return true;
  }
  return false;
}

// ---- Tracks ----

let lastChosen: { inputs: readonly unknown[]; ids: TrackId[] } | null = null;

/**
 * The tracks the Track menu acts on: the selection, or the inspected track.
 * Most of its items ask, so go through a long list once for all of them.
 */
function chosen(): TrackId[] {
  const inputs = [ui(), useLibrary.getState(), useHistory.getState().played];
  if (!lastChosen || inputs.some((v, i) => v !== lastChosen?.inputs[i])) {
    lastChosen = { inputs, ids: selectedTrackIds() };
  }
  return lastChosen.ids;
}

function onlyTrack(): Track | undefined {
  const ids = chosen();
  return ids.length === 1
    ? useLibrary.getState().tracks.get(ids[0])
    : undefined;
}

/** A command on one track, when just one is selected. */
function onTrack(
  run: (id: TrackId, track: Track) => void,
  enabled: (track: Track) => boolean = () => true,
): Command {
  return {
    run: () => {
      const track = onlyTrack();
      if (track) run(track.id, track);
    },
    enabled: () => {
      const track = onlyTrack();
      return track !== undefined && enabled(track);
    },
  };
}

const present = (track: Track) => track.missing_since === null;
/** Reading or writing the track's file has to wait for a running job. */
const fileFree = (track: Track) => present(track) && idle();
const detailsOf = (track: Track) => useDetails.getState().details.get(track.id);
const analyzed = (track: Track) =>
  track.quality !== null && track.quality.verdict !== "unchecked";

function review(status: ReviewStatus, checkable = true): Command {
  const command = onTrack((id) => {
    const table = showing("inspect") ? ui().inspectSourceTable : activeTable();
    if (table) void reviewTrack(table, id, status);
  }, analyzed);
  if (!checkable) return command;
  return {
    ...command,
    checked: () => onlyTrack()?.quality?.review === status,
  };
}

const exportAs = (format: ExportPreset): Command =>
  onTrack((id) => void exportCopy(id, format), fileFree);

/** Moves the inspector, in the track list or among checked files. */
function stepInspector(direction: 1 | -1): Command {
  return {
    run: () => {
      if (showing("check")) stepCheckInspect(direction);
      else stepInspectedTrack(direction);
    },
    enabled: () => {
      const { inspectedTrackId, inspectSourceTable } = ui();
      const { items, filter, inspectedId } = useCheck.getState();
      const [ids, current] = showing("inspect")
        ? [currentVisibleIds(inspectSourceTable), inspectedTrackId]
        : showing("check")
          ? [filteredCheckItems(items, filter).map(({ id }) => id), inspectedId]
          : [[], null];
      const index = current === null ? -1 : ids.indexOf(current);
      return index >= 0 && ids[index + direction] !== undefined;
    },
  };
}

// ---- Vibes ----

/** The vibe chosen in the sidebar, while it's what is showing. */
function chosenVibe(): number | null {
  const { view: current, vibeFilter } = ui();
  if (current === "collection" || navView(ui()) !== "library") return null;
  return useLibrary.getState().vibes.some(({ id }) => id === vibeFilter)
    ? vibeFilter
    : null;
}

function onVibe(run: (id: number) => void): Command {
  return {
    run: () => {
      const id = chosenVibe();
      if (id !== null) run(id);
    },
    enabled: () => chosenVibe() !== null,
  };
}

// ---- Playback ----

const loaded = () => {
  const { currentId, currentSet, currentCheckId } = player();
  return currentId !== null || currentSet !== null || currentCheckId !== null;
};

function step(direction: 1 | -1): Command {
  const name = direction === 1 ? "Next" : "Previous";
  return {
    run: () => stepPlayback(direction),
    enabled: () =>
      !showing("double") || (double().trackAId !== null && !double().loading),
    title: () =>
      showing("double")
        ? `${name} Deck B Candidate`
        : player().currentSet
          ? `${name} Chapter`
          : undefined,
  };
}

const seekBy = (seconds: number): Command => ({
  run: () => seekPlaybackBy(seconds),
  enabled: () => (showing("double") ? double().plan !== null : loaded()),
});

const jump = (level: "phrase" | "section", direction: 1 | -1): Command => ({
  run: () => jumpTo(level, direction),
  enabled: () =>
    !showing("double") && musicMapOf(player().currentId) !== undefined,
});

const VOLUME_STEP = 0.1;

const changeVolume = (delta: number): Command => ({
  run: () => setVolume(Math.round((player().volume + delta) * 100) / 100),
  enabled: () => (delta > 0 ? player().volume < 1 : player().volume > 0),
});

/** A control of the pair in Quick Double, while it's showing. */
const onDouble = (run: () => void, checked?: () => boolean): Command => ({
  run,
  enabled: () => showing("double") && double().plan !== null,
  checked,
});

// ---- Visualizer ----

const scene = (id: VisualizerScene): Command => ({
  run: () => setVisualizerScene(id),
  enabled: () => showing("visualizer"),
  checked: () => visualizer().scene === id,
});

const bars = (count: 8 | 16): Command => ({
  run: () => setSceneBars(count),
  enabled: () => showing("visualizer"),
  checked: () => visualizer().sceneBars === count,
});

const theme = (name: Theme): Command => ({
  run: () => setTheme(name),
  checked: () => useTheme.getState().theme === name,
});

// ---- Sync ----

/** Opens Sync at one of its sections. */
function openSync(headingId?: string): void {
  // Opening the view reads everything again, so don't ask twice.
  if (showing("sync")) refreshSyncStatus();
  else goTo("sync");
  if (!headingId) return;
  // The first visit mounts the view, so wait until it is there.
  requestAnimationFrame(() =>
    document
      .getElementById(headingId)
      ?.closest("section")
      ?.scrollIntoView({ block: "start" }),
  );
}

/** Only previews: applying is a step of its own, in the Sync view. */
function previewSync(
  target: {
    use: { getState: () => { busy: unknown } };
    preview: () => Promise<void>;
  },
  headingId: string,
): Command {
  return {
    run: () => {
      openSync(headingId);
      void target.preview();
    },
    enabled: () => target.use.getState().busy === null,
  };
}

// ---- History ----

const exportHistoryAs = (table: () => HistoryTable | null): Command => ({
  run: () => {
    openHistoryExport();
    void exportHistory(table());
  },
  enabled: () => useHistory.getState().report?.record.entries !== 0,
});

// ---- Jobs ----

/** What Cancel Job would stop, or null. */
function cancellable(): (() => Promise<void>) | null {
  const { audit, background } = useJobs.getState();
  const duplicates = useDuplicates.getState();
  if (duplicates.progress) {
    return duplicates.cancelling ? null : cancelDuplicates;
  }
  if (useCheck.getState().running) return cancelCheck;
  if (audit.running) return audit.cancelling ? null : cancelAudit;
  if (background.running) {
    return background.cancelling ? null : cancelBackground;
  }
  return null;
}

const COMMANDS: Record<string, Command> = {
  "app.settings": { run: () => goTo("settings") },

  "file.addFolder": { run: () => void addLibraryFolder() },
  "file.addSetsFolder": {
    run: () => {
      goTo("sets");
      void chooseSetsFolder();
    },
    enabled: () => !useSets.getState().changingFolders,
  },
  "file.importCollection": { run: () => goTo("collection") },
  "file.importHistory": {
    run: () => {
      goTo("history");
      void importHistory();
    },
    enabled: () => !useHistory.getState().importing,
  },
  "file.exportHistoryCsv": exportHistoryAs(
    () => useHistory.getState().exportTable,
  ),
  "file.exportHistoryJson": exportHistoryAs(() => null),
  "check.files": {
    run: () => {
      goTo("check");
      void chooseCheckFiles();
    },
    enabled: () => !useCheck.getState().running,
  },
  "check.folder": {
    run: () => {
      goTo("check");
      void chooseCheckFolders();
    },
    enabled: () => !useCheck.getState().running,
  },
  "check.reveal": {
    run: () => {
      const { inspectedId } = useCheck.getState();
      if (inspectedId !== null) void revealCheckFile(inspectedId);
    },
    enabled: () => showing("check") && useCheck.getState().inspectedId !== null,
  },

  "edit.undoLatest": { run: undoLatest, enabled: canUndo },
  "edit.selectTracks": onTable(
    (key) =>
      dispatchSelection(key, { type: "all", order: currentVisibleIds(key) }),
    { enabled: (key) => currentVisibleIds(key).length > 0 },
  ),
  "edit.deselectTracks": onTable(
    (key) => dispatchSelection(key, { type: "clear" }),
    { enabled: (_, { selection }) => selection.selected.size > 0 },
  ),
  "edit.find": {
    run: focusSearch,
    enabled: () =>
      activeTable() !== null ||
      showing("double") ||
      (showing("sets") &&
        (useSets.getState().catalog?.recordings.length ?? 0) > 0),
  },

  // The sidebar's button goes back to the list opened last. This item doesn't,
  // because All Tracks has one of its own.
  "view.vibes": view("vibes", () => setView("vibes")),
  "view.library": view("library", () => openTable("library")),
  "view.sets": view("sets"),
  "view.history": view("history"),
  "view.review": view("review", () => openTable("review")),
  "view.check": view("check"),
  "view.double": view("double"),
  "view.health": { ...view("health"), enabled: () => !isAndroid() },
  "view.duplicates": view("duplicates"),
  "view.visualizer": view("visualizer"),
  // DJ software sync is desktop-only.
  "view.sync": { ...view("sync"), enabled: () => !isAndroid() },
  "view.inspector": {
    run: toggleInspector,
    enabled: () => activeTable() !== null,
    checked: () => ui().inspectorOpen && !ui().queueOpen,
  },
  "view.queue": {
    run: () => setQueueOpen(!ui().queueOpen),
    enabled: () => !showing("double") && !immersive(),
    checked: () => ui().queueOpen,
  },
  "view.playsColumn": {
    run: () => setPlaysColumn(!useHistory.getState().playsColumn),
    checked: () => useHistory.getState().playsColumn,
  },

  "sort.title": sortBy("title"),
  "sort.artist": sortBy("artist"),
  "sort.bpm": sortBy("bpm"),
  "sort.key": sortBy("key"),
  "sort.format": sortBy("format"),
  "sort.duration": sortBy("duration"),
  "sort.quality": sortBy("quality"),
  "sort.plays": sortBy("plays"),
  "sort.asc": sortDirection("asc"),
  "sort.desc": sortDirection("desc"),

  "filter.suspect": verdictFilter("suspect"),
  "filter.warning": verdictFilter("warning"),
  "filter.inconclusive": verdictFilter("inconclusive"),
  "filter.unchecked": verdictFilter("unchecked"),
  "filter.pass": verdictFilter("pass"),
  "filter.missing": onTable((key) => toggleFilter(key, "missing"), {
    checked: (_, table) => table.missing === "missing",
  }),
  "filter.damaged": onTable((key) => toggleFilter(key, "damaged"), {
    enabled: (_, table) =>
      table.damaged || useLibrary.getState().damaged.size > 0,
    checked: (_, table) => table.damaged,
  }),
  "filter.importProblems": onTable(
    (key) => toggleFilter(key, "importProblems"),
    {
      enabled: (_, table) =>
        table.importProblems || useLibrary.getState().importProblems.size > 0,
      checked: (_, table) => table.importProblems,
    },
  ),
  "filter.gridReview": onTable((key) => toggleFilter(key, "gridReview"), {
    enabled: (_, table) => table.gridReview || someGridReview(),
    checked: (_, table) => table.gridReview,
  }),
  "filter.longIntro": musicFilter("long_intro"),
  "filter.instrumental": musicFilter("instrumental"),
  "filter.tempoMoves": musicFilter("tempo_moves"),
  "filter.directOnly": onTable(toggleDirectOnly, {
    enabled: (key) => key === "library" && chosenVibe() !== null,
    checked: (key) => key === "library" && ui().vibeDirectOnly,
  }),
  "filter.clear": onTable((key) => clearFilters(key), {
    enabled: (key) => hasFilters(ui(), key),
  }),

  "visualizer.particles": scene("particles"),
  "visualizer.blackHole": scene("blackHole"),
  "visualizer.pulsar": scene("pulsar"),
  "visualizer.ink": scene("ink"),
  "visualizer.fractal": scene("fractal"),
  "visualizer.oscilloscope": scene("oscilloscope"),
  "visualizer.bars8": bars(8),
  "visualizer.bars16": bars(16),
  "visualizer.coverTint": {
    run: () => setVisualizerCoverTint(!visualizer().coverTint),
    enabled: () => showing("visualizer"),
    checked: () => visualizer().coverTint,
  },
  "visualizer.hdr": {
    run: () => setVisualizerHdr(!visualizer().hdr),
    enabled: () => showing("visualizer") && isMac(),
    checked: () => visualizer().hdr,
  },

  "theme.overtone": theme("overtone"),
  "theme.instrument": theme("instrument"),
  "theme.sleeve": theme("sleeve"),

  "track.play": onTrack((id) => playTrack(id), present),
  "track.playNext": {
    run: () => queueTracks(chosen(), "next"),
    enabled: () => chosen().length > 0,
  },
  "track.queue": {
    run: () => queueTracks(chosen(), "last"),
    enabled: () => chosen().length > 0,
  },
  "track.double": {
    run: () => openTracksInQuickDouble(chosen()),
    enabled: () => chosen().length === 1 || chosen().length === 2,
  },
  "track.inspect": onTrack(
    (id) => openTrackInspect(id, activeTable() ?? undefined),
    () => !showing("inspect"),
  ),
  // Says so when nothing is selected, like T.
  "track.tag": { run: openPalette },
  "review.verified": review("verified_ok"),
  "review.replace": review("replace_wanted"),
  "review.clear": review("unreviewed", false),
  "track.analyze": onTrack(
    (id) => void runAudit([id]),
    (track) => fileFree(track) && !analyzed(track),
  ),
  "track.integrity": onTrack((id) => void runIntegrity([id]), fileFree),
  "track.lookup": onTrack((id) => void runLookup([id]), fileFree),
  "track.history": onTrack(
    (id) => openTrackHistory(id),
    (track) => useHistory.getState().played?.has(track.id) ?? false,
  ),
  // These five look before they write, and ask. So they are available before
  // the inspector has loaded the track, and say so if there's nothing to do.
  "track.writeTags": onTrack((id) => void writeTagsWithConfirm([id]), fileFree),
  "track.restoreTags": onTrack(
    (id) => void restoreTagsWithConfirm(id),
    (track) => fileFree(track) && detailsOf(track)?.restorable !== false,
  ),
  "track.repair": onTrack((id) => void repairWithConfirm([id]), fileFree),
  "track.convert": onTrack(
    (id) => void convertWithConfirm(id),
    (track) => isConvertible(track) && idle() && !detailsOf(track)?.conversion,
  ),
  "track.discardCopy": onTrack(
    (id) => void discardCopyWithConfirm(id),
    (track) => idle() && detailsOf(track)?.conversion !== null,
  ),
  "export.cdj": exportAs("cdj"),
  "export.aac": exportAs("aac"),
  "export.mp3": exportAs("mp3"),
  "export.flac": exportAs("flac"),
  "export.aiff": exportAs("aiff"),
  "export.wav": exportAs("wav"),
  "track.next": stepInspector(1),
  "track.previous": stepInspector(-1),

  "vibe.new": { run: () => startNewVibe(), enabled: () => !immersive() },
  "vibe.nest": onVibe((id) => startNewVibe(id)),
  "vibe.rename": onVibe(startRenamingVibe),
  "vibe.move": onVibe(startMovingVibe),
  "vibe.delete": onVibe((id) => void deleteVibeWithConfirm(id)),

  "playback.toggle": {
    run: playPause,
    enabled: () => !showing("double") || double().plan !== null,
    title: () =>
      (showing("double") ? double().playing : player().playing)
        ? "Pause"
        : undefined,
  },
  "playback.next": step(1),
  "playback.previous": step(-1),
  "playback.forward": seekBy(5),
  "playback.back": seekBy(-5),
  "playback.nextPhrase": jump("phrase", 1),
  "playback.previousPhrase": jump("phrase", -1),
  "playback.nextSection": jump("section", 1),
  "playback.previousSection": jump("section", -1),
  "playback.volumeUp": changeVolume(VOLUME_STEP),
  "playback.volumeDown": changeVolume(-VOLUME_STEP),
  "playback.mute": { run: toggleMute, checked: () => player().volume === 0 },
  "playback.inspect": {
    run: toggleInspectPlaying,
    enabled: () =>
      !showing("double") &&
      (player().currentId !== null || player().currentSet !== null),
    title: () => (player().currentSet ? "Open Playing Set" : undefined),
  },
  "playback.clearQueue": {
    run: clearQueue,
    enabled: () => useQueue.getState().entries.length > 0,
  },

  "double.solo.a": onDouble(
    () => toggleDeckSolo("a"),
    () => double().solo === "a",
  ),
  "double.solo.b": onDouble(
    () => toggleDeckSolo("b"),
    () => double().solo === "b",
  ),
  "double.bass": onDouble(flipBassOwner),
  "double.swap": {
    run: swapDoubleDecks,
    enabled: () =>
      showing("double") && double().plan !== null && !double().loading,
  },
  "double.transition": onDouble(cycleTransitionPreset),
  "double.ducking": onDouble(
    toggleVocalDucking,
    () => double().transition.vocal_ducking,
  ),
  "double.masterTempo": onDouble(
    toggleStretchMode,
    () => double().stretchMode === "master_tempo",
  ),
  "double.tune": onDouble(toggleTune, () => double().tuneOpen),
  "double.drop": onDouble(() => jumpDoublePreRoll(0)),
  "double.before8": onDouble(() => jumpDoublePreRoll(8)),
  "double.before16": onDouble(() => jumpDoublePreRoll(16)),
  "double.barEarlier": onDouble(() => shiftDeckBBars(-1)),
  "double.barLater": onDouble(() => shiftDeckBBars(1)),
  "double.nudgeEarlier": onDouble(() => nudgeDeckB(-5)),
  "double.nudgeLater": onDouble(() => nudgeDeckB(5)),

  "library.scan": {
    run: () => void runScan(false),
    enabled: () => !useJobs.getState().scan.running,
  },
  "library.refresh": {
    run: () => void runScan(true),
    enabled: () => !useJobs.getState().scan.running,
  },
  "library.audit": { run: () => void auditPending(), enabled: idle },
  "library.auditAll": { run: () => void auditAll(), enabled: idle },
  "library.map": {
    run: () => void runMusicMap(null),
    enabled: () => idle() && useApple.getState().features !== null,
    title: () => {
      const { features } = useApple.getState();
      return features && features.music_understanding.state !== "ready"
        ? `Map New Tracks (May Download About ${MAP_MODELS_SIZE})`
        : undefined;
    },
  },
  "library.lookup": { run: () => void runLookup(null), enabled: idle },
  "library.integrity": { run: () => void runIntegrity(null), enabled: idle },
  "library.duplicates": {
    run: () => {
      goTo("duplicates");
      void findDuplicates();
    },
    enabled: () => idle() && useDuplicates.getState().progress === null,
  },
  "library.refreshSets": {
    run: () => void refreshSets(),
    enabled: () => (useSets.getState().catalog?.folders.length ?? 0) > 0,
  },
  "library.convert": {
    run: () => void convertAllWithConfirm(),
    enabled: idle,
  },
  "library.writeTags": {
    run: () => void writeTagsWithConfirm(null),
    enabled: idle,
  },
  "sync.serato": previewSync(SERATO, "sync-serato"),
  "sync.rekordbox": previewSync(REKORDBOX_XML, "sync-rekordbox"),
  "sync.rekordboxTags": previewSync(REKORDBOX_TAGS, "sync-rekordbox-my-tags"),
  "sync.traktor": previewSync(TRAKTOR, "sync-traktor"),
  "sync.comments": previewSync(COMMENT_TAGS, "sync-comment-tags"),
  "sync.usb": { run: () => openSync("sync-usb-stick") },
  "sync.recover": {
    run: () => openSync(),
    enabled: () => useSyncRecovery.getState().interrupted.length > 0,
  },
  "sync.restore": { run: () => openSync("sync-history") },
  "sync.restoreComments": {
    run: () => {
      openSync("sync-comment-tags");
      void restoreCommentsWithConfirm();
    },
    enabled: () => idle() && COMMENT_TAGS.use.getState().busy === null,
  },
  "library.cancel": {
    run: () => void cancellable()?.(),
    enabled: () => cancellable() !== null,
  },

  "help.shortcuts": { run: () => openModal("shortcuts") },
};

const isViewCommand = (id: string): id is ViewCommandId =>
  (VIEW_COMMAND_IDS as readonly string[]).includes(id);

/** Every id this table or a view can run, for the test against the menu. */
export const COMMAND_IDS: readonly string[] = [
  ...Object.keys(COMMANDS),
  ...VIEW_COMMAND_IDS,
];

/** Whether a dialog waits for an answer, so that nothing else may start. */
function dialogOpen(): boolean {
  return (
    ui().modal !== null ||
    ui().treeFullscreen ||
    useFileDialog.getState().open > 0
  );
}

function commandOf(id: string): Command | undefined {
  if (!isViewCommand(id)) return COMMANDS[id];
  const command = viewCommand(id);
  return (
    command && {
      run: command.run,
      enabled: () => command.enabled !== false,
      checked: () => command.checked ?? false,
    }
  );
}

export function canRun(id: string): boolean {
  const command = commandOf(id);
  return (
    command !== undefined && !dialogOpen() && (command.enabled?.() ?? true)
  );
}

/** Runs a command if the app's own control for it would work now. */
export function runCommand(id: string): void {
  if (!canRun(id)) return;
  closeContextMenu();
  commandOf(id)?.run();
}

/** What the menu shows for an item. */
export interface ItemState {
  enabled: boolean;
  checked?: boolean;
  title?: string;
}

/** The state of every item the page runs. */
export function menuItems(): Record<string, ItemState> {
  const items: Record<string, ItemState> = {};
  for (const { id, check, url } of MENU_COMMANDS) {
    if (url) continue;
    const command = commandOf(id);
    const item: ItemState = { enabled: canRun(id) };
    if (check) item.checked = command?.checked?.() ?? false;
    const title = command?.title?.();
    if (title !== undefined) item.title = title;
    items[id] = item;
  }
  return items;
}
