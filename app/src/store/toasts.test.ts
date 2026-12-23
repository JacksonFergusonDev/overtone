import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import {
  dismissToast,
  notify,
  notifyError,
  pauseToasts,
  resetToasts,
  resumeToasts,
  undoLatest,
  useToasts,
} from "./toasts";

const messages = () => useToasts.getState().toasts.map((t) => t.message);

beforeEach(() => {
  vi.useFakeTimers();
  resetToasts();
});

afterEach(() => {
  resetToasts();
  vi.useRealTimers();
});

describe("toasts", () => {
  it("stay longer when there is a button to reach or an error to read", () => {
    notify("plain");
    notify("undoable", { label: "Undo", onSelect: () => {} });
    notifyError("broken");
    vi.advanceTimersByTime(4_000);
    expect(messages()).toEqual(["undoable", "broken"]);
    vi.advanceTimersByTime(4_000);
    expect(messages()).toEqual(["broken"]);
    vi.advanceTimersByTime(2_000);
    expect(messages()).toEqual([]);
  });

  it("wait while paused, then get their whole time again", () => {
    notify("read me");
    vi.advanceTimersByTime(3_000);
    pauseToasts();
    vi.advanceTimersByTime(60_000);
    expect(messages()).toEqual(["read me"]);
    resumeToasts();
    vi.advanceTimersByTime(3_999);
    expect(messages()).toEqual(["read me"]);
    vi.advanceTimersByTime(1);
    expect(messages()).toEqual([]);
  });

  it("don't stay up for good when the one being pointed at is closed", () => {
    const first = notify("first");
    notify("second");
    pauseToasts();
    dismissToast(first);
    vi.advanceTimersByTime(4_000);
    expect(messages()).toEqual([]);
  });

  it("undo the latest change that still offers it, once", () => {
    const older = vi.fn();
    const newer = vi.fn();
    notify("older", { label: "Undo", onSelect: older });
    notify("newer", { label: "Undo", onSelect: newer });
    notify("no undo here");
    undoLatest();
    expect(newer).toHaveBeenCalledOnce();
    expect(older).not.toHaveBeenCalled();
    undoLatest();
    undoLatest();
    expect(newer).toHaveBeenCalledOnce();
    expect(older).toHaveBeenCalledOnce();
  });
});
