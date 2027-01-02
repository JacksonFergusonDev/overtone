import {
  act,
  fireEvent,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { startTrackDrag, TRACK_DRAG_TYPE } from "../store/trackDrag";
import {
  handleMediaCommand,
  playTrack,
  seek,
  togglePlay,
  usePlayer,
} from "../store/player";
import {
  loadDoublePair,
  toggleDoublePlay,
  useQuickDouble,
} from "../store/quickDouble";
import { setView } from "../store/ui";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("QuickDoubleView", () => {
  it("opens from a focused library track via D and aligns a compatible Deck B", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("d");

    expect(backend.doublePrepare).toHaveBeenCalledTimes(1);
    const callArg = backend.doublePrepare.mock.calls[0][0];
    expect(callArg.track_a).toBe(1);
    expect(callArg.track_b).not.toBe(1);
    expect(callArg.autoplay).toBe(true);

    expect(
      await screen.findByRole("heading", { name: "Quick Double" }),
    ).toBeInTheDocument();
    expect(screen.getByText(/Match 91/)).toBeInTheDocument();

    const deckA = screen.getByRole("region", { name: "Deck A" });
    const deckB = screen.getByRole("region", { name: "Deck B" });
    expect(within(deckA).getByText("Alpha")).toBeInTheDocument();
    expect(within(deckA).getByRole("button", { name: "Bass" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect(within(deckB).getByRole("button", { name: "Bass" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("drives bass swap, deck solo, EQ preset cycling, and micro-nudges from hotkeys", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("d");
    await screen.findByText(/Match 91/);

    // X flips bass ownership from Deck A to Deck B.
    await user.keyboard("x");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({ bass_owner: "b" }),
    );
    const deckB = screen.getByRole("region", { name: "Deck B" });
    expect(within(deckB).getByRole("button", { name: "Bass" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    // A solos Deck A; pressing A again clears solo.
    await user.keyboard("a");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({ solo: "a" }),
    );
    await user.keyboard("a");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({ solo: null }),
    );

    // E cycles from Double Drop to Ext. Phrase.
    await user.keyboard("e");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({
          preset: "extended_phrase",
          anchor: "straddle_drop",
          duration_bars: 16,
          curve: "s_curve",
        }),
      }),
    );

    // . nudges Deck B +5 ms from -3.5 ms to +1.5 ms.
    await user.keyboard(".");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({ nudge_ms: 1.5 }),
    );
  });

  it("switches all 6 transition presets, toggles Vocal Duck, and tunes/resets Fine-Tune parameters", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("d");
    await screen.findByText(/Match 91/);

    const kind = screen.getByRole("combobox", { name: "Kind of transition" });
    expect(kind).toHaveValue("double_drop");
    expect(within(kind).getAllByRole("option")).toHaveLength(6);

    await user.selectOptions(kind, "filter_sweep");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({
          preset: "filter_sweep",
          duration_bars: 8,
          curve: "exponential",
          filter_sweep: 0.78,
        }),
      }),
    );

    // Vocal Duck sits with the other effects, and stays across presets.
    await user.click(screen.getByRole("button", { name: /^Tune/ }));
    const vocalDuckBtn = screen.getByRole("button", { name: "Vocal Duck" });
    await user.click(vocalDuckBtn);
    expect(vocalDuckBtn).toHaveAttribute("aria-pressed", "true");
    await user.selectOptions(kind, "echo_out_wash");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({
          preset: "echo_out_wash",
          echo_wet: 0.65,
          reverb_wet: 0.48,
          vocal_ducking: true,
        }),
      }),
    );
    await user.click(screen.getByRole("button", { name: /^Tune/ }));

    // Fine-Tune strip starts collapsed and opens with T shortcut.
    expect(
      screen.queryByRole("region", { name: "Transition fine-tune" }),
    ).not.toBeInTheDocument();
    await user.keyboard("t");
    const fineTune = screen.getByRole("region", {
      name: "Transition fine-tune",
    });
    expect(fineTune).toBeInTheDocument();

    await user.click(
      within(within(fineTune).getByRole("group", { name: "Curve" })).getByRole(
        "button",
        { name: "S-Curve" },
      ),
    );
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({ curve: "s_curve" }),
      }),
    );

    const sweepSlider = within(fineTune).getByRole("slider", {
      name: "Filter sweep",
    });
    fireEvent.change(sweepSlider, { target: { value: "0.9" } });
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({ filter_sweep: 0.9 }),
      }),
    );

    // Tune button shows active customization dot; Reset restores preset defaults while keeping Vocal Duck.
    expect(
      screen.getByLabelText("Customized from preset defaults"),
    ).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({
        transition: expect.objectContaining({
          preset: "echo_out_wash",
          duration_bars: 4,
          curve: "exponential",
          filter_sweep: 0.3,
          vocal_ducking: true,
        }),
      }),
    );
    expect(
      screen.queryByLabelText("Customized from preset defaults"),
    ).not.toBeInTheDocument();
  });

  it("loads two explicitly selected library tracks as Deck A and Deck B", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("{Meta>}");
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{/Meta}");

    await user.click(screen.getByRole("button", { name: "Double" }));
    expect(backend.doublePrepare).toHaveBeenCalledWith(
      expect.objectContaining({
        track_a: 2,
        track_b: 1,
      }),
    );
  });

  it("labels decks found without a track map and marks a guessed drop", async () => {
    type Prepare = typeof backend.doublePrepare;
    const prepare =
      backend.doublePrepare.getMockImplementation() as unknown as (
        request: Parameters<Prepare>[0],
      ) => ReturnType<Prepare>;
    backend.doublePrepare.mockImplementation(async (request) => {
      const snapshot = await prepare(request);
      const deckB = snapshot.plan.deck_b;
      snapshot.plan.deck_a.has_music_map = true;
      deckB.beats_estimated = true;
      deckB.anchors = [
        ...deckB.anchors,
        {
          id: "downbeat-1",
          label: "Bar 17",
          kind: "downbeat" as const,
          position_sec: 30,
          snapped_sec: 30,
          color: null,
        },
      ];
      return snapshot;
    });
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("{Meta>}");
    await user.click(screen.getByRole("row", { name: /Bravo/ }));
    await user.keyboard("{/Meta}");
    await user.click(screen.getByRole("button", { name: "Double" }));

    const deckA = await screen.findByRole("combobox", {
      name: "Deck A anchor",
    });
    const deckB = screen.getByRole("combobox", { name: "Deck B anchor" });
    // Deck A has a Music Understanding map: no label.
    expect(screen.queryByText("Basic analysis")).not.toBeInTheDocument();
    expect(screen.getAllByText("Minimal analysis")).toHaveLength(1);
    expect(
      screen.getByRole("button", { name: "What minimal analysis misses" }),
    ).toBeInTheDocument();
    expect(
      within(deckB).getByRole("option", { name: /Bar 17, guessed/ }),
    ).toBeInTheDocument();
    expect(within(deckA).queryByRole("option", { name: /guessed/ })).toBeNull();
  });

  it("supports dragging 1 or 2 tracks onto the Quick Double sidebar item and rejects more than 2", async () => {
    await renderApp();
    const navBtn = screen.getByRole("button", { name: /Quick Double/ });

    // Dragging 3 tracks shows rejection feedback and does not open Quick Double.
    startTrackDrag([1, 2, 3], 10, 10);
    const threeData = {
      types: [TRACK_DRAG_TYPE],
      dropEffect: "copy",
      getData: (t: string) => (t === TRACK_DRAG_TYPE ? "[1,2,3]" : ""),
    };
    fireEvent.dragOver(navBtn, { dataTransfer: threeData });
    expect(navBtn).toHaveClass("drop-target-reject");
    expect(within(navBtn).getByText("Max 2")).toBeInTheDocument();
    fireEvent.drop(navBtn, { dataTransfer: threeData });
    expect(backend.doublePrepare).not.toHaveBeenCalled();

    // Dragging 2 tracks opens Quick Double with both tracks loaded.
    startTrackDrag([1, 2], 10, 10);
    const twoData = {
      types: [TRACK_DRAG_TYPE],
      dropEffect: "copy",
      getData: (t: string) => (t === TRACK_DRAG_TYPE ? "[1,2]" : ""),
    };
    fireEvent.dragOver(navBtn, { dataTransfer: twoData });
    expect(navBtn).toHaveClass("drop-target");
    expect(within(navBtn).getByText("Load A + B")).toBeInTheDocument();
    fireEvent.drop(navBtn, { dataTransfer: twoData });
    expect(backend.doublePrepare).toHaveBeenCalledWith(
      expect.objectContaining({
        track_a: 1,
        track_b: 2,
      }),
    );
  });

  it("highlights and replaces Deck A or Deck B when dragging a candidate onto a deck", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("d");
    await screen.findByText(/Match 91/);

    const deckA = screen.getByRole("region", { name: "Deck A" });
    startTrackDrag([3], 10, 10);
    const candData = {
      types: [TRACK_DRAG_TYPE],
      dropEffect: "copy",
      getData: (t: string) => (t === TRACK_DRAG_TYPE ? "[3]" : ""),
    };
    fireEvent.dragOver(deckA, { dataTransfer: candData });
    expect(deckA).toHaveClass("drop-target");
    expect(
      within(deckA).getByText("Drop to replace Deck A"),
    ).toBeInTheDocument();

    fireEvent.drop(deckA, { dataTransfer: candData });
    expect(backend.doublePrepare).toHaveBeenLastCalledWith(
      expect.objectContaining({
        track_a: 3,
      }),
    );
  });

  it("opens custom right-click context menus in Library and Quick Double", async () => {
    const { user } = await renderApp();
    const rowAlpha = screen.getByRole("row", { name: /Alpha/ });
    const rowBravo = screen.getByRole("row", { name: /Bravo/ });

    // Select two tracks and right-click to open them together in Quick Double.
    await user.click(rowAlpha);
    await user.keyboard("{Meta>}");
    await user.click(rowBravo);
    await user.keyboard("{/Meta}");

    fireEvent.contextMenu(rowBravo, { clientX: 120, clientY: 160 });
    const menu = screen.getByRole("menu", { name: "Context actions" });
    await user.click(
      within(menu).getByRole("menuitem", {
        name: /Quick Double Selected Pair/,
      }),
    );

    expect(backend.doublePrepare).toHaveBeenCalledWith(
      expect.objectContaining({
        track_a: 2,
        track_b: 1,
      }),
    );
    await screen.findByText(/Match 91/);

    // Right-click a candidate in Quick Double to load it into Deck A.
    const candidateOption = screen.getByRole("option", { name: /Charlie/ });
    fireEvent.contextMenu(candidateOption, { clientX: 200, clientY: 300 });
    const qdMenu = screen.getByRole("menu", { name: "Context actions" });
    await user.click(
      within(qdMenu).getByRole("menuitem", { name: "Load as Deck A" }),
    );
    expect(backend.doublePrepare).toHaveBeenLastCalledWith(
      expect.objectContaining({
        track_a: 3,
        track_b: 1,
      }),
    );
  });

  it("shows a Deck A picker when opened from sidebar with no selection and loads clicked song as Deck A", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("button", { name: /Quick Double/ }));

    // Should NOT silently auto-load an arbitrary track into Deck A.
    expect(backend.doublePrepare).not.toHaveBeenCalled();
    expect(
      screen.getByRole("region", { name: "Choose Deck A" }),
    ).toBeInTheDocument();

    // Clicking a track in the picker loads THAT track as Deck A with its best-fit Deck B.
    await user.click(screen.getByRole("option", { name: /Bravo/ }));
    expect(backend.doublePrepare).toHaveBeenCalledWith(
      expect.objectContaining({
        track_a: 2,
      }),
    );
    expect(backend.doublePrepare.mock.calls[0][0].track_b).not.toBe(2);
  });
});

