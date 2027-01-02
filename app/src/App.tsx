import { useEffect } from "react";
import { HotkeysProvider } from "react-hotkeys-hook";
import { BlocksView } from "./components/BlocksView";
import { CheckView } from "./components/CheckView";
import { CollectionImportView } from "./components/CollectionImportView";
import { ContextMenu } from "./components/ContextMenu";
import { DuplicatesView } from "./components/DuplicatesView";
import { FileDropZone } from "./components/FileDropZone";
import { InfoPopover } from "./components/InfoButton";
import { HistoryView } from "./components/HistoryView";
import { HealthView } from "./components/HealthView";
import { HomeView } from "./components/HomeView";
import { Inspector } from "./components/Inspector";
import { PHONE_LAYOUT, useMediaQuery } from "./hooks/useMediaQuery";
import { handleAndroidBack } from "./lib/androidBack";
import { backend, errorMessage } from "./lib/backend";
import { isAndroid, listenForAndroidSetsFolder } from "./lib/platform";
import { LibraryView } from "./components/LibraryView";
import {
  ConfirmDialog,
  ShortcutsOverlay,
  StatusBar,
  Toasts,
} from "./components/Overlays";
import { PlannedSetsView } from "./components/PlannedSetsView";
import { PlayerBar } from "./components/PlayerBar";
import { QueuePanel } from "./components/QueuePanel";
import { QuickDoubleView } from "./components/QuickDoubleView";
import { QuickTagPalette } from "./components/QuickTagPalette";
import { SetsView } from "./components/SetsView";
import { SettingsView } from "./components/SettingsView";
import { Sidebar, VibesView, ToolsView } from "./components/Sidebar";
import { SyncView } from "./components/SyncView";
import { TrackInspectView } from "./components/TrackInspectView";
import { VisualizerView } from "./components/VisualizerView";
import {
  BASE_SCOPES,
  useGlobalHotkeys,
  useModalScopes,
} from "./hooks/useAppHotkeys";
import { connectMenuBar, hasMenuBar } from "./menu/bridge";
import { loadAppleFeatures } from "./store/apple";
import { loadBlocks } from "./store/blocks";
import { loadEnergy } from "./store/energy";
import { preloadHistory, subscribePlayedOnSelection } from "./store/history";
import { loadLibrary, useLibrary } from "./store/library";
import { restoreVolume, subscribeMediaCommands } from "./store/player";
import { refreshSets, subscribeSetsPolling } from "./store/sets";
import { notifyError } from "./store/toasts";
import { recoverSyncsAtStart } from "./store/syncRecovery";
import { loadSetSheets } from "./store/setSheets";
import { setView, useUi, VIEW_NAMES, type View } from "./store/ui";
import { useVisualizer } from "./store/visualizer";
import { openStageAfterLaunch } from "./lib/visualizer/appStage";
import "./fonts.css";
import "./styles.css";
import "./details.css";
import "./themes/instrument.css";
import "./themes/sleeve.css";

function VibesHome() {
  const phone = useMediaQuery(PHONE_LAYOUT);
  return phone ? <VibesView phone /> : <HomeView />;
}

const VIEWS: { view: View; content: React.ReactNode }[] = [
  { view: "vibes", content: <VibesHome /> },
  { view: "sets", content: <SetsView /> },
  { view: "planned", content: <PlannedSetsView /> },
  { view: "blocks", content: <BlocksView /> },
  { view: "history", content: <HistoryView /> },
  { view: "tools", content: <ToolsView /> },
  { view: "library", content: <LibraryView tableKey="library" /> },
  { view: "collection", content: <CollectionImportView /> },
  { view: "review", content: <LibraryView tableKey="review" /> },
  { view: "check", content: <CheckView /> },
  { view: "inspect", content: <TrackInspectView /> },
  { view: "double", content: <QuickDoubleView /> },
  { view: "health", content: <HealthView /> },
  { view: "duplicates", content: <DuplicatesView /> },
  { view: "visualizer", content: <VisualizerView /> },
  { view: "sync", content: <SyncView /> },
  { view: "settings", content: <SettingsView /> },
];

