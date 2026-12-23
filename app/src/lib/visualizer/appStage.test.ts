import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const open = vi.fn(async (...args: [first?: string | null]) => void args);
const setNativeHdr = vi.fn(async (...args: [enabled: boolean]) => void args);
let mac = true;

vi.mock("../backend", () => ({ backend: { setNativeHdr } }));
vi.mock("../platform", () => ({ isMac: () => mac }));
vi.mock("./nativeStage", () => ({
  NativeStage: class {
    open = open;
  },
}));

const { OPEN_AFTER_LAUNCH_MS, openStageAfterLaunch } =
  await import("./appStage");
const { useVisualizer } = await import("../../store/visualizer");

describe("openStageAfterLaunch", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    open.mockClear();
    setNativeHdr.mockClear();
    useVisualizer.setState({ hdr: false });
    mac = true;
  });
  afterEach(() => {
    vi.clearAllTimers();
    vi.useRealTimers();
  });

  it("opens the GPU shortly after launch", () => {
    openStageAfterLaunch();
    expect(open).not.toHaveBeenCalled();
    vi.advanceTimersByTime(OPEN_AFTER_LAUNCH_MS);
    // Only the selected visualizer, which is Particles at launch.
    expect(open.mock.calls).toEqual([["particles"]]);
    expect(setNativeHdr).not.toHaveBeenCalled();
  });

  it("says HDR is on before it builds the first visualizer", async () => {
    useVisualizer.setState({ hdr: true });
    openStageAfterLaunch();
    await vi.advanceTimersByTimeAsync(OPEN_AFTER_LAUNCH_MS);
    expect(setNativeHdr.mock.calls).toEqual([[true]]);
    expect(open.mock.calls).toEqual([["particles"]]);
    expect(setNativeHdr.mock.invocationCallOrder[0]).toBeLessThan(
      open.mock.invocationCallOrder[0],
    );
  });

  it("leaves other systems to open it with the Visualizer", () => {
    mac = false;
    openStageAfterLaunch();
    vi.advanceTimersByTime(OPEN_AFTER_LAUNCH_MS);
    expect(open).not.toHaveBeenCalled();
  });

  it("doesn't open after the app goes away", () => {
    const cancel = openStageAfterLaunch();
    cancel();
    vi.advanceTimersByTime(OPEN_AFTER_LAUNCH_MS);
    expect(open).not.toHaveBeenCalled();
  });
});
