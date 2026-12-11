import { screen, waitFor, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { SpectrogramImage } from "../lib/types";
import { useUi } from "../store/ui";
import { TRACKS, quality, track } from "../test/fixtures";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

const inspector = () =>
  screen.getByRole("complementary", { name: "Inspector" });

describe("Quality inspector", () => {
  it("opens on the review queue and advances after a review", async () => {
    backend.setReview.mockImplementation(async (id: number, review) => {
      const track = TRACKS.find((t) => t.id === id);
      if (!track?.quality) throw new Error("no report");
      return { ...track, quality: { ...track.quality, review } };
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: /^Needs review/ }));
    const queue = screen.getByRole("grid", { name: "Needs review" });
    // Worst first: Bravo (suspect), then Charlie (warning).
    expect(within(queue).getAllByRole("row")).toHaveLength(3);
    expect(
      within(inspector()).getByRole("heading", { name: "Bravo" }),
    ).toBeInTheDocument();
    expect(
      within(inspector()).getByText("Cutoff at 16 kHz"),
    ).toBeInTheDocument();

    await user.keyboard("o");
    expect(backend.setReview).toHaveBeenCalledWith(2, "verified_ok");
    await waitFor(() =>
      expect(
        within(inspector()).getByRole("heading", { name: "Charlie" }),
      ).toBeInTheDocument(),
    );
    expect(within(queue).getAllByRole("row")).toHaveLength(2);

    await user.click(
      within(inspector()).getByRole("button", { name: /Replace wanted/ }),
    );
    expect(backend.setReview).toHaveBeenLastCalledWith(3, "replace_wanted");
    expect(await screen.findByText(/Nothing needs review/)).toBeInTheDocument();
  });

  it("shows the spectrogram with a frequency axis and a cutoff marker", async () => {
    const image: SpectrogramImage = {
      path: "/cache/2-lin.png",
      report: quality({ verdict: "suspect", cutoff_hz: 16_000 }),
      log_frequency: false,
    };
    backend.renderSpectrogram.mockResolvedValue(image);
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("i");
    const img = await within(inspector()).findByRole("img", {
      name: /Linear spectrogram of Bravo/,
    });
    expect(img).toHaveAttribute("src", "asset:///cache/2-lin.png");
    expect(within(inspector()).getByText("Cutoff 16 kHz")).not.toHaveClass(
      "below",
    );
    expect(within(inspector()).getByText("20 kHz")).toBeInTheDocument();
    expect(within(inspector()).getByText("-120 dB")).toBeInTheDocument();
    expect(backend.renderSpectrogram).toHaveBeenCalledWith(2, false);

    await user.click(within(inspector()).getByRole("button", { name: "Log" }));
    expect(backend.renderSpectrogram).toHaveBeenCalledWith(2, true);
    expect(within(inspector()).getByText("0.05 kHz")).toBeInTheDocument();
    // On a log axis 16 kHz sits near the top, so the label moves below the
    // line instead of being cut off by the frame.
    expect(within(inspector()).getByText("Cutoff 16 kHz")).toHaveClass("below");
    expect(useUi.getState().inspectorOpen).toBe(true);
  });

  it("shows both checks and marks them when they disagree", async () => {
    backend.listTracks.mockResolvedValue([
      track(1, {
        title: "Pipebomb",
        quality: quality({
          verdict: "warning",
          confidence: 0.997,
          reason:
            "Content reaches 21.9 kHz. The spectral rules found nothing, but the trained model disagrees.",
          spectral_verdict: "pass",
          spectral_confidence: 0.85,
          model: {
            model: "lossprint 1.0",
            transcode_probability: 0.997,
            encoder: "mp3",
            bitrate_kbps: 283.4,
          },
        }),
      }),
    ]);
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Pipebomb/ }));
    await user.keyboard("i");
    const panel = inspector();
    const spectral = within(panel).getByText("Spectral check").parentElement;
    const model = within(panel).getByText("Trained model").parentElement;
    expect(spectral).toHaveTextContent("Pass · 85%");
    expect(model).toHaveTextContent("99.7% lossy · MP3, about 283 kbps");
    expect(spectral).toHaveClass("fact-disagree");
    expect(model).toHaveClass("fact-disagree");
    expect(
      within(panel).getByText(/trained model disagrees/),
    ).toBeInTheDocument();
  });

  it("leaves agreeing checks unmarked and hides them without a model", async () => {
    backend.listTracks.mockResolvedValue([
      track(1, {
        title: "Clean",
        quality: quality({
          spectral_verdict: "pass",
          spectral_confidence: 0.9,
          model: {
            model: "lossprint 1.0",
            transcode_probability: 0.003,
            encoder: null,
            bitrate_kbps: null,
          },
        }),
      }),
      track(2, { title: "Old report", quality: quality() }),
    ]);
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Clean/ }));
    await user.keyboard("i");
    const model = within(inspector()).getByText("Trained model").parentElement;
    expect(model).toHaveTextContent("0.3% lossy");
    expect(model).not.toHaveClass("fact-disagree");

    await user.click(screen.getByRole("row", { name: /Old report/ }));
    expect(within(inspector()).queryByText("Trained model")).toBeNull();
  });

  it("offers to analyze a track that has no report", async () => {
    backend.auditTracks.mockResolvedValue({
      analyzed: 1,
      verdicts: {
        pass: 1,
        warning: 0,
        suspect: 0,
        inconclusive: 0,
        unchecked: 0,
      },
      flagged: [],
      analyzer_version: 1,
      elapsed_ms: 10,
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Delta/ }));
    await user.keyboard("i");
    expect(
      within(inspector()).getByText(/file is missing/),
    ).toBeInTheDocument();
    expect(
      within(inspector()).getByRole("button", { name: "Analyze this track" }),
    ).toBeDisabled();
  });
});
