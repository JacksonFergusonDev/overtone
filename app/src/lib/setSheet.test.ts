import { describe, expect, it } from "vitest";
import { mockSetSheets } from "../dev/mockSetSheets";
import { mixWarnings, summarizeSheet } from "./setSheet";

const [friday, radio] = mockSetSheets("Mac").sheets;

describe("summarizeSheet", () => {
  it("places each block after the one before, cut where transitions line up", () => {
    const { blocks, seconds, parts } = summarizeSheet(friday);
    expect(blocks.map(({ name }) => name)).toEqual([
      "Opening",
      "Double drops",
      "Comedown",
    ]);
    expect(blocks[0].start).toBe(0);
    expect(blocks[1].start).toBeCloseTo(300 + 270 * 0.66);
    expect(blocks[1].start).toBe(blocks[0].end);
    expect(blocks[2].end).toBe(seconds);
    // The mix out of one block sets where the next one comes in.
    expect(parts[2].from).toBeCloseTo(240 * 0.21);
    expect(parts[2].to).toBeCloseTo(240 * 0.66);
  });

  it("counts mixes across blocks, and only practiced ones as practiced", () => {
    expect(summarizeSheet(friday)).toMatchObject({
      mixes: 5,
      practiced: 2,
      tempo: [140, 174],
    });
    expect(summarizeSheet(radio)).toMatchObject({ mixes: 0, practiced: 0 });
  });

  it("counts half time as the same tempo", () => {
    const [block] = radio.blocks;
    const [track] = block.tracks;
    const sheet = {
      ...radio,
      blocks: [{ ...block, tracks: [track, { ...track, bpm: 86 }] }],
    };
    expect(summarizeSheet(sheet).tempo).toEqual([172, 172]);
  });

  it("copes with an empty block and an empty set", () => {
    const empty = { name: "Later", notes: "", tracks: [] };
    const sheet = { ...radio, blocks: [empty, ...radio.blocks, empty] };
    const { blocks, seconds } = summarizeSheet(sheet);
    expect(blocks.map(({ start, end }) => [start, end])).toEqual([
      [0, 0],
      [0, seconds],
      [seconds, seconds],
    ]);
    expect(summarizeSheet({ ...radio, blocks: [] })).toMatchObject({
      seconds: 0,
      tempo: null,
      mixes: 0,
    });
  });
});

describe("mixWarnings", () => {
  const [a] = radio.blocks[0].tracks;
  it("names a clash of tempo or key", () => {
    expect(mixWarnings(a, { ...a, bpm: 140, camelot: "3B" })).toEqual([
      "Tempo 23% apart",
      "Key clash",
    ]);
  });
  it("says nothing about what fits or isn't known", () => {
    expect(mixWarnings(a, { ...a, bpm: 86, camelot: "9A" })).toEqual([]);
    expect(mixWarnings(a, { ...a, bpm: null, camelot: null })).toEqual([]);
  });
});
