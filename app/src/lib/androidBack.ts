import { matchesMedia, PHONE_LAYOUT } from "../hooks/useMediaQuery";
import { selectSet, useSets } from "../store/sets";
import { selectSetSheet, useSetSheets } from "../store/setSheets";
import { closeContextMenu, useContextMenu } from "../store/contextMenu";
import { settleChoice, settleConfirm, useConfirm } from "../store/confirm";
import { closeInfo, useInfo } from "../store/info";
import { setDoubleSheetOpen, useQuickDouble } from "../store/quickDouble";
import {
  closeModal,
  isTool,
  closeTrackInspect,
  setInspectorOpen,
  setQueueOpen,
  setView,
  useUi,
} from "../store/ui";
import { setVisualizerFullscreen, useVisualizer } from "../store/visualizer";

/**
 * Steps back one level: the topmost menu, explanation, or dialog, the
 * queue, the expanded player, fullscreen Visualizer, Quick Double's controls
 * sheet, the Inspector, the track inspector, an open set, then any other tab back to
 * Vibes.
 * Returns false when already at Vibes with nothing to dismiss, so the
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
    if (useConfirm.getState().choiceRequest) settleChoice(null);
    else settleConfirm(false);
    return true;
  }
  if (ui.modal !== null) {
    closeModal();
    return true;
  }
  const immersive =
    ui.view === "visualizer" && useVisualizer.getState().fullscreen;
  if (ui.queueOpen && ui.view !== "double" && !immersive) {
    setQueueOpen(false);
    return true;
  }
  if (ui.playerExpanded) {
    useUi.setState({ playerExpanded: false });
    return true;
  }
  if (immersive) {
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
  if (ui.view === "planned" && useSetSheets.getState().selected !== null) {
    selectSetSheet(null);
    return true;
  }
  const phone = matchesMedia(PHONE_LAYOUT);
  if (phone && ui.view === "sets" && useSets.getState().selected !== null) {
    selectSet(null);
    return true;
  }
  if (phone && isTool(ui.view)) {
    setView("tools");
    return true;
  }
  if (ui.view !== "vibes") {
    setView("vibes");
    return true;
  }
  return false;
}
