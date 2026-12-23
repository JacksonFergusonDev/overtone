import { act, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { resetLibrary, useLibrary } from "../store/library";
import { setTheme } from "../store/theme";
import { backend, resetBackend } from "../test/backendMock";
import { Waveform } from "./Waveform";

vi.mock("../lib/backend", () => import("../test/backendMock"));

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  setTheme("overtone");
  localStorage.clear();
});

it("redraws in the new colors when the theme changes", () => {
  // A wave color per theme, since jsdom doesn't load the stylesheets.
  const style = document.createElement("style");
  style.textContent = `
    :root[data-theme="overtone"] { --wave: navy; }
    :root[data-theme="instrument"] { --wave: gray; }`;
  document.head.append(style);
  vi.stubGlobal(
    "ResizeObserver",
    class {
      constructor(private notify: ResizeObserverCallback) {}
      observe() {
        this.notify(
          [{ contentRect: { width: 200, height: 40 } } as ResizeObserverEntry],
          this as unknown as ResizeObserver,
        );
      }
      disconnect() {}
    },
  );
  const fills: string[] = [];
  const context = {
    fillStyle: "",
    setTransform() {},
    clearRect() {},
    fillRect() {
      fills.push(this.fillStyle);
    },
  };
  vi.spyOn(HTMLCanvasElement.prototype, "getContext").mockReturnValue(
    context as unknown as CanvasRenderingContext2D & GPUCanvasContext,
  );

  render(<Waveform trackId={null} />);
  expect(fills).toContain("navy");

  fills.length = 0;
  act(() => setTheme("instrument"));
  expect(fills).toContain("gray");
  expect(fills).not.toContain("navy");
  style.remove();
});

it("loads the waveform again when a sync drops it from the cache", async () => {
  resetBackend();
  resetLibrary();
  render(<Waveform trackId={1} />);
  await act(async () => {});
  expect(backend.trackWaveform).toHaveBeenCalledOnce();
  await act(async () => useLibrary.setState({ waveforms: new Map() }));
  expect(backend.trackWaveform).toHaveBeenCalledTimes(2);
});

it("tries again after a reload when the waveform couldn't be fetched", async () => {
  resetBackend();
  resetLibrary();
  backend.trackWaveform.mockRejectedValueOnce(new Error("offline"));
  render(<Waveform trackId={1} />);
  await act(async () => {});
  expect(backend.trackWaveform).toHaveBeenCalledOnce();
  await act(async () => {
    const [track] = await backend.listTracks();
    useLibrary.setState({ tracks: new Map([[1, { ...track }]]) });
  });
  expect(backend.trackWaveform).toHaveBeenCalledTimes(2);
});
