import { Play, X } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type { PlayedArtist } from "../bindings/PlayedArtist";
import type { PlayedPair } from "../bindings/PlayedPair";
import type { PlayedSet } from "../bindings/PlayedSet";
import type { PlayedSong } from "../bindings/PlayedSong";
import type { PlayedTrack } from "../bindings/PlayedTrack";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import type { SetHistory } from "../bindings/SetHistory";
import type { SetLabel } from "../bindings/SetLabel";
import type { TrackHistory } from "../bindings/TrackHistory";
import type { VibePlays } from "../bindings/VibePlays";
import { backend, errorMessage } from "../lib/backend";
import {
  formatBpm,
  formatKey,
  plural,
  trackTitle,
  VERDICT_LABEL,
} from "../lib/format";
import {
  byLuck,
  countOf,
  dayName,
  foldBpms,
  formatPace,
  LABEL_NAMES,
  MINIMUM,
  monthName,
  percent,
  roughHours,
  songName,
} from "../lib/playHistory";
import {
  labelSet,
  showHistorySet,
  showHistoryTrack,
  useHistory,
  type ExploreTab,
} from "../store/history";
import { useLibrary } from "../store/library";
import { playTrack } from "../store/player";
import { openTrackInspect, showVibe } from "../store/ui";
import { Boxed, Columns, Figure, SetShape } from "./HistoryCharts";
import { KeptPanels, useShown } from "./HistoryPanels";
import { HistoryTable, type HistoryColumn } from "./HistoryTable";
import { Search, Tabs } from "./HistoryView";
import { InfoButton } from "./InfoButton";
import type { Track } from "../lib/types";

const TABS: Record<ExploreTab, string> = {
  tracks: "Tracks",
  artists: "Artists",
  sets: "Sets",
  transitions: "Transitions",
  vibes: "Vibes",
};

export function HistoryExplore({ report }: { report: PlayHistoryReport }) {
  const tab = useHistory((s) => s.exploreTab);
  return (
    <>
      <Tabs
        small
        label="Explore"
        names={TABS}
        current={tab}
        onSelect={(next) => useHistory.setState({ exploreTab: next })}
      />
      <KeptPanels
        names={TABS}
        current={tab}
        panels={{
          tracks: () => <Tracks report={report} />,
          artists: () => <Artists report={report} />,
          sets: () => <Sets report={report} />,
          transitions: () => <TransitionsTab report={report} />,
          vibes: () => <Vibes report={report} />,
        }}
      />
    </>
  );
}

/**
 * Loads what is open beside a list, again whenever the report changes. The
 * last answer stays until the next one is there.
 */
