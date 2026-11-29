import { describe, expect, it } from "vitest";
import { droppedTrackId } from "./drop";

const tracks = new Map([
  [1, { path: "/Music/Album/01 Intro.mp3" }],
  [2, { path: "/Downloads/01 Intro.mp3" }],
  [3, { path: "/Downloads/Set/b.flac" }],
  [4, { path: "/Downloads/Set/a.flac" }],
  [5, { path: "/Downloads/Settings.mp3" }],
]);

describe("droppedTrackId", () => {
  it("picks the dropped file itself, not a same-named file elsewhere", () => {
    const before = new Set([1, 2, 3, 4, 5]);
    expect(droppedTrackId(["/Downloads/01 Intro.mp3"], tracks, before)).toBe(2);
  });

  it("picks the first track by path inside a dropped folder", () => {
    const before = new Set([1, 2, 3, 4, 5]);
    expect(droppedTrackId(["/Downloads/Set"], tracks, before)).toBe(4);
  });

  it("prefers tracks the drop just added", () => {
    const before = new Set([1, 2, 4, 5]);
    expect(droppedTrackId(["/Downloads/Set"], tracks, before)).toBe(3);
  });

  it("returns null when nothing matches a dropped path", () => {
    expect(droppedTrackId(["/Elsewhere/x.mp3"], tracks, new Set())).toBeNull();
  });
});
