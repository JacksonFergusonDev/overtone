import {
  defaultRangeExtractor,
  useVirtualizer,
  type Range,
  type Rect,
} from "@tanstack/react-virtual";
import { GripVertical, X } from "lucide-react";
import {
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent,
  type PointerEvent,
  type ReactNode,
} from "react";
import { TOUCH_ROWS, useMediaQuery } from "../hooks/useMediaQuery";
import { formatClock, trackTitle } from "../lib/format";
import { isAndroid } from "../lib/platform";
import type { Track, TrackId } from "../lib/types";
import { useLibrary } from "../store/library";
import { playFromSource, playQueued } from "../store/player";
import {
  clearQueue,
  moveUpcoming,
  removeUpcoming,
  useQueue,
  type Place,
  type PlaySource,
  type QueueEntry,
} from "../store/queue";
import { setQueueOpen } from "../store/ui";
import { TableRectContext } from "./TrackTable";

const HEADING_HEIGHT = 36;
const ROW_HEIGHT = 44;
const TOUCH_ROW_HEIGHT = 56;
/** How close to an edge a drag scrolls the list, and how fast. */
const SCROLL_EDGE_PX = 40;
const SCROLL_PX_PER_MS = 0.6;

/** A row of the panel. `slot` counts the rows of its own list. */
interface Row {
  kind: "row";
  id: string;
  place: Place;
  slot: number;
  trackId: TrackId;
}

type Item = { kind: "heading"; id: string; text: string } | Row;

/** A track on the move, in pixels from the top of the list. */
interface Drag {
  id: string;
  /** Where in the row it was picked up. */
  grab: number;
  pointer: number;
}

/** The queue as rows. */
function queueRows(entries: readonly QueueEntry[]): Row[] {
  return entries.map((entry, slot) => ({
    kind: "row",
    id: `q${entry.key}`,
    place: { list: "queue", index: slot },
    slot,
    trackId: entry.trackId,
  }));
}

/** What the source plays after its current track, leaving out missing files. */
function sourceRows(
  source: PlaySource | null,
  tracks: ReadonlyMap<TrackId, Track>,
): Row[] {
  const rows: Row[] = [];
  if (source === null) return rows;
  const seen = new Map<TrackId, number>();
  for (let index = source.index + 1; index < source.ids.length; index += 1) {
    const trackId = source.ids[index];
    if (tracks.get(trackId)?.missing_since !== null) continue;
    const nth = seen.get(trackId) ?? 0;
    seen.set(trackId, nth + 1);
    rows.push({
      kind: "row",
      id: `s${trackId}-${nth}`,
      place: { list: "source", index },
      slot: rows.length,
      trackId,
    });
  }
  return rows;
}

/**
 * The place of slot `slot` in a list once `row` is taken out. The source's
 * missing files have no slot, so its places come from the rows around it.
 */
function placeOf(
  list: Place["list"],
  slot: number,
  row: Row,
  upcoming: readonly Row[],
): Place {
  if (list === "queue") return { list, index: slot };
  const own = row.place.list === "source";
  const rest = (n: number) => upcoming[own && n >= row.slot ? n + 1 : n];
  const indexOf = (other: Row) =>
    other.place.index - (own && other.place.index > row.place.index ? 1 : 0);
  const after = rest(slot);
  if (after) return { list, index: indexOf(after) };
  const before = rest(slot - 1);
  return { list, index: before ? indexOf(before) + 1 : row.place.index };
}

interface Drop {
  list: Place["list"];
  slot: number;
  /** The dragged row's top, kept inside the list. */
  top: number;
  /** Its index among the panel's items if it is dropped here. */
  item: number;
}

