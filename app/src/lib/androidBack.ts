import { matchesMedia, PHONE_LAYOUT } from "../hooks/useMediaQuery";
import { closeContextMenu, useContextMenu } from "../store/contextMenu";
import { settleConfirm } from "../store/confirm";
import { closeInfo, useInfo } from "../store/info";
import { setDoubleSheetOpen, useQuickDouble } from "../store/quickDouble";
import {
  closeModal,
  isTool,
  showVibe,
  closeTrackInspect,
  setInspectorOpen,
  setView,
  useUi,
} from "../store/ui";
import { setVisualizerFullscreen, useVisualizer } from "../store/visualizer";

/**
 * Steps back one level: the topmost menu, explanation, or dialog, fullscreen Visualizer,
 * Quick Double's controls sheet, the Inspector, the track inspector, then
 * any other tab back to Library.
 * Returns false when already at the Library with nothing to dismiss, so the
 * Android shell can ask for a second back to exit.
 */
export function handleAndroidBack(): boolean {
  if (useContextMenu.getState().open) {
    closeContextMenu();
    return true;
  }
  if (useInfo.getState().topic !== null) {
    closeInfo();
    return true;
  }
  const ui = useUi.getState();
  if (ui.modal === "confirm") {
    settleConfirm(false);
    return true;
  }
  if (ui.modal !== null) {
    closeModal();
    return true;
  }
  if (ui.playerExpanded) {
    useUi.setState({ playerExpanded: false });
    return true;
  }
  if (ui.view === "visualizer" && useVisualizer.getState().fullscreen) {
    setVisualizerFullscreen(false);
    return true;
  }
  if (ui.view === "double" && useQuickDouble.getState().sheetOpen) {
    setDoubleSheetOpen(false);
    return true;
  }
  if (ui.inspectorOpen && (ui.view === "library" || ui.view === "review")) {
    setInspectorOpen(false);
    return true;
  }
  if (ui.view === "inspect") {
    closeTrackInspect();
    return true;
  }
  if (matchesMedia(PHONE_LAYOUT)) {
    if (isTool(ui.view)) {
      setView("tools");
      return true;
    }
    if (ui.view === "library" && ui.vibeFilter !== null) {
      setView("vibes");
      return true;
    }
    if (ui.view !== "library") {
      showVibe(null);
      return true;
    }
  }
  if (ui.view !== "library") {
    setView("library");
    return true;
  }
  return false;
}
