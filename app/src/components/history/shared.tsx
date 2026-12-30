import { X } from "lucide-react";
import { useEffect, useState, type ReactNode } from "react";
import type { HistoryBin } from "../../bindings/HistoryBin";
import type { PlayedSong } from "../../bindings/PlayedSong";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import { errorMessage } from "../../lib/backend";
import { plural } from "../../lib/format";
import { songName } from "../../lib/playHistory";
import { showHistoryTrack } from "../../store/history";
import { Columns } from "../HistoryCharts";
import { useShown } from "../HistoryPanels";

export const share = (value: number) => `${Math.round(value * 100)}%`;

/** Where a bin starts: `1:30`, `<30 s`, `10+`. */
export function binStart(bin: string): string {
  return bin
    .split(" to ")[0]
    .replace("under ", "<")
    .replace(/ or more$/, "+")
    .replace(/ min(\+?)$/, "$1");
}

/** A histogram whose bins are named for the reader and labeled sparsely. */
export function Bins({
  label,
  bins,
  unit,
  tick,
}: {
  label: string;
  bins: readonly HistoryBin[];
  unit: string;
  tick?: (bin: string) => string;
}) {
  return (
    <Columns
      label={label}
      columns={bins.map((bin) => ({
        label: bin.label,
        value: bin.count,
        text: `${bin.label}: ${plural(bin.count, unit)}`,
      }))}
      tick={tick && ((column) => tick(column.label))}
    />
  );
}

/**
 * Loads what is open beside a list, again whenever the report changes. The
 * last answer stays until the next one is there.
 */
export function useOpen<T>(
  load: () => Promise<T | null>,
  key: string | number | null,
  report: PlayHistoryReport,
): { found: T | null; missing: boolean; error: string | null } {
  const shown = useShown();
  const [state, setState] = useState<{
    key: string | number | null;
    report: PlayHistoryReport | null;
    found: T | null;
    error: string | null;
  }>({ key: null, report: null, found: null, error: null });
  const loaded = state.key === key && state.report === report;
  useEffect(() => {
    if (key === null || !shown || loaded) return;
    let live = true;
    load().then(
      (found) => live && setState({ key, report, found, error: null }),
      (error: unknown) =>
        live &&
        setState({ key, report, found: null, error: errorMessage(error) }),
    );
    return () => {
      live = false;
    };
    // `load` only depends on the key and the report's query.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, report, shown, loaded]);
  const current = state.key === key;
  return {
    found: current ? state.found : null,
    missing: current && state.found === null && state.error === null,
    error: current ? state.error : null,
  };
}

export const matchesQuery = (query: string, ...texts: (string | null)[]) =>
  texts.join(" ").toLowerCase().includes(query.trim().toLowerCase());

export function Panel({
  label,
  onClose,
  children,
}: {
  label: string;
  onClose: () => void;
  children: ReactNode;
}) {
  return (
    <aside className="history-panel" aria-label={label}>
      <button
        type="button"
        className="icon-button history-close"
        aria-label={`Close ${label.toLowerCase()}`}
        onClick={(event) => {
          // The button is about to go, and the focus with it.
          const list = event.currentTarget
            .closest(".history-split")
            ?.querySelector<HTMLElement>('[role="grid"]');
          onClose();
          list?.focus();
        }}
      >
        <X size={15} aria-hidden="true" />
      </button>
      {children}
    </aside>
  );
}

export function SongLink({ song }: { song: PlayedSong }) {
  return (
    <button
      type="button"
      className="link-button history-song-link"
      title={songName(song)}
      onClick={() => showHistoryTrack(song.key)}
    >
      {songName(song)}
    </button>
  );
}

/** A share as a bar, with a mark where chance would put it. */
export function ShareBar({
  part,
  whole,
  chance,
}: {
  part: number;
  whole: number;
  chance: number | null;
}) {
  return (
    <div className="history-share" aria-hidden="true">
      <span style={{ width: `${whole ? (part / whole) * 100 : 0}%` }} />
      {chance !== null && <i style={{ left: `${chance * 100}%` }} />}
    </div>
  );
}
