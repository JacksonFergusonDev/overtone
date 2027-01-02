import { act, screen, waitFor, within } from "@testing-library/react";
import type { UserEvent } from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { saveDouble } from "../../store/blocks";
import { usePlayer } from "../../store/player";
import { mockDeckLayout } from "../../dev/deckMock";
import { loopRange, stopsOf, stopTargetSec } from "../../lib/deckCaptions";
import {
  doublePlaybackClock,
  doubleTiming,
  goToStop,
  setDeckMoves,
  loadDoublePair,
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
    // Each entry, beside its button for hearing the transition without it.
    const entries = within(list)
      .getAllByRole("button")
      .filter((b) => !b.classList.contains("qd-without"));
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
    // The engine is told to pause, and only then to seek back.
    await waitFor(() =>
      expect(backend.doubleSeek).toHaveBeenLastCalledWith(
        expect.closeTo(start, 3),
      ),
    );
    expect(backend.doublePause.mock.invocationCallOrder.at(-1)).toBeLessThan(
      backend.doubleSeek.mock.invocationCallOrder.at(-1)!,
    );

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

  it("asks for the moves when the pair or controls change, not as it plays", async () => {
    const { user } = await openDeck();
    const asked = backend.deckMoves.mock.calls.length;
    // Every poll brings an equal copy of the controls.
    const answer =
      backend.doubleState.getMockImplementation() as () => Promise<object>;
    backend.doubleState.mockImplementation(
      async () => structuredClone(await answer()) as never,
    );
    await user.keyboard(" ");
    const polled = backend.doubleState.mock.calls.length;
    await waitFor(() =>
      expect(backend.doubleState.mock.calls.length).toBeGreaterThan(polled + 3),
    );
    expect(backend.deckMoves).toHaveBeenCalledTimes(asked);

    // Another Deck B at the same tempo.
    const { trackAId, trackBId } = state();
    const other = [1, 2, 3, 4, 5].find(
      (id) => id !== trackAId && id !== trackBId,
    )!;
    await act(() => loadDoublePair(trackAId!, other));
    await waitFor(() => expect(state().deckMoves.length).toBeGreaterThan(0));
    expect(backend.deckMoves).toHaveBeenCalledTimes(asked + 1);
  });

  it("lists the old pair's moves again when another fails to load", async () => {
    await openDeck();
    const before = state().deckMoves;
    const { trackAId, trackBId } = state();
    const other = [1, 2, 3, 4, 5].find(
      (id) => id !== trackAId && id !== trackBId,
    )!;
    backend.doublePrepare.mockRejectedValueOnce(new Error("can't decode"));
    await act(() => loadDoublePair(trackAId!, other));
    expect(state().trackBId).toBe(trackBId);
    await waitFor(() => expect(state().deckMovesLoaded).toBe(true));
    expect(state().deckMoves).toEqual(before);
  });

  it("closes the list with Escape and gives focus back to its button", async () => {
    const { user } = await openDeck();
    await user.click(button("List"));
    within(screen.getByRole("region", { name: "Moves in this transition" }))
      .getAllByRole("button")[0]
      .focus();
    await user.keyboard("{Escape}");
    expect(
      screen.queryByRole("region", { name: "Moves in this transition" }),
    ).toBeNull();
    expect(button("List")).toHaveFocus();
  });

  it("doesn't pass off a solo or a failure as a transition with no moves", async () => {
    const { user } = await openDeck();
    const list = () =>
      screen.getByRole("region", { name: "Moves in this transition" });
    await user.click(button("List"));
    await user.keyboard("a");
    await waitFor(() =>
      expect(list()).toHaveTextContent("Solo: you hear Deck A alone"),
    );
    expect(list()).not.toHaveTextContent("moves no controls.");

    backend.deckMoves.mockRejectedValue(new Error("no backend"));
    await user.keyboard("a");
    await waitFor(() =>
      expect(list()).toHaveTextContent("Couldn't list the moves: no backend"),
    );
    expect(screen.getByRole("alert")).toHaveTextContent("Moves failed");
  });

  it("marks a joint move on both waveforms", async () => {
    await openDeck();
    act(() => setTransitionPreset("eq_blend"));
    await waitFor(() =>
      expect(state().deckMoves.map((m) => m.kind)).toContain("bass_swap"),
    );
    const joint = state().deckMoves.filter(
      (m) => new Set(m.targets.map((t) => t.deck)).size === 2,
    );
    expect(joint.length).toBeGreaterThan(0);
    for (const side of ["a", "b"]) {
      expect(
        document.querySelectorAll(`.qd-move-tick.deck-${side}`),
      ).toHaveLength(
        state().deckMoves.filter((m) => m.targets.some((t) => t.deck === side))
          .length,
      );
    }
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

/** EQ Blend, whose drop swaps the bass among other moves. */
async function openEqBlend() {
  const app = await openDeck();
  act(() => setTransitionPreset("eq_blend"));
  await waitFor(() =>
    expect(state().deckMoves.map((m) => m.kind)).toContain("bass_swap"),
  );
  return app;
}

const moveOf = (kind: string) =>
  state().deckMoves.findIndex((m) => m.kind === kind);

const stopOf = (kind: string) =>
  stopsOf(state().deckMoves).findIndex((stop) =>
    stop.moves.includes(moveOf(kind)),
  );

const sent = () => backend.doubleSetControls.mock.lastCall?.[0];

const withoutButton = () => button("Without this move");

/** At the stop with the bass swap, paused, with the swap left out. */
async function leaveOutTheSwap() {
  const app = await openEqBlend();
  act(() => goToStop(stopOf("bass_swap")));
  await app.user.click(withoutButton());
  await waitFor(() => expect(state().without?.kind).toBe("bass_swap"));
  await waitFor(() => expect(sent()?.without?.kind).toBe("bass_swap"));
  return app;
}

describe("hearing a transition without a move", () => {
  it("loops the move with its most instructive part left out, and says so", async () => {
    const { user } = await leaveOutTheSwap();
    const { timing, stops } = targets();
    const range = loopRange(stops[state().loopStop!], timing);

    expect(state().loopStop).toBe(stopOf("bass_swap"));
    await waitFor(() => expect(state().playing).toBe(true));
    expect(backend.doubleSeek).toHaveBeenCalledWith(range.start);
    expect(withoutButton()).toHaveAttribute("aria-pressed", "true");
    expect(withoutButton()).toHaveAccessibleDescription(
      "Without the bass swap",
    );
    const captions = screen.getByRole("group", { name: "Captions" });
    await waitFor(() =>
      expect(captions).toHaveTextContent("Without the bass swap"),
    );
    expect(captions).toHaveTextContent(/Listen for: both tracks' bass/);
    expect(captions).not.toHaveTextContent("Bass swap: Deck B takes");
    expect(
      screen.getByText(/^Without the bass swap\. Listen for/),
    ).toHaveAttribute("role", "status");
    // The words are the point, so hiding reasons keeps them.
    await user.click(button("Why"));
    expect(captions).toHaveTextContent(/Listen for:/);
  });

  it("puts the move back in the same loop, and out again", async () => {
    const { user } = await leaveOutTheSwap();
    const loop = state().loopStop;
    await waitFor(() => expect(state().playing).toBe(true));
    const seeks = backend.doubleSeek.mock.calls.length;

    await user.keyboard("w");
    await waitFor(() => expect(sent()?.without).toBeNull());
    expect(state().without).toBeNull();
    expect(state().loopStop).toBe(loop);
    expect(
      screen.getByText("Full transition, with every move."),
    ).toHaveAttribute("role", "status");
    await user.keyboard("w");
    await waitFor(() => expect(sent()?.without?.kind).toBe("bass_swap"));
    expect(state().loopStop).toBe(loop);
    // Nothing jumped: the same bars, with and without.
    expect(backend.doubleSeek.mock.calls.length).toBe(seeks);
  });

  it.each<[string, (user: UserEvent) => unknown]>([
    ["going to another move", (user) => user.keyboard("p")],
    ["ending the loop", (user) => user.keyboard("l")],
    ["seeking by hand", (user) => user.keyboard("0")],
    ["changing the preset", (user) => user.keyboard("e")],
    ["soloing a deck", (user) => user.keyboard("a")],
    ["flipping the bass owner", (user) => user.keyboard("x")],
    ["closing the deck view", (user) => user.keyboard("v")],
    ["leaving Quick Double", () => act(() => setView("library"))],
    ["saving the transition", () => act(() => void saveDouble())],
    ["loading the pair again", (user) => user.keyboard("m")],
  ])("plays the whole transition again after %s", async (_name, leave) => {
    const { user } = await leaveOutTheSwap();
    await leave(user);
    await waitFor(() => expect(state().without).toBeNull());
    await waitFor(() => expect(sent()?.without).toBeNull());
  });

  it("isn't offered for a move the new track needs", async () => {
    const { user } = await openDeck();
    // Double Drop opens by bringing Deck B's fader up.
    act(() => goToStop(stopOf("fader_up")));
    const off = button("Needed for Deck B");
    expect(off).toHaveAttribute("aria-disabled", "true");
    expect(off).not.toHaveAttribute("aria-pressed");
    expect(off).toHaveAttribute(
      "title",
      "Deck B comes in with this move, so it always plays.",
    );
    await user.click(off);
    await user.keyboard("w");
    expect(state().without).toBeNull();
    expect(state().loopStop).toBeNull();

    await user.click(button("List"));
    const list = within(
      screen.getByRole("region", { name: "Moves in this transition" }),
    );
    expect(
      list.getAllByRole("button", { name: "Needed for Deck B" }),
    ).toHaveLength(
      state().deckMoves.filter((m) => m.compare === "needed").length,
    );
  });

  it("says when a move would be too quiet to hear", async () => {
    await openEqBlend();
    // As Rust marks one, on the stop with the swap.
    const quiet = state().deckMoves.map((m) =>
      m.start_bar === state().deckMoves[moveOf("bass_swap")].start_bar
        ? { ...m, held: [], compare: "too_quiet" as const }
        : m,
    );
    act(() => {
      setDeckMoves(quiet.map((m) => ({ ...m, end_bar: m.end_bar + 0.01 })));
      goToStop(stopOf("bass_swap"));
    });
    const off = button("Too quiet to hear here");
    expect(off).toHaveAttribute("aria-disabled", "true");
    expect(off).toHaveAttribute(
      "title",
      "Leaving it out would change too little to hear.",
    );
  });

  it("keeps keyboard focus when the button stops being offered", async () => {
    const { user } = await openEqBlend();
    act(() => goToStop(stopOf("bass_swap")));
    const toggle = withoutButton();
    toggle.focus();
    // Back to Deck B's fader coming up, which it needs.
    await user.keyboard("p");
    await waitFor(() =>
      expect(toggle).toHaveAttribute("aria-disabled", "true"),
    );
    expect(toggle).toHaveTextContent("Needed for Deck B");
    expect(toggle).toHaveFocus();
  });

  /** The library took the engine, with the swap's stop current. */
  async function loseTheEngine() {
    const app = await openEqBlend();
    await app.user.keyboard("n");
    act(() => goToStop(stopOf("bass_swap")));
    act(() => usePlayer.setState({ playing: true }));
    let resume = () => {};
    const prepare = backend.doublePrepare.getMockImplementation() as (
      request: unknown,
    ) => ReturnType<typeof backend.doublePrepare>;
    backend.doublePrepare.mockImplementationOnce(async (request) => {
      await new Promise<void>((done) => {
        resume = done;
      });
      return prepare(request);
    });
    await app.user.click(withoutButton());
    await waitFor(() => expect(state().loading).toBe(true));
    return { ...app, resume: () => act(async () => resume()) };
  }

  it("leaves the move out once the pair is loaded again", async () => {
    const { resume } = await loseTheEngine();
    await resume();
    await waitFor(() => expect(state().without?.kind).toBe("bass_swap"));
  });

  it.each<[string, () => void]>([
    ["you have gone to the library", () => setView("library")],
    ["the preset has changed", () => setTransitionPreset("filter_sweep")],
  ])("leaves nothing out if, while it loads, %s", async (_name, meanwhile) => {
    const { resume } = await loseTheEngine();
    act(meanwhile);
    await resume();
    await waitFor(() => expect(state().loading).toBe(false));
    await act(async () => {});
    expect(state().without).toBeNull();
    expect(
      backend.doubleSetControls.mock.calls.filter(([c]) => c.without),
    ).toHaveLength(0);
  });

  it("isn't left pressed when the library takes the engine", async () => {
    await leaveOutTheSwap();
    act(() => usePlayer.setState({ playing: true }));
    await waitFor(() => expect(state().without).toBeNull());
    expect(withoutButton()).toHaveAttribute("aria-pressed", "false");
  });

  it("offers each move in the list", async () => {
    const { user } = await openEqBlend();
    await user.click(button("List"));
    const list = within(
      screen.getByRole("region", { name: "Moves in this transition" }),
    );
    const fade = list.getByRole("button", {
      name: "Without Deck A's fader coming down",
    });
    await user.click(fade);
    await waitFor(() => expect(sent()?.without?.kind).toBe("fader_down"));
    expect(fade).toHaveAttribute("aria-pressed", "true");
    // Another takes its place.
    await user.click(
      list.getByRole("button", { name: "Without the bass swap" }),
    );
    await waitFor(() => expect(sent()?.without?.kind).toBe("bass_swap"));
    expect(fade).toHaveAttribute("aria-pressed", "false");
  });

  it("says so if the engine doesn't make the move", async () => {
    const { user } = await openEqBlend();
    backend.doubleSetControls.mockImplementationOnce(async (controls) => ({
      ...(await backend.doubleState()),
      ...controls,
      active: true,
      without: null,
    }));
    act(() => goToStop(stopOf("bass_swap")));
    await user.click(withoutButton());
    await waitFor(() => expect(state().without).toBeNull());
    expect(screen.getByText(/isn't in this transition/)).toHaveAttribute(
      "role",
      "status",
    );
  });
});
