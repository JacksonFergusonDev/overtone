import { fireEvent, screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { TRACK_DRAG_TYPE } from "./TrackTable";
import { startTrackDrag } from "../store/trackDrag";
import { backend, resetBackend } from "../test/backendMock";
import { renderApp, resetStores } from "../test/render";

vi.mock("../lib/backend", () => import("../test/backendMock"));

beforeEach(() => {
  resetBackend();
  resetStores();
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

    // E cycles from Bass Swap to Vocal-Aware.
    await user.keyboard("e");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({ eq_preset: "vocal_aware" }),
    );

    // . nudges Deck B +5 ms from -3.5 ms to +1.5 ms.
    await user.keyboard(".");
    expect(backend.doubleSetControls).toHaveBeenLastCalledWith(
      expect.objectContaining({ nudge_ms: 1.5 }),
    );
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
});