function Shell() {
  useModalScopes();
  useEffect(() => {
    window.__overtoneBack = handleAndroidBack;
    return () => {
      delete window.__overtoneBack;
    };
  }, []);
  useEffect(() => {
    if (!isAndroid()) return;
    const fail = (error: unknown) => notifyError(errorMessage(error));
    return listenForAndroidSetsFolder((path) => {
      void backend
        .setAddFolder(path)
        .then(async () => {
          await refreshSets(true);
          setView("sets");
        })
        .catch(fail);
    }, fail);
  }, []);
  useEffect(() => subscribeSetsPolling(), []);
  useGlobalHotkeys();
  useEffect(() => (hasMenuBar() ? connectMenuBar() : undefined), []);
  useEffect(() => subscribePlayedOnSelection(), []);
  useEffect(() => (isAndroid() ? undefined : preloadHistory()), []);
  useEffect(() => openStageAfterLaunch(), []);
  const view = useUi((s) => s.view);
  const phone = useMediaQuery(PHONE_LAYOUT);
  const visited = useUi((s) => s.visited);
  const modal = useUi((s) => s.modal);
  const inspectorOpen = useUi((s) => s.inspectorOpen);
  const immersive = useVisualizer((s) => s.fullscreen) && view === "visualizer";
  const queueOpen = useUi((s) => s.queueOpen);
  // Quick Double shows its own transport. A library track keeps playing
  // under it until you press play on the double.
  const playerHidden = view === "double";
  const showQueue = queueOpen && !playerHidden && !immersive;
  const showInspector =
    inspectorOpen && !showQueue && (view === "library" || view === "review");

  return (
    <div
      className={`app${showInspector || showQueue ? " with-inspector" : ""}${immersive ? " immersive" : ""}${playerHidden ? " player-hidden" : ""}`}
      onContextMenu={(event) => {
        const target = event.target as HTMLElement | null;
        if (
          target?.closest(
            'input, textarea, [contenteditable="true"], [contenteditable=""]',
          )
        ) {
          return;
        }
        event.preventDefault();
      }}
    >
      <Sidebar />
      <main className="main">
        {/* Views stay mounted once shown, so scroll and selection survive. */}
        {VIEWS.filter(
          ({ view: v }) => visited.has(v) && (phone || v !== "tools"),
        ).map(({ view: v, content }) => (
          <section
            key={v}
            className="view-slot"
            hidden={v !== view}
            aria-label={VIEW_NAMES[v]}
          >
            {content}
          </section>
        ))}
      </main>
      {showInspector && <Inspector />}
      {showQueue && <QueuePanel />}
      <PlayerBar />
      <StatusBar />
      <Toasts />
      <FileDropZone />
      {modal === "palette" && <QuickTagPalette />}
      {modal === "shortcuts" && <ShortcutsOverlay />}
      <ConfirmDialog />
      <ContextMenu />
      <InfoPopover />
    </div>
  );
}

export default function App() {
  const load = useLibrary((s) => s.load);
  const error = useLibrary((s) => s.error);

  useEffect(() => {
    void loadLibrary();
    void loadAppleFeatures();
    void loadBlocks();
    void loadEnergy();
    void loadSetSheets();
    if (!isAndroid()) void recoverSyncsAtStart();
    const unsubscribeMedia = subscribeMediaCommands();
    restoreVolume();
    return unsubscribeMedia;
  }, []);

  if (load === "error") {
    return (
      <main className="fatal">
        <h1>Overtone</h1>
        <p className="error" role="alert">
          Couldn't open your library: {error}
        </p>
        <p className="dim">
          Quit and reopen Overtone after fixing the problem above.
        </p>
      </main>
    );
  }

  if (load !== "ready") {
    return (
      <main className="fatal">
        <p className="dim" role="status">
          Opening your library…
        </p>
      </main>
    );
  }

  return (
    <HotkeysProvider initiallyActiveScopes={BASE_SCOPES}>
      <Shell />
    </HotkeysProvider>
  );
}
