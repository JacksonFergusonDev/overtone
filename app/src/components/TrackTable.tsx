import { useVirtualizer, type Rect } from "@tanstack/react-virtual";
import { AlertCircle, Volume2 } from "lucide-react";
import {
  createContext,
  memo,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useRef,
  type CSSProperties,
  type DragEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type MouseEvent,
} from "react";
import { useHotkeys } from "react-hotkeys-hook";
import {
  bars,
  formatAudio,
  formatBpm,
  formatDuration,
  formatKey,
  keyBpmTitle,
  trackTitle,
} from "../lib/format";
import {
  PHONE_LAYOUT,
  TOUCH_ROWS,
  useMediaQuery,
} from "../hooks/useMediaQuery";
import { isAndroid } from "../lib/platform";
import { nextSort, type SortKey } from "../lib/sort";
import { ensurePlayed, useHistory } from "../store/history";
import type { MusicSummary, Track, TrackId, Vibe, VibeId } from "../lib/types";
import {
  openPalette,
  openTracksInQuickDouble,
  queueTracks,
} from "../store/actions";
import { openBlockMenu } from "../store/blocks";
import { openEnergyMenu } from "../store/energy";
import { openContextMenu, type ContextMenuItem } from "../store/contextMenu";
import { useLibrary } from "../store/library";
import {
  playingTrackId,
  playTrack,
  togglePlay,
  usePlayer,
} from "../store/player";
import { currentVisibleIds, useVibeMap } from "../store/selectors";
import {
  endTrackDrag,
  startTrackDrag,
  TRACK_DRAG_TYPE,
} from "../store/trackDrag";
import {
  dispatchSelection,
  openTrackInspect,
  setSelecting,
  updateTable,
  useUi,
  type TableKey,
} from "../store/ui";
import { VerdictBadge, VibePills } from "./Badges";

const ROW_HEIGHT = 30;
/** Tall enough to tap. */
const TOUCH_ROW_HEIGHT = 44;
/** Title over artist, as music apps on phones lay out their lists. */
const PHONE_ROW_HEIGHT = 56;

/**
 * Lets tests give the virtualizer a fixed viewport, since jsdom has no
 * layout and would otherwise render no rows.
 */
export const TableRectContext = createContext<Rect | null>(null);

interface Column {
  id: string;
  label: string;
  sort: SortKey | null;
  className: string;
}

const COLUMNS: Column[] = [
  { id: "state", label: "", sort: null, className: "col-state" },
  { id: "title", label: "Title", sort: "title", className: "col-title" },
  { id: "artist", label: "Artist", sort: "artist", className: "col-artist" },
  { id: "bpm", label: "BPM", sort: "bpm", className: "col-bpm num" },
  { id: "key", label: "Key", sort: "key", className: "col-key" },
  { id: "format", label: "Format", sort: "format", className: "col-format" },
  {
    id: "duration",
    label: "Time",
    sort: "duration",
    className: "col-time num",
  },
  {
    id: "quality",
    label: "Quality",
    sort: "quality",
    className: "col-quality",
  },
  { id: "vibes", label: "Vibes", sort: null, className: "col-vibes" },
];

/** Shown once any track has a music map (Music Understanding, macOS 27). */
const MUSIC_COLUMNS: Column[] = [
  { id: "intro", label: "Intro", sort: null, className: "col-intro num" },
  { id: "outro", label: "Outro", sort: null, className: "col-outro num" },
];

/** From the play history. Shown when turned on in Settings. */
const PLAYS_COLUMN: Column = {
  id: "plays",
  label: "Plays",
  sort: "plays",
  className: "col-plays num",
};

/** Hover text for the Intro or Outro cell. */
export function mixTitle(
  summary: MusicSummary,
  end: "intro" | "outro",
): string {
  const vocal =
    end === "intro"
      ? summary.vocal_free_intro_bars
      : summary.vocal_free_outro_bars;
  const drums =
    end === "intro" ? summary.drumless_intro_bars : summary.drumless_outro_bars;
  const lines = [
    summary.instrumental ? "Instrumental" : `${bars(vocal)} without vocals`,
  ];
  if (drums > 0) lines.push(`${bars(drums)} without drums`);
  return lines.join("\n");
}

