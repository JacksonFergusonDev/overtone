import { Table2 } from "lucide-react";
import {
  useCallback,
  useRef,
  useState,
  type KeyboardEvent,
  type ReactNode,
} from "react";
import type { InfoTopic } from "../lib/explanations";
import { InfoButton } from "./InfoButton";

/** Charts for the History page: SVG, one accent color, and a table for each. */

export interface ChartTable {
  head: string[];
  rows: (string | number)[][];
}

/** A titled chart that can be read as a table instead. */
export function Figure({
  title,
  topic,
  note,
  table,
  children,
}: {
  title: string;
  topic?: InfoTopic;
  /** What the chart shows, in a sentence. */
  note?: ReactNode;
  table?: ChartTable;
  children: ReactNode;
}) {
  const [asTable, setAsTable] = useState(false);
  return (
    <section className="card history-figure">
      <header className="card-header">
        <div>
          <h2>
            {title} {topic && <InfoButton topic={topic} />}
          </h2>
          {note && <p className="dim">{note}</p>}
        </div>
        {table && (
          <button
            type="button"
            className="icon-button"
            aria-pressed={asTable}
            aria-label={`Show ${title} as a table`}
            title="Show as a table"
            onClick={() => setAsTable(!asTable)}
          >
            <Table2 size={15} aria-hidden="true" />
          </button>
        )}
      </header>
      {asTable && table ? <DataTable {...table} /> : children}
    </section>
  );
}

/** Gives a scrolling list inside a card the height of its rows, up to ten. */
export function Boxed({
  rows,
  children,
}: {
  rows: number;
  children: ReactNode;
}) {
  return (
    <div
      className="history-boxed"
      style={{ height: 32 + Math.min(rows, 10) * 30 }}
    >
      {children}
    </div>
  );
}

