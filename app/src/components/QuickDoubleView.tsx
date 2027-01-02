import {
  AlertTriangle,
  ArrowUpDown,
  ChevronDown,
  ChevronUp,
  Pause,
  Play,
  RotateCcw,
  SlidersHorizontal,
} from "lucide-react";
import { useMemo, useState } from "react";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { isAndroid } from "../lib/platform";
import { bars, formatClock, trackTitle } from "../lib/format";
import {
  TRANSITION_PRESET_DESCRIPTIONS,
  TRANSITION_PRESET_LABELS,
  TRANSITION_PRESET_GROUPS,
  formatStretchPct,
  isTransitionCustomized,
} from "../lib/quickDouble";
import type { DoubleTransitionPreset } from "../lib/types";
import { useLibrary } from "../store/library";
import {
  jumpDoublePreRoll,
  nudgeDeckB,
  resetDeckBBars,
  resetDeckBNudge,
  setDoublePostDropBars,
  setDoubleSheetOpen,
  setDoubleStretchMode,
  setTransitionPreset,
  shiftDeckBBars,
  swapDoubleDecks,
  toggleDeck,
  toggleDoublePlay,
  toggleTune,
  toggleVocalDucking,
  useQuickDouble,
} from "../store/quickDouble";
import { useUi } from "../store/ui";
import { InfoButton } from "./InfoButton";
import { QuickDoubleIcon } from "./icons";
import { CandidateList } from "./quickDouble/CandidateList";
import { DeckAPicker } from "./quickDouble/DeckAPicker";
import { DeckCard, DeckControls, DeckFacts } from "./quickDouble/DeckCard";
import { DeckStepper } from "./quickDouble/DeckStepper";
import { DeckView } from "./quickDouble/DeckView";
import { TransitionFineTune } from "./quickDouble/TransitionFineTune";
import { useQuickDoubleHotkeys } from "./quickDouble/useQuickDoubleHotkeys";
import { SaveDoubleButtons } from "./quickDouble/SaveDoubleButtons";
import { StrobeLoader } from "./StrobeLoader";

/**
 * Where the full layout and the deck view don't both fit: the header wraps and
 * the transport takes more rows in a narrower window. Measured in the browser.
 */
const SHORT_FOR_DECK =
  "(max-height: 794px), (max-width: 1159px) and (max-height: 854px), (max-width: 1100px) and (max-height: 946px)";

function QuickDoubleClock({
  dropTimelineSec,
  barDurationSec,
  duration,
}: {
  dropTimelineSec: number;
  barDurationSec: number;
  duration: number;
}) {
  const position = useQuickDouble((s) => s.position);
  const relativeBarLabel = useMemo(() => {
    if (barDurationSec <= 0) return "";
    const rel = (position - dropTimelineSec) / barDurationSec;
    if (rel < -0.05) {
      return `${Math.floor(rel)} bars`;
    }
    return `Bar ${Math.floor(rel) + 1}`;
  }, [dropTimelineSec, barDurationSec, position]);

  return (
    <span className="qd-clock num">
      <strong>{relativeBarLabel}</strong>
      <span className="qd-clock-time">
        {" "}
        · {formatClock(position)} / {formatClock(duration)}
      </span>
    </span>
  );
}

