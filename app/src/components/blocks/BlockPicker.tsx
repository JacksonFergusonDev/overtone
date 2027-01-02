import { useMemo, type ReactNode } from "react";
import { formatBpm, formatKey, trackTitle } from "../../lib/format";
import { rankDeckBCandidates } from "../../lib/quickDouble";
import type { Block, Track } from "../../lib/types";
import { transitionsBetween, useBlocks } from "../../store/blocks";
import { useEnergy } from "../../store/energy";
import { useLibrary } from "../../store/library";
import { Score } from "./Score";

/**
 * Blocks to choose from, those whose first track best follows `last` first.
 * A mix the DJ has practiced goes ahead of any score.
 */
export function BlockPicker({
  blocks,
  last,
  icon,
  label,
  note,
  onChoose,
}: {
  blocks: readonly Block[];
  last: Track | undefined;
  icon: ReactNode;
  /** The button's name, from the block's. */
  label: (name: string) => string;
  /** Something to say about a block, such as that it's already used. */
  note?: (block: Block) => string | null;
  onChoose: (block: Block) => void;
}) {
  const { tracks, music } = useLibrary();
  const transitions = useBlocks((s) => s.transitions);
  const levels = useEnergy((s) => s.levels);
  const rows = useMemo(() => {
    const firsts = new Set(
      blocks.flatMap((block) => block.tracks.at(0)?.track_id ?? []),
    );
    const scores = new Map(
      last
        ? rankDeckBCandidates(last, tracks, [...firsts], music, {
            harmonicOnly: false,
            withinSixPct: false,
            query: "",
          }).map(({ track, score }) => [track.id, score])
        : [],
    );
    return blocks
      .map((block) => {
        const first = tracks.get(block.tracks.at(0)?.track_id ?? -1);
        const practiced =
          last !== undefined &&
          first !== undefined &&
          transitionsBetween(transitions, last.id, first.id).some(
            (saved) => saved.practiced,
          );
        return {
          block,
          first,
          practiced,
          score: first ? (scores.get(first.id) ?? null) : null,
        };
      })
      .sort(
        (a, b) =>
          Number(b.practiced) - Number(a.practiced) ||
          (b.score ?? -1) - (a.score ?? -1),
      );
  }, [blocks, last, tracks, music, transitions]);

  return (
    <ul className="block-candidates">
      {rows.map(({ block, first, practiced, score }) => {
        const level = first && levels.get(first.id);
        const facts = [practiced ? "Practiced" : null, note?.(block)];
        return (
          <li key={block.id}>
            <button
              type="button"
              className="block-candidate"
              aria-label={label(block.name)}
              onClick={() => onChoose(block)}
            >
              {icon}
              <Score score={score} />
              <span className="truncate">
                {block.name}{" "}
                <span className="dim small">
                  {facts.filter(Boolean).join(" · ")}
                </span>
              </span>
              <span className="truncate dim">
                {first ? `Starts with ${trackTitle(first)}` : "No tracks yet"}
              </span>
              <span className="num dim energy-level" title="Energy">
                {level ? `E${level}` : ""}
              </span>
              <span className="num">
                {first ? formatBpm(first.key_bpm.bpm) : ""}
              </span>
              <span className="num">
                {first ? formatKey(first.key_bpm) : ""}
              </span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}
