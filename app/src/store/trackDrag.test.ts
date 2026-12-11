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
  let row: HTMLElement;

  beforeEach(() => {
    addVibeToTracks.mockClear();
    useTrackDrag.setState({ ids: null, overVibe: null });
    document.body.innerHTML =
      '<ul><li data-vibe-id="7"><button>Peak time</button></li></ul><main>Table</main>';
    row = document.querySelector("button")!;
    const table = document.querySelector("main")!;
    document.elementFromPoint = (x: number) => (x < 100 ? row : table);
  });

  it("highlights the vibe under the pointer and tags the tracks on drop", () => {
    startTrackDrag([1, 2]);
    trackDragOver(50, 10);
    expect(useTrackDrag.getState().overVibe).toBe(7);
    trackDragOver(300, 10);
    expect(useTrackDrag.getState().overVibe).toBeNull();
    dropTrackDrag(50, 10);
    expect(addVibeToTracks).toHaveBeenCalledWith([1, 2], 7);
    expect(useTrackDrag.getState().ids).toBeNull();
  });

  it("does nothing when dropped away from a vibe", () => {
    startTrackDrag([1]);
    dropTrackDrag(300, 10);
    expect(addVibeToTracks).not.toHaveBeenCalled();
  });

  it("ignores pointer moves when no track drag is running", () => {
    trackDragOver(50, 10);
    expect(useTrackDrag.getState().overVibe).toBeNull();
  });
});
