import { act, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { mockDeckLayout } from "../../dev/deckMock";
import { loopRange, stopsOf, stopTargetSec } from "../../lib/deckCaptions";
import {
  doublePlaybackClock,
  doubleTiming,
  seekDouble,
  seekWithin,
  setTransitionPreset,
  useQuickDouble,
} from "../../store/quickDouble";
import { setView } from "../../store/ui";
import { backend, resetBackend } from "../../test/backendMock";
import { renderApp, resetStores } from "../../test/render";

vi.mock("../../lib/backend", () => import("../../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
  backend.deckLayout.mockImplementation(async () =>
    mockDeckLayout(640, 280, true),
  );
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(
    new DOMRect(200, 300, 640, 280),
  );
});

afterEach(() => {
  vi.restoreAllMocks();
});

const state = () => useQuickDouble.getState();

async function openDeck() {
  const app = await renderApp();
  await app.user.click(screen.getByRole("row", { name: /Alpha/ }));
  await app.user.keyboard("d");
  await screen.findByText(/Match 91/);
  await app.user.keyboard("v");
  await waitFor(() => expect(state().deckMoves.length).toBeGreaterThan(0));
  // The pair starts playing as it loads.
  await waitFor(() => expect(state().playing).toBe(true));
  await app.user.keyboard(" ");
  expect(state().playing).toBe(false);
  return app;
}

function targets() {
  const timing = doubleTiming(state().plan!);
  return {
    timing,
    stops: stopsOf(state().deckMoves),
    at: (i: number) =>
      stopTargetSec(stopsOf(state().deckMoves)[i], doubleTiming(state().plan!)),
  };
}

const button = (name: string | RegExp) =>
  within(screen.getByRole("toolbar", { name: "Moves" })).getByRole("button", {
    name,
  });

describe("stepping through the moves", () => {
  it("jumps a bar before each move, forward and back, with P and N", async () => {
    const { user } = await openDeck();
    act(() => seekDouble(0));
    const { at, stops } = targets();
    expect(stops.length).toBeGreaterThan(1);

    await user.keyboard("n");
    expect(state().position).toBeCloseTo(at(0), 3);
    await user.click(button("Next move"));
    expect(state().position).toBeCloseTo(at(1), 3);
    expect(screen.getByText(`Move 2 of ${stops.length}`)).toBeInTheDocument();
    await user.keyboard("p");
    expect(state().position).toBeCloseTo(at(0), 3);
    expect(button("Previous move")).toBeDisabled();
  });

  it("shows captions, hides the reason or all of them, and remembers", async () => {
    const { user } = await openDeck();
    await user.keyboard("n");
    const captions = () => screen.queryByRole("group", { name: "Captions" });
    const why = () => document.querySelector(".qd-caption-why");
    await waitFor(() => expect(why()).not.toBeNull());
    // Read on demand, never announced as it changes.
    expect(captions()!.closest("[aria-live]")).toBeNull();
    expect(captions()!.querySelector("[aria-live]")).toBeNull();

    await user.click(button("Why"));
    expect(why()).toBeNull();
    expect(document.querySelector(".qd-caption-what")).not.toBeNull();

    await user.keyboard("c");
    expect(captions()).toBeNull();
    await waitFor(() =>
      expect(backend.showDeck).toHaveBeenLastCalledWith(
        expect.anything(),
        expect.anything(),
        false,
        false,
      ),
    );
    await user.keyboard("vv");
    expect(state().captionsOn).toBe(false);
    expect(button("Captions")).toHaveAttribute("aria-pressed", "false");
  });

  it("lists every move, and each entry goes there", async () => {
    const { user } = await openDeck();
    await user.click(button("List"));
    const list = screen.getByRole("region", {
      name: "Moves in this transition",
    });
    const entries = within(list).getAllByRole("button");
    expect(entries).toHaveLength(state().deckMoves.length);
    await user.click(entries.at(-1)!);
    const { at, stops } = targets();
    expect(state().position).toBeCloseTo(at(stops.length - 1), 3);
  });

  it("loops a move until you seek or change the preset", async () => {
    const { user } = await openDeck();
    await user.keyboard("n");
    await user.keyboard("l");
    expect(button("Loop move")).toHaveAttribute("aria-pressed", "true");
    const { stops, timing } = targets();
    const range = loopRange(stops[state().loopStop!], timing);

    await user.keyboard(" ");
    await waitFor(() => expect(state().playing).toBe(true));
    act(() => seekWithin(range.end - 0.05));
    await waitFor(() =>
      expect(backend.doubleSeek).toHaveBeenLastCalledWith(range.start),
    );

    // Stepping takes the loop along.
    await user.keyboard("n");
    expect(state().loopStop).toBe(state().steppedStop);

    act(() => seekDouble(1));
    expect(state().loopStop).toBeNull();

    await user.keyboard("l");
    expect(state().loopStop).not.toBeNull();
    act(() => setTransitionPreset("echo_out_wash"));
    await waitFor(() => expect(state().loopStop).toBeNull());
  });

  it("pauses as a move begins, and carries on with Space", async () => {
    const { user } = await openDeck();
    await user.keyboard("h");
    expect(button("Pause at each")).toHaveAttribute("aria-pressed", "true");
    const { stops, timing } = targets();
    // The last stop: the first may be at the very start of the timeline.
    const start = timing.dropSec + stops.at(-1)!.startBar * timing.barSec;
    act(() => seekDouble(start - 5));
    await user.keyboard(" ");
    // The mock engine stands still between seeks.
    act(() => seekWithin(start - 0.05));

    await waitFor(() => expect(state().playing).toBe(false));
    expect(state().position).toBeCloseTo(start, 3);

    await user.keyboard(" ");
    await waitFor(() =>
      expect(doublePlaybackClock().position).toBeGreaterThan(start + 0.05),
    );
    // Past the move it paused at, it keeps playing.
    expect(state().playing).toBe(true);
    await user.keyboard(" ");
  });

  it("doesn't pause a double you're hearing from another view", async () => {
    const { user } = await openDeck();
    await user.keyboard("h");
    const { stops, timing } = targets();
    const start = timing.dropSec + stops.at(-1)!.startBar * timing.barSec;
    act(() => seekDouble(start - 5));
    await user.keyboard(" ");
    act(() => setView("library"));
    act(() => seekWithin(start - 0.05));
    await waitFor(() =>
      expect(doublePlaybackClock().position).toBeGreaterThan(start + 0.05),
    );
    expect(state().playing).toBe(true);
  });

  it("does nothing while the deck view is closed", async () => {
    const { user } = await openDeck();
    await user.keyboard("v");
    const before = state().position;
    await user.keyboard("nlhc");
    expect(state().position).toBe(before);
    expect(state().loopStop).toBeNull();
    expect(state().holdAtMoves).toBe(false);
    expect(state().captionsOn).toBe(true);
  });
});
