import { screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS } from "../test/fixtures";
import { renderApp, resetStores } from "../test/render";
import {
  pauseForQuickDouble,
  playTrack,
  seek,
  usePlayer,
} from "../store/player";
import { useVisualizer } from "../store/visualizer";

vi.mock("@tauri-apps/plugin-opener", () => ({
  openUrl: vi.fn(async () => undefined),
}));
vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
  // The app's one stage asks once and keeps the answer for every test here.
  backend.nativeVisualizers.mockResolvedValue(["particles", "pulsar", "ink"]);
  // jsdom lays nothing out, and Rust isn't asked to draw into an empty area.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
    new DOMRect(0, 0, 800, 500),
  );
});

afterEach(() => {
  vi.restoreAllMocks();
});

async function openVisualizer() {
  const app = await renderApp();
  await app.user.click(
    screen.getByRole("button", { name: "Open 3D Visualizer" }),
  );
  return app;
}

describe("Visualizers on the native stage", () => {
  it("shows the chosen visualizer first, and hides it on leaving", async () => {
    useVisualizer.setState({ scene: "ink" });
    const { user } = await openVisualizer();
    await vi.waitFor(() =>
      expect(backend.showNativeVisualizer).toHaveBeenCalled(),
    );
    expect(
      backend.showNativeVisualizer.mock.calls.map(([name]) => name),
    ).toEqual(["ink"]);

    backend.hideNativeVisualizer.mockClear();
    await user.click(screen.getByRole("button", { name: /^All Tracks/ }));
    await vi.waitFor(() =>
      expect(backend.hideNativeVisualizer).toHaveBeenCalled(),
    );
  });

  it("changes the look when a phrase ends, and moves the playhead", async () => {
    // Two-second bars: the ninth, which starts a phrase, begins at 16 s.
    const bars = Array.from({ length: 30 }, (_, i) => i * 2);
    backend.analyzeTrackBeats.mockResolvedValue({
      bpm: 120,
      beats: Array.from({ length: 120 }, (_, i) => i / 2),
      downbeats: bars,
      phrase_boundaries: [0],
      sections: [{ start_sec: 0, end_sec: 60, kind: "drop", energy: 0.8 }],
      duration_sec: 60,
      model_used: "beat_this_small_coreml",
      grid_review: null,
    });
    const { container } = await openVisualizer();
    await vi.waitFor(() =>
      expect(document.documentElement).toHaveClass("native-visualizer"),
    );

    const started = performance.now();
    const state = async () => ({
      playing: true,
      position_sec: 15.5 + (performance.now() - started) / 1000,
      duration_sec: 60,
      volume: 0.8,
      ended: false,
      error: null,
    });
    backend.playerLoad.mockImplementation(state);
    backend.playerState.mockImplementation(state);
    playTrack(TRACKS[0].id);
    await vi.waitFor(() => expect(backend.nextNativeLook).toHaveBeenCalled(), {
      timeout: 4000,
    });
    const playhead = container.querySelector<HTMLElement>(
      ".visualizer-playhead",
    );
    expect(parseFloat(playhead?.style.left ?? "")).toBeGreaterThan(25);
  });

  it("tells Rust when Shuffle, not a click, changed the visualizer", async () => {
    const bars = Array.from({ length: 30 }, (_, i) => i * 2);
    backend.analyzeTrackBeats.mockResolvedValue({
      bpm: 120,
      beats: Array.from({ length: 120 }, (_, i) => i / 2),
      downbeats: bars,
      phrase_boundaries: [0],
      sections: [{ start_sec: 0, end_sec: 60, kind: "drop", energy: 0.8 }],
      duration_sec: 60,
      model_used: "beat_this_small_coreml",
      grid_review: null,
    });
    useVisualizer.setState({ scene: "shuffle" });
    await openVisualizer();
    await vi.waitFor(() =>
      expect(backend.showNativeVisualizer).toHaveBeenCalled(),
    );
    // The first one is the person's choice of Shuffle, so it does not wait.
    expect(backend.showNativeVisualizer.mock.calls[0]).toHaveLength(2);

    const started = performance.now();
    const state = async () => ({
      playing: true,
      position_sec: 15.5 + (performance.now() - started) / 1000,
      duration_sec: 60,
      volume: 0.8,
      ended: false,
      error: null,
    });
    backend.playerLoad.mockImplementation(state);
    backend.playerState.mockImplementation(state);
    playTrack(TRACKS[0].id);
    await vi.waitFor(
      () =>
        expect(
          backend.showNativeVisualizer.mock.calls.some(
            (call) => call[2] === true,
          ),
        ).toBe(true),
      { timeout: 4000 },
    );
  });

  it("keeps a paused track's place while Quick Double has the engine", async () => {
    const { user } = await renderApp();
    playTrack(TRACKS[0].id);
    await vi.waitFor(() => expect(usePlayer.getState().duration).toBe(210));
    seek(120);
    pauseForQuickDouble();
    const { position } = usePlayer.getState();
    expect(position).toBeGreaterThanOrEqual(120);
    // The engine has only the double loaded now.
    backend.playerState.mockResolvedValue({
      playing: false,
      position_sec: 0,
      duration_sec: 0,
      volume: 0.8,
      ended: false,
      error: null,
    });
    await user.click(
      screen.getByRole("button", { name: "Open 3D Visualizer" }),
    );
    await vi.waitFor(() =>
      expect(backend.showNativeVisualizer).toHaveBeenCalled(),
    );
    await new Promise((resolve) => setTimeout(resolve, 300));
    expect(usePlayer.getState().position).toBe(position);
  });
});
