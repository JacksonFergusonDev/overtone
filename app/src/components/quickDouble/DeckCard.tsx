import { useState, type MouseEvent } from "react";
import { formatBpm, formatClock, trackTitle } from "../../lib/format";
import { bassDeck, formatStretchPct } from "../../lib/quickDouble";
import type {
  DeckSide,
  DoubleDeckSummary,
  DoublePlan,
  DoubleTransitionConfig,
  Track,
} from "../../lib/types";
import { openTracksInQuickDouble } from "../../store/actions";
import { openContextMenu } from "../../store/contextMenu";
import {
  flipBassOwner,
  replaceQuickDoubleDeck,
  selectDeckAnchor,
  setBassOwner,
  swapDoubleDecks,
  toggleDeckSolo,
} from "../../store/quickDouble";
import { notify } from "../../store/toasts";
import {
  draggedTrackIds,
  TRACK_DRAG_TYPE,
  useTrackDrag,
} from "../../store/trackDrag";
import { openTrackInspect } from "../../store/ui";
import { AnalysisLevel, deckAnalysisLevel } from "../AnalysisLevel";
import { DropLockedWaveform } from "./DropLockedWaveform";
import { PointOverview } from "./PointOverview";

export function DeckCard({
  side,
  track,
  deck,
  plan,
  transition,
  bassOwner,
  solo,
}: {
  side: DeckSide;
  track: Track | undefined;
  deck: DoubleDeckSummary;
  plan: DoublePlan;
  transition: DoubleTransitionConfig;
  bassOwner: DeckSide;
  solo: DeckSide | null;
}) {
  const ownsBass = bassDeck(transition, bassOwner) === side;
  const isSolo = solo === side;
  const muted = solo !== null && solo !== side;
  const level = deckAnalysisLevel(deck);
  const camelot =
    side === "a" ? plan.compatibility.camelot_a : plan.compatibility.camelot_b;
  const folded =
    plan.compatibility.octave_factor === 1
      ? ""
      : ` ×${plan.compatibility.octave_factor}`;
  const bpmLabel =
    side === "a"
      ? `${formatBpm(deck.bpm)} BPM`
      : `${formatBpm(deck.bpm)}${folded} → ${formatBpm(plan.deck_a.bpm)}`;
  // Kept off the row, so that it stays one line and both decks fit.
  const loudness = `Drop loudness ${deck.drop_lufs.toFixed(1)} LUFS, trimmed ${deck.trim_db >= 0 ? "+" : ""}${deck.trim_db.toFixed(1)} dB toward -12.0 LUFS`;

  const [htmlDropOver, setHtmlDropOver] = useState(false);
  const nativeDropOver = useTrackDrag((s) => s.overDoubleDeck === side);
  const draggedIds = useTrackDrag((s) => s.ids);
  const isDropOver = htmlDropOver || nativeDropOver;
  const draggedCount = draggedIds?.length ?? 1;

  const onDeckContextMenu = (event: MouseEvent) => {
    event.preventDefault();
    event.stopPropagation();
    const label = side.toUpperCase();
    openContextMenu(event.clientX, event.clientY, [
      {
        label: "Swap Deck A ↔ B",
        onSelect: () => swapDoubleDecks(),
      },
      {
        label: isSolo ? `Unsolo Deck ${label}` : `Solo Deck ${label}`,
        shortcut: label,
        onSelect: () => toggleDeckSolo(side),
      },
      {
        label: ownsBass
          ? `Give Bass to Deck ${side === "a" ? "B" : "A"}`
          : `Give Bass to Deck ${label}`,
        shortcut: "X",
        onSelect: () => flipBassOwner(),
      },
      { type: "separator" },
      {
        label: "Inspect Track",
        onSelect: () => openTrackInspect(deck.track_id),
      },
    ]);
  };

  return (
    <section
      className={`qd-deck${ownsBass ? " owns-bass" : ""}${muted ? " is-muted" : ""}${isDropOver ? " drop-target" : ""}`}
      data-double-deck={side}
      aria-label={`Deck ${side.toUpperCase()}`}
      onContextMenu={onDeckContextMenu}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) return;
        const count = useTrackDrag.getState().ids?.length ?? 1;
        if (count > 2) return;
        event.preventDefault();
        event.dataTransfer.dropEffect = "copy";
        setHtmlDropOver(true);
      }}
      onDragLeave={(event) => {
        if (!event.currentTarget.contains(event.relatedTarget as Node | null)) {
          setHtmlDropOver(false);
        }
      }}
      onDrop={(event) => {
        setHtmlDropOver(false);
        if (!event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) return;
        event.preventDefault();
        const ids = draggedTrackIds(event.dataTransfer);
        if (!ids || ids.length === 0) return;
        if (ids.length === 1) {
          replaceQuickDoubleDeck(side, ids[0]);
        } else if (ids.length === 2) {
          openTracksInQuickDouble(ids);
        } else {
          notify("Quick Double accepts at most two tracks.");
        }
      }}
    >
      {isDropOver && (
        <div className="qd-deck-drop-overlay" aria-live="polite">
          <span>
            {draggedCount === 2
              ? "Drop to load Deck A + B"
              : `Drop to replace Deck ${side.toUpperCase()}`}
          </span>
        </div>
      )}
      <div className="qd-deck-head">
        <span className={`qd-deck-badge deck-${side}`}>
          {side.toUpperCase()}
        </span>
        <div className="qd-deck-meta truncate">
          <span
            className="qd-deck-title truncate"
            title={track ? trackTitle(track) : ""}
          >
            {track ? trackTitle(track) : `Track #${deck.track_id}`}
          </span>
          {track?.tags.artist && (
            <span className="dim truncate"> · {track.tags.artist}</span>
          )}
        </div>
        <div className="qd-deck-facts num">
          <span
            className="qd-fact"
            title={
              side === "a"
                ? loudness
                : `Tempo ${formatStretchPct(plan.compatibility.stretch_pct)}. ${loudness}`
            }
          >
            {bpmLabel}
          </span>
          {camelot && <span className="qd-key-pill">{camelot}</span>}
          <span className="visually-hidden">{loudness}</span>
          {level && <AnalysisLevel level={level} />}
        </div>
        <div className="qd-deck-controls">
          <select
            aria-label={`Deck ${side.toUpperCase()} anchor`}
            className="qd-select"
            value={deck.selected_anchor_id}
            onChange={(e) => selectDeckAnchor(side, e.target.value)}
          >
            {deck.anchors.map((a) => (
              <option key={a.id} value={a.id}>
                {a.label}
                {a.kind === "downbeat" ? ", guessed" : ""} (
                {formatClock(a.snapped_sec)})
              </option>
            ))}
          </select>
          <button
            type="button"
            className={`chip qd-bass-btn${ownsBass ? " active" : ""}`}
            aria-pressed={ownsBass}
            title="Give this deck 100% Low band in the mix (X swaps bass owner)"
            onClick={() => {
              if (!ownsBass) setBassOwner(side);
            }}
          >
            Bass
          </button>
          <button
            type="button"
            className={`chip qd-solo-btn${isSolo ? " active" : ""}`}
            aria-pressed={isSolo}
            title={`Solo Deck ${side.toUpperCase()} (${side.toUpperCase()})`}
            onClick={() => toggleDeckSolo(side)}
          >
            Solo
          </button>
        </div>
      </div>
      <DropLockedWaveform
        side={side}
        plan={plan}
        deck={deck}
        transition={transition}
        bassOwner={bassOwner}
        solo={solo}
        muted={muted}
        ownsBass={ownsBass}
      />
      <PointOverview
        side={side}
        plan={plan}
        deck={deck}
        transition={transition}
      />
    </section>
  );
}
