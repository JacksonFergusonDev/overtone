import { Info, X } from "lucide-react";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { explanationOf, type InfoTopic } from "../lib/explanations";
import { closeInfo, toggleInfo, useInfo } from "../store/info";

const VIEWPORT_MARGIN = 8;
const GAP = 6;

/** A small (i) button that explains how the feature beside it works. */
export function InfoButton({ topic }: { topic: InfoTopic }) {
  const open = useInfo((s) => s.topic === topic);
  const { title } = explanationOf(topic);
  return (
    <button
      type="button"
      className="info-button"
      aria-label={title}
      title={title}
      aria-expanded={open}
      aria-haspopup="dialog"
      onClick={(event) => {
        event.stopPropagation();
        toggleInfo(topic, event.currentTarget);
      }}
    >
      <Info size={13} aria-hidden="true" />
    </button>
  );
}

/**
 * The explanation an (i) button opened: a popover beside the button, or a
 * sheet from the bottom edge on a phone. Rendered once, by the app.
 */
export function InfoPopover() {
  const topic = useInfo((s) => s.topic);
  const anchor = useInfo((s) => s.anchor);
  const sheet = useMediaQuery(PHONE_LAYOUT);
  const ref = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null);

  useLayoutEffect(() => {
    const el = ref.current;
    if (!topic || !anchor || !el || sheet) {
      setPos(null);
      return;
    }
    const rect = el.getBoundingClientRect();
    const maxLeft = window.innerWidth - rect.width - VIEWPORT_MARGIN;
    const below = anchor.bottom + GAP;
    const above = anchor.top - GAP - rect.height;
    // Below the button, or above it when there's no room below.
    const top =
      below + rect.height <= window.innerHeight - VIEWPORT_MARGIN || above < 0
        ? below
        : above;
    setPos({
      left: Math.max(VIEWPORT_MARGIN, Math.min(anchor.left, maxLeft)),
      top: Math.max(VIEWPORT_MARGIN, top),
    });
  }, [topic, anchor, sheet]);

  useEffect(() => {
    if (!topic) return;
    ref.current?.focus();
    const onPointerDown = (event: MouseEvent) => {
      const target = event.target as Element | null;
      if (ref.current?.contains(target)) return;
      // The button toggles it, and the backdrop closes it on click.
      if (target?.closest?.(".info-button, .sheet-backdrop")) return;
      closeInfo();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        closeInfo();
      }
    };
    window.addEventListener("mousedown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("resize", closeInfo);
    return () => {
      window.removeEventListener("mousedown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", closeInfo);
    };
  }, [topic]);

  if (!topic) return null;
  const explanation = explanationOf(topic);

  const popover = (
    <div
      ref={ref}
      className={`info-popover${sheet ? " sheet" : ""}`}
      role="dialog"
      aria-labelledby="info-popover-title"
      tabIndex={-1}
      style={
        sheet
          ? undefined
          : {
              left: pos?.left ?? 0,
              top: pos?.top ?? 0,
              visibility: pos ? "visible" : "hidden",
            }
      }
    >
      {sheet && <div className="sheet-handle" aria-hidden="true" />}
      <header className="info-popover-header">
        <h2 id="info-popover-title">{explanation.title}</h2>
        <button
          type="button"
          className="icon-button"
          aria-label="Close"
          onClick={closeInfo}
        >
          <X size={14} aria-hidden="true" />
        </button>
      </header>
      <div className="info-popover-body">
        {explanation.intro.map((text) => (
          <p key={text}>{text}</p>
        ))}
        {explanation.list && (
          <dl className="info-popover-list">
            {explanation.list.map(({ label, text }) => (
              <div key={label}>
                <dt>{label}</dt>
                <dd>{text}</dd>
              </div>
            ))}
          </dl>
        )}
        {explanation.outro?.map((text) => (
          <p key={text}>{text}</p>
        ))}
      </div>
    </div>
  );

  if (!sheet) return popover;
  return (
    <>
      <div className="sheet-backdrop" aria-hidden="true" onClick={closeInfo} />
      {popover}
    </>
  );
}
