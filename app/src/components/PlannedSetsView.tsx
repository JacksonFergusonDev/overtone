import { ArrowLeft, Check, RefreshCw } from "lucide-react";
import { useLayoutEffect, useMemo, useRef } from "react";
import { energyTimeline, UNRATED_ENERGY } from "../lib/energy";
import {
  formatBpm,
  formatClock,
  formatDateTime,
  formatHours,
  plural,
} from "../lib/format";
import { TRANSITION_PRESET_LABELS } from "../lib/quickDouble";
import { summarizeSheet, type SheetRow } from "../lib/setSheet";
import type { SetSheet, SheetMix, SheetSetup } from "../lib/types";
import {
  loadSetSheets,
  selectSetSheet,
  syncSetSheets,
  useSetSheets,
} from "../store/setSheets";
import { setView } from "../store/ui";
import { EnergyKinds, EnergySlices } from "./blocks/EnergySlices";
import { SetsTabs } from "./SetsTabs";

const presetName = ({ preset }: SheetSetup): string | undefined =>
  (TRANSITION_PRESET_LABELS as Record<string, string | undefined>)[preset];

/** The mix into the next track, or nothing when there is nothing to know. */
function Mix({ mix, warnings }: { mix: SheetMix | null; warnings: string[] }) {
  const setup = mix?.setup;
  const notes = mix?.notes;
  if (!setup && !notes && !mix?.practiced && warnings.length === 0) return null;
  return (
    <div className="sheet-mix small">
      {setup && (
        <p>
          <span className="dim">Line up</span> {setup.point_a.label}{" "}
          <span className="num strong">
            {formatClock(setup.point_a.position_sec)}
          </span>{" "}
          <span className="dim">with</span> {setup.point_b.label}{" "}
          <span className="num strong">
            {formatClock(setup.point_b.position_sec)}
          </span>
        </p>
      )}
      {(setup || mix?.practiced || warnings.length > 0) && (
        <p className="sheet-tags">
          {setup && presetName(setup) && <span>{presetName(setup)}</span>}
          {mix?.practiced && (
            <span className="ok">
              <Check size={11} aria-hidden="true" /> Practiced
            </span>
          )}
          {warnings.map((warning) => (
            <span key={warning} className="warn">
              {warning}
            </span>
          ))}
        </p>
      )}
      {notes && <p className="sheet-notes">{notes}</p>}
    </div>
  );
}

/** The whole track, with what the set skips faded. */
function TrackShape({ row: { track, part } }: { row: SheetRow }) {
  const whole = useMemo(
    () =>
      energyTimeline(
        [
          {
            track: {
              id: 0,
              properties: { duration_ms: track.duration_ms },
            },
            into: null,
          },
        ],
        new Map(track.energy === null ? [] : [[0, track.energy]]),
        new Map([[0, track.sections]]),
      ),
    [track],
  );
  if (whole.seconds <= 0) return null;
  const percent = (sec: number) => `${(sec / whole.seconds) * 100}%`;
  const trimmed = part.from > 0 || part.to < whole.seconds;
  return (
    <div className="sheet-shape">
      <EnergySlices
        parts={whole.parts}
        seconds={whole.seconds}
        label={`${
          trimmed
            ? `Plays from ${formatClock(part.from)} to ${formatClock(part.to)}`
            : "Plays in full"
        }, ${track.energy === null ? "no energy level" : `energy ${track.energy}`}`}
      />
      <i
        className="sheet-skipped"
        style={{ left: 0, width: percent(part.from) }}
      />
      <i
        className="sheet-skipped"
        style={{ left: percent(part.to), right: 0 }}
      />
    </div>
  );
}

function Sheet({ sheet }: { sheet: SetSheet }) {
  const summary = useMemo(() => summarizeSheet(sheet), [sheet]);
  const { blocks, parts, seconds, tempo, mixes, practiced } = summary;
  const sections = useRef<(HTMLElement | null)[]>([]);
  const unrated = parts.filter(({ level }) => level === null).length;
  const unmapped = parts.filter(({ mapped }) => !mapped).length;
  const bpm = tempo?.map((value) => Math.round(value));
  return (
    <article className="sheet">
      <header>
        <h1 className="view-title">{sheet.name}</h1>
        <p className="dim small num">
          {[
            formatHours(seconds * 1000),
            plural(parts.length, "track"),
            bpm &&
              (bpm[0] === bpm[1]
                ? `${bpm[0]} BPM`
                : `${bpm[0]} to ${bpm[1]} BPM`),
            mixes > 0 && `${practiced} of ${mixes} mixes practiced`,
          ]
            .filter(Boolean)
            .join(" · ")}
        </p>
        {sheet.notes && <p className="sheet-notes">{sheet.notes}</p>}
      </header>
      {seconds > 0 && (
        <div className="sheet-overview">
          <EnergySlices
            parts={parts}
            seconds={seconds}
            label="Energy over the set"
          />
          {blocks.map(({ name, start, end }, index) =>
            end > start ? (
              <button
                key={index}
                type="button"
                aria-label={`Go to ${name}, at ${formatClock(start)}`}
                style={{
                  left: `${(start / seconds) * 100}%`,
                  width: `${((end - start) / seconds) * 100}%`,
                }}
                onClick={() =>
                  sections.current[index]?.scrollIntoView({ block: "start" })
                }
              >
                <span className="truncate">{name}</span>
              </button>
            ) : null,
          )}
        </div>
      )}
      {parts.some(({ mapped }) => mapped) && (
        <p className="energy-legend small dim">
          <EnergyKinds parts={parts} />
        </p>
      )}
      {(unrated > 0 || unmapped > 0) && (
        <p className="small dim">
          {[
            unrated > 0 &&
              `${plural(unrated, "track")} without an energy level, faded at ${UNRATED_ENERGY}.`,
            unmapped > 0 &&
              `${plural(unmapped, "track")} without a track map, dashed.`,
          ]
            .filter(Boolean)
            .join(" ")}
        </p>
      )}
      {blocks.length === 0 && (
        <p className="dim">This set has no blocks yet.</p>
      )}
      {blocks.map((block, index) => (
        <section
          key={index}
          aria-label={block.name}
          ref={(element) => {
            sections.current[index] = element;
          }}
        >
          <header className="sheet-block">
            <h2 className="truncate">{block.name}</h2>
            <span className="dim small num">
              {formatHours((block.end - block.start) * 1000)}
            </span>
          </header>
          {block.notes && <p className="sheet-notes">{block.notes}</p>}
          <ol>
            {block.rows.map((row, at) => (
              <li key={at}>
                <span className="sheet-time num">
                  {formatClock(row.part.start)}
                </span>
                <div className="sheet-track">
                  <div className="sheet-name">
                    <strong>{row.track.title}</strong>
                    {row.track.artist && (
                      <span className="dim small">{row.track.artist}</span>
                    )}
                  </div>
                  <div className="sheet-facts num">
                    <strong>{formatBpm(row.track.bpm)}</strong>
                    <span className="dim small">{row.track.camelot}</span>
                  </div>
                  <TrackShape row={row} />
                  <Mix mix={row.mix} warnings={row.warnings} />
                </div>
              </li>
            ))}
          </ol>
        </section>
      ))}
    </article>
  );
}

