import type { PlayHistoryReport } from "../../bindings/PlayHistoryReport";
import type { VibePlays } from "../../bindings/VibePlays";
import { countOf, MINIMUM, percent } from "../../lib/playHistory";
import { showVibe } from "../../store/ui";
import { HistoryTable, type HistoryColumn } from "../HistoryTable";
import { InfoButton } from "../InfoButton";
import { ShareBar } from "./shared";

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

export function VibesTab({ report }: { report: PlayHistoryReport }) {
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
