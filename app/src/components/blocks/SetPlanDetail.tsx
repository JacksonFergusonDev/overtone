import { Plus } from "lucide-react";
import { formatHours, plural, trackTitle } from "../../lib/format";
import type { Block, SetPlan, Track, TrackId } from "../../lib/types";
import { openBlock, useBlocks } from "../../store/blocks";
import { useLibrary } from "../../store/library";
import {
  addToSetPlan,
  deleteSetPlanWithConfirm,
  doneNamingSetPlan,
  moveSetPlanBlock,
  removeSetPlanBlock,
  renameSetPlan,
  saveSetPlanNotes,
} from "../../store/setPlans";
import { NameField, NotesField } from "./Fields";
import { Join } from "./Join";
import { OrderedRow } from "./OrderedRow";

const lengthOf = (tracks: readonly Track[]) =>
  tracks.reduce((sum, track) => sum + (track.properties.duration_ms ?? 0), 0);

function tracksOf(
  block: Block | undefined,
  tracks: ReadonlyMap<TrackId, Track>,
): Track[] {
  return (block?.tracks ?? []).flatMap(
    ({ track_id }) => tracks.get(track_id) ?? [],
  );
}

/** A planned set: its blocks in order, and the mixes from one into the next. */
export function SetPlanDetail({ plan }: { plan: SetPlan }) {
  const tracks = useLibrary((s) => s.tracks);
  const blocks = useBlocks((s) => s.blocks);
  const naming = useBlocks((s) => s.namingPlan === plan.id);
  const parts = plan.blocks.map((id) => {
    const block = blocks.find((other) => other.id === id);
    return { id, block, tracks: tracksOf(block, tracks) };
  });
  const all = parts.flatMap((part) => part.tracks);
  const repeats = all.length - new Set(all.map(({ id }) => id)).size;

  return (
    <div className="block-detail">
      <header className="block-header">
        <NameField
          label="Planned set name"
          name={plan.name}
          naming={naming}
          onNaming={doneNamingSetPlan}
          onRename={(name) => renameSetPlan(plan.id, name)}
        />
        <button
          type="button"
          className="btn btn-small"
          onClick={() => void deleteSetPlanWithConfirm(plan.id)}
        >
          Delete…
        </button>
      </header>
      <NotesField
        field={`plan:${plan.id}`}
        label="Planned set notes"
        placeholder="Notes, such as the venue and your slot"
        value={plan.notes}
        onSave={(notes) => saveSetPlanNotes(plan.id, notes)}
      />
      {parts.length > 0 && (
        <p className="dim small">
          {plural(parts.length, "block")} · {plural(all.length, "track")} ·{" "}
          {formatHours(lengthOf(all))} if you play every track in full
          {repeats > 0 &&
            ` · ${plural(repeats, "repeat")}, left out when you sync`}
        </p>
      )}
      <ol className="block-tracks">
        {parts.map(({ id, block, tracks: own }, index) => {
          const name = block?.name ?? "Unknown block";
          const from = own.at(-1);
          const into = parts.at(index + 1)?.tracks.at(0);
          return (
            <li key={index}>
              <OrderedRow
                index={index}
                count={parts.length}
                title={name}
                from="the set"
                onMove={(to) => moveSetPlanBlock(plan.id, index, to)}
                onRemove={() => removeSetPlanBlock(plan.id, index)}
              >
                <span className="num dim">{index + 1}</span>
                <button
                  type="button"
                  className="block-title wide"
                  title="Open this block (Alt with the up or down arrow moves it)"
                  onClick={() => openBlock(id)}
                >
                  <strong className="truncate">{name}</strong>
                  <span className="dim small plan-tracks">
                    {own.length > 0
                      ? own.map((track) => trackTitle(track)).join(" → ")
                      : "No tracks yet"}
                  </span>
                </button>
                <span className="num dim block-duration">
                  {formatHours(lengthOf(own))}
                </span>
              </OrderedRow>
              {from && into && <Join a={from} b={into} />}
            </li>
          );
        })}
      </ol>
      <section className="block-picker" aria-labelledby="plan-picker-heading">
        <h2 id="plan-picker-heading">Add a block</h2>
        {blocks.length === 0 ? (
          <p className="dim">
            Make a block first. A set is made of the blocks you choose here.
          </p>
        ) : (
          <ul className="block-candidates">
            {blocks.map(({ id, name, tracks: entries }) => (
              <li key={id}>
                <button
                  type="button"
                  className="block-candidate plan-candidate"
                  aria-label={`Add ${name}`}
                  onClick={() => addToSetPlan(plan.id, id)}
                >
                  <Plus size={14} aria-hidden="true" />
                  <span className="truncate">{name}</span>
                  <span className="dim small num">
                    {plural(entries.length, "track")}
                  </span>
                </button>
              </li>
            ))}
          </ul>
        )}
      </section>
    </div>
  );
}