/** Where a row dragged to `top` would land. */
function dropAt(
  top: number,
  row: Row,
  queued: number,
  upcoming: number,
  rowHeight: number,
): Drop {
  const inQueue = row.place.list === "queue";
  // The slots left once the row is taken out. A list's heading stays.
  const queueSlots = inQueue ? queued - 1 : queued;
  const sourceSlots = inQueue ? upcoming : upcoming - 1;
  const queueEnd = queued > 0 ? HEADING_HEIGHT + queueSlots * rowHeight : 0;
  const sourceTop = queueEnd + HEADING_HEIGHT;
  const lowest = upcoming > 0 ? sourceTop + sourceSlots * rowHeight : queueEnd;
  const at = Math.min(lowest, Math.max(HEADING_HEIGHT, top));
  if (queued > 0 && (upcoming === 0 || at < sourceTop - HEADING_HEIGHT / 2)) {
    const slot = Math.min(
      queueSlots,
      Math.round((at - HEADING_HEIGHT) / rowHeight),
    );
    return { list: "queue", slot, top: at, item: 1 + slot };
  }
  const slot = Math.max(0, Math.round((at - sourceTop) / rowHeight));
  const before = queued > 0 ? 1 + queueSlots : 0;
  return { list: "source", slot, top: at, item: before + 1 + slot };
}

/** A track in the panel. Plays on a double click, a tap, or Enter. */
function RowTrack({ track, onPlay }: { track: Track; onPlay: () => void }) {
  const missing = track.missing_since !== null;
  const title = trackTitle(track);
  return (
    <>
      <button
        type="button"
        className="queue-track"
        aria-label={`Play ${title}`}
        title={title}
        onClick={(event: MouseEvent) => {
          // Enter gives a click with no pointer behind it.
          if (isAndroid() || event.detail === 0) onPlay();
        }}
        onDoubleClick={() => {
          if (!isAndroid()) onPlay();
        }}
      >
        <span className="queue-title truncate">{title}</span>
        <span className="queue-artist truncate">
          {missing ? (
            <span className="error-text">File missing</span>
          ) : (
            (track.tags.artist ?? "")
          )}
        </span>
      </button>
      <span className="queue-time num">
        {formatClock((track.properties.duration_ms ?? 0) / 1000)}
      </span>
    </>
  );
}