export function QuickDoubleView() {
  const view = useUi((s) => s.view);
  const active = view === "double";

  const tracks = useLibrary((s) => s.tracks);
  const order = useLibrary((s) => s.order);
  const music = useLibrary((s) => s.music);
  const vibes = useLibrary((s) => s.vibes);

  const trackAId = useQuickDouble((s) => s.trackAId);
  const trackBId = useQuickDouble((s) => s.trackBId);
  const plan = useQuickDouble((s) => s.plan);
  const loading = useQuickDouble((s) => s.loading);
  const playing = useQuickDouble((s) => s.playing);
  const duration = useQuickDouble((s) => s.duration);
  const transition = useQuickDouble((s) => s.transition);
  const bassOwner = useQuickDouble((s) => s.bassOwner);
  const solo = useQuickDouble((s) => s.solo);
  const stretchMode = useQuickDouble((s) => s.stretchMode);
  const postDropBars = useQuickDouble((s) => s.postDropBars);
  const barOffsetB = useQuickDouble((s) => s.barOffsetB);
  const nudgeMs = useQuickDouble((s) => s.nudgeMs);
  const error = useQuickDouble((s) => s.error);
  const filters = useQuickDouble((s) => s.filters);
  const sheetOpen = useQuickDouble((s) => s.sheetOpen);
  // On a phone the controls fold into a sheet under the candidate list.
  const phone = useMediaQuery(PHONE_LAYOUT);

  const tuneOpen = useQuickDouble((s) => s.tuneOpen);
  const deckOpen = useQuickDouble((s) => s.deckOpen);
  const deckFailure = useQuickDouble((s) => s.deckFailure);
  const withoutStatus = useQuickDouble((s) => s.withoutStatus);
  const modal = useUi((s) => s.modal);
  // Not offered on a phone, where it has no room.
  const deckOffered = !phone && !isAndroid();
  const deckShown = deckOffered && deckOpen && plan !== null;
  // With the deck open in a short window, everything else folds up.
  const short = useMediaQuery(SHORT_FOR_DECK);
  const compact = short && deckShown && deckFailure === null;

  const customized = useMemo(
    () => isTransitionCustomized(transition),
    [transition],
  );

  useQuickDoubleHotkeys(active);

  const trackA = trackAId !== null ? tracks.get(trackAId) : undefined;
  const trackB = trackBId !== null ? tracks.get(trackBId) : undefined;
  const [candidateLimit, setCandidateLimit] = useState(150);

  const resolvedBpmA =
    trackA && plan && plan.deck_a.track_id === trackA.id
      ? plan.deck_a.bpm
      : null;

  const comp = plan?.compatibility;

  const headerActions = plan && (
    <div className="qd-header-actions">
      <button
        type="button"
        className="btn btn-small"
        title="Swap Deck A and Deck B"
        onClick={() => swapDoubleDecks()}
        disabled={loading}
      >
        <ArrowUpDown size={13} aria-hidden="true" /> Swap A ↔ B
      </button>
      {!isAndroid() && <SaveDoubleButtons disabled={loading} />}
    </div>
  );

  const pairSummary = (
    <>
      {comp && (
        <div className="qd-compat-strip" aria-label="Pair compatibility">
          <span
            className={`qd-badge ${
              comp.score >= 75 ? "ok" : comp.score >= 50 ? "warn" : "danger"
            } num`}
            title="Technical transition compatibility score (tempo, key, vocal overlap, and grid stability)"
          >
            Match {comp.score}
          </span>
          <span
            className={`qd-badge ${
              comp.harmonic === true
                ? "ok"
                : comp.harmonic === false
                  ? "danger"
                  : "neutral"
            }`}
          >
            {comp.same_key
              ? `Same key (${comp.camelot_a})`
              : comp.harmonic === true
                ? `Harmonic (${comp.camelot_a} → ${comp.camelot_b})`
                : comp.harmonic === false
                  ? `Key clash (${comp.camelot_a} vs ${comp.camelot_b})`
                  : "Key unknown"}
          </span>
          <span
            className={`qd-badge num ${comp.stretch_warning ? "warn" : "neutral"}`}
            title={
              comp.stretch_warning
                ? "Tempo stretch exceeds 6%: check transients and vocals by ear"
                : "Tempo change applied to Deck B"
            }
          >
            Stretch {formatStretchPct(comp.stretch_pct)}
          </span>
          {comp.vocal_clash_bars > 0 && (
            <span
              className="qd-badge danger"
              title="Both decks have active vocals simultaneously during the shaded bars"
            >
              <AlertTriangle size={12} aria-hidden="true" /> Vocal clash (
              {bars(comp.vocal_clash_bars)})
            </span>
          )}
          {(comp.grid_review_a ||
            comp.grid_review_b ||
            comp.variable_tempo_a ||
            comp.variable_tempo_b) && (
            <span
              className="qd-badge warn"
              title="One or both tracks have a flagged or drifting beat grid; nudge with , and . if kicks drift"
            >
              <AlertTriangle size={12} aria-hidden="true" />{" "}
              {comp.variable_tempo_a || comp.variable_tempo_b
                ? "Tempo moves"
                : "Check grid"}
            </span>
          )}
        </div>
      )}
      {!compact && headerActions}
    </>
  );

  const jumpGroup = plan && (
    <div className="qd-transport-group">
      <button
        type="button"
        className="btn btn-primary qd-play-btn"
        aria-label={playing ? "Pause Quick Double" : "Play Quick Double"}
        title="Play or pause (Space)"
        onClick={() => toggleDoublePlay()}
      >
        {playing ? (
          <Pause size={14} aria-hidden="true" />
        ) : (
          <Play size={14} aria-hidden="true" />
        )}
        {playing ? "Pause" : "Play"}
      </button>
      <button
        type="button"
        className="chip"
        title="Jump 16 bars before the drop (Shift+R)"
        onClick={() => jumpDoublePreRoll(16)}
      >
        -16b
      </button>
      <button
        type="button"
        className="chip"
        title="Jump 8 bars before the drop (R)"
        onClick={() => jumpDoublePreRoll(8)}
      >
        -8b
      </button>
      <button
        type="button"
        className="chip"
        title="Jump straight to the aligned drop downbeat (0)"
        onClick={() => jumpDoublePreRoll(0)}
      >
        Drop
      </button>
      <QuickDoubleClock
        dropTimelineSec={plan.drop_timeline_sec}
        barDurationSec={plan.bar_duration_sec}
        duration={duration}
      />
    </div>
  );

  const duckButton = (
    <button
      type="button"
      className="chip qd-vocal-duck-btn"
      aria-pressed={transition.vocal_ducking}
      title="Automatically duck the non-bass-owner's Mids by -3.5 dB when both decks have active vocals"
      onClick={() => toggleVocalDucking()}
    >
      Vocal Duck
    </button>
  );

  const tuneButton = (
    <button
      type="button"
      className="chip qd-tune-btn"
      aria-expanded={tuneOpen}
      aria-controls={compact ? "qd-tune-drawer" : "qd-fine-tune"}
      title="Toggle Fine-Tune transition parameters (T)"
      onClick={toggleTune}
    >
      <SlidersHorizontal size={12} aria-hidden="true" />
      Tune
      {customized && (
        <span
          className="qd-tune-dot"
          aria-label="Customized from preset defaults"
        />
      )}
    </button>
  );

  const deckButton = deckOffered && (
    <button
      type="button"
      className="chip"
      aria-pressed={deckOpen}
      title="Show the decks and mixer as the transition moves them (V)"
      onClick={toggleDeck}
    >
      Deck
    </button>
  );

  const tempoGroup = (
    <div className="qd-transport-group">
      <button
        type="button"
        className="chip"
        aria-pressed={stretchMode === "master_tempo"}
        title="Toggle pitch-preserving Master Tempo vs. turntable Repitch (M)"
        onClick={() =>
          setDoubleStretchMode(
            stretchMode === "master_tempo" ? "repitch" : "master_tempo",
          )
        }
      >
        {stretchMode === "master_tempo" ? "Master Tempo" : "Repitch"}
      </button>
      <button
        type="button"
        className="chip"
        aria-pressed={postDropBars === 48}
        title="Switch post-drop audition window between 32 and 48 bars"
        onClick={() => setDoublePostDropBars(postDropBars === 32 ? 48 : 32)}
      >
        {postDropBars}b window
      </button>
    </div>
  );

  const alignGroup = plan && (
    <div
      className="qd-transport-group num"
      role="group"
      aria-label="Phrase and kick alignment"
    >
      <span className="qd-nudge-cluster">
        <button
          type="button"
          className="chip"
          title="Shift Deck B earlier by 4 bars (Shift+[)"
          onClick={() => shiftDeckBBars(-4)}
        >
          -4b
        </button>
        <button
          type="button"
          className="chip"
          title="Shift Deck B earlier by 1 bar ([)"
          onClick={() => shiftDeckBBars(-1)}
        >
          -1b
        </button>
        <button
          type="button"
          className="chip qd-readout"
          title="Reset Deck B bar phrase offset to 0"
          onClick={() => resetDeckBBars()}
        >
          {barOffsetB > 0 ? `+${barOffsetB}` : barOffsetB}b
        </button>
        <button
          type="button"
          className="chip"
          title="Shift Deck B later by 1 bar (])"
          onClick={() => shiftDeckBBars(1)}
        >
          +1b
        </button>
        <button
          type="button"
          className="chip"
          title="Shift Deck B later by 4 bars (Shift+])"
          onClick={() => shiftDeckBBars(4)}
        >
          +4b
        </button>
      </span>

      <span className="qd-nudge-cluster">
        <button
          type="button"
          className="chip"
          title="Nudge Deck B 5 ms earlier (, · Shift+, for 1 ms)"
          onClick={() => nudgeDeckB(-5)}
        >
          -5ms
        </button>
        <button
          type="button"
          className="chip qd-readout"
          title={`Auto kick-transient offset: ${plan.auto_micro_offset_ms >= 0 ? "+" : ""}${plan.auto_micro_offset_ms.toFixed(1)} ms. Click to reset.`}
          onClick={() => resetDeckBNudge()}
        >
          {nudgeMs >= 0 ? "+" : ""}
          {nudgeMs.toFixed(1)}ms
          {Math.abs(nudgeMs - plan.auto_micro_offset_ms) > 0.15 && (
            <RotateCcw size={10} aria-hidden="true" />
          )}
        </button>
        <button
          type="button"
          className="chip"
          title="Nudge Deck B 5 ms later (. · Shift+. for 1 ms)"
          onClick={() => nudgeDeckB(5)}
        >
          +5ms
        </button>
      </span>
    </div>
  );

  const presetSelect = (
    <select
      className="qd-select qd-preset-select"
      aria-label="Transition preset"
      value={transition.preset}
      title={`${TRANSITION_PRESET_DESCRIPTIONS[transition.preset]} (E cycles)`}
      onChange={(event) =>
        setTransitionPreset(event.target.value as DoubleTransitionPreset)
      }
    >
      {TRANSITION_PRESET_GROUPS.map((group) => (
        <optgroup key={group.label} label={group.label}>
          {group.presets.map((preset) => (
            <option key={preset} value={preset}>
              {TRANSITION_PRESET_LABELS[preset]}
            </option>
          ))}
        </optgroup>
      ))}
    </select>
  );

  // Tune and Deck keep their place in both layouts, so the button you press
  // keeps the focus when the layout folds up.
  const presetGroup = (
    <div
      className={`qd-transport-group${compact ? "" : " qd-preset-group"}`}
      role="group"
      aria-label="Transition preset"
    >
      {compact
        ? presetSelect
        : TRANSITION_PRESET_GROUPS.map((group) => (
            <div
              key={group.label}
              className="qd-preset-family"
              role="group"
              aria-label={`${group.label} transitions`}
            >
              <span className="qd-tune-label" aria-hidden="true">
                {group.label}
              </span>
              {group.presets.map((preset) => (
                <button
                  key={preset}
                  type="button"
                  className="chip"
                  aria-pressed={transition.preset === preset}
                  title={`${TRANSITION_PRESET_DESCRIPTIONS[preset]} (E cycles)`}
                  onClick={() => setTransitionPreset(preset)}
                >
                  {TRANSITION_PRESET_LABELS[preset]}
                </button>
              ))}
            </div>
          ))}
      {!compact && duckButton}
      {tuneButton}
      {deckButton}
    </div>
  );

  // What the compact layout has no room for, reached through Tune.
  const moreInTune = plan && (
    <div
      className="qd-tune-more"
      role="group"
      aria-label="More Quick Double controls"
    >
      {(["a", "b"] as const).map((side) => {
        const deck = side === "a" ? plan.deck_a : plan.deck_b;
        return (
          <div
            key={side}
            className="qd-tune-deck"
            role="group"
            aria-label={`Deck ${side.toUpperCase()} settings`}
          >
            <span className="qd-tune-label">Deck {side.toUpperCase()}</span>
            <DeckControls
              side={side}
              deck={deck}
              ownsBass={bassOwner === side}
              solo={solo}
            />
            <DeckFacts side={side} deck={deck} plan={plan} />
          </div>
        );
      })}
      {duckButton}
      {tempoGroup}
      {alignGroup}
      {headerActions}
    </div>
  );

  const controls = plan && (
    <>
      <div className={`qd-decks${loading ? " is-loading" : ""}`}>
        {(["a", "b"] as const).map((side) => (
          <DeckCard
            key={side}
            side={side}
            track={side === "a" ? trackA : trackB}
            deck={side === "a" ? plan.deck_a : plan.deck_b}
            plan={plan}
            transition={transition}
            bassOwner={bassOwner}
            solo={solo}
            compact={compact}
          />
        ))}
      </div>

      <div
        className="qd-transport"
        role="toolbar"
        aria-label="Quick Double controls"
      >
        {jumpGroup}
        {presetGroup}
        {!compact && tempoGroup}
        {!compact && alignGroup}
      </div>

      {tuneOpen &&
        (compact ? (
          // Over the deck, so the waveforms and transport stay in view.
          <div id="qd-tune-drawer" className="qd-tune-drawer">
            <div className="qd-tune-sheet">
              {moreInTune}
              <TransitionFineTune
                transition={transition}
                customized={customized}
              />
            </div>
          </div>
        ) : (
          <TransitionFineTune transition={transition} customized={customized} />
        ))}
    </>
  );

  return (
    <div className={`view qd-view${compact ? " compact" : ""}`}>
      <header className="view-header qd-header">
        <h1 className="view-title">
          <QuickDoubleIcon size={16} aria-hidden="true" /> Quick Double
        </h1>
        <InfoButton topic="quickDouble" />
        {!phone && pairSummary}
      </header>

      {/* Always here, so a move put back is announced as the deck closes. */}
      <span className="visually-hidden" role="status">
        {withoutStatus}
      </span>

      {error && (
        <p className="error qd-banner" role="alert">
          {error}
        </p>
      )}

      {!plan && !loading && (
        <DeckAPicker
          tracks={tracks}
          order={order}
          phone={phone}
          candidateLimit={candidateLimit}
          onShowMore={() => setCandidateLimit((n) => n + 150)}
        />
      )}

      {loading && !plan && (
        <div className="qd-empty" role="status">
          <StrobeLoader size={28} className="qd-loading-strobe" />
          <p className="dim">
            Aligning drops, time-stretching Deck B, and locking kick transients…
          </p>
        </div>
      )}

      {plan && !phone && controls}

      {deckShown && deckFailure === null && <DeckStepper />}
      {deckShown && <DeckView active={active && modal === null} />}

      {/* Hidden, not removed, so its scroll and J and K keys carry on. */}
      {trackA && (
        <div className="qd-lower" hidden={deckShown && deckFailure === null}>
          <CandidateList
            trackA={trackA}
            trackAId={trackAId}
            trackBId={trackBId}
            tracks={tracks}
            order={order}
            music={music}
            vibes={vibes}
            filters={filters}
            resolvedBpmA={resolvedBpmA}
            loading={loading}
            candidateLimit={candidateLimit}
            onShowMore={() => setCandidateLimit((n) => n + 150)}
          />
        </div>
      )}

      {plan && phone && (
        <section
          className={`qd-sheet${sheetOpen ? " open" : ""}`}
          aria-label="Quick Double controls sheet"
        >
          <div className="qd-sheet-bar">
            <button
              type="button"
              className="btn btn-primary qd-sheet-play"
              aria-label={playing ? "Pause Quick Double" : "Play Quick Double"}
              onClick={() => toggleDoublePlay()}
            >
              {playing ? (
                <Pause size={16} aria-hidden="true" />
              ) : (
                <Play size={16} aria-hidden="true" />
              )}
            </button>
            <button
              type="button"
              className="qd-sheet-toggle"
              aria-expanded={sheetOpen}
              aria-controls="qd-sheet-body"
              title={sheetOpen ? "Hide the controls" : "Show the controls"}
              onClick={() => setDoubleSheetOpen(!sheetOpen)}
            >
              <span className="qd-sheet-titles truncate">
                {trackA ? trackTitle(trackA) : "Deck A"}
                <span className="dim"> × </span>
                {trackB ? trackTitle(trackB) : "Deck B"}
              </span>
              <span className="qd-sheet-facts dim small num truncate">
                {comp && `Match ${comp.score} · `}
                {comp && `${formatStretchPct(comp.stretch_pct)} · `}
                {stretchMode === "master_tempo" ? "Master Tempo" : "Repitch"}
                {" · "}
                {TRANSITION_PRESET_LABELS[transition.preset]}
              </span>
              {sheetOpen ? (
                <ChevronDown size={18} aria-hidden="true" className="dim" />
              ) : (
                <ChevronUp size={18} aria-hidden="true" className="dim" />
              )}
            </button>
          </div>
          <div id="qd-sheet-body" className="qd-sheet-body" hidden={!sheetOpen}>
            <div className="qd-sheet-summary">{pairSummary}</div>
            {controls}
          </div>
        </section>
      )}
    </div>
  );
}
