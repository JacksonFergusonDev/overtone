import { beforeEach, describe, expect, it, vi } from "vitest";
import {
  dropTrackDrag,
  startTrackDrag,
  trackDragOver,
  useTrackDrag,
} from "./trackDrag";

const addVibeToTracks = vi.fn(async () => {});
vi.mock("./actions", () => ({
  addVibeToTracks: (...args: unknown[]) => addVibeToTracks(...(args as [])),
}));

describe("track drags through native drag events", () => {
  beforeEach(() => {
    addVibeToTracks.mockClear();
    useTrackDrag.setState({ ids: null, overVibe: null });
    document.body.innerHTML =
      '<ul><li data-vibe-id="7"><button>Peak time</button></li></ul><main>Table</main>';
    const row = document.querySelector("button")!;
    const table = document.querySelector("main")!;
    // The vibe row covers x < 100, y < 30; the table is everything else.
    document.elementFromPoint = (x: number, y: number) =>
      x < 100 && y < 30 ? row : table;
  });

  it("corrects Tauri's offset, highlights the vibe, and tags on drop", () => {
    // Drag starts on a table row at (300, 200); Tauri reports 28 px lower.
    startTrackDrag([1, 2], 300, 200);
    trackDragOver(300, 228);
    expect(useTrackDrag.getState().overVibe).toBeNull();
    // Pointer over the vibe at (50, 10): Tauri says (50, 38).
    trackDragOver(50, 38);
    expect(useTrackDrag.getState().overVibe).toBe(7);
    dropTrackDrag(50, 38);
    expect(addVibeToTracks).toHaveBeenCalledWith([1, 2], 7);
    expect(useTrackDrag.getState().ids).toBeNull();
  });

  it("does nothing when dropped away from a vibe", () => {
    startTrackDrag([1], 300, 200);
    trackDragOver(300, 200);
    dropTrackDrag(300, 400);
    expect(addVibeToTracks).not.toHaveBeenCalled();
  });

  it("ignores pointer moves when no track drag is running", () => {
    trackDragOver(50, 10);
    expect(useTrackDrag.getState().overVibe).toBeNull();
  });
});
