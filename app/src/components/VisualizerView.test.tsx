import { openUrl } from "@tauri-apps/plugin-opener";
import { fireEvent, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS } from "../test/fixtures";
import { renderApp, resetStores } from "../test/render";
import { useLibrary } from "../store/library";
import { ensureBeatStructure, useVisualizer } from "../store/visualizer";

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(async () => undefined),
}));
vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

async function openVisualizer() {
  const app = await renderApp();
  await app.user.click(
    screen.getByRole("button", { name: "Open 3D Visualizer" }),
  );
  return app;
}

describe("Visualizers that only Rust draws", () => {
  it("says where Particles and Pulsar run when there is no native stage", async () => {
    const { user } = await openVisualizer();
    await user.click(screen.getByRole("button", { name: "Particles" }));
    expect(
      await screen.findByText(
        "Particles runs only in the Overtone app on macOS, Windows, Linux, and Android.",
      ),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Pulsar" }));
    expect(
      await screen.findByText(
        "Pulsar runs only in the Overtone app on macOS, Windows, Linux, and Android.",
      ),
    ).toBeInTheDocument();
  });
});

describe("Visualizer fullscreen and controls", () => {
  it("fills the window with F and returns with Esc", async () => {
    const { user, container } = await openVisualizer();
    const shell = container.querySelector(".app");
    await user.keyboard("f");
    expect(useVisualizer.getState().fullscreen).toBe(true);
    expect(shell).toHaveClass("immersive");
    expect(
      screen.getByRole("button", { name: "Exit fullscreen" }),
    ).toBeInTheDocument();
    await user.keyboard("{Escape}");
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(shell).not.toHaveClass("immersive");
  });

  it("toggles fullscreen on canvas double-click while ignoring controls", async () => {
    const { container } = await openVisualizer();
    const shell = container.querySelector(".app");
    const canvas = container.querySelector(".visualizer-canvas") as HTMLElement;

    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(shell).not.toHaveClass("immersive");

    // Double-clicking a scene button does not toggle fullscreen.
    fireEvent.doubleClick(screen.getByRole("button", { name: "Pulsar" }));
    expect(useVisualizer.getState().fullscreen).toBe(false);

    // Double-clicking the canvas enters fullscreen.
    fireEvent.doubleClick(canvas);
    expect(useVisualizer.getState().fullscreen).toBe(true);
    expect(shell).toHaveClass("immersive");

    // Double-clicking the canvas again exits fullscreen.
    fireEvent.doubleClick(canvas);
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(shell).not.toHaveClass("immersive");
  });

  it("leaves fullscreen when you switch to another view", async () => {
    const { user, container } = await openVisualizer();
    await user.click(screen.getByRole("button", { name: "Fullscreen" }));
    expect(container.querySelector(".app")).toHaveClass("immersive");
    await user.click(screen.getByRole("button", { name: /^Library/ }));
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(container.querySelector(".app")).not.toHaveClass("immersive");
  });

  it("steps through scenes with [ and ] and toggles Shuffle with S", async () => {
    const { user } = await openVisualizer();
    expect(useVisualizer.getState().scene).toBe("pulsar");
    await user.keyboard("]");
    expect(useVisualizer.getState().scene).toBe("ink");
    // "[[" is how user-event types one "[".
    await user.keyboard("[[[[[[[[[[");
    expect(useVisualizer.getState().scene).toBe("fractal");
    await user.keyboard("s");
    expect(useVisualizer.getState().scene).toBe("shuffle");
    expect(screen.getByRole("button", { name: "Shuffle" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    await user.keyboard("s");
    expect(useVisualizer.getState().scene).not.toBe("shuffle");
  });

  it("ignores the Visualizer keys in other views", async () => {
    const { user } = await renderApp();
    await user.keyboard("f]");
    expect(useVisualizer.getState().fullscreen).toBe(false);
    expect(useVisualizer.getState().scene).toBe("pulsar");
  });

  it("selects the Oscilloscope and Fractal scenes from the scene controls", async () => {
    const { user } = await openVisualizer();
    const oscilloscope = screen.getByRole("button", { name: "Oscilloscope" });
    expect(oscilloscope).toHaveAttribute("aria-pressed", "false");
    await user.click(oscilloscope);
    expect(useVisualizer.getState().scene).toBe("oscilloscope");
    expect(oscilloscope).toHaveAttribute("aria-pressed", "true");

    const fractal = screen.getByRole("button", { name: "Fractal" });
    expect(fractal).toHaveAttribute("aria-pressed", "false");
    await user.click(fractal);
    expect(useVisualizer.getState().scene).toBe("fractal");
    expect(fractal).toHaveAttribute("aria-pressed", "true");
  });
  it("credits the artist behind a visualizer and opens their work", async () => {
    const { user } = await openVisualizer();
    expect(screen.queryByRole("link", { name: /Kishimisu/ })).toBeNull();
    await user.click(screen.getByRole("button", { name: "Fractal" }));
    const credit = await screen.findByRole("link", { name: /by Kishimisu$/ });
    await user.click(credit);
    expect(openUrl).toHaveBeenCalledWith(credit.getAttribute("href"));
  });

  it("refreshes the library track when beat analysis fuses or flags it", async () => {
    await renderApp();
    const target = TRACKS[0];
    const updated = {
      ...target,
      key_bpm: {
        ...target.key_bpm,
        bpm: 174,
        bpm_review: "beats_disagree" as const,
      },
    };
    backend.getTrack.mockResolvedValue(updated);
    backend.analyzeTrackBeats.mockResolvedValueOnce({
      bpm: 174,
      beats: [0, 0.345],
      downbeats: [0],
      phrase_boundaries: [0],
      sections: [],
      duration_sec: 210,
      model_used: "beat_this_small_coreml",
      grid_review: "beats_disagree",
    });

    await ensureBeatStructure(target.id);
    await vi.waitFor(() => {
      expect(backend.getTrack).toHaveBeenCalledWith(target.id);
      expect(
        useLibrary.getState().tracks.get(target.id)?.key_bpm.bpm_review,
      ).toBe("beats_disagree");
    });

    // Single-source results leave the library alone.
    backend.getTrack.mockClear();
    const second = TRACKS[1];
    backend.analyzeTrackBeats.mockResolvedValueOnce({
      bpm: 128,
      beats: [0, 0.468],
      downbeats: [0],
      phrase_boundaries: [0],
      sections: [],
      duration_sec: 210,
      model_used: "beat_this_small_coreml",
      grid_review: null,
    });
    await ensureBeatStructure(second.id);
    expect(backend.getTrack).not.toHaveBeenCalled();
  });
});
