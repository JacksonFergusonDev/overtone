import { useEffect } from "react";
import { HotkeysProvider } from "react-hotkeys-hook";
import { CheckView } from "./components/CheckView";
import { ContextMenu } from "./components/ContextMenu";
import { DuplicatesView } from "./components/DuplicatesView";
import { FileDropZone } from "./components/FileDropZone";
import { InfoPopover } from "./components/InfoButton";
import { Inspector } from "./components/Inspector";
import { handleAndroidBack } from "./lib/androidBack";
import { LibraryView } from "./components/LibraryView";
import {
  ConfirmDialog,
  ShortcutsOverlay,
  StatusBar,
  Toasts,
} from "./components/Overlays";
import { PlayerBar } from "./components/PlayerBar";
import { QuickDoubleView } from "./components/QuickDoubleView";
import { QuickTagPalette } from "./components/QuickTagPalette";
import { SettingsView } from "./components/SettingsView";
import { Sidebar } from "./components/Sidebar";
import { SyncView } from "./components/SyncView";
import { TrackInspectView } from "./components/TrackInspectView";
import { VisualizerView } from "./components/VisualizerView";
import {
  BASE_SCOPES,
  useGlobalHotkeys,
  useModalScopes,
} from "./hooks/useAppHotkeys";
import { loadAppleFeatures } from "./store/apple";
import { loadLibrary, useLibrary } from "./store/library";
import {
  restoreVolume,
  shareAudioFocus,
  subscribeMediaCommands,
} from "./store/player";
import { useUi, type View } from "./store/ui";
import { useVisualizer } from "./store/visualizer";
import { openStageAfterLaunch } from "./lib/visualizer/appStage";
import "./fonts.css";
import "./styles.css";
import "./details.css";
import "./themes/instrument.css";
import "./themes/sleeve.css";

const VIEWS: { view: View; render: () => React.ReactNode }[] = [
  { view: "library", render: () => <LibraryView tableKey="library" /> },
  { view: "review", render: () => <LibraryView tableKey="review" /> },
  { view: "check", render: () => <CheckView /> },
  { view: "inspect", render: () => <TrackInspectView /> },
  { view: "double", render: () => <QuickDoubleView /> },
  { view: "duplicates", render: () => <DuplicatesView /> },
  { view: "visualizer", render: () => <VisualizerView /> },
  { view: "sync", render: () => <SyncView /> },
  { view: "settings", render: () => <SettingsView /> },
];

function Shell() {
  useModalScopes();
  useEffect(() => {
    window.__overtoneBack = handleAndroidBack;
    return () => {
      delete window.__overtoneBack;
    };
  }, []);
  useGlobalHotkeys();
  useEffect(() => openStageAfterLaunch(), []);
  const view = useUi((s) => s.view);
  const visited = useUi((s) => s.visited);
  const modal = useUi((s) => s.modal);
  const inspectorOpen = useUi((s) => s.inspectorOpen);
  const immersive = useVisualizer((s) => s.fullscreen) && view === "visualizer";
  const showInspector =
    inspectorOpen && (view === "library" || view === "review");
  // Quick Double has its own transport and owns the audio engine while you
  // use it, so the library player bar would control nothing that is playing.
  const playerHidden = view === "double";

  return (
    <div
      className={`app${showInspector ? " with-inspector" : ""}${immersive ? " immersive" : ""}${playerHidden ? " player-hidden" : ""}`}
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
        {VIEWS.filter(({ view: v }) => visited.has(v)).map(
          ({ view: v, render }) => (
            <section
              key={v}
              className="view-slot"
              hidden={v !== view}
              aria-label={v}
            >
              {render()}
            </section>
          ),
        )}
      </main>
      {showInspector && <Inspector />}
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
    subscribeMediaCommands();
    restoreVolume();
    return shareAudioFocus();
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
