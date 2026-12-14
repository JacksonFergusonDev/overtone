import { screen, within } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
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
        track_a: 1,
        track_b: 2,
      }),
    );
  });
});
