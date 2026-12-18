import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const open = vi.fn(async (...args: [first?: string | null]) => void args);
let mac = true;

vi.mock("../backend", () => ({ backend: {} }));
vi.mock("../platform", () => ({ isMac: () => mac }));
vi.mock("./nativeStage", () => ({
  NativeStage: class {
    open = open;
  },
}));

const { OPEN_AFTER_LAUNCH_MS, openStageAfterLaunch } =
  await import("./appStage");

describe("openStageAfterLaunch", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    open.mockClear();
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
    // Only the selected visualizer, which is Pulsar at launch.
    expect(open.mock.calls).toEqual([["pulsar"]]);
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
