import { act, render } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { setTheme } from "../store/theme";
import { Waveform } from "./Waveform";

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
