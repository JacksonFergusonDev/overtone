import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { backend, resetBackend } from "../test/backendMock";

vi.mock("../lib/backend", () => import("../test/backendMock"));

const openDialog = vi.fn();
vi.mock("@tauri-apps/plugin-dialog", () => ({
  open: (...args: unknown[]) => openDialog(...args),
}));

import { isArchivePath, resetCheck, useCheck } from "../store/check";
import { resetPlayer } from "../store/player";
import { resetUi, setView } from "../store/ui";
import { CheckView } from "./CheckView";

function sampleReport() {
  return {
    items: [
      {
        id: 1,
        display_path: "pack.zip › 01 Good.flac",
        source_path: "/tmp/pack.zip",
        archive_entry: "01 Good.flac",
        format: "flac" as const,
        duration_ms: 180_000,
        sample_rate_hz: 44_100,
        channels: 2,
        bits_per_sample: 16,
        bitrate_kbps: 950,
        file_size: 20_000_000,
        report: {
          verdict: "pass" as const,
          cutoff_hz: 21_500,
          confidence: 0.92,
          reason: "Full-band lossless audio.",
          analyzer_version: 6,
          analyzed_at: 0,
          review: "unreviewed" as const,
          reviewed_at: null,
          spectral_verdict: "pass" as const,
          spectral_confidence: 0.92,
          model: null,
          bit_depth_padded: false,
        },
        decoded_with_ffmpeg: false,
      },
      {
        id: 2,
        display_path: "pack.zip › 02 Fake.wav",
        source_path: "/tmp/pack.zip",
        archive_entry: "02 Fake.wav",
        format: "wav" as const,
        duration_ms: 210_000,
        sample_rate_hz: 44_100,
        channels: 2,
        bits_per_sample: 16,
        bitrate_kbps: 1411,
        file_size: 37_000_000,
        report: {
          verdict: "suspect" as const,
          cutoff_hz: 16_000,
          confidence: 0.96,
          reason: "Hard shelf at 16.0 kHz looks like a 128 kbps MP3 transcode.",
          analyzer_version: 6,
          analyzed_at: 0,
          review: "unreviewed" as const,
          reviewed_at: null,
          spectral_verdict: "suspect" as const,
          spectral_confidence: 0.96,
          model: null,
          bit_depth_padded: false,
        },
        decoded_with_ffmpeg: false,
      },
    ],
    failures: [],
    verdicts: {
      pass: 1,
      warning: 0,
      suspect: 1,
      inconclusive: 0,
      unchecked: 0,
    },
    analyzed: 2,
    skipped: 0,
    cancelled: false,
    analyzer_version: 6,
    elapsed_ms: 420,
    decoded_with_ffmpeg: 0,
    ffmpeg_available: true,
  };
}

