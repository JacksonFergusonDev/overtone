import { describe, expect, it, vi } from "vitest";
import { DeckStage } from "./deckStage";

const area = { x: 0, y: 0, width: 600, height: 280, page_height: 560 };
const colors = {
  background: [0, 0, 0] as [number, number, number],
  deck_a: [1, 1, 1] as [number, number, number],
  deck_b: [2, 2, 2] as [number, number, number],
};

function setup() {
  const backend = {
    deckLayout: vi.fn(),
    showDeck: vi.fn(async () => undefined),
    moveDeck: vi.fn(async () => undefined),
    hideDeck: vi.fn(async () => undefined),
  };
  const shown = vi.fn();
  const paints: (() => void)[] = [];
  const stage = new DeckStage(backend, shown, (then) => paints.push(then));
  const paint = () => paints.splice(0).forEach((then) => then());
  return { backend, shown, stage, paint };
}

describe("DeckStage", () => {
  it("clears a window once the picture is up, and hides after painting", async () => {
    const { backend, shown, stage, paint } = setup();
    await stage.show(area, colors, false, true);
    expect(shown).toHaveBeenLastCalledWith(true);

    stage.hide();
    expect(shown).toHaveBeenLastCalledWith(false);
    expect(backend.hideDeck).not.toHaveBeenCalled();
    paint();
    expect(backend.hideDeck).toHaveBeenCalledTimes(1);
  });

  it("keeps a picture that is wanted again before the page painted", async () => {
    const { backend, stage, paint } = setup();
    await stage.show(area, colors, false, true);
    stage.hide();
    await stage.show(area, colors, false, true);
    paint();
    expect(backend.hideDeck).not.toHaveBeenCalled();
  });

  it("ignores the answer to a show that a hide replaced", async () => {
    const { shown, stage } = setup();
    const showing = stage.show(area, colors, false, true);
    stage.hide();
    await showing;
    expect(shown).not.toHaveBeenCalledWith(true);
  });

  it("moves only when the place changes", async () => {
    const { backend, stage } = setup();
    await stage.show(area, colors, false, true);
    stage.move({ ...area });
    expect(backend.moveDeck).not.toHaveBeenCalled();
    stage.move({ ...area, y: -20 });
    expect(backend.moveDeck).toHaveBeenCalledTimes(1);
  });

  it("reports a failure and takes the window back", async () => {
    const { backend, shown, stage } = setup();
    backend.showDeck.mockRejectedValueOnce(new Error("no GPU"));
    await expect(stage.show(area, colors, false, true)).rejects.toThrow(
      "no GPU",
    );
    expect(shown).toHaveBeenLastCalledWith(false);
  });

  it("shows again for the captions, and only while shown", async () => {
    const { backend, shown, stage } = setup();
    await stage.recaption(false);
    expect(backend.showDeck).not.toHaveBeenCalled();

    await stage.show(area, colors, false, true);
    await stage.recaption(true);
    expect(backend.showDeck).toHaveBeenCalledTimes(1);
    await stage.recaption(false);
    expect(backend.showDeck).toHaveBeenLastCalledWith(
      area,
      colors,
      false,
      false,
    );
    expect(shown).toHaveBeenLastCalledWith(true);
    expect(backend.hideDeck).not.toHaveBeenCalled();
  });
});
