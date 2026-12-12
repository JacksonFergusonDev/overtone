/**
 * Builds the `key_bpm` the Rust side resolves, for the mock backend and
 * tests. It understands Camelot keys only, which is all the mocks use.
 */
import type { KeyBpm, KeyBpmReading, KeyBpmSource } from "../lib/types";

const MINOR = [
  "Abm",
  "Ebm",
  "Bbm",
  "Fm",
  "Cm",
  "Gm",
  "Dm",
  "Am",
  "Em",
  "Bm",
  "F#m",
  "C#m",
];
const MAJOR = ["B", "F#", "Db", "Ab", "Eb", "Bb", "F", "C", "G", "D", "A", "E"];

export function keyDisplay(raw: string): KeyBpm["key"] {
  const match = /^0?(\d{1,2})([AB])$/i.exec(raw.trim());
  const number = match ? Number(match[1]) : 0;
  if (!match || number < 1 || number > 12) {
    return { camelot: null, name: null, open_key: null, raw, rank: null };
  }
  const minor = match[2].toUpperCase() === "A";
  return {
    camelot: `${number}${minor ? "A" : "B"}`,
    name: (minor ? MINOR : MAJOR)[number - 1],
    open_key: `${((number + 4) % 12) + 1}${minor ? "m" : "d"}`,
    raw,
    rank: (number - 1) * 2 + (minor ? 0 : 1),
  };
}

/** One source's values, plus any others, resolved first-source-wins. */
export function mockKeyBpm(
  bpm: number | null,
  key: string | null,
  source: KeyBpmSource = "file",
  others: KeyBpmReading[] = [],
): KeyBpm {
  const readings: KeyBpmReading[] = [];
  if (bpm !== null || key !== null) readings.push({ source, bpm, key });
  readings.push(...others);
  const bpmReading = readings.find((r) => r.bpm !== null);
  const keyReading = readings.find((r) => r.key !== null);
  const chosenKey = keyReading?.key ? keyDisplay(keyReading.key) : null;
  return {
    bpm: bpmReading?.bpm ?? null,
    bpm_source: bpmReading?.source ?? null,
    key: chosenKey,
    key_source: keyReading?.source ?? null,
    bpm_disagrees: readings.some(
      (r) =>
        r.bpm !== null &&
        bpmReading?.bpm != null &&
        Math.abs(r.bpm - bpmReading.bpm) > 1,
    ),
    key_disagrees: readings.some(
      (r) =>
        r.key !== null &&
        chosenKey?.camelot != null &&
        keyDisplay(r.key)?.camelot !== chosenKey.camelot,
    ),
    bpm_review: null,
    readings,
  };
}
