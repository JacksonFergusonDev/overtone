import { isAndroid, isMac } from "../../lib/platform";
import { focusSearch, goTo, openTable } from "../../store/actions";
import { setPlaysColumn, useHistory } from "../../store/history";
import { useSets } from "../../store/sets";
import { setTheme, useTheme, type Theme } from "../../store/theme";
import { canUndo, undoLatest, useToasts } from "../../store/toasts";
import {
  activeTable,
  navView,
  openModal,
  setQueueOpen,
  setView,
  toggleInspector,
  useUi,
  type View,
} from "../../store/ui";
import {
  setSceneBars,
  setVisualizerCoverTint,
  setVisualizerHdr,
  setVisualizerScene,
  useVisualizer,
  type VisualizerScene,
} from "../../store/visualizer";
import { immersive, showing, ui, type Command, type MenuDomain } from "./types";

const visualizer = () => useVisualizer.getState();

function view(name: View, open: () => void = () => goTo(name)): Command {
  return {
    run: open,
    checked: () =>
      navView(ui()) === name &&
      (name !== "library" || ui().vibeFilter === null),
  };
}

const scene = (id: VisualizerScene): Command => ({
  run: () => setVisualizerScene(id),
  enabled: () => showing("visualizer"),
  checked: () => visualizer().scene === id,
});

const bars = (count: 8 | 16): Command => ({
  run: () => setSceneBars(count),
  enabled: () => showing("visualizer"),
  checked: () => visualizer().sceneBars === count,
});

const theme = (name: Theme): Command => ({
  run: () => setTheme(name),
  checked: () => useTheme.getState().theme === name,
});

export const navigationDomain: MenuDomain = {
  stores: [useUi, useVisualizer, useTheme, useHistory, useToasts, useSets],
  commands: {
    "app.settings": { run: () => goTo("settings") },

    "edit.undoLatest": { run: undoLatest, enabled: canUndo },
    "edit.find": {
      run: focusSearch,
      enabled: () =>
        activeTable() !== null ||
        showing("double") ||
        (showing("sets") &&
          (useSets.getState().catalog?.recordings.length ?? 0) > 0),
    },

    // The sidebar's button goes back to the list opened last. This item doesn't,
    // because All Tracks has one of its own.
    "view.vibes": view("vibes", () => setView("vibes")),
    "view.library": view("library", () => openTable("library")),
    "view.sets": view("sets"),
    "view.blocks": { ...view("blocks"), enabled: () => !isAndroid() },
    "view.history": view("history"),
    "view.review": view("review", () => openTable("review")),
    "view.check": view("check"),
    "view.double": view("double"),
    "view.health": { ...view("health"), enabled: () => !isAndroid() },
    "view.duplicates": view("duplicates"),
    "view.visualizer": view("visualizer"),
    // DJ software sync is desktop-only.
    "view.sync": { ...view("sync"), enabled: () => !isAndroid() },
    "view.inspector": {
      run: toggleInspector,
      enabled: () => activeTable() !== null,
      checked: () => ui().inspectorOpen && !ui().queueOpen,
    },
    "view.queue": {
      run: () => setQueueOpen(!ui().queueOpen),
      enabled: () => !showing("double") && !immersive(),
      checked: () => ui().queueOpen,
    },
    "view.playsColumn": {
      run: () => setPlaysColumn(!useHistory.getState().playsColumn),
      checked: () => useHistory.getState().playsColumn,
    },

    "visualizer.particles": scene("particles"),
    "visualizer.blackHole": scene("blackHole"),
    "visualizer.pulsar": scene("pulsar"),
    "visualizer.ink": scene("ink"),
    "visualizer.fractal": scene("fractal"),
    "visualizer.oscilloscope": scene("oscilloscope"),
    "visualizer.bars8": bars(8),
    "visualizer.bars16": bars(16),
    "visualizer.coverTint": {
      run: () => setVisualizerCoverTint(!visualizer().coverTint),
      enabled: () => showing("visualizer"),
      checked: () => visualizer().coverTint,
    },
    "visualizer.hdr": {
      run: () => setVisualizerHdr(!visualizer().hdr),
      enabled: () => showing("visualizer") && isMac(),
      checked: () => visualizer().hdr,
    },

    "theme.overtone": theme("overtone"),
    "theme.instrument": theme("instrument"),
    "theme.sleeve": theme("sleeve"),

    "help.shortcuts": { run: () => openModal("shortcuts") },
  },
};