export const rowDomId = (key: TableKey, id: TrackId): string =>
  `${key}-row-${id}`;

interface RowProps {
  track: Track;
  tableKey: TableKey;
  index: number;
  start: number;
  selected: boolean;
  focused: boolean;
  playing: boolean;
  vibes: ReadonlyMap<VibeId, Vibe>;
  /** Undefined when the library shows no music columns. */
  music?: MusicSummary | null;
  /** Undefined when the Plays column is off. */
  plays?: number;
  /** Shows the artist under the title, where the Artist column is hidden. */
  subtitle: boolean;
}

const TrackRow = memo(function TrackRow({
  track,
  tableKey,
  index,
  start,
  selected,
  focused,
  playing,
  vibes,
  music,
  plays,
  subtitle,
}: RowProps) {
  const title = trackTitle(track);
  const artist = track.tags.artist ?? "";
  const audio = formatAudio(track.properties);
  const keyBpm = track.key_bpm;
  const missing = track.missing_since !== null;
  const classes = ["row", "track-grid"];
  if (selected) classes.push("selected");
  if (focused) classes.push("focused");
  if (missing) classes.push("missing");
  if (playing) classes.push("playing");
  return (
    <div
      role="row"
      id={rowDomId(tableKey, track.id)}
      className={classes.join(" ")}
      aria-selected={selected}
      aria-rowindex={index + 2}
      data-id={track.id}
      // A long press opens the menu on Android, so it can't start a drag.
      draggable={!isAndroid()}
      style={{ transform: `translateY(${start}px)` }}
    >
      <span role="gridcell" className="cell col-state">
        {missing ? (
          <AlertCircle
            size={14}
            aria-label="File missing"
            className="icon-missing"
          />
        ) : playing ? (
          <Volume2
            size={14}
            aria-label="Now playing"
            className="icon-playing"
          />
        ) : null}
      </span>
      <span role="gridcell" className="cell col-title" title={title}>
        {subtitle ? (
          <>
            <span className="row-title">{title}</span>
            {/* The Artist column is hidden; screen readers have it there. */}
            <span className="row-subtitle" aria-hidden="true">
              {artist}
            </span>
          </>
        ) : (
          title
        )}
      </span>
      <span role="gridcell" className="cell col-artist" title={artist}>
        {artist}
      </span>
      <span
        role="gridcell"
        className={`cell col-bpm num${keyBpm.bpm_disagrees || keyBpm.bpm_review ? " disagrees" : ""}`}
        title={keyBpmTitle(keyBpm, "bpm") || undefined}
      >
        {formatBpm(keyBpm.bpm) || (keyBpm.bpm_review ? "—" : "")}
      </span>
      <span
        role="gridcell"
        className={`cell col-key${keyBpm.key_disagrees ? " disagrees" : ""}`}
        title={keyBpmTitle(keyBpm, "key") || undefined}
      >
        {formatKey(keyBpm)}
      </span>
      <span
        role="gridcell"
        className="cell col-format"
        title={`${audio.label} ${audio.detail}`.trim()}
      >
        {audio.label}
        {audio.detail && <span className="dim"> {audio.detail}</span>}
      </span>
      <span role="gridcell" className="cell col-time num">
        {formatDuration(track.properties.duration_ms)}
      </span>
      <span role="gridcell" className="cell col-quality">
        <VerdictBadge quality={track.quality} />
      </span>
      <span role="gridcell" className="cell col-vibes">
        <VibePills ids={track.vibes} vibes={vibes} />
      </span>
      {music !== undefined && (
        <>
          <span
            role="gridcell"
            className="cell col-intro num"
            title={music ? mixTitle(music, "intro") : undefined}
          >
            {music && (music.instrumental ? "—" : music.vocal_free_intro_bars)}
          </span>
          <span
            role="gridcell"
            className="cell col-outro num"
            title={music ? mixTitle(music, "outro") : undefined}
          >
            {music && (music.instrumental ? "—" : music.vocal_free_outro_bars)}
          </span>
        </>
      )}
      {plays !== undefined && (
        <span
          role="gridcell"
          className={`cell col-plays num${plays === 0 ? " dim" : ""}`}
        >
          {plays}
        </span>
      )}
    </div>
  );
});

