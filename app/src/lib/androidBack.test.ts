import { beforeEach, describe, expect, it } from "vitest";
import { handleAndroidBack } from "./androidBack";
import {
  openModal,
  resetUi,
  setInspectorOpen,
  setView,
  useUi,
} from "../store/ui";
import { setVisualizerFullscreen, useVisualizer } from "../store/visualizer";

describe("handleAndroidBack", () => {
  beforeEach(() => {
    resetUi();
    setVisualizerFullscreen(false);
  });

  it("leaves the root view alone so the shell can confirm exit", () => {
    expect(handleAndroidBack()).toBe(false);
  });

  it("closes a dialog before anything else", () => {
    setView("sync");
    openModal("shortcuts");
    expect(handleAndroidBack()).toBe(true);
    expect(useUi.getState().modal).toBeNull();
    expect(useUi.getState().view).toBe("sync");
  });

  it("leaves fullscreen Visualizer before the tab", () => {
    setView("visualizer");
    setVisualizerFullscreen(true);
    expect(handleAndroidBack()).toBe(true);
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(useUi.getState().view).toBe("visualizer");
  });

  it("closes the Inspector, then returns other tabs to Library", () => {
    setView("review");
    setInspectorOpen(true);
    expect(handleAndroidBack()).toBe(true);
    expect(useUi.getState().inspectorOpen).toBe(false);
    expect(useUi.getState().view).toBe("review");
    expect(handleAndroidBack()).toBe(true);
    expect(useUi.getState().view).toBe("library");
    expect(handleAndroidBack()).toBe(false);
  });
});
