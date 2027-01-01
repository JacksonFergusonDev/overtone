import type { HistoryTable } from "../../bindings/HistoryTable";
import type { MusicFilter } from "../../lib/filter";
import { nextSort, type SortDirection, type SortKey } from "../../lib/sort";
import type {
  QualityVerdict,
  ReviewStatus,
  Track,
  TrackId,
} from "../../lib/types";
import {
  goTo,
  openPalette,
  openTracksInQuickDouble,
  queueTracks,
  reviewTrack,
  selectedTrackIds,
  stepInspectedTrack,
} from "../../store/actions";
import {
  filteredCheckItems,
  stepCheckInspect,
  useCheck,
} from "../../store/check";
import { useDetails } from "../../store/details";
import {
  exportHistory,
  importHistory,
  openHistoryExport,
  openTrackHistory,
  useHistory,
} from "../../store/history";
import {
  convertWithConfirm,
  discardCopyWithConfirm,
  exportCopy,
  isConvertible,
  repairWithConfirm,
  restoreTagsWithConfirm,
  runIntegrity,
  runLookup,
  writeTagsWithConfirm,
  type ExportPreset,
} from "../../store/jobRunners";
import { runAudit, useJobs } from "../../store/jobs";
import { useLibrary } from "../../store/library";
import { addLibraryFolder } from "../../store/libraryTasks";
import { playTrack } from "../../store/player";
import { currentVisibleIds } from "../../store/selectors";
import { chooseSetsFolder, useSets } from "../../store/sets";
import {
  activeTable,
  clearFilters,
  dispatchSelection,
  hasFilters,
  navView,
  openTrackInspect,
  toggleDirectOnly,
  toggleFilter,
  toggleMusicFilter,
  toggleVerdictFilter,
  updateTable,
  useUi,
  type TableKey,
  type TableState,
} from "../../store/ui";
import {
  deleteVibeWithConfirm,
  startMovingVibe,
  startNewVibe,
  startRenamingVibe,
} from "../../store/vibeEditor";
import { useVisualizer } from "../../store/visualizer";
import {
  idle,
  immersive,
  showing,
  ui,
  type Command,
  type MenuDomain,
} from "./types";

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

function somePadded(): boolean {
  for (const track of useLibrary.getState().tracks.values()) {
    if (track.quality?.bit_depth_padded) return true;
  }
  return false;
}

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

const exportHistoryAs = (table: () => HistoryTable | null): Command => ({
  run: () => {
    openHistoryExport();
    void exportHistory(table());
  },
  enabled: () => useHistory.getState().report?.record.entries !== 0,
});

export const libraryDomain: MenuDomain = {
  stores: [
    useUi,
    useLibrary,
    useHistory,
    useDetails,
    useJobs,
    useCheck,
    useSets,
    useVisualizer,
  ],
  commands: {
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

    "edit.selectTracks": onTable(
      (key) =>
        dispatchSelection(key, { type: "all", order: currentVisibleIds(key) }),
      { enabled: (key) => currentVisibleIds(key).length > 0 },
    ),
    "edit.deselectTracks": onTable(
      (key) => dispatchSelection(key, { type: "clear" }),
      { enabled: (_, { selection }) => selection.selected.size > 0 },
    ),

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
    "filter.padded": onTable((key) => toggleFilter(key, "padded"), {
      enabled: (_, table) => table.padded || somePadded(),
      checked: (_, table) => table.padded,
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
    "track.writeTags": onTrack(
      (id) => void writeTagsWithConfirm([id]),
      fileFree,
    ),
    "track.restoreTags": onTrack(
      (id) => void restoreTagsWithConfirm(id),
      (track) => fileFree(track) && detailsOf(track)?.restorable !== false,
    ),
    "track.repair": onTrack((id) => void repairWithConfirm([id]), fileFree),
    "track.convert": onTrack(
      (id) => void convertWithConfirm(id),
      (track) =>
        isConvertible(track) && idle() && !detailsOf(track)?.conversion,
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
  },
};