/** Plays a tapped track. The current one carries on instead of restarting. */
function playOrResume(id: TrackId): void {
  const player = usePlayer.getState();
  if (id !== playingTrackId(player)) playTrack(id);
  else if (!player.playing) togglePlay();
}

export interface TrackTableProps {
  tableKey: TableKey;
  ids: readonly TrackId[];
  label: string;
}

export function TrackTable({ tableKey, ids, label }: TrackTableProps) {
  const tracks = useLibrary((s) => s.tracks);
  const music = useLibrary((s) => s.music);
  const showMusic = music.size > 0;
  const playsColumn = useHistory((s) => s.playsColumn);
  const played = useHistory((s) => s.played);
  // Without any history the column would only be zeros.
  const plays = playsColumn && played && played.size > 0 ? played : null;
  const columns = [
    ...COLUMNS,
    ...(showMusic ? MUSIC_COLUMNS : []),
    ...(plays ? [PLAYS_COLUMN] : []),
  ];
  useEffect(() => {
    if (playsColumn) void ensurePlayed();
  }, [playsColumn]);
  const vibes = useVibeMap();
  const sort = useUi((s) => s.tables[tableKey].sort);
  const selection = useUi((s) => s.tables[tableKey].selection);
  const currentId = usePlayer(playingTrackId);
  const fixedRect = useContext(TableRectContext);
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const phone = useMediaQuery(PHONE_LAYOUT);
  const touch = useMediaQuery(TOUCH_ROWS);
  const rowHeight = phone
    ? PHONE_ROW_HEIGHT
    : touch
      ? TOUCH_ROW_HEIGHT
      : ROW_HEIGHT;

  // The app doesn't use React Compiler; rows memoize themselves.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count: ids.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: 12,
    getItemKey: (index) => ids[index],
    ...(fixedRect
      ? {
          initialRect: fixedRect,
          observeElementRect: (_: unknown, cb: (rect: Rect) => void) => {
            cb(fixedRect);
            return undefined;
          },
        }
      : {}),
  });

  useLayoutEffect(() => {
    // Rows keep their measured positions until told that the height changed.
    virtualizer.measure();
  }, [rowHeight, virtualizer]);

  const cursor = selection.cursor;
  const cursorIndex = cursor === null ? -1 : ids.indexOf(cursor);
  useEffect(() => {
    if (cursorIndex >= 0)
      virtualizer.scrollToIndex(cursorIndex, { align: "auto" });
  }, [cursorIndex, virtualizer]);

  const pageSize = () =>
    Math.max(
      1,
      Math.floor(
        (scrollRef.current?.clientHeight || rowHeight * 10) / rowHeight,
      ) - 1,
    );

  const gridRef = useHotkeys<HTMLDivElement>(
    [
      "up",
      "down",
      "shift+up",
      "shift+down",
      "home",
      "end",
      "shift+home",
      "shift+end",
      "pageup",
      "pagedown",
      "shift+pageup",
      "shift+pagedown",
      "enter",
      "mod+a",
      "escape",
    ],
    (event) => {
      const order = currentVisibleIds(tableKey);
      const extend = event.shiftKey;
      const move = (delta: number) =>
        dispatchSelection(tableKey, { type: "move", delta, order, extend });
      switch (event.code) {
        case "ArrowUp":
          return move(-1);
        case "ArrowDown":
          return move(1);
        case "Home":
          return move(-order.length);
        case "End":
          return move(order.length);
        case "PageUp":
          return move(-pageSize());
        case "PageDown":
          return move(pageSize());
        case "Enter": {
          const id = useUi.getState().tables[tableKey].selection.cursor;
          if (id !== null) playTrack(id);
          return;
        }
        case "KeyA":
          return dispatchSelection(tableKey, { type: "all", order });
        case "Escape":
          return dispatchSelection(tableKey, { type: "clear" });
      }
    },
    { scopes: "table", preventDefault: true },
  );

  const rowIdFromEvent = (event: MouseEvent | DragEvent): TrackId | null => {
    const row = (event.target as HTMLElement).closest<HTMLElement>("[data-id]");
    return row ? Number(row.dataset.id) : null;
  };

  const onClick = useCallback(
    (event: MouseEvent) => {
      const id = rowIdFromEvent(event);
      if (id === null) return;
      if (event.shiftKey) {
        dispatchSelection(tableKey, {
          type: "range",
          id,
          order: currentVisibleIds(tableKey),
        });
      } else if (
        event.metaKey ||
        event.ctrlKey ||
        useUi.getState().selecting === tableKey
      ) {
        dispatchSelection(tableKey, { type: "toggle", id });
      } else {
        dispatchSelection(tableKey, { type: "select", id });
        if (isAndroid()) playOrResume(id);
      }
    },
    [tableKey],
  );

  const onDoubleClick = useCallback((event: MouseEvent) => {
    if (isAndroid()) return; // The first tap already played it.
    const id = rowIdFromEvent(event);
    if (id !== null) playTrack(id);
  }, []);

  const openRowMenu = useCallback(
    (id: TrackId, x: number, y: number) => {
      const current = useUi.getState().tables[tableKey].selection;
      let targetIds: TrackId[];
      if (current.selected.has(id)) {
        targetIds = currentVisibleIds(tableKey).filter((t) =>
          current.selected.has(t),
        );
      } else {
        dispatchSelection(tableKey, { type: "select", id });
        targetIds = [id];
      }

      const queueItems: ContextMenuItem[] = [
        {
          label: "Play Next",
          shortcut: "Shift Q",
          onSelect: () => queueTracks(targetIds, "next"),
        },
        {
          label: "Add to Queue",
          shortcut: "Q",
          onSelect: () => queueTracks(targetIds, "last"),
        },
      ];
      const items: ContextMenuItem[] = [];
      if (targetIds.length === 1) {
        const trackId = targetIds[0];
        items.push(
          {
            label: "Play",
            shortcut: "Enter",
            onSelect: () => playTrack(trackId),
          },
          ...queueItems,
          {
            label: "Open in Quick Double (Deck A)",
            shortcut: "D",
            onSelect: () => openTracksInQuickDouble([trackId]),
          },
          {
            label: "Inspect Track",
            shortcut: "Shift I",
            onSelect: () => openTrackInspect(trackId, tableKey),
          },
          { type: "separator" },
          {
            label: "Tag Vibes…",
            shortcut: "T",
            onSelect: () => openPalette(),
          },
        );
      } else if (targetIds.length === 2) {
        items.push(
          ...queueItems,
          {
            label: "Quick Double Selected Pair (A + B)",
            shortcut: "D",
            onSelect: () => openTracksInQuickDouble(targetIds),
          },
          { type: "separator" },
          {
            label: "Tag Vibes (2 tracks)…",
            shortcut: "T",
            onSelect: () => openPalette(),
          },
        );
      } else {
        items.push(
          ...queueItems,
          {
            label: "Quick Double (select at most 2 tracks)",
            disabled: true,
            onSelect: () => {},
          },
          { type: "separator" },
          {
            label: `Tag Vibes (${targetIds.length} tracks)…`,
            shortcut: "T",
            onSelect: () => openPalette(),
          },
        );
      }

      if (!isAndroid()) {
        items.push(
          {
            label: "Add to Block…",
            onSelect: () => openBlockMenu(targetIds, x, y),
          },
          {
            label: "Set Energy…",
            onSelect: () => openEnergyMenu(targetIds, x, y),
          },
        );
      }

      if (isAndroid() && useUi.getState().selecting !== tableKey) {
        items.push({
          label: "Select Several…",
          onSelect: () => setSelecting(tableKey),
        });
      }

      openContextMenu(x, y, items);
    },
    [tableKey],
  );

  const onContextMenu = useCallback(
    (event: MouseEvent) => {
      const id = rowIdFromEvent(event);
      if (id === null) return;
      event.preventDefault();
      event.stopPropagation();
      openRowMenu(id, event.clientX, event.clientY);
    },
    [openRowMenu],
  );

  // The keyboard's way to a right click: the menu key, or Shift F10.
  const onKeyDown = (event: ReactKeyboardEvent) => {
    const menuKey =
      event.key === "ContextMenu" || (event.key === "F10" && event.shiftKey);
    if (!menuKey || cursor === null) return;
    const row = document.getElementById(rowDomId(tableKey, cursor));
    if (!row) return;
    event.preventDefault();
    const rect = row.getBoundingClientRect();
    openRowMenu(cursor, rect.left + 36, rect.bottom);
  };

  const onDragStart = useCallback(
    (event: DragEvent) => {
      const id = rowIdFromEvent(event);
      if (id === null) return;
      let dragged: TrackId[];
      const current = useUi.getState().tables[tableKey].selection;
      if (current.selected.has(id)) {
        dragged = currentVisibleIds(tableKey).filter((t) =>
          current.selected.has(t),
        );
      } else {
        dispatchSelection(tableKey, { type: "select", id });
        dragged = [id];
      }
      event.dataTransfer.setData(TRACK_DRAG_TYPE, JSON.stringify(dragged));
      event.dataTransfer.setData(
        "text/plain",
        `${dragged.length} ${dragged.length === 1 ? "track" : "tracks"}`,
      );
      event.dataTransfer.effectAllowed = "copy";
      startTrackDrag(dragged, event.clientX, event.clientY);
    },
    [tableKey],
  );

  const activeDescendant =
    cursor !== null && cursorIndex >= 0
      ? rowDomId(tableKey, cursor)
      : undefined;

  return (
    <div
      ref={gridRef}
      className={`table${showMusic ? " with-music" : ""}${plays ? " with-plays" : ""}`}
      role="grid"
      data-table={tableKey}
      aria-label={label}
      aria-rowcount={ids.length + 1}
      aria-colcount={columns.length}
      aria-multiselectable="true"
      aria-activedescendant={activeDescendant}
      tabIndex={0}
      onKeyDown={onKeyDown}
    >
      <div role="rowgroup" className="table-head">
        <div role="row" className="track-grid head-row" aria-rowindex={1}>
          {columns.map((column) => {
            const sorted = column.sort !== null && sort.key === column.sort;
            return (
              <span
                key={column.id}
                role="columnheader"
                className={`cell ${column.className}`}
                aria-sort={
                  sorted
                    ? sort.dir === "asc"
                      ? "ascending"
                      : "descending"
                    : undefined
                }
              >
                {column.sort ? (
                  <button
                    type="button"
                    className="sort-button"
                    tabIndex={-1}
                    onClick={() =>
                      updateTable(tableKey, {
                        sort: nextSort(sort, column.sort as SortKey),
                      })
                    }
                  >
                    {column.label}
                    {sorted && (
                      <span aria-hidden="true" className="sort-arrow">
                        {sort.dir === "asc" ? "▲" : "▼"}
                      </span>
                    )}
                  </button>
                ) : (
                  column.label
                )}
              </span>
            );
          })}
        </div>
      </div>
      <div
        ref={scrollRef}
        role="rowgroup"
        className="table-body"
        onClick={onClick}
        onDoubleClick={onDoubleClick}
        onContextMenu={onContextMenu}
        onDragStart={onDragStart}
        onDragEnd={endTrackDrag}
      >
        <div
          className="table-spacer"
          style={
            {
              height: virtualizer.getTotalSize(),
              "--row-h": `${rowHeight}px`,
            } as CSSProperties
          }
        >
          {virtualizer.getVirtualItems().map((item) => {
            const id = ids[item.index];
            const track = tracks.get(id);
            if (!track) return null;
            return (
              <TrackRow
                key={id}
                track={track}
                tableKey={tableKey}
                index={item.index}
                start={item.start}
                selected={selection.selected.has(id)}
                focused={cursor === id}
                playing={currentId === id}
                vibes={vibes}
                music={showMusic ? (music.get(id) ?? null) : undefined}
                plays={plays ? (plays.get(id)?.plays ?? 0) : undefined}
                subtitle={phone}
              />
            );
          })}
        </div>
      </div>
    </div>
  );
}
