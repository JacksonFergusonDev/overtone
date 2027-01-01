import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { CheckedFile } from "../lib/types";
import { openCheckInspect, resetCheck, useCheck } from "../store/check";
import { openModal, openTrackInspect, setView, useUi } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { quality, TRACKS } from "../test/fixtures";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

function checkedFile(id: number, name: string): CheckedFile {
  return {
    id,
    display_path: name,
    source_path: `/tmp/${name}`,
    archive_entry: null,
    format: "flac",
    duration_ms: 180_000,
    sample_rate_hz: 44_100,
    channels: 2,
    bits_per_sample: 16,
    bitrate_kbps: 950,
    file_size: 20_000_000,
    report: quality(),
    decoded_with_ffmpeg: false,
  };
}

const openCheck = () =>
  act(() => {
    setView("check");
    openCheckInspect(1);
  });
const openTrack = () => act(() => openTrackInspect(2, "review"));

/** One of the two pages, which stays mounted while another view is shown. */
function page(name: string) {
  const region = within(screen.getByRole("region", { name, hidden: true }));
  return {
    title: () =>
      region.getByRole("heading", { level: 1, hidden: true }).textContent,
    isLog: () =>
      region
        .getByRole("button", { name: "Log", hidden: true })
        .getAttribute("aria-pressed") === "true",
    zoom: () => region.queryByText(/× T/)?.textContent ?? null,
  };
}

const PAGES = [
  {
    name: "Check",
    open: openCheck,
    titles: ["one.flac", "two.flac"],
    isOpen: () => useCheck.getState().inspectedId !== null,
    other: { name: "Track inspector", open: openTrack, next: "Charlie" },
  },
  {
    name: "Track inspector",
    open: openTrack,
    titles: ["Bravo", "Charlie"],
    isOpen: () => useUi.getState().view === "inspect",
    other: { name: "Check", open: openCheck, next: "two.flac" },
  },
];

beforeEach(() => {
  resetBackend();
  resetStores();
  resetCheck();
  useCheck.setState({
    items: [checkedFile(1, "one.flac"), checkedFile(2, "two.flac")],
  });
  backend.setReview.mockImplementation(async (id: number, review) => {
    const track = TRACKS.find((item) => item.id === id);
    if (!track?.quality) throw new Error("no report");
    return { ...track, quality: { ...track.quality, review } };
  });
});

