import { fireEvent, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { resetBackend } from "../test/backendMock";
import { resetStores } from "../test/render";
import { setView, useUi } from "../store/ui";
import { useVisualizer } from "../store/visualizer";
import { VisualizerView } from "./VisualizerView";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
  setView("visualizer");
});

describe("VisualizerView fullscreen", () => {
  it("toggles fullscreen on canvas double-click and exits on Escape or view switch", () => {
    const { container } = render(<VisualizerView />);
    const stage = container.querySelector(".visualizer-view") as HTMLElement;
    const canvas = container.querySelector(".visualizer-canvas") as HTMLElement;

    expect(useUi.getState().visualizerFullscreen).toBe(false);
    expect(stage).not.toHaveClass("fullscreen");

    // Double-clicking a scene button does not toggle fullscreen.
    fireEvent.doubleClick(screen.getByRole("button", { name: "Tunnel" }));
    expect(useUi.getState().visualizerFullscreen).toBe(false);

    // Double-clicking the canvas enters fullscreen.
    fireEvent.doubleClick(canvas);
    expect(useUi.getState().visualizerFullscreen).toBe(true);
    expect(stage).toHaveClass("fullscreen");

    // Pressing Escape exits fullscreen.
    fireEvent.keyDown(window, { key: "Escape" });
    expect(useUi.getState().visualizerFullscreen).toBe(false);
    expect(stage).not.toHaveClass("fullscreen");

    // Double-clicking enters again, and double-clicking again exits.
    fireEvent.doubleClick(canvas);
    expect(useUi.getState().visualizerFullscreen).toBe(true);
    fireEvent.doubleClick(canvas);
    expect(useUi.getState().visualizerFullscreen).toBe(false);

    // Leaving the visualizer view also clears fullscreen.
    fireEvent.doubleClick(canvas);
    expect(useUi.getState().visualizerFullscreen).toBe(true);
    setView("library");
    expect(useUi.getState().visualizerFullscreen).toBe(false);
  });

  it("selects the Speaker scene from the scene controls", () => {
    render(<VisualizerView />);
    const button = screen.getByRole("button", { name: "Speaker" });
    expect(button).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(button);
    expect(useVisualizer.getState().scene).toBe("subwoofer");
    expect(button).toHaveAttribute("aria-pressed", "true");
  });

  it("selects the Cathedral scene from the scene controls", () => {
    render(<VisualizerView />);
    const button = screen.getByRole("button", { name: "Cathedral" });
    expect(button).toHaveAttribute("aria-pressed", "false");

    fireEvent.click(button);
    expect(useVisualizer.getState().scene).toBe("cathedral");
    expect(button).toHaveAttribute("aria-pressed", "true");
  });
});
