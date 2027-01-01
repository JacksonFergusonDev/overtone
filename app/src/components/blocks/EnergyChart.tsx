import { useEffect, useMemo, useState } from "react";
import { kindName } from "../../lib/arrangement";
import {
  energyTimeline,
  MAX_ENERGY,
  UNRATED_ENERGY,
  type EnergyPart,
  type EnergySlice,
  type PlannedTrack,
} from "../../lib/energy";
import { formatClock, formatHours, plural, trackTitle } from "../../lib/format";
import type { SectionKind } from "../../lib/types";
import { SECTION_COLORS_CSS } from "../../lib/visualizer/beatState";
import { loadSections, useEnergy } from "../../store/energy";
import { useLibrary } from "../../store/library";

const KINDS = Object.keys(SECTION_COLORS_CSS) as SectionKind[];

const sectionName = ({ kind }: EnergySlice) =>
  kind ? kindName(kind) : "No track map";

const levelName = (level: number | null) =>
  level === null ? "no energy level" : `energy ${level}`;

/** A run of the chart that is named below it, such as a block. */
export interface ChartGroup {
  name: string;
  /** How many of the tracks are in it. */
  count: number;
}

/** Energy over time, with each section as high as the track's level lets it. */
export function EnergyChart({
  tracks,
  groups,
}: {
  tracks: readonly PlannedTrack[];
  /** What to name below the chart. Each track, if left out. */
  groups?: readonly ChartGroup[];
}) {
  const levels = useEnergy((s) => s.levels);
  const sections = useEnergy((s) => s.sections);
  // Changes when a track gets a map.
  const music = useLibrary((s) => s.music);
  const [hovered, setHovered] = useState<{
    part: EnergyPart;
    slice: EnergySlice;
  } | null>(null);
  const ids = [...new Set(tracks.map(({ track }) => track.id))].join();
  useEffect(() => {
    void loadSections(ids ? ids.split(",").map(Number) : []);
  }, [ids, music]);
  const { parts, seconds, trimmed, longestPushSec } = useMemo(
    () => energyTimeline(tracks, levels, sections),
    [tracks, levels, sections],
  );
  if (seconds <= 0) return null;

  const percent = (sec: number) => `${(sec / seconds) * 100}%`;
  const count = (test: (part: EnergyPart) => boolean) =>
    new Set(parts.filter(test).map(({ track }) => track.id)).size;
  const unrated = count(({ level }) => level === null);
  // Says nothing about tracks that are still being looked up.
  const unmapped = count(
    ({ mapped, track }) => !mapped && sections.has(track.id),
  );
  const shown = new Set(
    parts.flatMap(({ slices }) => slices.map(({ kind }) => kind)),
  );
  const named =
    groups ??
    tracks.map(({ track }) => ({ name: trackTitle(track), count: 1 }));
  const names = named.flatMap(({ name, count: size }, index) => {
    const first = named
      .slice(0, index)
      .reduce((sum, group) => sum + group.count, 0);
    const own = parts.slice(first, first + size);
    const last = own.at(-1);
    return last ? [{ name, start: own[0].start, end: last.end }] : [];
  });

  return (
    <section className="energy" aria-label="Energy over time">
      <p className="energy-facts small">
        <span
          title={
            trimmed
              ? "Saved transitions set where a track comes in and goes out. Tracks without one count in full."
              : "Save a transition in Quick Double to set where a track comes in and goes out."
          }
        >
          {formatHours(seconds * 1000)}{" "}
          <span className="dim">
            {trimmed
              ? "with your saved transitions"
              : "if you play every track in full"}
          </span>
        </span>
        {longestPushSec !== null && longestPushSec > 0 && (
          <span title="A breather is an intro, a breakdown, or an outro">
            {formatClock(longestPushSec)}{" "}
            <span className="dim">longest stretch without a breather</span>
          </span>
        )}
      </p>
      <div className="energy-plot" onMouseLeave={() => setHovered(null)}>
        <div className="energy-scale num" aria-hidden="true">
          <span>5</span>
          <span>0</span>
        </div>
        <div
          className="energy-slices"
          role="img"
          aria-label={parts
            .map(
              ({ track, level, start }) =>
                `${trackTitle(track)} at ${formatClock(start)}, ${levelName(level)}`,
            )
            .join("; ")}
        >
          {parts.map((part, index) => (
            <div
              key={index}
              className={`energy-part${part.level === null ? " unrated" : ""}`}
              style={{
                left: percent(part.start),
                width: percent(part.end - part.start),
              }}
            />
          ))}
          {parts.flatMap((part, index) =>
            part.slices.map((slice) => (
              <div
                key={`${index}:${slice.start}`}
                className={`energy-slice${part.level === null ? " unrated" : ""}`}
                style={{
                  left: percent(slice.start),
                  width: percent(slice.end - slice.start),
                }}
                onMouseEnter={() => setHovered({ part, slice })}
              >
                <i
                  className={slice.kind ? undefined : "unmapped"}
                  style={{
                    height: `${(slice.height / MAX_ENERGY) * 100}%`,
                    backgroundColor:
                      slice.kind === null
                        ? undefined
                        : SECTION_COLORS_CSS[slice.kind],
                  }}
                />
              </div>
            )),
          )}
        </div>
        <div className="energy-names small dim" aria-hidden="true">
          {names.map(({ name, start, end }, index) => (
            <span
              key={index}
              className="truncate"
              title={name}
              style={{ left: percent(start), width: percent(end - start) }}
            >
              {name}
            </span>
          ))}
        </div>
      </div>
      <p className="energy-legend small dim">
        {hovered ? (
          <span>
            {formatClock(hovered.slice.start)} ·{" "}
            {trackTitle(hovered.part.track)} · {sectionName(hovered.slice)} ·{" "}
            {levelName(hovered.part.level)}
          </span>
        ) : (
          KINDS.filter((kind) => shown.has(kind)).map((kind) => (
            <span key={kind}>
              <i style={{ backgroundColor: SECTION_COLORS_CSS[kind] }} />
              {kindName(kind)}
            </span>
          ))
        )}
      </p>
      {unrated > 0 && (
        <p className="dim small">
          {plural(unrated, "track has", "tracks have")} no energy level, and{" "}
          {unrated === 1 ? "is" : "are"} drawn faded at {UNRATED_ENERGY}. Choose
          a level from 1 to 5 beside a track in its block.
        </p>
      )}
      {unmapped > 0 && (
        <p className="dim small">
          {plural(unmapped, "track has", "tracks have")} no track map, and{" "}
          {unmapped === 1 ? "is" : "are"} drawn flat. Play a track to map it.
        </p>
      )}
    </section>
  );
}
