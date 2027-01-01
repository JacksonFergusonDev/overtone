import {
  ArrowDown,
  ArrowUp,
  Check,
  Plus,
  Search,
  Trash2,
  X,
} from "lucide-react";
import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
} from "react";
import { errorMessage } from "../lib/backend";
import {
  formatBpm,
  formatDuration,
  formatKey,
  plural,
  trackTitle,
} from "../lib/format";
import {
  checkCamelotCompatibility,
  foldTempo,
  formatStretchPct,
  rankDeckBCandidates,
  STRETCH_WARNING_PCT,
  TRANSITION_PRESET_LABELS,
} from "../lib/quickDouble";
import type {
  Block,
  BlockTrack,
  SavedTransition,
  Track,
  TrackId,
} from "../lib/types";
import { openTracksInQuickDouble } from "../store/actions";
import {
  addToBlock,
  annotateTransition,
  chooseTransition,
  deleteBlockWithConfirm,
  deleteTransitionWithConfirm,
  doneNaming,
  loadBlocks,
  moveBlockTrack,
  newBlock,
  openTransition,
  removeBlockTrack,
  renameBlock,
  saveBlockNotes,
  selectBlock,
  transitionsBetween,
  useBlocks,
} from "../store/blocks";
import { dropDraft, setDraft, useDraft } from "../store/drafts";
import { useLibrary } from "../store/library";
import { playTrack } from "../store/player";
import { QuickDoubleIcon } from "./icons";
import { InfoButton } from "./InfoButton";

/** How many tracks the picker lists. Typing narrows it down. */
const PICKER_LIMIT = 8;

/** Text that saves when you leave the field. Escape puts the saved text back. */
function NotesField({
  field,
  label,
  placeholder,
  value,
  onSave,
}: {
  field: string;
  label: string;
  placeholder: string;
  value: string;
  onSave: (text: string) => Promise<boolean>;
}) {
  const draft = useDraft(field);
  const save = async () => {
    if (draft === undefined) return;
    if (draft.trim() === value || (await onSave(draft))) dropDraft(field);
  };
  return (
    <textarea
      rows={1}
      className="block-notes"
      aria-label={label}
      placeholder={placeholder}
      value={draft ?? value}
      onChange={(event) => setDraft(field, event.target.value)}
      onBlur={() => void save()}
      onKeyDown={(event) => {
        if (event.key !== "Escape") return;
        event.stopPropagation();
        dropDraft(field);
      }}
    />
  );
}

