import { beforeEach, expect, it, vi } from "vitest";
import type { TrackForensics } from "../lib/types";
import { backend, resetBackend } from "../test/backendMock";
import {
  checkSpectrogramKey,
  ensureCheckForensics,
  loadCheckSpectrogram,
  loadCheckWaveform,
  resetCheck,
  useCheck,
} from "./check";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetCheck();
});

function held<T>() {
  let release!: (value: T) => void;
  const promise = new Promise<T>((resolve) => {
    release = resolve;
  });
  return { promise, release };
}

it("drops evidence that arrives after another check has started", async () => {
  const old = held<TrackForensics>();
  const oldImage = held<never>();
  const oldPeaks = held<never>();
  backend.checkForensics.mockReturnValueOnce(old.promise);
  backend.checkRenderSpectrogram.mockReturnValueOnce(oldImage.promise);
  backend.checkWaveform.mockReturnValueOnce(oldPeaks.promise);
  const late = [
    ensureCheckForensics(1),
    loadCheckSpectrogram(1, false),
    loadCheckWaveform(1),
  ];

  resetCheck();
  const fresh = { duration_sec: 2 } as TrackForensics;
  backend.checkForensics.mockResolvedValueOnce(fresh);
  await ensureCheckForensics(1);
  expect(backend.checkForensics).toHaveBeenCalledTimes(2);

  old.release({ duration_sec: 1 } as TrackForensics);
  oldImage.release({} as never);
  oldPeaks.release({} as never);
  await Promise.all(late);
  const state = useCheck.getState();
  expect(state.forensics.get(1)).toBe(fresh);
  expect(state.spectrograms.has(checkSpectrogramKey(1, false))).toBe(false);
  expect(state.waveforms.has(1)).toBe(false);
});
