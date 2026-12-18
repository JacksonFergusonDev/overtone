import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const open = vi.fn(async () => undefined);
let android = false;

vi.mock("../backend", () => ({ backend: {} }));
vi.mock("../platform", () => ({ isAndroid: () => android }));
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
    android = false;
  });
  afterEach(() => {
    vi.clearAllTimers();
    vi.useRealTimers();
  });

  it("opens the GPU shortly after launch", () => {
    openStageAfterLaunch();
    expect(open).not.toHaveBeenCalled();
    vi.advanceTimersByTime(OPEN_AFTER_LAUNCH_MS);
    expect(open).toHaveBeenCalledTimes(1);
  });

  it("leaves Android to open it with the Visualizer", () => {
    android = true;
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
