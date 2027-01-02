/**
 * Where the captions, their leader lines, and the rings around the controls go,
 * from the one layout Rust makes.
 */
import type { DeckControlId } from "../bindings/DeckControlId";
import type { DeckLayout } from "../bindings/DeckLayout";
import type { DeckSide } from "../bindings/DeckSide";
import type { LayoutRect } from "../bindings/LayoutRect";

export type Point = [number, number];

export interface Ring {
  rect: LayoutRect;
  round: boolean;
  deck: DeckSide;
}

export interface PlacedCaption {
  lane: 0 | 1;
  box: LayoutRect;
  /** From the box to the first control, if a line fits without crossing. */
  line: Point[] | null;
  rings: Ring[];
}

export interface CaptionRequest {
  lane: 0 | 1;
  targets: DeckControlId[];
}

/** How far a ring stands off its control. */
const RING_PAD = 3;
const BOX_GAP = 6;
const ROUND = ["platter", "high", "mid", "low", "filter", "echo", "reverb"];

const right = (r: LayoutRect) => r.x + r.width;
const bottom = (r: LayoutRect) => r.y + r.height;
const middleX = (r: LayoutRect) => r.x + r.width / 2;
const middleY = (r: LayoutRect) => r.y + r.height / 2;

function find(layout: DeckLayout, deck: DeckSide, control: string) {
  return layout.controls.find(
    (item) => item.id.deck === deck && item.id.control === control,
  )?.rect;
}

/** Where the captions of each place go. */
function boxes(layout: DeckLayout): [LayoutRect, LayoutRect] | null {
  const [first, second] = layout.margins;
  if (first === undefined) return null;
  if (second === undefined) {
    // A strip under the hardware: two boxes side by side.
    const width = first.width / 2 - BOX_GAP;
    const box = (x: number) => ({ ...first, x, width });
    return [box(first.x), box(first.x + first.width - width)];
  }
  // Margins beside the hardware.
  const box = (m: LayoutRect) => ({
    x: m.x + BOX_GAP,
    y: m.y + m.height * 0.3,
    width: Math.max(0, m.width - 2 * BOX_GAP),
    height: m.height * 0.5,
  });
  return [box(first), box(second)];
}

/**
 * The way from a caption's top edge to a control: along a clear band to a gap
 * between the controls, then along it, so no line covers the control it names.
 */
function route(
  layout: DeckLayout,
  box: LayoutRect,
  target: DeckControlId,
  nudge: number,
): Point[] | null {
  const deck = target.deck;
  if (deck === null) return null;
  const rect = find(layout, deck, target.control);
  const high = find(layout, deck, "high");
  const echo = find(layout, deck, "echo");
  const [panelA, mixer, panelB] = layout.panels;
  if (!rect || !high || !echo || !panelA || !mixer || !panelB) return null;
  const a = deck === "a";
  const strip = layout.margins.length === 1;
  const panel = a ? panelA : panelB;
  // Below the hardware, or above every control.
  const rail = strip
    ? (bottom(panelA) + box.y) / 2
    : panelA.y + (high.y - panelA.y) / 2;
  const innerGap = a ? (right(echo) + high.x) / 2 : (right(high) + echo.x) / 2;
  const outerGap = a
    ? (right(panelA) + mixer.x) / 2
    : (right(mixer) + panelB.x) / 2;
  const control = target.control;

  let gutter: number;
  let end: Point[];
  if (strip && (control === "platter" || control === "fader")) {
    // Nothing is under these.
    gutter = middleX(rect) + nudge;
    end = [[gutter, bottom(rect) + RING_PAD]];
  } else {
    if (control === "platter") {
      gutter = a ? (panel.x + rect.x) / 2 : (right(rect) + right(panel)) / 2;
    } else if (
      control === "high" ||
      control === "mid" ||
      control === "low" ||
      control === "filter"
    ) {
      gutter = innerGap;
    } else {
      gutter = outerGap;
    }
    gutter += nudge;
    const y = middleY(rect);
    const edge =
      gutter < middleX(rect) ? rect.x - RING_PAD : right(rect) + RING_PAD;
    end = [
      [gutter, y],
      [edge, y],
    ];
  }
  const from = Math.min(Math.max(gutter, box.x + 10), right(box) - 10);
  const start: Point[] = [
    [from, box.y],
    [from, rail],
    [gutter, rail],
  ];
  // Drop points that repeat the one before.
  return [...start, ...end].filter(
    (p, i, all) =>
      i === 0 ||
      Math.abs(p[0] - all[i - 1][0]) > 0.5 ||
      Math.abs(p[1] - all[i - 1][1]) > 0.5,
  );
}

/** Whether two axis-aligned segments touch. */
function touch(a: Point, b: Point, c: Point, d: Point): boolean {
  const overlap = (p: number, q: number, r: number, s: number) =>
    Math.max(Math.min(p, q), Math.min(r, s)) <=
    Math.min(Math.max(p, q), Math.max(r, s)) + 0.5;
  return overlap(a[0], b[0], c[0], d[0]) && overlap(a[1], b[1], c[1], d[1]);
}

export function linesCross(a: readonly Point[], b: readonly Point[]): boolean {
  return a
    .slice(1)
    .some((p, i) => b.slice(1).some((q, j) => touch(a[i], p, b[j], q)));
}

function rings(layout: DeckLayout, targets: DeckControlId[]): Ring[] {
  return targets.flatMap(({ deck, control }) => {
    const rect = deck === null ? undefined : find(layout, deck, control);
    if (deck === null || !rect) return [];
    return [
      {
        deck,
        round: ROUND.includes(control),
        rect: {
          x: rect.x - RING_PAD,
          y: rect.y - RING_PAD,
          width: rect.width + 2 * RING_PAD,
          height: rect.height + 2 * RING_PAD,
        },
      },
    ];
  });
}

/**
 * Places the captions. `requests` are oldest first: a newer one whose line
 * would cross an older one goes without, and keeps its numbered ring.
 */
export function placeCaptions(
  layout: DeckLayout,
  requests: readonly CaptionRequest[],
): PlacedCaption[] {
  const places = boxes(layout);
  if (places === null) return [];
  const drawn: Point[][] = [];
  return requests.map(({ lane, targets }) => {
    const box = places[lane];
    let line: Point[] | null = null;
    // Step aside from a line already in the same gap.
    for (const nudge of [0, 4, -4]) {
      const tried = targets[0] ? route(layout, box, targets[0], nudge) : null;
      if (tried && !drawn.some((other) => linesCross(tried, other))) {
        line = tried;
        break;
      }
    }
    if (line) drawn.push(line);
    return { lane, box, line, rings: rings(layout, targets) };
  });
}
