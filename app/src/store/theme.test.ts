import { beforeEach, describe, expect, it, vi } from "vitest";

/** The store reads the saved theme on import, so each test imports it anew. */
async function loadTheme() {
  vi.resetModules();
  return import("./theme");
}

const applied = () => document.documentElement.dataset.theme;

beforeEach(() => {
  localStorage.clear();
  delete document.documentElement.dataset.theme;
});

describe("theme", () => {
  it("starts with the Overtone theme", async () => {
    const { useTheme } = await loadTheme();
    expect(useTheme.getState().theme).toBe("overtone");
    expect(applied()).toBe("overtone");
  });

  it("applies a chosen theme and restores it in the next session", async () => {
    const first = await loadTheme();
    first.setTheme("instrument");
    expect(applied()).toBe("instrument");

    delete document.documentElement.dataset.theme;
    const next = await loadTheme();
    expect(next.useTheme.getState().theme).toBe("instrument");
    expect(applied()).toBe("instrument");
  });

  it("falls back to the default for a saved theme it doesn't know", async () => {
    localStorage.setItem("overtone.theme", "retired");
    const { useTheme } = await loadTheme();
    expect(useTheme.getState().theme).toBe("overtone");
  });

  it("still switches when storage is unavailable", async () => {
    const { setTheme, useTheme } = await loadTheme();
    const setItem = vi
      .spyOn(Storage.prototype, "setItem")
      .mockImplementation(() => {
        throw new Error("blocked");
      });
    setTheme("instrument");
    setItem.mockRestore();
    expect(useTheme.getState().theme).toBe("instrument");
    expect(applied()).toBe("instrument");
  });

  it("uses the default when saved settings can't be read", async () => {
    const getItem = vi
      .spyOn(Storage.prototype, "getItem")
      .mockImplementation(() => {
        throw new Error("blocked");
      });
    const { useTheme } = await loadTheme();
    getItem.mockRestore();
    expect(useTheme.getState().theme).toBe("overtone");
  });
});