function BlockName({ block }: { block: Block }) {
  const naming = useBlocks((s) => s.naming === block.id);
  const input = useRef<HTMLInputElement | null>(null);
  const [value, setValue] = useState(block.name);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    if (!naming) return;
    input.current?.focus();
    input.current?.select();
    doneNaming();
  }, [naming]);

  const save = async () => {
    if (value.trim() === block.name) {
      setValue(block.name);
      setError(null);
      return;
    }
    try {
      setValue(await renameBlock(block.id, value));
      setError(null);
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <div className="block-name">
      <input
        ref={input}
        aria-label="Block name"
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? "block-name-error" : undefined}
        value={value}
        onChange={(event) => {
          setValue(event.target.value);
          setError(null);
        }}
        onBlur={() => void save()}
        onKeyDown={(event) => {
          if (event.key === "Enter") event.currentTarget.blur();
          if (event.key === "Escape") {
            event.stopPropagation();
            setValue(block.name);
            setError(null);
          }
        }}
      />
      {error && (
        <p id="block-name-error" className="error-text small" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

/** How the tempo and key of two tracks go together, as far as is known. */
function PairFacts({ a, b }: { a: Track; b: Track }) {
  const bpmA = a.key_bpm.bpm;
  const bpmB = b.key_bpm.bpm;
  const stretch = bpmA && bpmB ? foldTempo(bpmA, bpmB).stretchPct : null;
  const key = checkCamelotCompatibility(
    a.key_bpm.key?.camelot,
    b.key_bpm.key?.camelot,
  );
  return (
    <>
      <span
        className={`qd-badge num ${
          stretch !== null && Math.abs(stretch) > STRETCH_WARNING_PCT
            ? "warn"
            : "neutral"
        }`}
        title="How far the second track's tempo has to move to match the first"
      >
        {stretch === null ? "Tempo unknown" : formatStretchPct(stretch)}
      </span>
      <span
        className={`qd-badge ${
          key.harmonic === null ? "neutral" : key.harmonic ? "ok" : "danger"
        }`}
      >
        {key.label}
      </span>
    </>
  );
}

const describe = ({ settings }: SavedTransition) =>
  `${TRANSITION_PRESET_LABELS[settings.transition.preset]} · ${settings.point_a.label} → ${settings.point_b.label}`;

/** The mix from one track of a block into the next. */
function Join({
  block,
  index,
  a,
  b,
}: {
  block: Block;
  index: number;
  a: Track;
  b: Track;
}) {
  const transitions = useBlocks((s) => s.transitions);
  const saved = useMemo(
    () => transitionsBetween(transitions, a.id, b.id),
    [transitions, a.id, b.id],
  );
  const chosen =
    saved.find(({ id }) => id === block.tracks[index].transition_id) ??
    saved[0];
  const pair = `${trackTitle(a)} into ${trackTitle(b)}`;
  return (
    <div className="block-join" role="group" aria-label={`Mix ${pair}`}>
      <div className="block-join-row">
        <PairFacts a={a} b={b} />
        {chosen &&
          (saved.length > 1 ? (
            <select
              aria-label={`Transition from ${pair}`}
              value={chosen.id}
              onChange={(event) =>
                chooseTransition(block.id, index, Number(event.target.value))
              }
            >
              {saved.map((option) => (
                <option key={option.id} value={option.id}>
                  {describe(option)}
                </option>
              ))}
            </select>
          ) : (
            <span className="truncate">{describe(chosen)}</span>
          ))}
        <span className="block-join-actions">
          {chosen && (
            <button
              type="button"
              className="chip"
              aria-pressed={chosen.practiced}
              title="Mark that you have practiced this transition"
              onClick={() =>
                void annotateTransition(chosen.id, {
                  practiced: !chosen.practiced,
                })
              }
            >
              {chosen.practiced && <Check size={12} aria-hidden="true" />}
              Practiced
            </button>
          )}
          <button
            type="button"
            className="btn btn-small"
            disabled={
              a.id === b.id ||
              a.missing_since !== null ||
              b.missing_since !== null
            }
            title={
              chosen
                ? "Open this transition in Quick Double as you saved it"
                : "Work out this transition in Quick Double"
            }
            onClick={() =>
              chosen
                ? void openTransition(chosen)
                : openTracksInQuickDouble([a.id, b.id], false)
            }
          >
            <QuickDoubleIcon size={13} aria-hidden="true" /> Quick Double
          </button>
          {chosen && (
            <button
              type="button"
              className="icon-button small"
              aria-label={`Delete the saved transition from ${pair}`}
              title="Delete this saved transition"
              onClick={() => void deleteTransitionWithConfirm(chosen)}
            >
              <Trash2 size={13} aria-hidden="true" />
            </button>
          )}
        </span>
      </div>
      {chosen && (
        <NotesField
          key={chosen.id}
          field={`transition:${chosen.id}`}
          label={`Notes on ${pair}`}
          placeholder="Notes, such as when to swap the bass"
          value={chosen.notes}
          onSave={(notes) => annotateTransition(chosen.id, { notes })}
        />
      )}
    </div>
  );
}

function TrackRow({
  block,
  index,
  track,
  repeated,
}: {
  block: Block;
  index: number;
  track: Track | undefined;
  repeated: boolean;
}) {
  const row = useRef<HTMLDivElement | null>(null);
  const title = track ? trackTitle(track) : "Unknown track";
  const last = block.tracks.length - 1;

  const move = (to: number) => {
    if (to < 0 || to > last) return;
    const list = row.current?.closest("ol");
    moveBlockTrack(block.id, index, to);
    // Focus follows the track, so it can be moved on with the next press.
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
      <span className="num dim">{index + 1}</span>
      <button
        type="button"
        className="block-title"
        title="Play (Alt with the up or down arrow moves it)"
        disabled={!track || track.missing_since !== null}
        onClick={() => playTrack(block.tracks[index].track_id)}
      >
        <strong className="truncate">{title}</strong>
        <span className="truncate dim small">
          {track?.missing_since != null ? (
            <span className="error-text">File missing</span>
          ) : (
            (track?.tags.artist ?? "")
          )}
          {repeated && " · Exported once, at its first place"}
        </span>
      </button>
      <span className="num">{track ? formatBpm(track.key_bpm.bpm) : ""}</span>
      <span className="num">{track ? formatKey(track.key_bpm) : ""}</span>
      <span className="num dim block-duration">
        {track ? formatDuration(track.properties.duration_ms) : ""}
      </span>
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
          title="Remove from the block"
          onClick={() => removeBlockTrack(block.id, index)}
        >
          <X size={14} aria-hidden="true" />
        </button>
      </span>
    </div>
  );
}

/** Finds the next track: the best matches for the last one, or a search. */
function TrackPicker({ block }: { block: Block }) {
  const { tracks, order, music, vibes } = useLibrary();
  const [query, setQuery] = useState("");
  const lastId = block.tracks.at(-1)?.track_id;
  const last = lastId === undefined ? undefined : tracks.get(lastId);

  const found = useMemo((): Track[] => {
    const inBlock = new Set<TrackId>(
      block.tracks.map((entry: BlockTrack) => entry.track_id),
    );
    if (last) {
      const filters = { harmonicOnly: false, withinSixPct: false, query };
      return rankDeckBCandidates(
        last,
        tracks,
        order,
        music,
        filters,
        null,
        vibes,
      )
        .map((match) => match.track)
        .filter(({ id }) => query.trim() !== "" || !inBlock.has(id))
        .slice(0, PICKER_LIMIT);
    }
    const search = query.trim().toLowerCase();
    const matches: Track[] = [];
    for (const id of order) {
      const track = tracks.get(id);
      if (!track || track.missing_since !== null) continue;
      const text = `${trackTitle(track)} ${track.tags.artist ?? ""}`;
      if (search && !text.toLowerCase().includes(search)) continue;
      matches.push(track);
      if (matches.length === PICKER_LIMIT) break;
    }
    return matches;
  }, [block.tracks, last, tracks, order, music, vibes, query]);

  return (
    <section className="block-picker" aria-labelledby="block-picker-heading">
      <h2 id="block-picker-heading">
        {last && !query.trim()
          ? `Good matches after ${trackTitle(last)}`
          : "Add a track"}
      </h2>
      <label className="search">
        <Search size={13} aria-hidden="true" />
        <input
          data-find
          type="search"
          aria-label="Find a track to add"
          placeholder="Find a track to add"
          value={query}
          onChange={(event) => setQuery(event.target.value)}
        />
      </label>
      {found.length === 0 && <p className="dim">No tracks match.</p>}
      <ul>
        {found.map((track) => (
          <li key={track.id}>
            <button
              type="button"
              className="block-candidate"
              aria-label={`Add ${trackTitle(track)}`}
              onClick={() => {
                setQuery("");
                void addToBlock(block.id, [track.id]);
              }}
            >
              <Plus size={14} aria-hidden="true" />
              <span className="truncate">{trackTitle(track)}</span>
              <span className="truncate dim">{track.tags.artist ?? ""}</span>
              <span className="num">{formatBpm(track.key_bpm.bpm)}</span>
              <span className="num">{formatKey(track.key_bpm)}</span>
            </button>
          </li>
        ))}
      </ul>
    </section>
  );
}

function BlockDetail({ block }: { block: Block }) {
  const tracks = useLibrary((s) => s.tracks);
  return (
    <div className="block-detail">
      <header className="block-header">
        <BlockName block={block} />
        <button
          type="button"
          className="btn btn-small"
          onClick={() => void deleteBlockWithConfirm(block.id)}
        >
          Delete…
        </button>
      </header>
      <NotesField
        field={`block:${block.id}`}
        label="Block notes"
        placeholder="Notes, such as when in a set to play it"
        value={block.notes}
        onSave={(notes) => saveBlockNotes(block.id, notes)}
      />
      {block.tracks.length === 0 && (
        <p className="dim">
          Add the track this block starts with. You can also right-click tracks
          in a list and choose Add to Block.
        </p>
      )}
      <ol className="block-tracks">
        {block.tracks.map((entry, index) => {
          const track = tracks.get(entry.track_id);
          const nextEntry = block.tracks.at(index + 1);
          const next = nextEntry && tracks.get(nextEntry.track_id);
          const first = block.tracks.findIndex(
            ({ track_id }) => track_id === entry.track_id,
          );
          return (
            <li key={index}>
              <TrackRow
                block={block}
                index={index}
                track={track}
                repeated={first !== index}
              />
              {track && next && (
                <Join block={block} index={index} a={track} b={next} />
              )}
            </li>
          );
        })}
      </ol>
      <TrackPicker key={block.id} block={block} />
    </div>
  );
}

export function BlocksView() {
  const { blocks, selected, loaded, error } = useBlocks();
  const block = blocks.find(({ id }) => id === selected);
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
        <ul aria-label="Blocks">
          {blocks.map(({ id, name, tracks }) => (
            <li key={id}>
              <button
                type="button"
                className="block-item"
                aria-current={id === selected ? "page" : undefined}
                onClick={() => selectBlock(id)}
              >
                <span className="truncate">{name}</span>{" "}
                <span className="dim small num">
                  {plural(tracks.length, "track")}
                </span>
              </button>
            </li>
          ))}
        </ul>
      </div>
      {block ? (
        <BlockDetail key={block.id} block={block} />
      ) : (
        <div className="block-detail dim">
          {blocks.length > 0 && "Choose a block to see its tracks."}
        </div>
      )}
    </div>
  );
}
