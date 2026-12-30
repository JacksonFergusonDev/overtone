import { screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MusicMap, SpectrogramImage, TrackMusicMap } from "../lib/types";
import { playingTrackId, playTrack, usePlayer } from "../store/player";
import { useUi } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { TRACKS, quality } from "../test/fixtures";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const SAMPLE_MAP: MusicMap = {
  duration_sec: 300,
  bpm: 124,
  beats: Array.from({ length: 160 }, (_, i) => i * 0.5),
  bars: Array.from({ length: 40 }, (_, i) => i * 2),
  sections: [
    { start_sec: 0, end_sec: 32, kind: "intro", energy: 0.3 },
    { start_sec: 32, end_sec: 64, kind: "drop", energy: 0.95 },
    { start_sec: 64, end_sec: 80, kind: "breakdown", energy: 0.25 },
  ],
  segment_starts: [0, 8, 16, 24, 32, 48, 64],
  phrase_starts: [0, 4, 8, 12, 16, 20, 24, 28, 32, 40, 48, 56, 64],
  curve_start_sec: 0,
  curve_interval_sec: 1,
  instruments: [
    {
      instrument: "vocal",
      spans: [{ start_sec: 32, end_sec: 64 }],
      activity: Array.from({ length: 80 }, (_, i) =>
        i >= 32 && i < 64 ? 220 : 0,
      ),
    },
    {
      instrument: "drum",
      spans: [
        { start_sec: 0, end_sec: 64 },
        { start_sec: 76, end_sec: 80 },
      ],
      activity: Array.from({ length: 80 }, (_, i) =>
        i < 64 || i >= 76 ? 240 : 0,
      ),
    },
    {
      instrument: "bass",
      spans: [{ start_sec: 32, end_sec: 64 }],
      activity: Array.from({ length: 80 }, (_, i) =>
        i >= 32 && i < 64 ? 200 : 20,
      ),
    },
    {
      instrument: "other",
      spans: [{ start_sec: 0, end_sec: 80 }],
      activity: Array.from({ length: 80 }, () => 120),
    },
  ],
  loudness: Array.from({ length: 80 }, (_, i) =>
    i >= 32 && i < 64 ? 190 : 150,
  ),
  integrated_lufs: -8.2,
};

beforeEach(() => {
  resetBackend();
  resetStores();
});

const inspectRegion = () =>
  screen.getByRole("region", { name: "Track inspector" });

