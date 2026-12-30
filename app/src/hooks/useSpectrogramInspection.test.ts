import { act, renderHook } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FULL_VIEWPORT, highEndViewport } from "../lib/inspectViewport";
import { viewCommand } from "../menu/registry";
import { useSpectrogramInspection } from "./useSpectrogramInspection";

describe("useSpectrogramInspection", () => {
  it("initializes defaults, flags evidence/profile, and registers view commands", () => {
    const { result, unmount } = renderHook(() =>
      useSpectrogramInspection({
        isActive: true,
        sampleRate: 44_100,
        hasCutoff: true,
        flagged: true,
      }),
    );

    expect(result.current.log).toBe(false);
    expect(result.current.showCutoff).toBe(true);
    expect(result.current.showGuides).toBe(true);
    expect(result.current.showEvidence).toBe(true);
    expect(result.current.showProfile).toBe(true);
    expect(result.current.zoomed).toBe(false);
    expect(result.current.highEndLabel).toBe("14–22 kHz");

    expect(viewCommand("spectrogram.zoomOut")?.enabled).toBe(false);
    expect(viewCommand("spectrogram.cutoff")?.enabled).toBe(true);
    expect(viewCommand("spectrogram.evidence")?.checked).toBe(true);

    act(() => {
      viewCommand("spectrogram.zoomIn")?.run();
    });
    expect(result.current.zoomed).toBe(true);
    expect(result.current.tZoom).toBeGreaterThan(1);
    expect(viewCommand("spectrogram.zoomOut")?.enabled).toBe(true);

    act(() => {
      viewCommand("spectrogram.log")?.run();
    });
    expect(result.current.log).toBe(true);
    expect(viewCommand("spectrogram.log")?.checked).toBe(true);

    act(() => {
      viewCommand("spectrogram.reset")?.run();
    });
    expect(result.current.viewport).toEqual(FULL_VIEWPORT);
    expect(result.current.zoomed).toBe(false);

    unmount();
    expect(viewCommand("spectrogram.zoomIn")).toBeUndefined();
  });

  it("detects high-end viewport and supports controlled prefs and extra commands", () => {
    const onLogChange = vi.fn();
    const onToggleCutoff = vi.fn();
    const onToggleGuides = vi.fn();
    const layerRun = vi.fn();

    const { result, rerender } = renderHook(
      ({ log }: { log: boolean }) =>
        useSpectrogramInspection({
          isActive: true,
          sampleRate: 48_000,
          hasCutoff: false,
          flagged: false,
          log,
          onLogChange,
          showCutoff: false,
          onToggleCutoff,
          showGuides: false,
          onToggleGuides,
          extraCommands: {
            "layer.beats": { run: layerRun, enabled: true, checked: true },
          },
        }),
      { initialProps: { log: false } },
    );

    expect(result.current.highEndLabel).toBe("14–24 kHz");
    expect(result.current.showEvidence).toBe(false);
    expect(result.current.showProfile).toBe(false);
    expect(viewCommand("spectrogram.cutoff")?.enabled).toBe(false);
    expect(viewCommand("layer.beats")?.checked).toBe(true);

    act(() => {
      result.current.setViewport((prev) =>
        highEndViewport(prev, 48_000, false),
      );
    });
    expect(result.current.highEndActive).toBe(true);

    act(() => {
      result.current.setLogScale(true);
    });
    expect(onLogChange).toHaveBeenCalledWith(true);
    rerender({ log: true });
    expect(result.current.log).toBe(true);

    act(() => {
      viewCommand("spectrogram.cutoff")?.run();
      viewCommand("spectrogram.guides")?.run();
      viewCommand("layer.beats")?.run();
    });
    expect(onToggleCutoff).toHaveBeenCalledTimes(1);
    expect(onToggleGuides).toHaveBeenCalledTimes(1);
    expect(layerRun).toHaveBeenCalledTimes(1);
  });
});