describe("CheckView", () => {
  beforeEach(() => {
    resetBackend();
    resetCheck();
    resetPlayer();
    resetUi();
    setView("check");
    openDialog.mockReset();
  });

  it("detects supported archive extensions", () => {
    expect(isArchivePath("/Users/dj/pack.zip")).toBe(true);
    expect(isArchivePath("/Users/dj/pack.7Z")).toBe(true);
    expect(isArchivePath("/Users/dj/pack.rar")).toBe(false);
    expect(isArchivePath("/Users/dj/track.flac")).toBe(false);
  });

  it("picks archives, displays results, filters flagged items, and opens full inspection", async () => {
    openDialog.mockResolvedValue(["/tmp/pack.zip"]);
    backend.checkPaths.mockResolvedValue(sampleReport());

    render(<CheckView />);
    expect(
      screen.getByText(/Drop files, folders, or archives here/i),
    ).toBeInTheDocument();

    fireEvent.click(
      screen.getByRole("button", { name: /Choose files \/ archives/i }),
    );

    await waitFor(() => {
      expect(backend.checkPaths).toHaveBeenCalledWith(
        ["/tmp/pack.zip"],
        expect.any(Function),
      );
    });

    expect(
      await screen.findByText("pack.zip › 01 Good.flac"),
    ).toBeInTheDocument();
    expect(screen.getByText("pack.zip › 02 Fake.wav")).toBeInTheDocument();

    // Filter to flagged only.
    fireEvent.click(screen.getByRole("tab", { name: /Flagged/i }));
    expect(
      screen.queryByText("pack.zip › 01 Good.flac"),
    ).not.toBeInTheDocument();
    expect(screen.getByText("pack.zip › 02 Fake.wav")).toBeInTheDocument();

    // Click row to open full inspection (spectrogram + forensics + playback).
    fireEvent.click(screen.getByText("pack.zip › 02 Fake.wav"));

    await waitFor(() => {
      expect(backend.checkRenderSpectrogram).toHaveBeenCalledWith(2, false);
      expect(backend.checkForensics).toHaveBeenCalledWith(2);
    });

    // Play the inspected checked file without importing.
    fireEvent.click(screen.getByRole("button", { name: /Play this file/i }));
    await waitFor(() => {
      expect(backend.checkPlay).toHaveBeenCalledWith(2, true);
    });

    // Return to the Check list.
    fireEvent.click(screen.getByRole("button", { name: /^Check$/i }));
    expect(useCheck.getState().inspectedId).toBeNull();
  });

  it("lays out the inspection page for the profile and shows what is selected", async () => {
    const report = sampleReport();
    useCheck.setState({ items: report.items, inspectedId: 2 });
    render(<CheckView />);
    const button = (name: string) => screen.getByRole("button", { name });
    const stage = screen.getByRole("region", { name: "Spectrogram" });

    // A flagged file starts with its profile, which needs its own column.
    expect(button("Profile")).toHaveAttribute("aria-pressed", "true");
    expect(stage).toHaveClass("inspect-stage", "with-profile");
    fireEvent.click(button("Profile"));
    expect(button("Profile")).toHaveAttribute("aria-pressed", "false");
    expect(stage).not.toHaveClass("with-profile");

    expect(button("Full band")).toHaveAttribute("aria-pressed", "true");
    fireEvent.click(button("14–22 kHz"));
    expect(button("14–22 kHz")).toHaveAttribute("aria-pressed", "true");
    expect(button("Full band")).toHaveAttribute("aria-pressed", "false");

    // Everything below the header scrolls together.
    const scroll = stage.closest(".inspect-scroll");
    for (const name of ["Quality analysis", "File"]) {
      expect(scroll).toContainElement(screen.getByRole("region", { name }));
    }
    await waitFor(() =>
      expect(backend.checkRenderSpectrogram).toHaveBeenCalled(),
    );
  });

  describe("on Android", () => {
    let files: string | null;
    let folder: string | null;

    beforeEach(() => {
      files = null;
      folder = null;
      vi.spyOn(window.navigator, "userAgent", "get").mockReturnValue(
        "Mozilla/5.0 (Linux; Android 15; Pixel 9)",
      );
      window.OvertoneAndroid = {
        pickCheckFiles: vi.fn(),
        takePickedCheckFiles: () => {
          const taken = files;
          files = null;
          return taken;
        },
        pickCheckFolder: vi.fn(),
        takePickedCheckFolder: () => {
          const taken = folder;
          folder = null;
          return taken;
        },
      };
      backend.checkPaths.mockResolvedValue(sampleReport());
    });

    afterEach(() => {
      delete window.OvertoneAndroid;
      vi.restoreAllMocks();
    });

    const filesButton = () =>
      screen.getByRole("button", { name: /(Check|Choose) files \/ archives/i });
    const folderButton = () =>
      screen.getByRole("button", { name: /(Check|Choose) folder/i });

    it("checks files and folders from the native pickers", async () => {
      render(<CheckView />);
      expect(
        screen.getByText(/Choose files, folders, or archives to check/i),
      ).toBeInTheDocument();

      fireEvent.click(filesButton());
      expect(window.OvertoneAndroid?.pickCheckFiles).toHaveBeenCalledOnce();
      // Files may still be copying after the picker closes.
      expect(folderButton()).toBeDisabled();
      files = JSON.stringify({
        paths: ["/storage/emulated/0/Download/pack.7z"],
        failed: [],
      });
      act(() => window.__overtoneCheckPicked?.());
      await waitFor(() =>
        expect(backend.checkPaths).toHaveBeenCalledWith(
          ["/storage/emulated/0/Download/pack.7z"],
          expect.any(Function),
        ),
      );
      await waitFor(() => expect(folderButton()).toBeEnabled());
      expect(
        screen.queryByRole("button", { name: /Reveal/i }),
      ).not.toBeInTheDocument();

      fireEvent.click(folderButton());
      expect(window.OvertoneAndroid?.pickCheckFolder).toHaveBeenCalledOnce();
      folder = JSON.stringify({ path: "/storage/emulated/0/Music/Promo" });
      act(() => window.__overtoneCheckPicked?.());
      await waitFor(() =>
        expect(backend.checkPaths).toHaveBeenCalledWith(
          ["/storage/emulated/0/Music/Promo"],
          expect.any(Function),
        ),
      );
    });

    it("lists picked files that couldn't be read", async () => {
      render(<CheckView />);
      files = JSON.stringify({ paths: ["/cache/a.wav"], failed: ["b.wav"] });
      act(() => window.__overtoneCheckPicked?.());
      expect(
        await screen.findByText(/b\.wav \(Couldn't read this file\.\)/),
      ).toBeInTheDocument();
      await waitFor(() => expect(useCheck.getState().running).toBe(false));
      expect(useCheck.getState().failures).toHaveLength(1);
    });

    it("takes a result that was waiting before it opened", async () => {
      folder = JSON.stringify({ path: "/storage/emulated/0/Music/Promo" });
      render(<CheckView />);
      await waitFor(() =>
        expect(backend.checkPaths).toHaveBeenCalledWith(
          ["/storage/emulated/0/Music/Promo"],
          expect.any(Function),
        ),
      );
    });

    it("lets you pick again after cancelling", () => {
      render(<CheckView />);
      fireEvent.click(filesButton());
      expect(filesButton()).toBeDisabled();
      files = "{}";
      act(() => window.__overtoneCheckPicked?.());
      expect(filesButton()).toBeEnabled();
      expect(backend.checkPaths).not.toHaveBeenCalled();
    });
  });
});
