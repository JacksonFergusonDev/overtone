import { Plus } from "lucide-react";
import { plural } from "../lib/format";
import { loadBlocks, newBlock, selectBlock, useBlocks } from "../store/blocks";
import { newSetPlan, selectSetPlan } from "../store/setPlans";
import { BlockDetail } from "./blocks/BlockDetail";
import { SetPlanDetail } from "./blocks/SetPlanDetail";
import { InfoButton } from "./InfoButton";

function Items({
  label,
  items,
  selected,
  onSelect,
}: {
  label: string;
  items: readonly { id: number; name: string; count: string }[];
  selected: number | null;
  onSelect: (id: number) => void;
}) {
  return (
    <ul aria-label={label}>
      {items.map(({ id, name, count }) => (
        <li key={id}>
          <button
            type="button"
            className="block-item"
            aria-current={id === selected ? "page" : undefined}
            onClick={() => onSelect(id)}
          >
            <span className="truncate">{name}</span>{" "}
            <span className="dim small num">{count}</span>
          </button>
        </li>
      ))}
    </ul>
  );
}

export function BlocksView() {
  const { blocks, plans, selected, selectedPlan, loaded, error } = useBlocks();
  const block = blocks.find(({ id }) => id === selected);
  const plan = plans.find(({ id }) => id === selectedPlan);
  return (
    <div className="view blocks-view">
      <div className="blocks-list">
        <header className="view-header sets-header">
          <h1 className="view-title">Blocks</h1>
          <InfoButton topic="blocks" />
          <button
            type="button"
            className="btn btn-small"
            disabled={!loaded}
            onClick={() => void newBlock()}
          >
            <Plus size={13} aria-hidden="true" /> New block
          </button>
        </header>
        {error && (
          <p className="error-text" role="alert">
            Couldn't read your blocks: {error}{" "}
            <button
              type="button"
              className="btn btn-small"
              onClick={() => void loadBlocks()}
            >
              Try again
            </button>
          </p>
        )}
        {loaded && blocks.length === 0 && (
          <p className="dim">
            Put two to six tracks that mix well in a block, and use it as a
            building block in your sets.
          </p>
        )}
        <Items
          label="Blocks"
          items={blocks.map(({ id, name, tracks }) => ({
            id,
            name,
            count: plural(tracks.length, "track"),
          }))}
          selected={selected}
          onSelect={selectBlock}
        />
        <header className="blocks-plans-header">
          <h2>Planned sets</h2>
          <button
            type="button"
            className="btn btn-small"
            disabled={!loaded}
            onClick={() => void newSetPlan()}
          >
            <Plus size={13} aria-hidden="true" /> New set
          </button>
        </header>
        {loaded && plans.length === 0 && (
          <p className="dim">Line up your blocks to plan a whole set.</p>
        )}
        <Items
          label="Planned sets"
          items={plans.map(({ id, name, blocks: ids }) => ({
            id,
            name,
            count: plural(ids.length, "block"),
          }))}
          selected={selectedPlan}
          onSelect={selectSetPlan}
        />
      </div>
      {block ? (
        <BlockDetail key={`block:${block.id}`} block={block} />
      ) : plan ? (
        <SetPlanDetail key={`plan:${plan.id}`} plan={plan} />
      ) : (
        <div className="block-detail dim">
          {(blocks.length > 0 || plans.length > 0) &&
            "Choose a block or a planned set to see what's in it."}
        </div>
      )}
    </div>
  );
}
