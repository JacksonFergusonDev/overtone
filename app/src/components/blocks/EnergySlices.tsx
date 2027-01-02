import {
  MAX_ENERGY,
  type EnergyPart,
  type EnergySlice,
  type TimedTrack,
} from "../../lib/energy";
import { kindName } from "../../lib/arrangement";
import type { SectionKind } from "../../lib/types";
import { SECTION_COLORS_CSS } from "../../lib/visualizer/beatState";

const KINDS = Object.keys(SECTION_COLORS_CSS) as SectionKind[];

/** What the colors in the chart stand for. */
export function EnergyKinds({
  parts,
}: {
  parts: readonly Pick<EnergyPart, "slices">[];
}) {
  const shown = new Set(
    parts.flatMap(({ slices }) => slices.map(({ kind }) => kind)),
  );
  return KINDS.filter((kind) => shown.has(kind)).map((kind) => (
    <span key={kind}>
      <i style={{ backgroundColor: SECTION_COLORS_CSS[kind] }} />
      {kindName(kind)}
    </span>
  ));
}

/** The bars of an energy chart, as wide and high as the element around them. */
export function EnergySlices<T extends TimedTrack>({
  parts,
  seconds,
  label,
  onHover,
}: {
  parts: readonly EnergyPart<T>[];
  seconds: number;
  label: string;
  onHover?: (part: EnergyPart<T>, slice: EnergySlice) => void;
}) {
  const percent = (sec: number) => `${(sec / seconds) * 100}%`;
  return (
    <div className="energy-slices" role="img" aria-label={label}>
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
        part.slices.map((slice, at) => (
          <div
            key={`${index}:${at}`}
            className={`energy-slice${part.level === null ? " unrated" : ""}`}
            style={{
              left: percent(slice.start),
              width: percent(slice.end - slice.start),
            }}
            onMouseEnter={onHover && (() => onHover(part, slice))}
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
  );
}
