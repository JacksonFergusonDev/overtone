import { ArrowDown, ArrowUp, X } from "lucide-react";
import { useRef, type KeyboardEvent, type ReactNode } from "react";

/**
 * A card in an ordered list, with buttons to move and remove it. Its title
 * (`.block-title`) also moves it, with Alt and the arrow keys.
 */
export function OrderedRow({
  index,
  count,
  title,
  from,
  onMove,
  onRemove,
  children,
}: {
  index: number;
  count: number;
  title: string;
  /** What the card is taken out of, as in "the block". */
  from: string;
  onMove: (to: number) => void;
  onRemove: () => void;
  children: ReactNode;
}) {
  const row = useRef<HTMLDivElement | null>(null);
  const last = count - 1;
  const move = (to: number) => {
    if (to < 0 || to > last) return;
    const list = row.current?.closest("ol");
    onMove(to);
    // Focus follows the card, so it can be moved on with the next press.
    requestAnimationFrame(() =>
      list
        ?.querySelector<HTMLElement>(`[data-block-row="${to}"] .block-title`)
        ?.focus(),
    );
  };
  const onKeyDown = (event: KeyboardEvent) => {
    if (!event.altKey) return;
    if (event.key !== "ArrowUp" && event.key !== "ArrowDown") return;
    event.preventDefault();
    event.stopPropagation();
    move(index + (event.key === "ArrowUp" ? -1 : 1));
  };
  return (
    <div
      ref={row}
      className="block-track"
      data-block-row={index}
      onKeyDown={onKeyDown}
    >
      {children}
      <span className="block-track-actions">
        <button
          type="button"
          className="icon-button small"
          aria-label={`Move ${title} up`}
          title="Move up"
          disabled={index === 0}
          onClick={() => move(index - 1)}
        >
          <ArrowUp size={14} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-button small"
          aria-label={`Move ${title} down`}
          title="Move down"
          disabled={index === last}
          onClick={() => move(index + 1)}
        >
          <ArrowDown size={14} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-button small"
          aria-label={`Remove ${title}`}
          title={`Remove from ${from}`}
          onClick={onRemove}
        >
          <X size={14} aria-hidden="true" />
        </button>
      </span>
    </div>
  );
}
