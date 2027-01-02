import { act, fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { defaultTransitionConfig, setWindowLength } from "../lib/quickDouble";
import {
  editTransition,
  newBlock,
  saveDouble,
  useBlocks,
} from "../store/blocks";
import {
  hasUnsavedChanges,
  loadDoublePair,
  loadNewPair,
  patchTransition,
  selectDeckAnchor,
  swapDoubleDecks,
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

const state = () => useQuickDouble.getState();
const tick = (ms = 50) =>
  act(() => new Promise<void>((resolve) => setTimeout(resolve, ms)));

async function open(autoplay = false) {
  const app = await renderApp();
  await act(async () => {
    setView("double");
    await loadDoublePair(1, 2, { autoplay });
  });
  return app;
}

/** An overview 100 px wide. */
function overview(side: "A" | "B") {
  const track = screen.getByRole("slider", {
    name: `Deck ${side} point in the track`,
  });
  // jsdom has no pointer to capture.
  track.setPointerCapture = () => {};
  track.getBoundingClientRect = () => ({ left: 0, width: 100 }) as DOMRect;
  return track;
}

describe("A DJ's work is kept", () => {
  it("keeps unsaved changes when the same mix is edited again from its block", async () => {
    await renderApp();
    await act(() => newBlock([1, 2]));
    const origin = {
      kind: "block" as const,
      id: useBlocks.getState().blocks[0].id,
      index: 0,
    };
    await act(() => editTransition(1, 2, undefined, origin));
    act(() => patchTransition({ duration_bars: 12 }));
    act(() => setView("blocks"));
    await act(() => editTransition(1, 2, undefined, origin));
    expect(state().transition.duration_bars).toBe(12);
    expect(hasUnsavedChanges(state())).toBe(true);
  });

  it("does not reset the loaded pair when D opens it again", async () => {
    await open();
    await act(async () => void (await saveDouble()));
    act(() => selectDeckAnchor("a", "at:60000"));
    await tick();
    act(() => loadNewPair(1, 2, false));
    await tick();
    expect(state().anchorAId).toBe("at:60000");
    expect(hasUnsavedChanges(state())).toBe(true);
  });

  it("keeps playing through two changes that each need more audio", async () => {
    await open(true);
    await act(async () => {
      patchTransition(setWindowLength(state().transition, 32));
      patchTransition(setWindowLength(state().transition, 64));
    });
    await tick();
    expect(state().playing).toBe(true);
    expect(state().plan?.pre_roll_bars).toBeGreaterThanOrEqual(64);
  });
});

describe("Pointer and fields", () => {
  it("does not move a point on a right click", async () => {
    await open();
    const track = overview("A");
    const before = state().anchorAId;
    // Apart, so that a drag the press started is seen by the release.
    fireEvent.pointerDown(track, { button: 2, buttons: 2, clientX: 70 });
    fireEvent.contextMenu(track, { clientX: 70 });
    fireEvent.pointerUp(track, { button: 2, clientX: 70 });
    await tick();
    expect(state().anchorAId).toBe(before);
    // The primary button still chooses.
    fireEvent.pointerDown(track, { button: 0, clientX: 70 });
    fireEvent.pointerUp(track, { button: 0, clientX: 70 });
    await tick();
    expect(state().anchorAId).not.toBe(before);
  });

  it("does not drag the window with the right button", async () => {
    await open();
    const start = screen.getByRole("slider", { name: "Transition start" });
    vi.spyOn(
      start.closest(".qd-lane")!,
      "getBoundingClientRect",
    ).mockReturnValue({
      left: 0,
      width: 400,
    } as DOMRect);
    start.setPointerCapture = () => {};
    const before = state().transition;
    fireEvent.pointerDown(start, { button: 2, clientX: 100 });
    fireEvent.pointerMove(start, { clientX: 10 });
    fireEvent.pointerUp(start, { button: 2, clientX: 10 });
    expect(state().transition).toEqual(before);
  });

  it("keeps the window and bass swap across Swap, and swapping twice restores all", async () => {
    await open();
    act(() =>
      patchTransition({
        offset_bars: -4,
        bass_swap_bar: -2,
        duration_bars: 12,
      }),
    );
    const before = {
      transition: state().transition,
      bassOwner: state().bassOwner,
      barOffsetB: state().barOffsetB,
      nudgeMs: state().nudgeMs,
      anchorAId: state().anchorAId,
      anchorBId: state().anchorBId,
    };
    await act(async () => swapDoubleDecks());
    await tick();
    expect(state().transition).toEqual(before.transition);
    await act(async () => swapDoubleDecks());
    await tick();
    expect(state()).toMatchObject(before);
  });

  it("keeps unsaved changes through Swap without asking", async () => {
    await open();
    await act(async () => void (await saveDouble()));
    act(() => patchTransition({ duration_bars: 12 }));
    await act(async () => swapDoubleDecks());
    await tick();
    expect(screen.queryByRole("alertdialog")).not.toBeInTheDocument();
    expect(state().trackAId).toBe(2);
    expect(hasUnsavedChanges(state())).toBe(true);
    await act(async () => swapDoubleDecks());
    await tick();
    expect(hasUnsavedChanges(state())).toBe(true);
    expect(
      screen.getByRole("button", { name: "Update transition" }),
    ).toBeInTheDocument();
  });

  it("adds one transition on a double click on Save as new", async () => {
    const { user } = await open();
    await act(async () => void (await saveDouble()));
    await user.dblClick(screen.getByRole("button", { name: "Save as new" }));
    await tick();
    expect(useBlocks.getState().transitions).toHaveLength(2);
  });

  it("does not start a second save while one runs", async () => {
    const { user } = await open();
    await act(async () => void (await saveDouble()));
    let finish = () => {};
    const save = backend.saveTransition.getMockImplementation() as (
      ...args: unknown[]
    ) => ReturnType<typeof backend.saveTransition>;
    backend.saveTransition.mockImplementationOnce(
      (...args) =>
        new Promise((resolve) => {
          finish = () => resolve(save(...args));
        }),
    );
    await user.click(screen.getByRole("button", { name: "Update transition" }));
    const asNew = screen.getByRole("button", { name: "Save as new" });
    expect(asNew).toBeDisabled();
    await user.click(asNew);
    await act(async () => finish());
    await tick();
    expect(useBlocks.getState().transitions).toHaveLength(1);
  });

  it("steps an empty bass swap from the preset's own swap", async () => {
    const { user } = await open();
    act(() => patchTransition(defaultTransitionConfig("breakdown_blend")));
    await user.click(screen.getByRole("textbox", { name: /^Bass swap/ }));
    await user.keyboard("{ArrowUp}");
    expect(state().transition.bass_swap_bar).toBe(-7.75);
  });

  it("steps a number field from what was typed", async () => {
    const { user } = await open();
    const field = screen.getByRole("textbox", { name: /^Length/ });
    await user.clear(field);
    await user.type(field, "12{ArrowUp}");
    expect(state().transition.duration_bars).toBe(12.25);
  });

  it("shows no bass marker where a preset never swaps, until one is set", async () => {
    const { user } = await open();
    const tool = screen.getByRole("group", { name: "Transition" });
    const field = within(tool).getByRole("textbox", { name: /^Bass swap/ });
    expect(field).toHaveAttribute("placeholder", "No swap");
    expect(
      within(tool).queryByRole("slider", { name: "Bass swap point" }),
    ).not.toBeInTheDocument();
    await user.type(field, "-2{Enter}");
    expect(
      within(tool).getByRole("slider", { name: "Bass swap point" }),
    ).toHaveTextContent("Bass");
    await user.selectOptions(
      within(tool).getByRole("combobox", { name: "Kind of transition" }),
      "breakdown_blend",
    );
    await user.click(
      within(tool).getByRole("button", { name: "Reset the bass swap" }),
    );
    expect(field).toHaveAttribute("placeholder", "Auto");
  });

  it("steps a half-time Deck B by its own bars past its last downbeat", async () => {
    await open();
    act(() =>
      useQuickDouble.setState(({ plan }) => ({
        anchorBId: "at:10000",
        plan: plan && {
          ...plan,
          deck_b: {
            ...plan.deck_b,
            bpm: 87,
            bar_sec: 240 / 174,
            downbeats: [0, 240 / 87],
            duration_sec: 300,
          },
        },
      })),
    );
    fireEvent.click(
      screen.getByRole("button", { name: "Move Deck B point 1 bar later" }),
    );
    expect(state().anchorBId).toBe(`at:${Math.round((10 + 240 / 87) * 1000)}`);
  });
});
