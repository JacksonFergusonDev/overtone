import { isAndroid } from "../lib/platform";
import { Maximize2, Search, X } from "lucide-react";
import { useHotkeys } from "react-hotkeys-hook";
import { useRef } from "react";
import {
  LONG_INTRO_BARS,
  type MissingFilter,
  type MusicFilter,
} from "../lib/filter";
import { VERDICT_LABEL } from "../lib/format";
import type { QualityVerdict } from "../lib/types";
import { useLibrary } from "../store/library";
import { auditionQuickDouble, goTo, openPalette } from "../store/actions";
import {
  useGridReviewCount,
  useVibeMap,
  useVisibleIds,
} from "../store/selectors";
import {
  clearFilters,
  hasFilters,
  openTrackInspect,
  setSelecting,
  showVibe,
  updateTable,
  useUi,
  type TableKey,
} from "../store/ui";
import { TrackTable } from "./TrackTable";
import { QuickDoubleIcon, VibeIcon } from "./icons";

const VERDICTS: QualityVerdict[] = [
  "suspect",
  "warning",
  "inconclusive",
  "unchecked",
  "pass",
];

const MUSIC_CHIPS: {
  filter: Exclude<MusicFilter, "any">;
  label: string;
  title: string;
}[] = [
  {
    filter: "long_intro",
    label: "Long intro",
    title: `At least ${LONG_INTRO_BARS} bars before the vocals come in, or no vocals at all`,
  },
  {
    filter: "instrumental",
    label: "Instrumental",
    title: "Vocals for less than 5% of the track",
  },
  {
    filter: "tempo_moves",
    label: "Tempo moves",
    title:
      "The beat grid doesn't hold one tempo: live-played, a tempo change, or a stretch read at another tempo. A fixed grid in a DJ app won't fit all of it.",
  },
];

function FilterBar({ tableKey }: { tableKey: TableKey }) {
  const table = useUi((s) => s.tables[tableKey]);
  const damagedCount = useLibrary((s) => s.damaged.size);
  const importCount = useLibrary((s) => s.importProblems.size);
  const gridCount = useGridReviewCount();
  const hasMusic = useLibrary((s) => s.music.size > 0);
  const active = useUi((s) => s.view === tableKey);
  const vibeFilter = useUi((s) => s.vibeFilter);
  const directOnly = useUi((s) => s.vibeDirectOnly);
  const vibes = useVibeMap();
  const inputRef = useRef<HTMLInputElement | null>(null);

  useHotkeys(
    ["slash", "mod+f"],
    () => {
      inputRef.current?.focus();
      inputRef.current?.select();
    },
    { scopes: "global", enabled: active, preventDefault: true },
  );

  const toggleVerdict = (verdict: QualityVerdict) => {
    const verdicts = table.verdicts.includes(verdict)
      ? table.verdicts.filter((v) => v !== verdict)
      : [...table.verdicts, verdict];
    updateTable(tableKey, { verdicts });
  };

  const vibe =
    tableKey === "library" && vibeFilter !== null
      ? vibes.get(vibeFilter)
      : undefined;

  return (
    <div className="filter-bar" role="search">
      <label className="search">
        <Search size={14} aria-hidden="true" />
        <input
          ref={inputRef}
          type="search"
          aria-label="Search title, artist, album, or comment"
          placeholder="Search"
          value={table.query}
          onChange={(event) =>
            updateTable(tableKey, { query: event.target.value })
          }
          onKeyDown={(event) => {
            if (event.key === "Escape") {
              if (table.query) updateTable(tableKey, { query: "" });
              else event.currentTarget.blur();
            } else if (event.key === "Enter" || event.key === "ArrowDown") {
              // Jump into the results.
              event.preventDefault();
              event.currentTarget
                .closest(".view")
                ?.querySelector<HTMLElement>("[role=grid]")
                ?.focus();
            }
          }}
        />
      </label>
      {/* One sideways-scrolling row on a phone; part of the bar on desktop. */}
      <div className="filter-chips">
        {tableKey === "library" && (
          <div className="chips" role="group" aria-label="Filter by verdict">
            {VERDICTS.map((verdict) => (
              <button
                key={verdict}
                type="button"
                className={`chip verdict-chip verdict-${verdict}`}
                aria-pressed={table.verdicts.includes(verdict)}
                onClick={() => toggleVerdict(verdict)}
              >
                {VERDICT_LABEL[verdict]}
              </button>
            ))}
          </div>
        )}
        <button
          type="button"
          className="chip"
          aria-pressed={table.missing === "missing"}
          onClick={() =>
            updateTable(tableKey, {
              missing: (table.missing === "missing"
                ? "any"
                : "missing") as MissingFilter,
            })
          }
        >
          Missing
        </button>
        {(damagedCount > 0 || table.damaged) && (
          <button
            type="button"
            className="chip"
            aria-pressed={table.damaged}
            title="Tracks whose integrity check found decode errors in the music"
            onClick={() => updateTable(tableKey, { damaged: !table.damaged })}
          >
            Damaged <span className="chip-count">{damagedCount}</span>
          </button>
        )}
        {(importCount > 0 || table.importProblems) && (
          <button
            type="button"
            className="chip"
            aria-pressed={table.importProblems}
            title="Tracks DJ apps are likely to refuse to import: wrong extension, truncation, or broken tags"
            onClick={() =>
              updateTable(tableKey, { importProblems: !table.importProblems })
            }
          >
            May not import <span className="chip-count">{importCount}</span>
          </button>
        )}
        {(gridCount > 0 || table.gridReview) && (
          <button
            type="button"
            className="chip"
            aria-pressed={table.gridReview}
            title="Tracks where the two beat analyses disagree: check the grid by ear in the Visualizer"
            onClick={() =>
              updateTable(tableKey, { gridReview: !table.gridReview })
            }
          >
            Check grid <span className="chip-count">{gridCount}</span>
          </button>
        )}
        {(hasMusic || table.music !== "any") && (
          <div className="chips" role="group" aria-label="Filter by track map">
            {MUSIC_CHIPS.map(({ filter, label, title }) => (
              <button
                key={filter}
                type="button"
                className="chip"
                aria-pressed={table.music === filter}
                title={title}
                onClick={() =>
                  updateTable(tableKey, {
                    music: table.music === filter ? "any" : filter,
                  })
                }
              >
                {label}
              </button>
            ))}
          </div>
        )}
        {vibe && (
          <button
            type="button"
            className="chip"
            aria-pressed={directOnly}
            onClick={() => useUi.setState({ vibeDirectOnly: !directOnly })}
          >
            Direct tracks only
          </button>
        )}
        {vibe && (
          <span className="chip chip-vibe">
            <span className="truncate" title={vibe.path}>
              Vibe: {vibe.path}
            </span>
            <button
              type="button"
              className="chip-clear"
              aria-label={`Stop filtering by ${vibe.path}`}
              onClick={() => showVibe(null)}
            >
              <X size={12} aria-hidden="true" />
            </button>
          </span>
        )}
      </div>
    </div>
  );
}