/** The queue, then what plays after it. */
export function QueuePanel() {
  const entries = useQueue((s) => s.entries);
  const source = useQueue((s) => s.source);
  const tracks = useLibrary((s) => s.tracks);
  const fixedRect = useContext(TableRectContext);
  const rowHeight = useMediaQuery(TOUCH_ROWS) ? TOUCH_ROW_HEIGHT : ROW_HEIGHT;
  const scrollRef = useRef<HTMLDivElement | null>(null);
  const spacerRef = useRef<HTMLDivElement | null>(null);
  /** The pointer's height in the window, for scrolling while it stays put. */
  const pointerY = useRef(0);
  const [drag, setDrag] = useState<Drag | null>(null);

  const queued = useMemo(() => queueRows(entries), [entries]);
  const upcoming = useMemo(() => sourceRows(source, tracks), [source, tracks]);
  const items = useMemo(() => {
    const list: Item[] = [];
    if (queued.length > 0) {
      list.push(
        { kind: "heading", id: "queue", text: "Next in queue" },
        ...queued,
      );
    }
    if (source !== null && upcoming.length > 0) {
      const text = `Next from ${source.label}`;
      list.push({ kind: "heading", id: "source", text }, ...upcoming);
    }
    return list;
  }, [queued, source, upcoming]);

  const dragFrom =
    drag === null ? -1 : items.findIndex((item) => item.id === drag.id);
  const dragged = dragFrom < 0 ? undefined : (items[dragFrom] as Row);
  const drop =
    drag && dragged
      ? dropAt(
          drag.pointer - drag.grab,
          dragged,
          queued.length,
          upcoming.length,
          rowHeight,
        )
      : null;

  const rangeExtractor = useCallback(
    (range: Range) => {
      const shown = defaultRangeExtractor(range);
      // The row being dragged holds the pointer, so it has to stay mounted.
      if (dragFrom < 0 || shown.includes(dragFrom)) return shown;
      return [...shown, dragFrom].sort((a, b) => a - b);
    },
    [dragFrom],
  );

  const virtualizer = useVirtualizer({
    count: items.length,
    getScrollElement: () => scrollRef.current,
    estimateSize: (index) =>
      items[index].kind === "heading" ? HEADING_HEIGHT : rowHeight,
    getItemKey: (index) => items[index].id,
    overscan: 8,
    rangeExtractor,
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

  const followPointer = useCallback(() => {
    const top = spacerRef.current?.getBoundingClientRect().top ?? 0;
    setDrag((d) => d && { ...d, pointer: pointerY.current - top });
  }, []);

  // Near an edge, the list scrolls under the row until you let go.
  const dragging = drag !== null;
  useEffect(() => {
    if (!dragging) return;
    let last = performance.now();
    let frame = requestAnimationFrame(function tick(now) {
      frame = requestAnimationFrame(tick);
      // At most 50 ms' worth, so a stalled frame doesn't jump far.
      const step = Math.min(50, Math.max(0, now - last)) * SCROLL_PX_PER_MS;
      last = now;
      const list = scrollRef.current;
      if (!list) return;
      const rect = list.getBoundingClientRect();
      const before = list.scrollTop;
      if (pointerY.current < rect.top + SCROLL_EDGE_PX) list.scrollTop -= step;
      else if (pointerY.current > rect.bottom - SCROLL_EDGE_PX)
        list.scrollTop += step;
      if (list.scrollTop !== before) followPointer();
    });
    return () => cancelAnimationFrame(frame);
  }, [dragging, followPointer]);

  const startDrag = (event: PointerEvent<HTMLElement>, id: string) => {
    if (!event.isPrimary || event.button !== 0) return;
    const row = event.currentTarget.closest("li");
    const spacer = spacerRef.current;
    if (!row || !spacer) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    pointerY.current = event.clientY;
    setDrag({
      id,
      grab: event.clientY - row.getBoundingClientRect().top,
      pointer: event.clientY - spacer.getBoundingClientRect().top,
    });
  };
  const move = (row: Row, list: Place["list"], slot: number) => {
    if (list === row.place.list && slot === row.slot) return;
    moveUpcoming(row.place, placeOf(list, slot, row, upcoming));
  };
  const endDrag = () => {
    if (dragged && drop) move(dragged, drop.list, drop.slot);
    setDrag(null);
  };

  /** Moves a row one place, on into the other list at the end of its own. */
  const step = (row: Row, direction: 1 | -1) => {
    let { list } = row.place;
    let slot = row.slot + direction;
    if (list === "queue" && slot === queued.length && upcoming.length > 0) {
      list = "source";
      slot = 0;
    } else if (list === "source" && slot < 0 && queued.length > 0) {
      list = "queue";
      slot = queued.length;
    } else if (
      slot < 0 ||
      slot === (list === "queue" ? queued : upcoming).length
    ) {
      return;
    }
    move(row, list, slot);
    // The row moved in the page, so its handle lost focus.
    requestAnimationFrame(() => {
      scrollRef.current
        ?.querySelector<HTMLElement>(
          `[data-slot="${list}-${slot}"] .queue-grip`,
        )
        ?.focus();
    });
  };

  const remove = (row: Row) => {
    removeUpcoming(row.place);
    // The button that had focus is gone.
    scrollRef.current?.focus();
  };

  const onRowKeyDown = (event: KeyboardEvent<HTMLElement>, row: Row) => {
    if (event.key === "Delete" || event.key === "Backspace") {
      event.preventDefault();
      remove(row);
    }
  };

  /** Where an item sits, making room for the row being dragged. */
  const topOf = (start: number, index: number): number => {
    if (!drop) return start;
    if (index === dragFrom) return drop.top;
    if (index > dragFrom && index <= drop.item) return start - rowHeight;
    if (index < dragFrom && index >= drop.item) return start + rowHeight;
    return start;
  };

  const headings: ReactNode[] = [];
  const rows = { queue: [] as ReactNode[], source: [] as ReactNode[] };
  for (const { index, start } of virtualizer.getVirtualItems()) {
    const item = items[index];
    if (!item) continue;
    const transform = `translateY(${topOf(start, index)}px)`;
    if (item.kind === "heading") {
      headings.push(
        <h3
          key={item.id}
          className="queue-heading truncate"
          title={item.text}
          style={{ transform }}
        >
          {item.text}
        </h3>,
      );
      continue;
    }
    const track = tracks.get(item.trackId);
    if (!track) continue;
    const { list } = item.place;
    const title = trackTitle(track);
    rows[list].push(
      <li
        key={item.id}
        className={`queue-row${index === dragFrom ? " dragging" : ""}`}
        data-slot={`${list}-${item.slot}`}
        aria-setsize={list === "queue" ? queued.length : upcoming.length}
        aria-posinset={item.slot + 1}
        style={{ height: rowHeight, transform }}
        onKeyDown={(event) => onRowKeyDown(event, item)}
      >
        <button
          type="button"
          className="icon-button queue-grip"
          aria-label={`Move ${title}`}
          title="Drag, or press ↑ or ↓, to reorder"
          onPointerDown={(event) => startDrag(event, item.id)}
          onPointerMove={(event) => {
            if (drag === null) return;
            pointerY.current = event.clientY;
            followPointer();
          }}
          onPointerUp={endDrag}
          onPointerCancel={() => setDrag(null)}
          onKeyDown={(event) => {
            if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
            event.preventDefault();
            step(item, event.key === "ArrowUp" ? -1 : 1);
          }}
        >
          <GripVertical size={14} aria-hidden="true" />
        </button>
        <RowTrack
          track={track}
          onPlay={() => {
            const entry = entries[item.slot];
            if (list === "source") playFromSource(item.place.index);
            else if (entry) playQueued(entry.key);
          }}
        />
        <button
          type="button"
          className="icon-button queue-remove"
          aria-label={`Remove ${title}`}
          title={
            list === "queue"
              ? "Remove from the queue"
              : "Remove from what plays next. Your library doesn't change."
          }
          onClick={() => remove(item)}
        >
          <X size={14} aria-hidden="true" />
        </button>
      </li>,
    );
  }

  return (
    <aside className="inspector queue-panel" aria-label="Queue">
      <header className="inspector-header">
        <h2>Queue</h2>
        <div className="inspector-header-actions">
          {entries.length > 0 && (
            <button
              type="button"
              className="btn btn-small"
              onClick={() => clearQueue()}
            >
              Clear
            </button>
          )}
          <button
            type="button"
            className="icon-button"
            aria-label="Close queue"
            onClick={() => setQueueOpen(false)}
          >
            <X size={16} aria-hidden="true" />
          </button>
        </div>
      </header>
      {entries.length === 0 && (
        <p className="queue-empty dim">
          {isAndroid()
            ? "The queue is empty. Hold a track, then choose Add to Queue."
            : "The queue is empty. Select tracks and press Q, or right-click them."}
        </p>
      )}
      <div ref={scrollRef} className="queue-list" tabIndex={-1}>
        <div
          ref={spacerRef}
          className={`queue-spacer${drop ? " reordering" : ""}`}
          style={{ height: virtualizer.getTotalSize() }}
        >
          {headings}
          {rows.queue.length > 0 && (
            <ul aria-label="Next in queue">{rows.queue}</ul>
          )}
          {rows.source.length > 0 && (
            <ul aria-label={`Next from ${source?.label ?? ""}`}>
              {rows.source}
            </ul>
          )}
        </div>
      </div>
    </aside>
  );
}
