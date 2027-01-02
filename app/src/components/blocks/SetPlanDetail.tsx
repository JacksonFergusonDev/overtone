import { Plus } from "lucide-react";
import { useMemo } from "react";
import { energyTimeline } from "../../lib/energy";
import { formatHours, plural, trackTitle } from "../../lib/format";
import type { Block, SetPlan, Track, TrackId } from "../../lib/types";
import { openBlock, plannedTracks, useBlocks } from "../../store/blocks";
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
import { BlockPicker } from "./BlockPicker";
import { EnergyChart } from "./EnergyChart";
import { NameField, NotesField } from "./Fields";
import { Join } from "./Join";
import { OrderedRow } from "./OrderedRow";

const NOTHING = new Map<never, never>();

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
  const transitions = useBlocks((s) => s.transitions);
  const planned = useMemo(
    () =>
      plannedTracks(
        plan.blocks.flatMap(
          (id) => blocks.find((block) => block.id === id)?.tracks ?? [],
        ),
        tracks,
        transitions,
      ),
    [plan.blocks, blocks, tracks, transitions],
  );
  const parts = plan.blocks.map((id) => {
    const block = blocks.find((other) => other.id === id);
    return { id, block, tracks: tracksOf(block, tracks) };
  });
  // How long each track plays depends on the transitions around it.
  const played = energyTimeline(planned, NOTHING, NOTHING).parts;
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
          {plural(parts.length, "block")} · {plural(all.length, "track")}
          {repeats > 0 &&
            ` · ${plural(repeats, "repeat")}, left out when you sync`}
        </p>
      )}
      <EnergyChart
        tracks={planned}
        groups={parts.map(({ block, tracks: own }) => ({
          name: block?.name ?? "Unknown block",
          count: own.length,
        }))}
      />
      <ol className="block-tracks">
        {parts.map(({ id, block, tracks: own }, index) => {
          const name = block?.name ?? "Unknown block";
          const first = parts
            .slice(0, index)
            .reduce((sum, part) => sum + part.tracks.length, 0);
          const seconds = played
            .slice(first, first + own.length)
            .reduce((sum, { start, end }) => sum + end - start, 0);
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
                  {formatHours(seconds * 1000)}
                </span>
              </OrderedRow>
              {from && into && (
                <Join
                  a={from}
                  b={into}
                  origin={{ kind: "plan", id: plan.id }}
                />
              )}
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
          <BlockPicker
            blocks={blocks}
            last={all.at(-1)}
            icon={<Plus size={14} aria-hidden="true" />}
            label={(name) => `Add ${name}`}
            note={({ id }) => (plan.blocks.includes(id) ? "In this set" : null)}
            onChoose={({ id }) => addToSetPlan(plan.id, id)}
          />
        )}
      </section>
    </div>
  );
}
