import { describe, expect, it } from "vitest";
import type { DeckMove } from "../bindings/DeckMove";
import type { DeckLayout } from "../bindings/DeckLayout";
import type { LayoutRect } from "../bindings/LayoutRect";
import rust from "../dev/deckCaptionLayouts.json";
import { mockDeckLayout } from "../dev/deckMock";
import movesByPreset from "../dev/deckMoves.json";
import { linesCross, placeCaptions, type Point } from "./captionLayout";
import { captionsAt, scheduleCaptions } from "./deckCaptions";

const presets = movesByPreset as unknown as Record<string, DeckMove[]>;
const barSec = 240 / 174;
const timing = {
  dropSec: 16 * barSec,
  barSec,
  durationSec: 48 * barSec,
};

/** What Rust lays out at the sizes the deck view takes. */
const LAYOUTS = rust as unknown as {
  width: number;
  height: number;
  layout: DeckLayout;
}[];

describe("the mock's stand-in for the layout", () => {
  it.each(LAYOUTS)(
    "matches Rust at $width x $height",
    ({ width, height, layout }) => {
      const made = mockDeckLayout(width, height, true);
      const numbers = (l: DeckLayout) =>
        [
          ...l.margins,
          ...l.panels,
          ...l.controls.flatMap((c) => [c.rect, c.label ?? c.rect]),
        ].flatMap((r) => [r.x, r.y, r.width, r.height]);
      expect(made.margins).toHaveLength(layout.margins.length);
      const expected = numbers(layout);
      numbers(made).forEach((n, i) => expect(n).toBeCloseTo(expected[i], 1));
    },
  );
});

/** Whether a segment passes through the inside of a rectangle. */
function enters(a: Point, b: Point, r: LayoutRect) {
  const inside = 1;
  return (
    Math.max(a[0], b[0]) > r.x + inside &&
    Math.min(a[0], b[0]) < r.x + r.width - inside &&
    Math.max(a[1], b[1]) > r.y + inside &&
    Math.min(a[1], b[1]) < r.y + r.height - inside
  );
}

/** Every pair of moves that is ever on screen together, and each alone. */
function together() {
  const seen: [DeckMove, number][][] = [];
  for (const moves of Object.values(presets)) {
    const spans = scheduleCaptions(moves, timing);
    for (const span of spans) {
      const shown = captionsAt(spans, span.from).sort(
        (a, b) => a.from - b.from,
      );
      seen.push(shown.map((s) => [moves[s.index], s.lane]));
    }
  }
  return seen;
}

describe.each(LAYOUTS)(
  "captions in a $width x $height deck view",
  ({ height, layout }) => {
    const placed = together().map((shown) => ({
      shown,
      captions: placeCaptions(
        layout,
        shown.map(([m, lane]) => ({
          lane: lane as 0 | 1,
          targets: m.targets,
        })),
      ),
    }));

    it("never crosses two lines", () => {
      for (const { captions } of placed) {
        const [a, b] = captions;
        if (a?.line && b?.line) expect(linesCross(a.line, b.line)).toBe(false);
      }
    });

    it("draws the first caption's line without covering a knob", () => {
      for (const { shown, captions } of placed) {
        captions.forEach((caption, i) => {
          if (i === 0) expect(caption.line).not.toBeNull();
          const line = caption.line ?? [];
          const own = shown[i][0].targets[0];
          const others = layout.controls.filter(
            ({ id }) =>
              ["high", "mid", "low", "filter", "echo", "reverb"].includes(
                id.control,
              ) && !(id.deck === own.deck && id.control === own.control),
          );
          for (const { id, rect } of others) {
            const hit = line.slice(1).some((p, j) => enters(line[j], p, rect));
            expect(
              hit,
              `${shown[i][0].kind} over ${id.deck} ${id.control}`,
            ).toBe(false);
          }
        });
      }
    });

    it("keeps the words clear of the hardware, and rings every target", () => {
      for (const { shown, captions } of placed) {
        captions.forEach(({ box, rings }, i) => {
          expect(rings).toHaveLength(shown[i][0].targets.length);
          for (const panel of layout.panels) {
            const apart =
              box.x + box.width <= panel.x ||
              panel.x + panel.width <= box.x ||
              box.y >= panel.y + panel.height;
            expect(apart).toBe(true);
          }
          expect(box.y + box.height).toBeLessThanOrEqual(height + 0.5);
        });
      }
    });
  },
);