function useOpen<T>(
  load: () => Promise<T | null>,
  key: string | number | null,
  report: PlayHistoryReport,
): { found: T | null; missing: boolean; error: string | null } {
  const shown = useShown();
  const [state, setState] = useState<{
    key: string | number | null;
    report: PlayHistoryReport | null;
    found: T | null;
    error: string | null;
  }>({ key: null, report: null, found: null, error: null });
  const loaded = state.key === key && state.report === report;
  useEffect(() => {
    if (key === null || !shown || loaded) return;
    let live = true;
    load().then(
      (found) => live && setState({ key, report, found, error: null }),
      (error: unknown) =>
        live &&
        setState({ key, report, found: null, error: errorMessage(error) }),
    );
    return () => {
      live = false;
    };
    // `load` only depends on the key and the report's query.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [key, report, shown, loaded]);
  const current = state.key === key;
  return {
    found: current ? state.found : null,
    missing: current && state.found === null && state.error === null,
    error: current ? state.error : null,
  };
}

type TrackFilter = "played" | "not_played" | "lately" | "flagged";

const TRACK_COLUMNS: HistoryColumn<PlayedTrack>[] = [
  {
    id: "title",
    label: "Title",
    width: "minmax(120px, 2fr)",
    value: (t) => t.song.title,
    title: (t) => songName(t.song),
  },
  {
    id: "artist",
    label: "Artist",
    width: "minmax(80px, 1.3fr)",
    value: (t) => t.song.artist,
  },
  {
    id: "plays",
    label: "Plays",
    width: "56px",
    num: true,
    value: (t) => t.plays,
  },
  { id: "sets", label: "Sets", width: "50px", num: true, value: (t) => t.sets },
  {
    id: "first",
    label: "First",
    width: "92px",
    value: (t) => t.first_date,
    show: (t) => dayName(t.first_date),
  },
  {
    id: "last",
    label: "Last",
    width: "92px",
    value: (t) => t.last_date,
    show: (t) => dayName(t.last_date),
  },
];

const FLAG_COLUMN: HistoryColumn<PlayedTrack> = {
  id: "flag",
  label: "Quality",
  width: "72px",
  value: (t) => t.flagged && VERDICT_LABEL[t.flagged],
};

const LIBRARY_COLUMNS: HistoryColumn<Track>[] = [
  {
    id: "title",
    label: "Title",
    width: "minmax(120px, 2fr)",
    value: trackTitle,
  },
  {
    id: "artist",
    label: "Artist",
    width: "minmax(80px, 1.3fr)",
    value: (t) => t.tags.artist,
  },
  {
    id: "bpm",
    label: "BPM",
    width: "56px",
    num: true,
    value: (t) => t.key_bpm.bpm,
    show: (t) => formatBpm(t.key_bpm.bpm),
  },
  {
    id: "key",
    label: "Key",
    width: "50px",
    value: (t) => t.key_bpm.key?.rank ?? null,
    show: (t) => formatKey(t.key_bpm),
  },
];

const matches = (query: string, ...texts: (string | null)[]) =>
  texts.join(" ").toLowerCase().includes(query.trim().toLowerCase());

function Tracks({ report }: { report: PlayHistoryReport }) {
  const open = useHistory((s) => s.track);
  const library = useLibrary((s) => s.tracks);
  const [filter, setFilter] = useState<TrackFilter>("played");
  const [query, setQuery] = useState("");
  const missed = useMemo(
    () => new Set(report.not_lately.map((t) => t.song.key)),
    [report],
  );
  const played = useMemo(
    () =>
      report.tracks.filter(
        (t) =>
          (filter !== "lately" || missed.has(t.song.key)) &&
          (filter !== "flagged" || t.flagged !== null) &&
          matches(query, t.song.title, t.song.artist),
      ),
    [report, filter, query, missed],
  );
  const unplayed = useMemo(
    () =>
      report.never_played.flatMap((id) => {
        const track = library.get(id);
        return track && matches(query, trackTitle(track), track.tags.artist)
          ? [track]
          : [];
      }),
    [report, library, query],
  );
  const filters: [TrackFilter, string, number][] = [
    ["played", "Played", report.tracks.length],
    ["not_played", "Not played", report.never_played.length],
    ["lately", "Not played lately", report.not_lately.length],
    ["flagged", "Quality flags", report.quality.flagged_tracks],
  ];
  return (
    <div className="history-split">
      <div className="history-main">
        <div className="history-toolbar">
          <Search value={query} onChange={setQuery} label="Find a track" />
          <div className="chips" role="group" aria-label="Which tracks">
            {filters.map(([id, name, count]) => (
              <button
                key={id}
                type="button"
                className="chip"
                aria-pressed={filter === id}
                onClick={() => setFilter(id)}
              >
                {name} <span className="num">{count.toLocaleString()}</span>
              </button>
            ))}
          </div>
        </div>
        {filter === "not_played" ? (
          <HistoryTable
            label="Library tracks you haven't played"
            rows={unplayed}
            columns={LIBRARY_COLUMNS}
            rowKey={(track) => track.id}
            onOpen={(track) => openTrackInspect(track.id, "library")}
            empty={
              query
                ? "No track matches."
                : "You've played every track in your library."
            }
          />
        ) : (
          <HistoryTable
            label="Played tracks"
            rows={played}
            columns={
              filter === "flagged"
                ? [...TRACK_COLUMNS, FLAG_COLUMN]
                : TRACK_COLUMNS
            }
            rowKey={(track) => track.song.key}
            current={open}
            onOpen={(track) => showHistoryTrack(track.song.key)}
            empty="No track matches."
          />
        )}
      </div>
      {open !== null && <TrackPanel id={open} report={report} />}
    </div>
  );
}

function Panel({
  label,
  onClose,
  children,
}: {
  label: string;
  onClose: () => void;
  children: React.ReactNode;
}) {
  return (
    <aside className="history-panel" aria-label={label}>
      <button
        type="button"
        className="icon-button history-close"
        aria-label={`Close ${label.toLowerCase()}`}
        onClick={(event) => {
          // The button is about to go, and the focus with it.
          const list = event.currentTarget
            .closest(".history-split")
            ?.querySelector<HTMLElement>('[role="grid"]');
          onClose();
          list?.focus();
        }}
      >
        <X size={15} aria-hidden="true" />
      </button>
      {children}
    </aside>
  );
}

function SongLink({ song }: { song: PlayedSong }) {
  return (
    <button
      type="button"
      className="link-button history-song-link"
      title={songName(song)}
      onClick={() => showHistoryTrack(song.key)}
    >
      {songName(song)}
    </button>
  );
}

function Neighbors({
  title,
  rows,
}: {
  title: string;
  rows: TrackHistory["before"];
}) {
  if (rows.length === 0) return null;
  return (
    <section>
      <h3>{title}</h3>
      <ul className="history-lines">
        {rows.slice(0, 5).map(({ song, sets }) => (
          <li key={song.key}>
            <SongLink song={song} />
            <span className="dim">{plural(sets, "set")}</span>
          </li>
        ))}
      </ul>
    </section>
  );
}

function TrackPanel({ id, report }: { id: string; report: PlayHistoryReport }) {
  const { found, missing, error } = useOpen(
    () => backend.playHistoryTrack(report.query, id),
    id,
    report,
  );
  const vibes = useLibrary((s) => s.vibes);
  const libraryTrack = useLibrary((s) =>
    s.tracks.get(found?.track.song.track_id ?? -1),
  );
  const close = () => showHistoryTrack(null);
  if (!found) {
    return (
      <Panel label="Track history" onClose={close}>
        <p className={error ? "error-text" : "dim"} role="status">
          {error ?? (missing ? "No plays of this track count here." : "")}
        </p>
      </Panel>
    );
  }
  const { track, months, plays } = found;
  const trackId = track.song.track_id;
  return (
    <Panel label="Track history" onClose={close}>
      <h2>{track.song.title}</h2>
      <p className="dim">{track.song.artist ?? ""}</p>
      {trackId !== null && libraryTrack ? (
        <div className="history-actions">
          <button
            type="button"
            className="btn btn-small"
            onClick={() => playTrack(trackId)}
          >
            <Play size={13} aria-hidden="true" /> Play
          </button>
          <button
            type="button"
            className="btn btn-small"
            onClick={() => openTrackInspect(trackId, "library")}
          >
            Inspect
          </button>
        </div>
      ) : (
        <p className="dim small">Not in your library.</p>
      )}
      <dl className="facts">
        <div>
          <dt>Plays</dt>
          <dd>
            {track.plays.toLocaleString()} in {plural(track.sets, "set")}
          </dd>
        </div>
        <div>
          <dt>First</dt>
          <dd>{dayName(track.first_date)}</dd>
        </div>
        {track.busiest_month && (
          <>
            <div>
              <dt>Busiest</dt>
              <dd>{monthName(track.busiest_month)}</dd>
            </div>
          </>
        )}
        <div>
          <dt>Last</dt>
          <dd>{dayName(track.last_date)}</dd>
        </div>
        {libraryTrack && libraryTrack.vibes.length > 0 && (
          <>
            <div>
              <dt>Vibes</dt>
              <dd>
                {libraryTrack.vibes
                  .map((vibe) => vibes.find((v) => v.id === vibe)?.path)
                  .filter(Boolean)
                  .join(", ")}
              </dd>
            </div>
          </>
        )}
      </dl>
      {months.length > 1 && (
        <Columns
          label={`Plays of ${track.song.title} by month`}
          height={96}
          columns={months.map((m) => ({
            label: monthName(m.month),
            value: m.plays,
            text: `${monthName(m.month)}: ${plural(m.plays, "play")}`,
          }))}
        />
      )}
      <Neighbors title="Often before it" rows={found.before} />
      <Neighbors title="Often after it" rows={found.after} />
      <h3>Every play</h3>
      <ul className="history-lines">
        {plays.map((play) => (
          <li key={`${play.date} ${play.time}`}>
            {play.set === null ? (
              <span>{dayName(play.date)}</span>
            ) : (
              <button
                type="button"
                className="link-button"
                onClick={() => showHistorySet(play.set)}
              >
                {dayName(play.date)}
              </button>
            )}
            <span className="dim">
              {play.time}
              {play.set !== null && `, track ${countOf(play.place, play.of)}`}
            </span>
          </li>
        ))}
      </ul>
    </Panel>
  );
}

const ARTIST_COLUMNS: HistoryColumn<PlayedArtist>[] = [
  {
    id: "artist",
    label: "Artist",
    width: "minmax(140px, 2fr)",
    value: (a) => a.artist,
  },
  {
    id: "plays",
    label: "Plays",
    width: "70px",
    num: true,
    value: (a) => a.plays,
  },
  {
    id: "tracks",
    label: "Tracks",
    width: "70px",
    num: true,
    value: (a) => a.tracks,
  },
  { id: "sets", label: "Sets", width: "70px", num: true, value: (a) => a.sets },
  {
    id: "first",
    label: "First",
    width: "110px",
    value: (a) => a.first_date,
    show: (a) => dayName(a.first_date),
  },
  {
    id: "last",
    label: "Last",
    width: "110px",
    value: (a) => a.last_date,
    show: (a) => dayName(a.last_date),
  },
];

function Artists({ report }: { report: PlayHistoryReport }) {
  const [query, setQuery] = useState("");
  const rows = useMemo(
    () => report.artists.filter((a) => matches(query, a.artist)),
    [report, query],
  );
  return (
    <div className="history-main">
      <div className="history-toolbar">
        <Search value={query} onChange={setQuery} label="Find an artist" />
      </div>
      <HistoryTable
        label="Played artists"
        rows={rows}
        columns={ARTIST_COLUMNS}
        rowKey={(artist) => artist.artist}
        empty="No artist matches."
      />
    </div>
  );
}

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

function Sets({ report }: { report: PlayHistoryReport }) {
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

const songColumn = <T,>(
  id: string,
  label: string,
  song: (row: T) => PlayedSong,
): HistoryColumn<T> => ({
  id,
  label,
  width: "minmax(120px, 2fr)",
  value: (row) => songName(song(row)),
  show: (row) => <SongLink song={song(row)} />,
});

const PAIR_COLUMNS: HistoryColumn<PlayedPair>[] = [
  songColumn("from", "From", (pair) => pair.from),
  songColumn("to", "Into", (pair) => pair.to),
  {
    id: "sets",
    label: "Sets",
    width: "56px",
    num: true,
    value: (pair) => pair.sets,
  },
  {
    id: "both",
    label: "Sets with both",
    width: "110px",
    num: true,
    value: (pair) => pair.sets_with_both,
  },
];

/** A share as a bar, with a mark where chance would put it. */
export function ShareBar({
  part,
  whole,
  chance,
}: {
  part: number;
  whole: number;
  chance: number | null;
}) {
  return (
    <div className="history-share" aria-hidden="true">
      <span style={{ width: `${whole ? (part / whole) * 100 : 0}%` }} />
      {chance !== null && <i style={{ left: `${chance * 100}%` }} />}
    </div>
  );
}

function AgainstChance({
  part,
  whole,
  chance,
}: {
  part: number;
  whole: number;
  chance: number | null;
}) {
  if (whole < MINIMUM.changes || chance === null) {
    return (
      <p className="dim">
        {countOf(part, whole)} changes. That&apos;s too few to say more.
      </p>
    );
  }
  return (
    <>
      <p>
        <strong>{percent(part, whole)}</strong> of {whole.toLocaleString()}{" "}
        changes, against {percent(chance, 1)} if you had played the same sets in
        a random order.
      </p>
      <ShareBar part={part} whole={whole} chance={chance} />
    </>
  );
}

function TransitionsTab({ report }: { report: PlayHistoryReport }) {
  const { transitions } = report;
  const { keys, bpm, pairs } = transitions;
  const near = keys.same + keys.step + keys.relative;
  if (transitions.changes === 0) {
    return (
      <p className="dim history-none">
        Transitions appear once you&apos;ve played a set.
      </p>
    );
  }
  return (
    <div className="scroll-view">
      <div className="history-columns">
        <Figure
          title="Staying in key"
          topic="history.keys"
          table={{
            head: ["Next key", "Changes"],
            rows: [
              ["Same key", keys.same],
              ["One step round the wheel", keys.step],
              ["Relative major or minor", keys.relative],
              ["Anything else", keys.changes - near],
            ],
          }}
        >
          <AgainstChance
            part={near}
            whole={keys.changes}
            chance={keys.near_by_chance}
          />
        </Figure>
        <Figure
          title="Staying near the BPM"
          topic="history.bpm"
          table={{
            head: ["Next BPM", "Changes"],
            rows: [
              ["Within 6%", bpm.within_six],
              ["Same", bpm.same],
              ["Faster", bpm.faster],
              ["Slower", bpm.slower],
            ],
          }}
        >
          <AgainstChance
            part={bpm.within_six}
            whole={bpm.changes}
            chance={bpm.within_six_by_chance}
          />
        </Figure>
      </div>
      <Figure title="Pairs you return to" topic="history.pairs">
        <p className="dim">
          {pairs.length === 0
            ? "You haven't played one track straight into another in three different sets yet."
            : `One track straight into another in at least 3 sets. A random order of your sets would give ${byLuck(transitions.pairs_by_chance)}.`}
        </p>
        {pairs.length > 0 && (
          <Boxed rows={pairs.length}>
            <HistoryTable
              label="Pairs you return to"
              rows={pairs}
              columns={PAIR_COLUMNS}
              rowKey={(pair) => `${pair.from.key}>${pair.to.key}`}
            />
          </Boxed>
        )}
      </Figure>
    </div>
  );
}

const VIBE_COLUMNS: HistoryColumn<VibePlays>[] = [
  {
    id: "name",
    label: "Vibe",
    width: "minmax(140px, 1.5fr)",
    value: (v) => v.name,
  },
  {
    id: "played",
    label: "Played",
    width: "110px",
    num: true,
    value: (v) => (v.tracks ? v.played / v.tracks : null),
    show: (v) => countOf(v.played, v.tracks),
  },
  {
    id: "share",
    label: "Share",
    width: "minmax(100px, 1fr)",
    value: (v) => (v.tracks ? v.played / v.tracks : null),
    show: (v) =>
      v.tracks < MINIMUM.vibeTracks ? (
        <span className="dim">Small vibe</span>
      ) : (
        <ShareBar part={v.played} whole={v.tracks} chance={null} />
      ),
  },
  {
    id: "plays",
    label: "Plays",
    width: "70px",
    num: true,
    value: (v) => v.plays,
  },
];

function Vibes({ report }: { report: PlayHistoryReport }) {
  const { vibes, library_tracks: all, library_played: played } = report.vibes;
  return (
    <div className="history-main">
      <p className="dim history-note">
        How much of each vibe you&apos;ve played. Across your whole library
        it&apos;s {countOf(played, all)} tracks
        {all > 0 && ` (${percent(played, all)})`}.{" "}
        <InfoButton topic="history.vibes" />
      </p>
      <HistoryTable
        label="Vibes"
        rows={vibes}
        columns={VIBE_COLUMNS}
        rowKey={(vibe) => vibe.id}
        onOpen={(vibe) => showVibe(vibe.id)}
        empty="You don't have any vibes yet."
      />
    </div>
  );
}