/** Why a table shows nothing, and the way out of it. */
function EmptyTable({
  tableKey,
  vibe,
}: {
  tableKey: TableKey;
  /** The path of the vibe the library is showing. */
  vibe: string | undefined;
}) {
  const total = useLibrary((s) => s.order.length);
  const filtered = useUi((s) => hasFilters(s, tableKey));
  if (total === 0) {
    return (
      <div className="empty">
        <p>Your library is empty. Add a folder in Settings, then scan it.</p>
        <button
          type="button"
          className="btn btn-primary"
          onClick={() => goTo("settings")}
        >
          Open Settings
        </button>
      </div>
    );
  }
  if (filtered) {
    return (
      <div className="empty">
        <p>No tracks match these filters.</p>
        <button
          type="button"
          className="btn"
          onClick={() => clearFilters(tableKey)}
        >
          Clear search and filters
        </button>
      </div>
    );
  }
  if (tableKey === "review") {
    return (
      <p className="empty">
        Nothing needs review. Flagged tracks appear here after an audit.
      </p>
    );
  }
  return (
    <div className="empty">
      <p>
        {vibe ? `No tracks in ${vibe} yet. ` : "No tracks to show. "}
        {isAndroid()
          ? "Hold a track in All Tracks and choose Tag Vibes."
          : "Select tracks in All Tracks and press T, or drag them onto the vibe."}
      </p>
      <button type="button" className="btn" onClick={() => goTo("library")}>
        Open All Tracks
      </button>
    </div>
  );
}

export function LibraryView({ tableKey }: { tableKey: TableKey }) {
  const ids = useVisibleIds(tableKey);
  const selectedCount = useUi(
    (s) => s.tables[tableKey].selection.selected.size,
  );
  const cursor = useUi((s) => s.tables[tableKey].selection.cursor);
  const selecting = useUi((s) => s.selecting === tableKey);
  const vibeFilter = useUi((s) => s.vibeFilter);
  const vibes = useVibeMap();
  const vibe =
    tableKey === "library" && vibeFilter !== null
      ? vibes.get(vibeFilter)
      : undefined;
  const title =
    tableKey === "review" ? "Needs review" : (vibe?.path ?? "All Tracks");

  return (
    <div className="view table-view">
      <header className="view-header">
        <h1 className="view-title truncate" title={title}>
          {title}
        </h1>
        <span className="view-count num" aria-live="polite">
          {ids.length.toLocaleString()} {ids.length === 1 ? "track" : "tracks"}
          {selectedCount > 0 && ` · ${selectedCount.toLocaleString()} selected`}
        </span>
        <div className="view-header-actions">
          {selecting && (
            <>
              <button
                type="button"
                className="btn btn-small"
                disabled={selectedCount === 0}
                onClick={() => openPalette()}
              >
                <VibeIcon size={13} aria-hidden="true" />
                Tag vibes
              </button>
              <button
                type="button"
                className="btn btn-small"
                onClick={() => setSelecting(null)}
              >
                Done
              </button>
            </>
          )}
          {!selecting && cursor !== null && (
            <>
              <button
                type="button"
                className="btn btn-small"
                aria-label="Double"
                title="Audition in Quick Double (D)"
                onClick={() => auditionQuickDouble()}
              >
                <QuickDoubleIcon size={13} aria-hidden="true" />
                <span className="btn-label">Double</span>
              </button>
              <button
                type="button"
                className="btn btn-small"
                aria-label="Inspect"
                title="Open full track inspector (Shift I)"
                onClick={() => openTrackInspect(cursor, tableKey)}
              >
                <Maximize2 size={13} aria-hidden="true" />
                <span className="btn-label">Inspect</span>
              </button>
            </>
          )}
          {/* Last, so it stays put when a selection adds the others. */}
          {tableKey === "library" && !isAndroid() && !selecting && (
            <button
              type="button"
              className="btn btn-small"
              onClick={() => goTo("collection")}
            >
              Import Collection
            </button>
          )}
        </div>
      </header>
      <FilterBar tableKey={tableKey} />
      {ids.length === 0 ? (
        <EmptyTable tableKey={tableKey} vibe={vibe?.path} />
      ) : (
        <TrackTable tableKey={tableKey} ids={ids} label={title} />
      )}
    </div>
  );
}
