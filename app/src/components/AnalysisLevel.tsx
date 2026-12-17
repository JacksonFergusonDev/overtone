/**
 * A label saying a result came from a weaker analysis than the best Overtone
 * can do, with an (i) button that says what's worse. The best level shows
 * nothing.
 */
import { InfoButton } from "./InfoButton";
import type { DoubleDeckSummary } from "../lib/types";

export type AnalysisLevelName = "reduced" | "basic" | "minimal";

const LABELS: Record<AnalysisLevelName, string> = {
  reduced: "Reduced analysis",
  basic: "Basic analysis",
  minimal: "Minimal analysis",
};

export function AnalysisLevel({ level }: { level: AnalysisLevelName }) {
  return (
    <span className={`analysis-level ${level}`}>
      <span className="analysis-level-name">{LABELS[level]}</span>
      <InfoButton topic={`analysis.${level}`} />
    </span>
  );
}

/** How a Quick Double deck found its drops, or null for a Music
 * Understanding map with Beat This! beats. */
export function deckAnalysisLevel(
  deck: Pick<DoubleDeckSummary, "beats_estimated" | "has_music_map">,
): AnalysisLevelName | null {
  if (deck.beats_estimated) return "minimal";
  if (!deck.has_music_map) return "basic";
  return null;
}
