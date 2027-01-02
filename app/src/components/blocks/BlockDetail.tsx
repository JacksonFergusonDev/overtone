import { ArrowRight } from "lucide-react";
import { useMemo } from "react";
import {
  formatBpm,
  formatDuration,
  formatKey,
  trackTitle,
} from "../../lib/format";
import type { Block, Track } from "../../lib/types";
import {
  chooseTransition,
  deleteBlockWithConfirm,
  doneNaming,
  moveBlockTrack,
  openBlock,
  plannedTracks,
  removeBlockTrack,
  renameBlock,
  saveBlockNotes,
  useBlocks,
} from "../../store/blocks";
import { useLibrary } from "../../store/library";
import { playTrack } from "../../store/player";
import { BlockPicker } from "./BlockPicker";
import { EnergyChart } from "./EnergyChart";
import { EnergySelect } from "./EnergySelect";
import { NameField, NotesField } from "./Fields";
import { Join } from "./Join";
import { OrderedRow } from "./OrderedRow";
import { TrackPicker } from "./TrackPicker";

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
  const title = track ? trackTitle(track) : "Unknown track";
  return (
    <OrderedRow
      index={index}
      count={block.tracks.length}
      title={title}
      from="the block"
      onMove={(to) => moveBlockTrack(block.id, index, to)}
      onRemove={() => removeBlockTrack(block.id, index)}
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
      {track ? <EnergySelect track={track} /> : <span />}
      <span className="num">{track ? formatBpm(track.key_bpm.bpm) : ""}</span>
      <span className="num">{track ? formatKey(track.key_bpm) : ""}</span>
      <span className="num dim block-duration">
        {track ? formatDuration(track.properties.duration_ms) : ""}
      </span>
    </OrderedRow>
  );
}

export function BlockDetail({ block }: { block: Block }) {
  const tracks = useLibrary((s) => s.tracks);
  const naming = useBlocks((s) => s.naming === block.id);
  const blocks = useBlocks((s) => s.blocks);
  const transitions = useBlocks((s) => s.transitions);
  const planned = useMemo(
    () => plannedTracks(block.tracks, tracks, transitions),
    [block.tracks, tracks, transitions],
  );
  const others = blocks.filter(
    ({ id, tracks: own }) => id !== block.id && own.length > 0,
  );
  const last = tracks.get(block.tracks.at(-1)?.track_id ?? -1);
  return (
    <div className="block-detail">
      <header className="block-header">
        <NameField
          label="Block name"
          name={block.name}
          naming={naming}
          onNaming={doneNaming}
          onRename={(name) => renameBlock(block.id, name)}
        />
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
      <EnergyChart tracks={planned} />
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
                <Join
                  a={track}
                  b={next}
                  chosenId={entry.transition_id}
                  onChoose={(id) => chooseTransition(block.id, index, id)}
                  origin={{ kind: "block", id: block.id, index }}
                />
              )}
            </li>
          );
        })}
      </ol>
      <TrackPicker key={block.id} block={block} />
      {last && others.length > 0 && (
        <section className="block-picker" aria-labelledby="follow-heading">
          <h2 id="follow-heading">Blocks that can follow</h2>
          <BlockPicker
            blocks={others}
            last={last}
            icon={<ArrowRight size={14} aria-hidden="true" />}
            label={(name) => `Open ${name}`}
            onChoose={({ id }) => openBlock(id)}
          />
        </section>
      )}
    </div>
  );
}
