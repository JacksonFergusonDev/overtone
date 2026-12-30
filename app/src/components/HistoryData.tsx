import type { PlayHistoryReport } from "../bindings/PlayHistoryReport";
import { setHistoryDataTab, useHistory, type DataTab } from "../store/history";
import { CompareTab } from "./history/CompareTab";
import { HabitsTab } from "./history/HabitsTab";
import { LibraryTab } from "./history/LibraryTab";
import { LogTab } from "./history/LogTab";
import { MixingTab } from "./history/MixingTab";
import { RulesTab } from "./history/RulesTab";
import { HistoryMatches } from "./HistoryMatches";
import { KeptPanels } from "./HistoryPanels";
import { Tabs } from "./HistoryView";

const TABS: Record<DataTab, string> = {
  habits: "Habits",
  library: "Played and owned",
  mixing: "Mixing",
  compare: "Compare",
  log: "Log",
  matches: "Matches",
  rules: "Rules and export",
};

export function HistoryData({ report }: { report: PlayHistoryReport }) {
  const tab = useHistory((s) => s.dataTab);
  return (
    <>
      <Tabs
        small
        label="Data"
        names={TABS}
        current={tab}
        onSelect={setHistoryDataTab}
      />
      <KeptPanels
        names={TABS}
        current={tab}
        panels={{
          habits: () => <HabitsTab report={report} />,
          library: () => <LibraryTab report={report} />,
          mixing: () => <MixingTab report={report} />,
          compare: () => <CompareTab report={report} />,
          log: () => <LogTab report={report} />,
          matches: () => <HistoryMatches report={report} />,
          rules: () => <RulesTab report={report} />,
        }}
      />
    </>
  );
}