export function DataTable({ head, rows }: ChartTable) {
  return (
    <div className="history-table-scroll">
      <table className="data-table">
        <thead>
          <tr>
            {head.map((name, at) => (
              <th key={name} className={at > 0 ? "num" : undefined}>
                {name}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {rows.map((row, at) => (
            <tr key={at}>
              {row.map((value, column) => (
                <td key={column} className={column > 0 ? "num" : undefined}>
                  {typeof value === "number" ? value.toLocaleString() : value}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

/** The element's width, so text and strokes keep their size at any width. */
function useWidth(): [(node: HTMLElement | null) => void, number] {
  const [width, setWidth] = useState(640);
  const observer = useRef<ResizeObserver | null>(null);
  const ref = useCallback((node: HTMLElement | null) => {
    observer.current?.disconnect();
    if (!node || typeof ResizeObserver === "undefined") return;
    observer.current = new ResizeObserver(([entry]) => {
      if (entry.contentRect.width > 0) setWidth(entry.contentRect.width);
    });
    observer.current.observe(node);
  }, []);
  return [ref, width];
}

/**
 * The frame of a chart. The pointer and the arrow keys both walk its marks,
 * and the current one's values show above the plot.
 */
function Marks({
  label,
  texts,
  children,
}: {
  label: string;
  /** What each mark says. */
  texts: readonly string[];
  children: (
    current: number | null,
    enter: (at: number) => void,
    width: number,
  ) => ReactNode;
}) {
  const [current, setCurrent] = useState<number | null>(null);
  const [ref, width] = useWidth();
  const at = current !== null && current < texts.length ? current : null;

  const onKeyDown = (event: KeyboardEvent) => {
    const step = {
      ArrowRight: 1,
      ArrowDown: 1,
      ArrowLeft: -1,
      ArrowUp: -1,
    }[event.key];
    if (step === undefined || texts.length === 0) return;
    event.preventDefault();
    event.stopPropagation();
    setCurrent(
      at === null ? 0 : Math.min(texts.length - 1, Math.max(0, at + step)),
    );
  };
  return (
    <div className="history-chart" ref={ref}>
      <p className="history-readout" role="status">
        {at === null ? "" : texts[at]}
      </p>
      <div
        role="img"
        aria-label={label}
        tabIndex={0}
        onKeyDown={onKeyDown}
        onPointerLeave={() => setCurrent(null)}
        onBlur={() => setCurrent(null)}
      >
        {children(at, setCurrent, width)}
      </div>
    </div>
  );
}

const AXIS = 20;
const TOP = 8;

/** A round step that gives at most four gridlines. */
export function gridStep(max: number): number {
  const rough = Math.max(max / 4, 1);
  const power = 10 ** Math.floor(Math.log10(rough));
  return [1, 2, 5, 10].map((n) => n * power).find((n) => n >= rough) ?? rough;
}

export interface Column {
  label: string;
  value: number;
  /** For the tooltip. */
  text: string;
  /** A second value to compare with, on the same scale. */
  against?: number;
}

/** Vertical bars. `against` draws a second, quieter bar beside each. */
export function Columns({
  label,
  columns,
  height = 160,
  tick,
  format = (value) => value.toLocaleString(),
}: {
  label: string;
  columns: readonly Column[];
  height?: number;
  /** Which columns get a label on the axis; the rest only have a tooltip. */
  tick?: (column: Column, at: number) => string | null;
  format?: (value: number) => string;
}) {
  const share = format(0.5) !== (0.5).toLocaleString();
  const max = Math.max(
    ...columns.map((c) => Math.max(c.value, c.against ?? 0)),
    share ? 0.01 : 1,
  );
  const step = share ? gridStep(max * 100) / 100 : gridStep(max);
  const top = Math.ceil(max / step - 1e-9) * step;
  const plot = height - AXIS - TOP;
  const y = (value: number) => TOP + plot * (1 - value / top);
  const lines = Array.from(
    { length: Math.round(top / step) + 1 },
    (_, i) => i * step,
  );
  return (
    <Marks label={label} texts={columns.map((mark) => mark.text)}>
      {(current, enter, width) => {
        const left = 34;
        const slot = (width - left) / Math.max(columns.length, 1);
        const pair = columns.some((c) => c.against !== undefined);
        const gap = Math.min(2, slot * 0.2);
        const bar = Math.min(
          24,
          (slot - gap) / (pair ? 2 : 1) - (pair ? 1 : 0),
        );
        // Skips axis labels that would run into each other.
        let free = -Infinity;
        return (
          <svg width={width} height={height} aria-hidden="true">
            {lines.map((value) => (
              <g key={value}>
                <line
                  className="history-grid"
                  x1={left}
                  x2={width}
                  y1={y(value)}
                  y2={y(value)}
                />
                <text
                  className="history-axis"
                  x={left - 6}
                  y={y(value) + 4}
                  textAnchor="end"
                >
                  {format(value)}
                </text>
              </g>
            ))}
            {columns.map((column, at) => {
              const middle = left + slot * (at + 0.5);
              const text = tick ? tick(column, at) : column.label;
              const wide = (text?.length ?? 0) * 6.2;
              const fits =
                text !== null &&
                middle - wide / 2 > free &&
                middle + wide / 2 <= width + 4;
              if (fits) free = middle + wide / 2 + 8;
              const x = pair ? middle - bar - 1 : middle - bar / 2;
              return (
                <g
                  key={at}
                  className={at === current ? "current" : undefined}
                  onPointerEnter={() => enter(at)}
                >
                  <rect
                    className="history-hit"
                    x={left + slot * at}
                    y={0}
                    width={slot}
                    height={height}
                  />
                  <Bar x={x} width={bar} top={y(column.value)} bottom={y(0)} />
                  {column.against !== undefined && (
                    <Bar
                      against
                      x={middle + 1}
                      width={bar}
                      top={y(column.against)}
                      bottom={y(0)}
                    />
                  )}
                  {fits && (
                    <text
                      className="history-axis"
                      x={middle}
                      y={height - 5}
                      textAnchor="middle"
                    >
                      {text}
                    </text>
                  )}
                </g>
              );
            })}
          </svg>
        );
      }}
    </Marks>
  );
}

/** A bar with its data end rounded and its base square. */
function Bar({
  x,
  width,
  top,
  bottom,
  against,
}: {
  x: number;
  width: number;
  top: number;
  bottom: number;
  against?: boolean;
}) {
  if (bottom - top < 0.01) return null;
  const y = Math.min(top, bottom - 1);
  const r = Math.min(4, width / 2, bottom - y);
  return (
    <path
      className={against ? "history-bar against" : "history-bar"}
      d={`M${x},${bottom}V${y + r}q0,${-r} ${r},${-r}h${width - 2 * r}q${r},0 ${r},${r}V${bottom}z`}
    />
  );
}

export function Legend({
  items,
}: {
  items: [string, "main" | "against" | "chance"][];
}) {
  return (
    <ul className="history-legend">
      {items.map(([name, kind]) => (
        <li key={name}>
          <span
            className="history-swatch"
            data-kind={kind}
            aria-hidden="true"
          />
          {name}
        </li>
      ))}
    </ul>
  );
}

export interface LinePoint {
  x: number;
  y: number;
  chance?: number;
  text: string;
}

/** A line from 0 to 1 on both axes, with a dashed one to compare with. */
export function ShareCurve({
  label,
  points,
  xLabel,
}: {
  label: string;
  points: readonly LinePoint[];
  xLabel: string;
}) {
  const height = 240;
  const left = 40;
  const bottom = height - 36;
  return (
    <Marks label={label} texts={points.map((mark) => mark.text)}>
      {(current, enter, width) => {
        const x = (value: number) => left + value * (width - left - 18);
        const y = (value: number) => TOP + (1 - value) * (bottom - TOP);
        const path = (value: (p: LinePoint) => number) =>
          points
            .map((p, at) => `${at ? "L" : "M"}${x(p.x)},${y(value(p))}`)
            .join("");
        const point = current === null ? null : points[current];
        return (
          <svg width={width} height={height} aria-hidden="true">
            {[0, 0.25, 0.5, 0.75, 1].map((value) => (
              <g key={value}>
                <line
                  className="history-grid"
                  x1={left}
                  x2={width - 18}
                  y1={y(value)}
                  y2={y(value)}
                />
                <text
                  className="history-axis"
                  x={left - 6}
                  y={y(value) + 4}
                  textAnchor="end"
                >
                  {value * 100}%
                </text>
                <text
                  className="history-axis"
                  x={x(value)}
                  y={bottom + 15}
                  textAnchor="middle"
                >
                  {value * 100}%
                </text>
              </g>
            ))}
            <text
              className="history-axis"
              x={left + (width - left) / 2}
              y={height - 4}
              textAnchor="middle"
            >
              {xLabel}
            </text>
            <path className="history-chance" d={path((p) => p.chance ?? 0)} />
            <path className="history-line" d={path((p) => p.y)} />
            {point && (
              <circle
                className="history-dot"
                cx={x(point.x)}
                cy={y(point.y)}
                r={4.5}
              />
            )}
            {points.map((p, at) => (
              <rect
                key={at}
                className="history-hit"
                x={x(p.x) - (width - left) / points.length / 2}
                y={0}
                width={(width - left) / points.length}
                height={height}
                onPointerEnter={() => enter(at)}
              />
            ))}
          </svg>
        );
      }}
    </Marks>
  );
}

export interface Shape {
  bpm: number | null;
  label: string;
  /** The key kept to a neighbor of the one before. */
  near: boolean | null;
  text: string;
}

/**
 * A set's BPM in play order. A gap where a BPM is unknown, and a filled dot
 * where the key kept to a neighbor.
 */
export function SetShape({
  label,
  points,
}: {
  label: string;
  points: readonly Shape[];
}) {
  const height = 190;
  const known = points.flatMap((p) => (p.bpm === null ? [] : [p.bpm]));
  if (known.length < 2) {
    return <p className="dim">Too few BPMs are known to draw this set.</p>;
  }
  const low = Math.floor(Math.min(...known) - 1);
  const high = Math.ceil(Math.max(...known) + 1);
  const left = 40;
  const bottom = height - 26;
  const y = (bpm: number) =>
    TOP + 6 + (1 - (bpm - low) / (high - low)) * (bottom - TOP - 14);
  const step = gridStep(high - low);
  const lines: number[] = [];
  for (let at = Math.ceil(low / step) * step; at <= high; at += step)
    lines.push(at);
  return (
    <Marks label={label} texts={points.map((mark) => mark.text)}>
      {(current, enter, width) => {
        const slot = (width - left) / points.length;
        const x = (at: number) => left + slot * (at + 0.5);
        const path = points
          .map((p, at) => {
            if (p.bpm === null) return "";
            const joined = at > 0 && points[at - 1].bpm !== null;
            return `${joined ? "L" : "M"}${x(at)},${y(p.bpm)}`;
          })
          .join("");
        let free = -Infinity;
        return (
          <svg width={width} height={height} aria-hidden="true">
            {lines.map((bpm) => (
              <g key={bpm}>
                <line
                  className="history-grid"
                  x1={left}
                  x2={width}
                  y1={y(bpm)}
                  y2={y(bpm)}
                />
                <text
                  className="history-axis"
                  x={left - 6}
                  y={y(bpm) + 4}
                  textAnchor="end"
                >
                  {bpm}
                </text>
              </g>
            ))}
            <path className="history-line" d={path} />
            {points.map((p, at) => {
              const fits = p.label !== "" && x(at) - 13 > free;
              if (fits) free = x(at) + 13;
              return (
                <g key={at} onPointerEnter={() => enter(at)}>
                  <rect
                    className="history-hit"
                    x={x(at) - slot / 2}
                    y={0}
                    width={slot}
                    height={height}
                  />
                  {p.bpm !== null && (
                    <circle
                      className={`history-dot${p.near ? "" : " open"}`}
                      cx={x(at)}
                      cy={y(p.bpm)}
                      r={at === current ? 6 : 4}
                    />
                  )}
                  {fits && (
                    <text
                      className="history-axis"
                      x={x(at)}
                      y={height - 6}
                      textAnchor="middle"
                    >
                      {p.label}
                    </text>
                  )}
                </g>
              );
            })}
          </svg>
        );
      }}
    </Marks>
  );
}

/** Scrolls to the right-hand end once, when the grid is first drawn. */
const toEnd = (node: HTMLElement | null) => {
  if (node) node.scrollLeft = node.scrollWidth;
};

export interface Cell {
  row: number;
  column: number;
  /** 0 to 1. 0 draws an empty cell. */
  shade: number;
  text: string;
}

/** From a fifth up, so the smallest amount is still visible. */
const shadeColor = (shade: number) =>
  `color-mix(in oklab, var(--accent) ${Math.round(22 + shade * 78)}%, var(--panel))`;

/** What the shades of a grid mean, from none to the most. */
export function ShadeKey({ none, most }: { none: string; most: string }) {
  return (
    <p className="history-key">
      {none}
      {[0, 0.05, 0.35, 0.65, 1].map((shade) => (
        <span
          key={shade}
          aria-hidden="true"
          style={shade > 0 ? { background: shadeColor(shade) } : undefined}
        />
      ))}
      {most}
    </p>
  );
}

/** A grid of shaded cells: a calendar, a key matrix, sets against sets. */
export function CellGrid({
  label,
  cells,
  rows,
  columns,
  rowLabels,
  columnLabels,
  size,
  fromEnd,
}: {
  label: string;
  cells: readonly Cell[];
  rows: number;
  columns: number;
  rowLabels: (at: number) => string;
  columnLabels?: (at: number) => string;
  size: number;
  /** Opens on the right-hand end when it doesn't fit, where the newest is. */
  fromEnd?: boolean;
}) {
  const left = 52;
  const width = columns * size;
  const top = columnLabels ? 20 : 4;
  const height = top + rows * size;
  return (
    <div className="history-cells">
      {/* Outside what scrolls, so the rows keep their names. */}
      <svg width={left} height={height} aria-hidden="true">
        {Array.from({ length: rows }, (_, at) => (
          <text
            key={at}
            className="history-axis"
            x={left - 6}
            y={top + at * size + size / 2 + 4}
            textAnchor="end"
          >
            {rowLabels(at)}
          </text>
        ))}
      </svg>
      <div className="history-grid-scroll" ref={fromEnd ? toEnd : undefined}>
        <Marks label={label} texts={cells.map((mark) => mark.text)}>
          {(current, enter) => (
            <svg width={width} height={height} aria-hidden="true">
              {Array.from({ length: columnLabels ? columns : 0 }, (_, at) => (
                <text
                  key={at}
                  className="history-axis"
                  x={at * size}
                  y={top - 6}
                >
                  {columnLabels?.(at)}
                </text>
              ))}
              {cells.map((cell, at) => (
                <rect
                  key={at}
                  className={`history-cell${cell.shade === 0 ? " empty" : ""}${at === current ? " current" : ""}`}
                  style={
                    cell.shade > 0
                      ? { fill: shadeColor(cell.shade) }
                      : undefined
                  }
                  x={cell.column * size}
                  y={top + cell.row * size}
                  width={size - 2}
                  height={size - 2}
                  rx={2}
                  onPointerEnter={() => enter(at)}
                />
              ))}
            </svg>
          )}
        </Marks>
      </div>
    </div>
  );
}
