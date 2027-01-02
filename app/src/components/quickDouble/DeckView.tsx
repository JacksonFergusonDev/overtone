import { useEffect, useRef, useState } from "react";
import type { DeckControlId } from "../../bindings/DeckControlId";
import type { DeckLayout } from "../../bindings/DeckLayout";
import type { DeckStageColors } from "../../bindings/DeckStageColors";
import { useMediaQuery } from "../../hooks/useMediaQuery";
import { backend, errorMessage } from "../../lib/backend";
import { cssVar } from "../../lib/cssVar";
import { DeckStage } from "../../lib/visualizer/deckStage";
import { areaOf } from "../../lib/visualizer/nativeStage";
import { setDeckFailure, useQuickDouble } from "../../store/quickDouble";
import { useTheme } from "../../store/theme";

const deckStage = new DeckStage(backend, (shown) =>
  document.documentElement.classList.toggle("native-deck", shown),
);

const NAMES: Record<DeckControlId["control"], string> = {
  platter: "",
  loop: "Loop",
  tempo: "Tempo",
  high: "Hi",
  mid: "Mid",
  low: "Low",
  filter: "Filter",
  echo: "Echo",
  reverb: "Reverb",
  fader: "",
  crossfader: "",
};

/** `#rgb` or `#rrggbb` as three numbers. */
function rgb(value: string, fallback: [number, number, number]) {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(value)?.[1];
  if (hex === undefined) return fallback;
  const full = hex.length === 3 ? hex.replace(/./g, "$&$&") : hex;
  return [0, 2, 4].map((at) => parseInt(full.slice(at, at + 2), 16)) as [
    number,
    number,
    number,
  ];
}

function themeColors(): DeckStageColors {
  return {
    background: rgb(cssVar("--bg", ""), [11, 17, 32]),
    deck_a: rgb(cssVar("--accent", ""), [244, 114, 182]),
    deck_b: rgb(cssVar("--deck-b", ""), [56, 189, 248]),
  };
}

/**
 * Calls `changed` when `element` may have moved or resized: its size, anything
 * in its view, scrolling, or the window. Nothing runs while the page is still.
 */
function watchPlace(element: Element, changed: () => void): () => void {
  const view = element.closest(".view") ?? element;
  // jsdom has no ResizeObserver.
  const sizes =
    typeof ResizeObserver === "function" ? new ResizeObserver(changed) : null;
  sizes?.observe(element);
  sizes?.observe(view);
  const content = new MutationObserver(changed);
  content.observe(view, {
    attributes: true,
    characterData: true,
    childList: true,
    subtree: true,
  });
  // Scrolling doesn't bubble, so catch it on the way down.
  window.addEventListener("scroll", changed, true);
  window.addEventListener("resize", changed);
  return () => {
    sizes?.disconnect();
    content.disconnect();
    window.removeEventListener("scroll", changed, true);
    window.removeEventListener("resize", changed);
  };
}

/** The names of the controls, over the picture Rust draws. */
function DeckLabels({ layout }: { layout: DeckLayout }) {
  return layout.controls.map(({ id, label }) => {
    if (label === null) return null;
    // A platter's label is its deck's letter.
    const letter = id.control === "platter";
    return (
      <span
        key={`${id.deck}-${id.control}`}
        aria-hidden="true"
        className={`qd-deck-label${letter ? ` letter deck-${id.deck}` : ""}`}
        style={{
          left: label.x,
          top: label.y,
          width: label.width,
          height: label.height,
          // Never under 11 px: the layout's label boxes are that tall.
          fontSize: Math.min(
            Math.max(label.height * (letter ? 0.55 : 0.8), 11),
            letter ? 30 : 16,
          ),
        }}
      >
        {letter ? id.deck?.toUpperCase() : NAMES[id.control]}
      </span>
    );
  });
}

/**
 * Two decks and a mixer, drawn by Rust behind this element, moving as the
 * transition plays. `active` is whether anyone can see it.
 */
export function DeckView({ active }: { active: boolean }) {
  const frame = useRef<HTMLDivElement>(null);
  const failure = useQuickDouble((s) => s.deckFailure);
  const theme = useTheme((s) => s.theme);
  const reducedMotion = useMediaQuery("(prefers-reduced-motion: reduce)");
  const [size, setSize] = useState<{ width: number; height: number }>();
  const [layout, setLayout] = useState<DeckLayout>();
  const show = active && failure === null;

  useEffect(() => {
    const element = frame.current;
    if (!show || element === null) return;
    element.scrollIntoView?.({ block: "nearest" });
    let up = false;
    let stopped = false;
    let pending = 0;
    const follow = () => {
      pending = 0;
      const area = areaOf(element);
      if (area.width <= 0 || area.height <= 0) return;
      setSize((was) =>
        was?.width === area.width && was.height === area.height
          ? was
          : { width: area.width, height: area.height },
      );
      if (up) {
        deckStage.move(area);
      } else {
        up = true;
        deckStage
          .show(area, themeColors(), reducedMotion)
          .catch((err: unknown) => {
            if (!stopped) setDeckFailure(errorMessage(err));
          });
      }
    };
    follow();
    const unwatch = watchPlace(element, () => {
      pending ||= requestAnimationFrame(follow);
    });
    return () => {
      stopped = true;
      cancelAnimationFrame(pending);
      unwatch();
      deckStage.hide();
    };
  }, [show, theme, reducedMotion]);

  useEffect(() => {
    if (size === undefined) return;
    let stale = false;
    void backend
      .deckLayout(size.width, size.height)
      .then((made) => {
        if (!stale) setLayout(made);
      })
      .catch(() => undefined);
    return () => {
      stale = true;
    };
  }, [size]);

  if (failure !== null) {
    return (
      <p className="error qd-banner" role="alert">
        Couldn't draw the deck view: {failure}{" "}
        <button
          type="button"
          className="link-button"
          onClick={() => setDeckFailure(null)}
        >
          Try again
        </button>
      </p>
    );
  }

  return (
    <div
      ref={frame}
      className="qd-deckview"
      role="img"
      aria-label="Deck view: Deck A, the mixer, and Deck B, with their knobs and faders set as the transition sets them"
    >
      {layout && <DeckLabels layout={layout} />}
    </div>
  );
}
