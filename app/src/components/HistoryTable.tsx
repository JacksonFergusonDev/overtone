import { useVirtualizer } from "@tanstack/react-virtual";
import {
  useContext,
  useId,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import { TableRectContext } from "./TrackTable";

const ROW_HEIGHT = 30;

export interface HistoryColumn<T> {
  id: string;
  label: string;
  /** A CSS grid track, such as `64px` or `minmax(120px, 2fr)`. */
  width: string;
  /** What the column sorts by. Null sorts last either way. */
  value: (row: T) => string | number | null;
  /** What it shows, when that isn't the value. */
  show?: (row: T) => ReactNode;
  num?: boolean;
  title?: (row: T) => string | undefined;
}

const collator = new Intl.Collator(undefined, {
  numeric: true,
  sensitivity: "base",
});

/** A sortable list of any length. Rows can open something beside it. */
export function HistoryTable<T>({
  label,
  rows,
  columns,
  rowKey,
  current,
  onOpen,
  initialSort,
  empty = "Nothing here.",
}: {
  label: string;
  rows: readonly T[];
  columns: readonly HistoryColumn<T>[];
  rowKey: (row: T) => string | number;
  current?: string | number | null;
  onOpen?: (row: T) => void;
  /** Rows keep the order they came in until a header is clicked. */
  initialSort?: { id: string; dir: "asc" | "desc" };
  empty?: string;
}) {
  const [sort, setSort] = useState(initialSort ?? null);
  const [cursor, setCursor] = useState(0);
  const scroll = useRef<HTMLDivElement | null>(null);
  const fixedRect = useContext(TableRectContext);
  const sorted = useMemo(() => {
    const column = columns.find((c) => c.id === sort?.id);
    if (!sort || !column) return rows;
    const sign = sort.dir === "asc" ? 1 : -1;
    return [...rows].sort((a, b) => {
      const [x, y] = [column.value(a), column.value(b)];
      if (x === null || y === null) return x === y ? 0 : x === null ? 1 : -1;
      return typeof x === "number" && typeof y === "number"
        ? (x - y) * sign
        : collator.compare(String(x), String(y)) * sign;
    });
  }, [rows, columns, sort]);
  // The app doesn't use React Compiler.
  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count: sorted.length,
    getScrollElement: () => scroll.current,
    estimateSize: () => ROW_HEIGHT,
    overscan: 12,
    ...(fixedRect && {
      initialRect: fixedRect,
      observeElementRect: (_, cb) => {
        cb(fixedRect);
        return undefined;
      },
    }),
  });
  const template = columns.map((column) => column.width).join(" ");
  const focused = Math.min(cursor, sorted.length - 1);
  const id = useId();
  const items = virtualizer.getVirtualItems();

  const onKeyDown = (event: KeyboardEvent) => {
    // A header or a link in a row has its own keys.
    if (event.target !== event.currentTarget) return;
    const step = {
      ArrowDown: 1,
      ArrowUp: -1,
      PageDown: 10,
      PageUp: -10,
      Home: -sorted.length,
      End: sorted.length,
    }[event.key];
    if (step !== undefined) {
      event.preventDefault();
      event.stopPropagation();
      const next = Math.min(sorted.length - 1, Math.max(0, focused + step));
      setCursor(next);
      virtualizer.scrollToIndex(next);
    } else if (event.key === "Enter" && onOpen && sorted[focused]) {
      event.preventDefault();
      event.stopPropagation();
      onOpen(sorted[focused]);
    }
  };
  if (rows.length === 0) return <p className="dim history-none">{empty}</p>;
  return (
    <div
      className="history-table"
      role="grid"
      aria-label={label}
      aria-rowcount={sorted.length + 1}
      // Only a drawn row has an element to point at.
      aria-activedescendant={
        items.some((item) => item.index === focused)
          ? `${id}-${focused}`
          : undefined
      }
      tabIndex={0}
      onKeyDown={onKeyDown}
    >
      <div role="rowgroup">
        <div
          role="row"
          className="history-row history-head"
          style={{ gridTemplateColumns: template }}
        >
          {columns.map((column) => {
            const active = sort?.id === column.id;
            return (
              <span
                key={column.id}
                role="columnheader"
                className={column.num ? "num" : undefined}
                aria-sort={
                  active
                    ? sort.dir === "asc"
                      ? "ascending"
                      : "descending"
                    : undefined
                }
              >
                <button
                  type="button"
                  className="sort-button"
                  onClick={() => {
                    const first = column.num ? "desc" : "asc";
                    const flipped = first === "desc" ? "asc" : "desc";
                    setSort({
                      id: column.id,
                      dir: active && sort.dir === first ? flipped : first,
                    });
                  }}
                >
                  {column.label}
                  {active && (
                    <span aria-hidden="true" className="sort-arrow">
                      {sort.dir === "asc" ? "▲" : "▼"}
                    </span>
                  )}
                </button>
              </span>
            );
          })}
        </div>
      </div>
      <div ref={scroll} role="rowgroup" className="history-rows">
        <div
          style={{ height: virtualizer.getTotalSize(), position: "relative" }}
        >
          {items.map((item) => {
            const row = sorted[item.index];
            const key = rowKey(row);
            return (
              <div
                key={key}
                id={`${id}-${item.index}`}
                role="row"
                aria-rowindex={item.index + 2}
                aria-selected={onOpen ? key === current : undefined}
                className={`history-row${onOpen ? " opens" : ""}${key === current ? " selected" : ""}${item.index === focused ? " focused" : ""}`}
                style={{
                  gridTemplateColumns: template,
                  transform: `translateY(${item.start}px)`,
                }}
                onClick={() => {
                  setCursor(item.index);
                  onOpen?.(row);
                }}
              >
                {columns.map((column) => (
                  <span
                    key={column.id}
                    role="gridcell"
                    className={column.num ? "num" : undefined}
                    title={column.title?.(row)}
                  >
                    {column.show ? column.show(row) : column.value(row)}
                  </span>
                ))}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