describe("Dedicated track inspection page", () => {
  it("opens from the sidebar inspector, stays pinned if another track plays, and returns to library", async () => {
    const image: SpectrogramImage = {
      path: "/cache/2-lin-v3.png",
      report: quality({ verdict: "suspect", cutoff_hz: 16_000 }),
      log_frequency: false,
    };
    backend.renderSpectrogram.mockResolvedValue(image);

    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("i");
    await user.click(
      screen.getByRole("button", { name: /Open full track inspector/ }),
    );

    expect(useUi.getState().view).toBe("inspect");
    expect(useUi.getState().inspectedTrackId).toBe(2);
    expect(
      screen.queryByRole("complementary", { name: "Inspector" }),
    ).not.toBeInTheDocument();

    const page = inspectRegion();
    expect(
      within(page).getByRole("heading", { name: "Bravo" }),
    ).toBeInTheDocument();
    expect(
      await within(page).findByRole("img", {
        name: /Linear spectrogram of Bravo/,
      }),
    ).toBeInTheDocument();

    // Playing a different track keeps the inspect page pinned to Bravo.
    playTrack(1);
    expect(playingTrackId(usePlayer.getState())).toBe(1);
    expect(useUi.getState().inspectedTrackId).toBe(2);
    expect(
      within(page).getByRole("heading", { name: "Bravo" }),
    ).toBeInTheDocument();

    await user.click(within(page).getByRole("button", { name: "All Tracks" }));
    expect(useUi.getState().view).toBe("library");
  });

  it("opens via the LibraryView Inspect button, Shift+I, and PlayerBar button", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Charlie/ }));
    await user.click(screen.getByRole("button", { name: "Inspect" }));
    expect(useUi.getState().view).toBe("inspect");
    expect(useUi.getState().inspectedTrackId).toBe(3);

    // Shift+I toggles back out.
    await user.keyboard("{Shift>}I{/Shift}");
    expect(useUi.getState().view).toBe("library");

    // Playing Alpha enables the PlayerBar inspect button for Alpha.
    playTrack(1);
    await user.click(
      screen.getByRole("button", { name: "Inspect playing track" }),
    );
    expect(useUi.getState().view).toBe("inspect");
    expect(useUi.getState().inspectedTrackId).toBe(1);
  });

  it("supports spectrogram zoom controls, high-end preset, scale toggle, and guides", async () => {
    backend.renderSpectrogram.mockImplementation(async (_id, log) => ({
      path: log ? "/cache/2-log-v3.png" : "/cache/2-lin-v3.png",
      report: quality({ verdict: "suspect", cutoff_hz: 16_000 }),
      log_frequency: log,
    }));

    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{Shift>}I{/Shift}");

    const page = inspectRegion();
    const img = await within(page).findByRole("img", {
      name: /Linear spectrogram of Bravo/,
    });
    expect(img).toHaveStyle({ width: "100%", height: "100%" });

    await user.click(within(page).getByRole("button", { name: "14–22 kHz" }));
    expect(
      within(page).getByRole("button", { name: "14–22 kHz" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(within(page).getByText(/× F/)).toBeInTheDocument();

    await user.click(within(page).getByRole("button", { name: "Zoom in (+)" }));
    expect(within(page).getByText(/1\.5× T/)).toBeInTheDocument();

    await user.click(within(page).getByRole("button", { name: "Guides" }));
    expect(
      within(page).getByRole("button", { name: "Guides" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(page.querySelectorAll(".freq-guide-line")).toHaveLength(3);

    await user.click(within(page).getByRole("button", { name: "Log" }));
    expect(
      await within(page).findByRole("img", {
        name: /Logarithmic spectrogram of Bravo/,
      }),
    ).toBeInTheDocument();

    // Esc resets zoom first; a second Esc returns to Library.
    await user.keyboard("{Escape}");
    expect(useUi.getState().view).toBe("inspect");
    expect(within(page).queryByText(/× F/)).not.toBeInTheDocument();

    await user.keyboard("{Escape}");
    expect(useUi.getState().view).toBe("library");
  });

  it("shows expanded sections, beat grid, instrument lanes, and layer toggles when a music map exists", async () => {
    backend.appleFeatures.mockResolvedValue({
      music_understanding: { state: "ready", detail: null },
      foundation_models: { state: "unavailable", detail: null },
    });
    backend.trackMusicMap.mockResolvedValue({
      source: "music_understanding",
      map: SAMPLE_MAP,
    });

    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{Shift>}I{/Shift}");

    const page = inspectRegion();
    expect(
      await within(page).findByRole("button", { name: /Drop · 16b/ }),
    ).toBeInTheDocument();
    expect(within(page).getByText("Vocals")).toBeInTheDocument();
    expect(within(page).getByText("Drums")).toBeInTheDocument();
    expect(within(page).getByText("Bass")).toBeInTheDocument();
    expect(within(page).getByText("Other")).toBeInTheDocument();

    // Clicking a section starts playing the inspected track at that section.
    await user.click(within(page).getByRole("button", { name: /Drop · 16b/ }));
    expect(playingTrackId(usePlayer.getState())).toBe(2);
    expect(usePlayer.getState().position).toBe(32);

    // Layer toggles hide and restore sections and instrument lanes.
    const sectionsToggle = within(page).getByRole("button", {
      name: "Sections",
    });
    await user.click(sectionsToggle);
    expect(sectionsToggle).toHaveAttribute("aria-pressed", "false");
    expect(
      within(page).queryByRole("button", { name: /Drop · 16b/ }),
    ).not.toBeInTheDocument();

    const instrumentsToggle = within(page).getByRole("button", {
      name: "Instruments",
    });
    await user.click(instrumentsToggle);
    expect(instrumentsToggle).toHaveAttribute("aria-pressed", "false");
    expect(
      within(page).queryByRole("group", { name: "Instrument activity lanes" }),
    ).not.toBeInTheDocument();

    const loudnessToggle = within(page).getByRole("button", {
      name: "Loudness",
    });
    expect(loudnessToggle).toHaveAttribute("aria-pressed", "false");
    await user.click(loudnessToggle);
    expect(loudnessToggle).toHaveAttribute("aria-pressed", "true");
  });

  it("steps through the source list and advances on review in Needs review", async () => {
    backend.setReview.mockImplementation(async (id: number, review) => {
      const t = TRACKS.find((item) => item.id === id);
      if (!t?.quality) throw new Error("no report");
      return { ...t, quality: { ...t.quality, review } };
    });

    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: /^Needs review/ }));
    await user.click(
      screen.getByRole("button", { name: /Open full track inspector/ }),
    );

    const page = inspectRegion();
    expect(
      within(page).getByRole("heading", { name: "Bravo" }),
    ).toBeInTheDocument();
    expect(within(page).getByText("1 / 2")).toBeInTheDocument();

    // Step next to Charlie and back to Bravo.
    await user.click(
      within(page).getByRole("button", { name: /Next track in list/ }),
    );
    expect(
      within(page).getByRole("heading", { name: "Charlie" }),
    ).toBeInTheDocument();
    expect(within(page).getByText("2 / 2")).toBeInTheDocument();

    await user.keyboard("[[");
    expect(
      within(page).getByRole("heading", { name: "Bravo" }),
    ).toBeInTheDocument();

    // Marking Verify OK advances to Charlie automatically.
    await user.keyboard("o");
    expect(backend.setReview).toHaveBeenCalledWith(2, "verified_ok");
    await waitFor(() =>
      expect(
        within(page).getByRole("heading", { name: "Charlie" }),
      ).toBeInTheDocument(),
    );
  });

  it("shows an analysis progress bar while background analysis runs and omits the redundant map button", async () => {
    backend.appleFeatures.mockResolvedValue({
      music_understanding: { state: "ready", detail: null },
      foundation_models: { state: "unavailable", detail: null },
    });

    let resolveSpec!: (image: SpectrogramImage) => void;
    let resolveMap!: (map: TrackMusicMap | null) => void;
    let reportMapProgress: Parameters<typeof backend.trackMusicMap>[1];
    backend.renderSpectrogram.mockImplementation(
      () => new Promise<SpectrogramImage>((r) => (resolveSpec = r)),
    );
    backend.trackMusicMap.mockImplementation((_id, onProgress) => {
      reportMapProgress = onProgress;
      return new Promise<TrackMusicMap | null>((r) => (resolveMap = r));
    });

    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{Shift>}I{/Shift}");

    const page = inspectRegion();
    // Never show a manual "Analyze sections & lanes" button while mapping runs automatically.
    expect(
      within(page).queryByRole("button", { name: /Analyze sections/ }),
    ).not.toBeInTheDocument();

    const bar = await within(page).findByRole("progressbar");
    expect(bar).toHaveAccessibleName(
      /Rendering spectrogram and mapping sections & lanes/,
    );
    expect(within(page).getByText(/1 of 2/)).toBeInTheDocument();

    // Once the spectrogram finishes, progress advances to 2 of 2 (50%) while mapping finishes.
    resolveSpec({
      path: "/cache/2-lin-v3.png",
      report: quality({ verdict: "suspect", cutoff_hz: 16_000 }),
      log_frequency: false,
    });
    await waitFor(() =>
      expect(within(page).getByRole("progressbar")).toHaveAttribute(
        "aria-valuenow",
        "50",
      ),
    );
    expect(within(page).getByText(/2 of 2/)).toBeInTheDocument();

    expect(reportMapProgress).toBeDefined();
    reportMapProgress?.({
      stage: "downloading",
      percent: 25,
      seconds_left: 45,
    });
    expect(
      await within(page).findByRole("progressbar", {
        name: /Downloading track map models/,
      }),
    ).toHaveAttribute("aria-valuenow", "25");
    expect(within(page).getByText("About 45 seconds left")).toBeInTheDocument();

    reportMapProgress?.({
      stage: "analyzing",
      percent: 60,
      seconds_left: 8,
    });
    expect(
      await within(page).findByRole("progressbar", {
        name: /Analyzing track map/,
      }),
    ).toHaveAttribute("aria-valuenow", "60");
    expect(within(page).getByText("About 8 seconds left")).toBeInTheDocument();

    // Once the music map arrives, the progress bar disappears and layer toggles show.
    resolveMap({ source: "music_understanding", map: SAMPLE_MAP });
    await waitFor(() =>
      expect(within(page).queryByRole("progressbar")).not.toBeInTheDocument(),
    );
    expect(
      within(page).getByRole("button", { name: /Drop · 16b/ }),
    ).toBeInTheDocument();
  });

  it("prefetches the next Needs review track spectrogram after the current one loads", async () => {
    backend.renderSpectrogram.mockImplementation(async (id, log) => ({
      path: `/cache/${id}-${log ? "log" : "lin"}-v3.png`,
      report: quality({ verdict: "suspect", cutoff_hz: 16_000 }),
      log_frequency: log,
    }));

    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: /^Needs review/ }));
    await user.click(
      screen.getByRole("button", { name: /Open full track inspector/ }),
    );

    const page = inspectRegion();
    expect(
      await within(page).findByRole("img", {
        name: /Linear spectrogram of Bravo/,
      }),
    ).toBeInTheDocument();

    // Charlie (id=3) is next in Needs review and should be prefetched automatically.
    await waitFor(() =>
      expect(backend.renderSpectrogram).toHaveBeenCalledWith(3, false),
    );
    const callsBeforeStep = backend.renderSpectrogram.mock.calls.length;

    // Stepping to Charlie reuses the prefetched spectrogram without another backend call.
    await user.click(
      within(page).getByRole("button", { name: /Next track in list/ }),
    );
    expect(
      within(page).getByRole("img", { name: /Linear spectrogram of Charlie/ }),
    ).toBeInTheDocument();
    expect(backend.renderSpectrogram.mock.calls.length).toBe(callsBeforeStep);
  });

  it("enables forensic overlays and spectrum profile by default for flagged tracks and off for pass tracks", async () => {
    backend.renderSpectrogram.mockImplementation(async (id, log) => ({
      path: `/cache/${id}-${log ? "log" : "lin"}-v3.png`,
      report: quality({ verdict: "suspect", cutoff_hz: 15_800 }),
      log_frequency: log,
    }));
    backend.trackForensics.mockResolvedValue({
      sample_rate_hz: 44_100,
      nyquist_hz: 22_050,
      duration_sec: 300,
      expected_cutoff_hz: 20_800,
      expected_cutoff_label: "44.1 kHz lossless",
      wall: {
        kind: "hard",
        cutoff_hz: 15_800,
        shelf_end_hz: 16_500,
        drop_db: 28,
        steepness_db_per_oct: 640,
        floor_spread_db: 1.1,
        hold_gap_db: 25,
        sporadic_content_to_hz: 19_200,
      },
      opus_edge: {
        edge_hz: 20_000,
        step_db: 22,
        floor_spread_db: 0.6,
      },
      content_edge_hz: 19_200,
      mean_db: Array.from({ length: 64 }, () => -46),
      hold_db: Array.from({ length: 64 }, () => -32),
      frame_grid: {
        codec: "MP3",
        hits: 14,
        segments: 16,
        hit_times_sec: [20, 60, 120],
        zero_share: 0.42,
        control_share: 0.11,
        resampled_to_hz: null,
      },
      padded_spans: [{ start_sec: 40, end_sec: 55 }],
      model_windows: [
        {
          start_sec: 12,
          end_sec: 26.5,
          transcode_probability: 0.98,
          bitrate_kbps: 128,
        },
      ],
      lame_lowpass_hz: null,
    });

    const { user } = await renderApp();
    // Pass track (Alpha): Evidence and Profile start off, no forensics call.
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("{Shift>}I{/Shift}");
    let page = inspectRegion();
    expect(
      within(page).getByRole("button", { name: "Evidence" }),
    ).toHaveAttribute("aria-pressed", "false");
    expect(
      within(page).getByRole("button", { name: "Profile" }),
    ).toHaveAttribute("aria-pressed", "false");
    expect(backend.trackForensics).not.toHaveBeenCalled();

    // Return and open flagged Suspect track (Bravo): Evidence and Profile start ON.
    await user.click(within(page).getByRole("button", { name: "All Tracks" }));
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{Shift>}I{/Shift}");
    page = inspectRegion();

    expect(
      within(page).getByRole("button", { name: "Evidence" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      within(page).getByRole("button", { name: "Profile" }),
    ).toHaveAttribute("aria-pressed", "true");
    expect(
      await within(page).findByLabelText(/Missing upper band above 15\.8 kHz/),
    ).toBeInTheDocument();
    expect(
      within(page).getByText(/Hard wall · 15\.8 kHz · -28 dB · 640 dB\/oct/),
    ).toBeInTheDocument();
    expect(
      within(page).getByLabelText(/MP3 shelf 15\.8 kHz to 16\.5 kHz/),
    ).toBeInTheDocument();
    expect(
      within(page).getByLabelText("Opus 20 kHz leakage wash"),
    ).toBeInTheDocument();
    expect(
      within(page).getByRole("group", {
        name: "Per-window trained model scores",
      }),
    ).toBeInTheDocument();
    expect(
      within(page).getByText(/MP3 frame grid · 14\/16 segments/),
    ).toBeInTheDocument();
    expect(
      within(page).getByRole("img", {
        name: "Mean and peak-hold spectrum profile",
      }),
    ).toBeInTheDocument();

    // Toggling Evidence and Profile off hides both cleanly.
    await user.click(within(page).getByRole("button", { name: "Evidence" }));
    expect(
      within(page).queryByLabelText(/Missing upper band/),
    ).not.toBeInTheDocument();
    await user.click(within(page).getByRole("button", { name: "Profile" }));
    expect(
      within(page).queryByRole("img", {
        name: "Mean and peak-hold spectrum profile",
      }),
    ).not.toBeInTheDocument();
  });

  it("does not paint a missing-upper-band warning on inconclusive tracks without a wall", async () => {
    const warmTrack = {
      ...TRACKS[0],
      id: 10,
      tags: { ...TRACKS[0].tags, title: "Warm Dub", artist: "Artist" },
      quality: quality({ verdict: "inconclusive", cutoff_hz: 14_500 }),
    };
    backend.listTracks.mockResolvedValue([warmTrack]);
    backend.trackForensics.mockResolvedValue({
      sample_rate_hz: 44_100,
      nyquist_hz: 22_050,
      duration_sec: 240,
      expected_cutoff_hz: 20_800,
      expected_cutoff_label: "44.1 kHz lossless",
      wall: null,
      opus_edge: null,
      content_edge_hz: 14_500,
      mean_db: Array.from({ length: 64 }, () => -60),
      hold_db: Array.from({ length: 64 }, () => -45),
      frame_grid: null,
      padded_spans: [],
      model_windows: [],
      lame_lowpass_hz: null,
    });

    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Warm Dub/ }));
    await user.keyboard("{Shift>}I{/Shift}");
    const page = inspectRegion();

    // Manually enable Evidence on the inconclusive track.
    await user.click(within(page).getByRole("button", { name: "Evidence" }));
    await waitFor(() =>
      expect(backend.trackForensics).toHaveBeenCalledWith(10),
    );
    expect(
      within(page).queryByLabelText(/Missing upper band/),
    ).not.toBeInTheDocument();
  });
});
