import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import {
  setHistoryExploreTab,
  useHistory,
  type ExploreTab,
} from "../store/history";
import { ArtistsTab } from "./history/ArtistsTab";
import { SetsTab } from "./history/SetsTab";
import { TracksTab } from "./history/TracksTab";
import { TransitionsTab } from "./history/TransitionsTab";
import { VibesTab } from "./history/VibesTab";
import { KeptPanels } from "./HistoryPanels";
import { Tabs } from "./HistoryView";

export { ShareBar } from "./history/shared";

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
        onSelect={setHistoryExploreTab}
      />
      <KeptPanels
        names={TABS}
        current={tab}
        panels={{
          tracks: () => <TracksTab report={report} />,
          artists: () => <ArtistsTab report={report} />,
          sets: () => <SetsTab report={report} />,
          transitions: () => <TransitionsTab report={report} />,
          vibes: () => <VibesTab report={report} />,
        }}
      />
    </>
  );
}
