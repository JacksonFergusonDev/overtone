import { useState } from "react";
import type { PlayedSet } from "../../bindings/PlayedSet";
import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import type { SetHistory } from "../../bindings/SetHistory";
import type { SetLabel } from "../../bindings/SetLabel";
import { backend } from "../../lib/backend";
import { formatBpm, plural } from "../../lib/format";
import {
  countOf,
  dayName,
  foldBpms,
  formatPace,
  LABEL_NAMES,
  roughHours,
  songName,
} from "../../lib/playHistory";
import { labelSet, showHistorySet, useHistory } from "../../store/history";
import { SetShape } from "../HistoryCharts";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { Panel, SongLink, useOpen } from "./shared";

const SET_COLUMNS: HistoryColumn<PlayedSet>[] = [
  {
    id: "date",
    label: "Date",
    width: "minmax(130px, 1.2fr)",
    value: (s) => `${s.date} ${s.start}`,
    show: (s) => `${dayName(s.date)}, ${s.start}`,
  },
  {
    id: "tracks",
    label: "Tracks",
    width: "62px",
    num: true,
    value: (s) => s.tracks,
  },
  {
    id: "playing",
    label: "Time",
    width: "minmax(92px, 1fr)",
    num: true,
    value: (s) => s.playing_ms,
    show: (s) => roughHours(s.playing_ms).replace("about ", "~"),
  },
  {
    id: "pace",
    label: "Pace",
    width: "56px",
    num: true,
    value: (s) => s.pace_seconds,
    show: (s) => formatPace(s.pace_seconds),
    title: () => "Usual time between loads",
  },
  {
    id: "new",
    label: "New",
    width: "76px",
    num: true,
    value: (s) => s.new_tracks,
    show: (s) => countOf(s.new_tracks, s.tracks),
    title: (s) =>
      s.early
        ? "At the start of your history, every track looks new"
        : "Tracks not in your history before this set",
  },
  {
    id: "label",
    label: "Label",
    width: "72px",
    value: (s) => s.label && LABEL_NAMES[s.label],
  },
];

function LabelPicker({ set }: { set: PlayedSet }) {
  const choices: [SetLabel | null, string][] = [
    [null, "No label"],
    ["gig", LABEL_NAMES.gig],
    ["practice", LABEL_NAMES.practice],
    ["ignored", LABEL_NAMES.ignored],
  ];
  return (
    <div className="chips" role="group" aria-label="Label this set">
      {choices.map(([label, name]) => (
        <button
          key={name}
          type="button"
          className="chip"
          aria-pressed={set.label === label}
          title={
            label === "ignored"
              ? "Leave this set out of every number"
              : undefined
          }
          onClick={() => void labelSet(set.id, label)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}

function SetPanel({ id, report }: { id: number; report: PlayHistoryReport }) {
  const { found, missing, error } = useOpen<SetHistory>(
    () => backend.playHistorySet(report.query, id),
    id,
    report,
  );
  const close = () => showHistorySet(null);
  if (!found) {
    return (
      <Panel label="Set" onClose={close}>
        <p className={error ? "error-text" : "dim"} role="status">
          {error ??
            (missing ? "This isn't a set under the current rules." : "")}
        </p>
      </Panel>
    );
  }
  const { set, plays, similar } = found;
  const bpms = foldBpms(plays.map((play) => play.bpm));
  return (
    <Panel label="Set" onClose={close}>
      <h2>{dayName(set.date)}</h2>
      <p className="dim">
        {set.start}, {roughHours(set.playing_ms)}
        {set.device && `, ${set.device}`}
      </p>
      <LabelPicker set={set} />
      <SetShape
        label={`BPM and key of each track, ${plays.length} in order`}
        points={plays.map((play, at) => ({
          bpm: bpms[at],
          label: play.musical_key ?? "",
          near: play.near_key,
          text: `${songName(play.song)}${play.bpm ? `, ${formatBpm(play.bpm)} BPM` : ""}`,
        }))}
      />
      <p className="dim small">
        Filled dots kept to a near key. Half and double time are drawn together.
        BPMs are the tracks&apos; own: Serato doesn&apos;t record the pitch
        fader.
      </p>
      <dl className="facts">
        <div>
          <dt>Pace</dt>
          <dd>{formatPace(set.pace_seconds)} between loads</dd>
        </div>
        <div>
          <dt>Near keys</dt>
          <dd>
            {set.key_changes === 0
              ? "Unknown"
              : `${countOf(set.key_changes_near, set.key_changes)} changes`}
          </dd>
        </div>
        <div>
          <dt>New to history</dt>
          <dd>{countOf(set.new_tracks, set.tracks)} tracks</dd>
        </div>
        {set.shared_with_previous !== null && (
          <>
            <div>
              <dt>From last set</dt>
              <dd>{countOf(set.shared_with_previous, set.tracks)} tracks</dd>
            </div>
          </>
        )}
      </dl>
      <h3>Tracks</h3>
      <ol className="history-setlist">
        {plays.map((play, at) => (
          <li key={at}>
            <span className="num dim">{play.time}</span>
            <SongLink song={play.song} />
            <span className="num dim">{formatBpm(play.bpm)}</span>
            <span className="num dim">{play.musical_key ?? ""}</span>
          </li>
        ))}
      </ol>
      {similar.length > 0 && (
        <>
          <h3>Sets most like it</h3>
          <ul className="history-lines">
            {similar.map((other) => (
              <li key={other.id}>
                <button
                  type="button"
                  className="link-button"
                  onClick={() => showHistorySet(other.id)}
                >
                  {dayName(other.date)}
                </button>
                <span className="dim">
                  {plural(other.shared, "shared track")}
                </span>
              </li>
            ))}
          </ul>
        </>
      )}
    </Panel>
  );
}

export function SetsTab({ report }: { report: PlayHistoryReport }) {
  const open = useHistory((s) => s.set);
  const [ignored, setIgnored] = useState(false);
  return (
    <div className="history-split">
      <div className="history-main">
        {report.ignored_sets.length > 0 && (
          <div className="history-toolbar chips">
            <button
              type="button"
              className="chip"
              aria-pressed={ignored}
              onClick={() => setIgnored(!ignored)}
            >
              Ignored <span className="num">{report.ignored_sets.length}</span>
            </button>
          </div>
        )}
        <HistoryTable
          label={ignored ? "Ignored sets" : "Sets"}
          rows={ignored ? report.ignored_sets : report.sets}
          columns={SET_COLUMNS}
          rowKey={(set) => set.id}
          current={open}
          onOpen={(set) => showHistorySet(set.id)}
          empty={`No sets here. A set is at least ${report.query.rules.min_set_plays} tracks played close together.`}
        />
      </div>
      {open !== null && <SetPanel id={open} report={report} />}
    </div>
  );
}