describe.each(PAGES)(
  "spectrogram shortcuts in $name",
  ({ name, open, titles, isOpen, other }) => {
    it("switches the scale, zooms, steps, and goes back", async () => {
      const { user } = await renderApp();
      open();
      const shown = page(name);

      await user.keyboard("l");
      expect(shown.isLog()).toBe(true);
      await user.keyboard("l");
      expect(shown.isLog()).toBe(false);

      await user.keyboard("==");
      expect(shown.zoom()).toBe("2.3× T · 2.3× F");
      await user.keyboard("-");
      expect(shown.zoom()).toBe("1.5× T · 1.5× F");
      await user.keyboard("0");
      expect(shown.zoom()).toBeNull();

      // The first item has nothing before it, and the last nothing after it.
      await user.keyboard("[[");
      expect(shown.title()).toBe(titles[0]);
      await user.keyboard("]");
      expect(shown.title()).toBe(titles[1]);
      await user.keyboard("]");
      expect(shown.title()).toBe(titles[1]);
      await user.keyboard("[[");
      expect(shown.title()).toBe(titles[0]);

      // Esc resets the zoom first, and only then leaves the page.
      await user.keyboard("={Escape}");
      expect(shown.zoom()).toBeNull();
      expect(isOpen()).toBe(true);
      await user.keyboard("{Escape}");
      expect(isOpen()).toBe(false);
    });

    it.each([
      { press: "Shift and =", key: "+", code: "Equal", shiftKey: true },
      { press: "numpad +", key: "+", code: "NumpadAdd", shiftKey: false },
      { press: "=", key: "=", code: "Equal", shiftKey: false },
    ])("zooms in one step with $press", async ({ key, code, shiftKey }) => {
      await renderApp();
      open();
      const shift = { key: "Shift", code: "ShiftLeft" };
      if (shiftKey)
        fireEvent.keyDown(document.body, { ...shift, shiftKey: true });
      // False means the browser doesn't get the key as well.
      expect(fireEvent.keyDown(document.body, { key, code, shiftKey })).toBe(
        false,
      );
      fireEvent.keyUp(document.body, { key, code, shiftKey });
      if (shiftKey) fireEvent.keyUp(document.body, shift);
      expect(page(name).zoom()).toBe("1.5× T · 1.5× F");
    });

    it("keeps only the zoom keys from the browser", async () => {
      await renderApp();
      open();
      const prevented = (key: string, code: string) =>
        !fireEvent.keyDown(document.body, { key, code });

      expect(prevented("=", "Equal")).toBe(true);
      expect(prevented("-", "Minus")).toBe(true);
      expect(prevented("l", "KeyL")).toBe(false);
      expect(prevented("0", "Digit0")).toBe(false);
      expect(prevented("]", "BracketRight")).toBe(false);
      expect(prevented("[", "BracketLeft")).toBe(false);
      expect(prevented("Escape", "Escape")).toBe(false);
    });

    it("ignores keys with a modifier, in a text field, or behind a dialog", async () => {
      const { user } = await renderApp();
      open();
      const shown = page(name);
      const expectUntouched = () => {
        expect(shown.isLog()).toBe(false);
        expect(shown.zoom()).toBeNull();
        expect(shown.title()).toBe(titles[0]);
        expect(isOpen()).toBe(true);
      };

      await user.keyboard("{Alt>}l=]{/Alt}");
      expectUntouched();

      const field = document.createElement("input");
      document.body.append(field);
      field.focus();
      await user.keyboard("l=]{Escape}");
      expectUntouched();
      field.remove();

      act(() => openModal("shortcuts"));
      await user.keyboard("l=]");
      expectUntouched();
    });

    // [ can only act on the second item, and ] only on the first.
    it.each([
      { position: "first", index: 0 },
      { position: "second", index: 1 },
    ])("ignores keys while hidden on the $position item", async ({ index }) => {
      const { user } = await renderApp();
      open();
      if (index === 1) await user.keyboard("]");
      await user.keyboard("=");
      const hidden = page(name);
      const zoom = hidden.zoom();
      expect(zoom).not.toBeNull();
      // Checked after each key, so that two of them can't cancel out.
      const pressEach = async (keys: string[]) => {
        for (const key of keys) {
          await user.keyboard(key);
          expect(hidden.isLog(), key).toBe(false);
          expect(hidden.zoom(), key).toBe(zoom);
          expect(hidden.title(), key).toBe(titles[index]);
        }
      };

      // Both pages are mounted now, and only the other one is shown.
      other.open();
      await pressEach(["l", "=", "-", "0", "[[", "]"]);
      expect(page(other.name).title()).toBe(other.next);

      act(() => setView("sync"));
      await pressEach(["l", "=", "-", "0", "[[", "]", "{Escape}"]);
      expect(useUi.getState().view).toBe("sync");
      expect(useCheck.getState().inspectedId).not.toBeNull();
    });
  },
);

it("reviews with O, R, and U in the track inspector only", async () => {
  const { user } = await renderApp();
  openTrack();
  for (const [key, review] of [
    ["o", "verified_ok"],
    ["r", "replace_wanted"],
    ["u", "unreviewed"],
  ] as const) {
    act(() => openTrackInspect(2, "library"));
    await user.keyboard(key);
    expect(backend.setReview).toHaveBeenLastCalledWith(2, review);
  }
  expect(backend.setReview).toHaveBeenCalledTimes(3);

  openCheck();
  await user.keyboard("oru");
  expect(backend.setReview).toHaveBeenCalledTimes(3);
});