describe("Quick Double and the library player", () => {
  function appRoot(): HTMLElement {
    const root = document.querySelector<HTMLElement>(".app");
    if (!root) throw new Error("App didn't render");
    return root;
  }

  it("keeps the library track playing on the Quick Double screen until you play the double", async () => {
    await renderApp();
    act(() => playTrack(1));
    await waitFor(() => expect(backend.playerLoad).toHaveBeenCalledTimes(1));
    expect(appRoot()).not.toHaveClass("player-hidden");

    act(() => setView("double"));
    expect(appRoot()).toHaveClass("player-hidden");
    await act(() => loadDoublePair(2, 3));
    expect(backend.doublePrepare).toHaveBeenLastCalledWith(
      expect.objectContaining({ autoplay: false }),
    );
    expect(usePlayer.getState().playing).toBe(true);
    expect(useQuickDouble.getState().playing).toBe(false);
    expect(backend.playerPause).not.toHaveBeenCalled();

    act(() => toggleDoublePlay());
    expect(usePlayer.getState().playing).toBe(false);
    await waitFor(() => expect(backend.doublePlay).toHaveBeenCalledTimes(1));
    expect(backend.playerPause).toHaveBeenCalledTimes(1);
    expect(backend.doublePrepare).toHaveBeenCalledTimes(2);
    expect(useQuickDouble.getState().playing).toBe(true);
  });

  it("keeps the double playing after you leave until you play the library track", async () => {
    await renderApp();
    vi.useFakeTimers();
    act(() => playTrack(1));
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(backend.playerLoad).toHaveBeenCalledTimes(1);
    act(() => seek(42));

    act(() => setView("double"));
    await act(async () => togglePlay());
    await act(() => loadDoublePair(1, 2));
    expect(useQuickDouble.getState().playing).toBe(true);

    act(() => setView("library"));
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(useQuickDouble.getState().playing).toBe(true);
    expect(backend.doublePause).not.toHaveBeenCalled();

    // The engine dropped the library track for the double: play loads it again.
    backend.playerSeek.mockClear();
    backend.playerPlay.mockClear();
    act(() => togglePlay());
    await act(() => vi.advanceTimersByTimeAsync(0));
    expect(useQuickDouble.getState().playing).toBe(false);
    expect(backend.doublePause).toHaveBeenCalled();
    expect(backend.playerLoad).toHaveBeenCalledTimes(2);
    expect(backend.playerLoad).toHaveBeenLastCalledWith(1, true);
    expect(backend.playerSeek).toHaveBeenCalledWith(expect.closeTo(42, 0));
    expect(backend.playerPlay).not.toHaveBeenCalled();
  });

  it("sends media keys to whichever player has the audio", async () => {
    await renderApp();
    act(() => playTrack(1));
    await waitFor(() => expect(backend.playerLoad).toHaveBeenCalledTimes(1));

    // The library track still plays on the Quick Double screen.
    act(() => setView("double"));
    await act(async () => handleMediaCommand({ kind: "pause" }));
    expect(usePlayer.getState().playing).toBe(false);
    await act(async () => handleMediaCommand({ kind: "play" }));
    expect(usePlayer.getState().playing).toBe(true);
    expect(backend.doublePlay).not.toHaveBeenCalled();

    // And a double keeps the keys after you leave its screen.
    await act(async () => togglePlay());
    await act(() => loadDoublePair(2, 3));
    act(() => setView("library"));
    await act(async () => handleMediaCommand({ kind: "pause" }));
    expect(backend.doublePause).toHaveBeenCalledTimes(1);
    await act(async () => handleMediaCommand({ kind: "play" }));
    expect(backend.doublePlay).toHaveBeenCalledTimes(1);
    expect(useQuickDouble.getState().playing).toBe(true);
  });

  it("sends media keys to the double while its screen is open", async () => {
    await renderApp();
    act(() => setView("double"));
    await act(() => loadDoublePair(1, 2, { autoplay: false }));

    act(() => handleMediaCommand({ kind: "toggle_play_pause" }));
    await waitFor(() => expect(backend.doublePlay).toHaveBeenCalledTimes(1));
    expect(backend.playerPlay).not.toHaveBeenCalled();
    expect(backend.playerLoad).not.toHaveBeenCalled();
  });

  it("prepares the double again after the library player took the engine", async () => {
    await renderApp();
    act(() => setView("double"));
    await act(() => loadDoublePair(1, 2));
    act(() => setView("library"));
    act(() => playTrack(3));
    await waitFor(() => expect(backend.playerLoad).toHaveBeenCalledTimes(1));

    act(() => setView("double"));
    expect(usePlayer.getState().playing).toBe(true);
    act(() => toggleDoublePlay());
    expect(usePlayer.getState().playing).toBe(false);
    await waitFor(() => expect(backend.doublePrepare).toHaveBeenCalledTimes(2));
    expect(backend.doublePrepare).toHaveBeenLastCalledWith(
      expect.objectContaining({ track_a: 1, track_b: 2, autoplay: false }),
    );
    await waitFor(() => expect(backend.doublePlay).toHaveBeenCalledTimes(1));
    expect(useQuickDouble.getState().playing).toBe(true);
  });

  it("moves a point by beats and bars to anywhere in the track", async () => {
    const { user } = await renderApp();
    await user.click(screen.getByRole("row", { name: /Alpha/ }));
    await user.keyboard("d");
    await screen.findByText(/Match 91/);
    const anchorA = () =>
      backend.doublePrepare.mock.calls.at(-1)?.[0].anchor_a_id;
    const bar = (4 * 60) / 174;

    await user.click(
      screen.getByRole("button", { name: "Move Deck A point 8 bars later" }),
    );
    // Drop 1 is at 44.1 s, and the grid's bar 33 is the nearest before it.
    const first = anchorA() ?? "";
    expect(Number(first.slice(3)) / 1000).toBeCloseTo(44.1 + 8 * bar, 2);
    await screen.findByRole("slider", { name: "Deck A point in the track" });
    expect(screen.getByRole("button", { name: "Mix point" })).toBeVisible();

    const overview = screen.getByRole("slider", {
      name: "Deck A point in the track",
    });
    overview.focus();
    await user.keyboard("{ArrowRight}");
    expect(Number((anchorA() ?? "").slice(3)) / 1000).toBeCloseTo(
      44.1 + 8.25 * bar,
      2,
    );
    await user.keyboard("{Shift>}{ArrowLeft}{/Shift}");
    expect(Number((anchorA() ?? "").slice(3)) / 1000).toBeCloseTo(
      44.1 + 7.25 * bar,
      2,
    );
  });

  /** Opens a pair and returns the transition the engine was last given. */
  async function openPair() {
    const app = await renderApp();
    await app.user.click(screen.getByRole("row", { name: /Alpha/ }));
    await app.user.keyboard("d");
    await screen.findByText(/Match 91/);
    return app;
  }
  const sent = () => useQuickDouble.getState().transition;
  const field = (name: RegExp) => screen.getByRole("textbox", { name });

  it("moves the window the same by drag, keys and fields", async () => {
    const { user } = await openPair();
    const plan = useQuickDouble.getState().plan!;
    const lane = screen.getByRole("slider", { name: "Transition start" });
    // A lane 480 px wide, one bar every 10 px, with the drop at 160 px.
    vi.spyOn(
      lane.closest(".qd-lane")!,
      "getBoundingClientRect",
    ).mockReturnValue({
      left: 0,
      width: (plan.timeline_duration_sec / plan.bar_duration_sec) * 10,
    } as DOMRect);
    const pointer = (clientX: number) => ({ pointerId: 1, clientX });

    // Drag the start 4 bars earlier, by key, then by typing.
    fireEvent.pointerDown(lane, pointer(80));
    fireEvent.pointerMove(lane, pointer(40));
    fireEvent.pointerUp(lane, pointer(40));
    const dragged = sent();
    expect([dragged.duration_bars, dragged.offset_bars]).toEqual([12, 0]);

    await user.click(screen.getByRole("button", { name: "Reset" }));
    lane.focus();
    await user.keyboard("{PageDown}{PageUp}{Shift>}{ArrowLeft}{/Shift}");
    await user.keyboard("{Shift>}{ArrowLeft}{ArrowLeft}{ArrowLeft}{/Shift}");
    expect(sent()).toEqual(dragged);

    await user.click(screen.getByRole("button", { name: "Reset" }));
    await user.clear(field(/^From/));
    await user.type(field(/^From/), "-12{Enter}");
    expect(sent()).toEqual(dragged);

    // The middle moves both ends.
    const window = screen.getByRole("slider", { name: "Transition position" });
    fireEvent.pointerDown(window, pointer(100));
    fireEvent.pointerMove(window, pointer(120));
    fireEvent.pointerUp(window, pointer(120));
    expect(field(/^From/)).toHaveValue("-10");
    expect(field(/^To/)).toHaveValue("2");
    expect(field(/^Length/)).toHaveValue("12");
    expect(screen.getByRole("combobox", { name: "Placement" })).toHaveValue(
      "moved",
    );
  });

  it("keeps a length and position set by hand across kinds, until Reset", async () => {
    const { user } = await openPair();
    const kind = screen.getByRole("combobox", { name: "Kind of transition" });
    await user.clear(field(/^Length/));
    await user.type(field(/^Length/), "12.25{Enter}");
    await user.clear(field(/^Bass swap/));
    await user.type(field(/^Bass swap/), "-4{Enter}");
    await user.selectOptions(kind, "extended_phrase");
    expect(sent()).toMatchObject({
      anchor: "pre_drop",
      duration_bars: 12.25,
      bass_swap_bar: -4,
    });

    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(sent()).toMatchObject({
      anchor: "straddle_drop",
      duration_bars: 16,
      bass_swap_bar: null,
    });
    // Untouched, the next kind brings its own.
    await user.selectOptions(kind, "drop_switchup");
    expect(sent()).toMatchObject({ anchor: "pre_drop", duration_bars: 4 });
  });

  it("gives a deck the bass by dropping a swap set by hand", async () => {
    const { user } = await openPair();
    // Double Drop with the bass on A has no swap, so one is typed first.
    await user.type(field(/^Bass swap/), "-1{Enter}");
    const swap = screen.getByRole("slider", { name: "Bass swap point" });
    swap.focus();
    await user.keyboard("{ArrowLeft}");
    expect(sent().bass_swap_bar).not.toBeNull();
    const deckB = screen.getByRole("region", { name: "Deck B" });
    const bass = within(deckB).getByRole("button", { name: "Bass" });
    // A swap before the point leaves Deck B with the bass there.
    await user.click(
      screen.getByRole("button", { name: "Reset the bass swap" }),
    );
    await user.click(bass);
    expect(sent().bass_swap_bar).toBeNull();
    expect(useQuickDouble.getState().bassOwner).toBe("b");
  });

  it("prepares again only when the window outgrows the audio", async () => {
    const { user } = await openPair();
    await user.clear(field(/^Length/));
    await user.type(field(/^Length/), "16{Enter}");
    expect(backend.doublePrepare).toHaveBeenCalledTimes(1);
    await user.clear(field(/^Length/));
    await user.type(field(/^Length/), "64{Enter}");
    await waitFor(() => expect(backend.doublePrepare).toHaveBeenCalledTimes(2));
    expect(
      backend.doublePrepare.mock.calls[1][0].transition.duration_bars,
    ).toBe(64);
    await waitFor(() => expect(backend.doublePlay).toHaveBeenCalled());
  });
});
