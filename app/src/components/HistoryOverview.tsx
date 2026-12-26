import { Music2 } from "lucide-react";
import { useEffect, useMemo, useState } from "react";
import type { PlayedTrack } from "../bindings/PlayedTrack";
import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import { backend, imageSrc } from "../lib/backend";
import { plural } from "../lib/format";
import {
  dayName,
  headline,
  LABEL_NAMES,
  monthName,
  roughHours,
  songName,
} from "../lib/playHistory";
import { showHistorySet, showHistoryTrack, useHistory } from "../store/history";
import { Columns, Figure } from "./HistoryCharts";
import { InfoButton } from "./InfoButton";

const TOP_TRACKS = 10;
const LISTED = 5;

function Cover({ path }: { path: string | null | undefined }) {
  const [failed, setFailed] = useState(false);
  return (
    <span className="history-cover">
      {path && !failed ? (
        <img src={imageSrc(path)} alt="" onError={() => setFailed(true)} />
      ) : (
        <Music2 size={16} aria-hidden="true" />
      )}
    </span>
  );
}

/** Covers by track id. They arrive after the list, which doesn't wait. */
function useCovers(tracks: readonly PlayedTrack[]): Map<number, string | null> {
  const ids = useMemo(
    () =>
      tracks.flatMap((t) =>
        t.song.track_id === null ? [] : [t.song.track_id],
      ),
    [tracks],
  );
  const [covers, setCovers] = useState<Map<number, string | null>>(new Map());
  useEffect(() => {
    if (ids.length === 0) return;
    let live = true;
    backend
      .playHistoryCovers(ids)
      .then((paths) => {
        if (live) setCovers(new Map(ids.map((id, at) => [id, paths[at]])));
      })
      .catch(() => {
        // The list reads fine without them.
      });
    return () => {
      live = false;
    };
  }, [ids]);
  return covers;
}

function Stat({
  label,
  value,
  info,
}: {
  label: string;
  value: string;
  info?: boolean;
}) {
  return (
    <div className="history-stat">
      <dt>
        {label} {info && <InfoButton topic="history.counts" />}
      </dt>
      <dd>{value}</dd>
    </div>
  );
}

export function HistoryOverview({ report }: { report: PlayHistoryReport }) {
  const { totals, months, not_lately: missed, sets } = report;
  const top = useMemo(
    () => report.tracks.slice(0, TOP_TRACKS),
    [report.tracks],
  );
  const covers = useCovers(top);
  const whole = report.query.from === null && report.query.to === null;
  const repeats = top.some((track) => track.plays > 1);
  return (
    <div className="scroll-view history-overview">
      <p className="history-headline">
        {headline(totals, whole && report.query.sets === "all")}
      </p>
      {totals.plays > 0 && (
        <>
          <dl className="history-stats">
            <Stat label="Plays" value={totals.plays.toLocaleString()} info />
            <Stat label="Tracks" value={totals.tracks.toLocaleString()} />
            <Stat label="Sets" value={totals.sets.toLocaleString()} />
            <Stat
              label="Time playing"
              value={roughHours(totals.playing_ms)}
              info
            />
          </dl>
          {months.length > 1 && (
            <Figure
              title="Plays by month"
              table={{
                head: ["Month", "Plays", "Sets"],
                rows: months.map((m) => [monthName(m.month), m.plays, m.sets]),
              }}
            >
              <Columns
                label={`Plays by month from ${monthName(months[0].month)} to ${monthName(months[months.length - 1].month)}`}
                columns={months.map((m) => ({
                  label: monthName(m.month),
                  value: m.plays,
                  text: `${monthName(m.month)}: ${plural(m.plays, "play")}, ${plural(m.sets, "set")}`,
                }))}
              />
            </Figure>
          )}
          <div className="history-columns">
            <Figure
              title={repeats ? "Your most played" : "Tracks you've played"}
            >
              <ol className="history-list">
                {top.map((track) => (
                  <li key={track.song.key}>
                    <button
                      type="button"
                      onClick={() => showHistoryTrack(track.song.key)}
                    >
                      <Cover
                        key={covers.get(track.song.track_id ?? -1) ?? ""}
                        path={covers.get(track.song.track_id ?? -1)}
                      />
                      <span className="history-song">
                        <strong>{track.song.title}</strong>
                        <span className="dim">{track.song.artist ?? ""}</span>
                      </span>
                      <span className="num">{plural(track.plays, "play")}</span>
                    </button>
                  </li>
                ))}
              </ol>
            </Figure>
            <div>
              {sets.length > 0 && (
                <Figure title="Your latest sets">
                  <ol className="history-list">
                    {sets.slice(0, LISTED).map((set) => (
                      <li key={set.id}>
                        <button
                          type="button"
                          onClick={() => showHistorySet(set.id)}
                        >
                          <span className="history-song">
                            <strong>
                              {dayName(set.date)}
                              {set.label && ` · ${LABEL_NAMES[set.label]}`}
                            </strong>
                            <span className="dim">
                              {roughHours(set.playing_ms)}
                            </span>
                          </span>
                          <span className="num">
                            {plural(set.tracks, "track")}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ol>
                </Figure>
              )}
              {missed.length > 0 && (
                <Figure title="Not played lately" topic="history.lately">
                  <ol className="history-list">
                    {missed.slice(0, LISTED).map((track) => (
                      <li key={track.song.key}>
                        <button
                          type="button"
                          title={songName(track.song)}
                          onClick={() => showHistoryTrack(track.song.key)}
                        >
                          <span className="history-song">
                            <strong>{track.song.title}</strong>
                            <span className="dim">
                              {track.song.artist ?? ""}
                            </span>
                          </span>
                          <span className="dim">
                            last in {monthName(track.last_date.slice(0, 7))}
                          </span>
                        </button>
                      </li>
                    ))}
                  </ol>
                </Figure>
              )}
            </div>
          </div>
          <button
            type="button"
            className="link-button"
            onClick={() => useHistory.setState({ level: "explore" })}
          >
            Explore your tracks and sets
          </button>
        </>
      )}
    </div>
  );
}