function SheetCard({ sheet, onOpen }: { sheet: SetSheet; onOpen: () => void }) {
  const { parts, seconds } = useMemo(() => summarizeSheet(sheet), [sheet]);
  return (
    <button type="button" className="sheet-card" onClick={onOpen}>
      <strong>{sheet.name}</strong>
      <span className="dim small num">
        {formatHours(seconds * 1000)} · {plural(sheet.blocks.length, "block")} ·{" "}
        {plural(parts.length, "track")}
      </span>
      {seconds > 0 && (
        <EnergySlices parts={parts} seconds={seconds} label="Energy" />
      )}
    </button>
  );
}

/** Your planned sets on a phone, to look through before you play. */
export function PlannedSetsView() {
  const { hosts, paired, selected, loaded, error, syncing } = useSetSheets();
  const scroller = useRef<HTMLDivElement>(null);
  const listTop = useRef(0);
  const shown = hosts
    .find(({ host_id }) => host_id === selected?.host)
    ?.sheets.find(({ id }) => id === selected?.set);
  const open = shown !== undefined;
  // A set opens at its top, and the list comes back where you left it.
  useLayoutEffect(() => {
    if (scroller.current)
      scroller.current.scrollTop = open ? 0 : listTop.current;
  }, [open]);
  const empty = hosts.every(({ sheets }) => sheets.length === 0);
  return (
    <div className="view scroll-view planned-view" ref={scroller}>
      {shown && (
        <div key={`${selected?.host}:${shown.id}`}>
          <button
            type="button"
            className="btn btn-small sheet-back"
            onClick={() => selectSetSheet(null)}
          >
            <ArrowLeft size={14} aria-hidden="true" /> Planned sets
          </button>
          <Sheet sheet={shown} />
        </div>
      )}
      <div hidden={shown !== undefined}>
        <header className="view-header sets-header">
          <h1 className="view-title">Sets</h1>
          {paired && (
            <button
              type="button"
              className="btn btn-small"
              disabled={syncing}
              onClick={() => void syncSetSheets()}
            >
              <RefreshCw size={13} aria-hidden="true" />{" "}
              {syncing ? "Syncing…" : "Sync"}
            </button>
          )}
        </header>
        <SetsTabs />
        {error && (
          <p className="error-text" role="alert">
            Couldn't read your planned sets: {error}{" "}
            <button
              type="button"
              className="btn btn-small"
              onClick={() => void loadSetSheets()}
            >
              Try again
            </button>
          </p>
        )}
        {loaded && empty && (
          <div className="sheet-empty dim">
            <p>
              Plan a set from blocks in Overtone on your computer, then sync. It
              shows up here, and you can open it without a connection.
            </p>
            {paired && hosts.length === 0 && (
              <p>
                If nothing shows up after a sync, update Overtone on your
                computer.
              </p>
            )}
            {!paired && (
              <button
                type="button"
                className="btn"
                onClick={() => setView("settings")}
              >
                Pair with your computer
              </button>
            )}
          </div>
        )}
        {hosts.map(({ host_id, host_name, synced_at, sheets }) =>
          sheets.length === 0 ? null : (
            <section key={host_id} aria-label={`Sets from ${host_name}`}>
              <p className="dim small">
                From {host_name}, synced {formatDateTime(synced_at)}
              </p>
              {sheets.map((sheet) => (
                <SheetCard
                  key={sheet.id}
                  sheet={sheet}
                  onOpen={() => {
                    listTop.current = scroller.current?.scrollTop ?? 0;
                    selectSetSheet({ host: host_id, set: sheet.id });
                  }}
                />
              ))}
            </section>
          ),
        )}
      </div>
    </div>
  );
}
