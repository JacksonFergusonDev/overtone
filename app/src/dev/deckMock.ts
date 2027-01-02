/**
 * Stand-ins for `deck_moves` and `deck_layout`, from fixtures a Rust test
 * keeps current.
 */
import type { DeckLayout } from "../bindings/DeckLayout";
import type { DeckMove } from "../bindings/DeckMove";
import type { DoubleLiveControls } from "../bindings/DoubleLiveControls";
import type { LayoutRect } from "../bindings/LayoutRect";
import design from "./deckLayout.json";
import moves from "./deckMoves.json";

/** Each preset's moves with its default settings; a solo makes none. */
export function mockDeckMoves(controls: DoubleLiveControls): DeckMove[] {
  if (controls.solo !== null) return [];
  return structuredClone(
    (moves as Record<string, DeckMove[]>)[controls.transition.preset],
  );
}

/** The 1000 x 450 design fitted to a picture, as `deck::layout` fits it. */
export function mockDeckLayout(
  width: number,
  height: number,
  captions: boolean,
): DeckLayout {
  const beside = width * 450 >= (1000 + 2 * 260) * height;
  const strip = captions && !beside ? height * 0.19 : 0;
  const room = height - strip;
  const scale = Math.min(width / 1000, room / 450);
  const left = (width - 1000 * scale) / 2;
  const top = (room - 450 * scale) / 2;
  const place = (r: LayoutRect) => ({
    x: left + r.x * scale,
    y: top + r.y * scale,
    width: r.width * scale,
    height: r.height * scale,
  });
  const { panels, controls } = design as DeckLayout;
  return {
    panels: panels.map(place),
    controls: controls.map((item) => ({
      id: item.id,
      rect: place(item.rect),
      // Labels are taller under a caption strip, all but the deck's letter.
      label:
        item.label &&
        place(
          strip > 0 && item.id.control !== "platter"
            ? { ...item.label, height: 22 }
            : item.label,
        ),
    })),
    margins:
      strip > 0
        ? [{ x: 0, y: room, width, height: strip }]
        : [0, width - left].map((x) => ({ x, y: 0, width: left, height })),
  };
}
