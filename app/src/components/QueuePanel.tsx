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
  moveQueued,
  removeQueued,
  useQueue,
  type PlaySource,
  type QueueEntry,
} from "../store/queue";
import { setQueueOpen } from "../store/ui";
import { TableRectContext } from "./TrackTable";

const HEADING_HEIGHT = 36;
const ROW_HEIGHT = 44;
const TOUCH_ROW_HEIGHT = 56;
/** How much of the list that plays after the queue is shown. */
const UPCOMING_LIMIT = 50;
/** How close to an edge a drag scrolls the list, and how fast. */
const SCROLL_EDGE_PX = 40;
const SCROLL_PX_PER_MS = 0.6;

type Item =
  | { kind: "heading"; id: string; text: string }
  | { kind: "queued"; id: string; entry: QueueEntry; position: number }
  | { kind: "upcoming"; id: string; trackId: TrackId; position: number };

/** A queued track on the move, in pixels from the top of the list. */
interface Drag {
  key: number;
  /** Where in the row it was picked up. */
  grab: number;
  pointer: number;
}

function upcomingIds(
  source: PlaySource | null,
  tracks: ReadonlyMap<TrackId, Track>,
): TrackId[] {
  if (source === null) return [];
  const ids: TrackId[] = [];
  const start = source.at === null ? 0 : source.ids.indexOf(source.at) + 1;
  for (let i = start; i < source.ids.length; i += 1) {
    if (ids.length === UPCOMING_LIMIT) break;
    if (tracks.get(source.ids[i])?.missing_since === null)
      ids.push(source.ids[i]);
  }
  return ids;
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

  const upcoming = useMemo(() => upcomingIds(source, tracks), [source, tracks]);
  const items = useMemo(() => {
    const list: Item[] = [];
    if (entries.length > 0) {
      list.push({ kind: "heading", id: "queued", text: "Next in queue" });
      entries.forEach((entry, position) =>
        list.push({ kind: "queued", id: `q${entry.key}`, entry, position }),
      );
    }
    if (source !== null && upcoming.length > 0) {
      list.push({
        kind: "heading",
        id: "upcoming",
        text: `Next from ${source.label}`,
      });
      upcoming.forEach((trackId, position) =>
        list.push({ kind: "upcoming", id: `u${trackId}`, trackId, position }),
      );
    }
    return list;
  }, [entries, source, upcoming]);

  const dragFrom =
    drag === null ? -1 : entries.findIndex((entry) => entry.key === drag.key);
  const dragTop =
    drag === null || dragFrom < 0
      ? 0
      : Math.min(
          HEADING_HEIGHT + (entries.length - 1) * rowHeight,
          Math.max(HEADING_HEIGHT, drag.pointer - drag.grab),
        );
  const dragTo =
    dragFrom < 0 ? -1 : Math.round((dragTop - HEADING_HEIGHT) / rowHeight);

  const rangeExtractor = useCallback(
    (range: Range) => {
      const shown = defaultRangeExtractor(range);
      // The row being dragged holds the pointer, so it has to stay mounted.
      const dragged = dragFrom + 1;
      if (dragFrom < 0 || shown.includes(dragged)) return shown;
      return [...shown, dragged].sort((a, b) => a - b);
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

  const startDrag = (event: PointerEvent<HTMLElement>, key: number) => {
    if (!event.isPrimary || event.button !== 0) return;
    const row = event.currentTarget.closest("li");
    const spacer = spacerRef.current;
    if (!row || !spacer) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    pointerY.current = event.clientY;
    setDrag({
      key,
      grab: event.clientY - row.getBoundingClientRect().top,
      pointer: event.clientY - spacer.getBoundingClientRect().top,
    });
  };
  const endDrag = () => {
    if (drag === null) return;
    if (dragTo >= 0) moveQueued(drag.key, dragTo);
    setDrag(null);
  };

  const moveByKey = (
    event: KeyboardEvent<HTMLElement>,
    entry: QueueEntry,
    position: number,
  ) => {
    const delta =
      event.key === "ArrowUp" ? -1 : event.key === "ArrowDown" ? 1 : 0;
    if (delta === 0) return;
    event.preventDefault();
    const grip = event.currentTarget;
    moveQueued(entry.key, position + delta);
    // Reordering moves the row in the page, which can drop its focus.
    requestAnimationFrame(() => grip.focus());
  };

  const remove = (key: number) => {
    removeQueued(key);
    // The button that had focus is gone.
    scrollRef.current?.focus();
  };

  /** Where a row sits, making room for the one being dragged. */
  const topOf = (start: number, position: number): number => {
    if (dragFrom < 0) return start;
    if (position === dragFrom) return dragTop;
    if (position > dragFrom && position <= dragTo) return start - rowHeight;
    if (position < dragFrom && position >= dragTo) return start + rowHeight;
    return start;
  };

  const headings: ReactNode[] = [];
  const queuedRows: ReactNode[] = [];
  const upcomingRows: ReactNode[] = [];
  for (const { index, start } of virtualizer.getVirtualItems()) {
    const item = items[index];
    if (!item) continue;
    if (item.kind === "heading") {
      headings.push(
        <h3
          key={item.id}
          className="queue-heading truncate"
          title={item.text}
          style={{ transform: `translateY(${start}px)` }}
        >
          {item.text}
        </h3>,
      );
      continue;
    }
    if (item.kind === "upcoming") {
      const track = tracks.get(item.trackId);
      if (!track) continue;
      upcomingRows.push(
        <li
          key={item.id}
          className="queue-row"
          aria-setsize={upcoming.length}
          aria-posinset={item.position + 1}
          style={{ height: rowHeight, transform: `translateY(${start}px)` }}
        >
          <RowTrack track={track} onPlay={() => playFromSource(track.id)} />
        </li>,
      );
      continue;
    }
    const { entry, position } = item;
    const track = tracks.get(entry.trackId);
    if (!track) continue;
    const title = trackTitle(track);
    queuedRows.push(
      <li
        key={item.id}
        className={`queue-row${position === dragFrom ? " dragging" : ""}`}
        aria-setsize={entries.length}
        aria-posinset={position + 1}
        style={{
          height: rowHeight,
          transform: `translateY(${topOf(start, position)}px)`,
        }}
      >
        <button
          type="button"
          className="icon-button queue-grip"
          aria-label={`Move ${title}`}
          title="Drag, or press ↑ or ↓, to reorder"
          onPointerDown={(event) => startDrag(event, entry.key)}
          onPointerMove={(event) => {
            if (drag === null) return;
            pointerY.current = event.clientY;
            followPointer();
          }}
          onPointerUp={endDrag}
          onPointerCancel={() => setDrag(null)}
          onKeyDown={(event) => moveByKey(event, entry, position)}
        >
          <GripVertical size={14} aria-hidden="true" />
        </button>
        <RowTrack track={track} onPlay={() => playQueued(entry.key)} />
        <button
          type="button"
          className="icon-button queue-remove"
          aria-label={`Remove ${title} from the queue`}
          title="Remove from the queue"
          onClick={() => remove(entry.key)}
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
          className={`queue-spacer${dragFrom >= 0 ? " reordering" : ""}`}
          style={{ height: virtualizer.getTotalSize() }}
        >
          {headings}
          {queuedRows.length > 0 && (
            <ul aria-label="Next in queue">{queuedRows}</ul>
          )}
          {upcomingRows.length > 0 && (
            <ul aria-label={`Next from ${source?.label ?? ""}`}>
              {upcomingRows}
            </ul>
          )}
        </div>
      </div>
    </aside>
  );
}
