import { useHotkeys } from "react-hotkeys-hook";
import type { SpectrogramInspection } from "./useSpectrogramInspection";

interface SpectrogramHotkeysOptions {
  /** Whether the page is on screen. Both pages stay mounted while hidden. */
  isActive: boolean;
  inspection: SpectrogramInspection;
  hasPrev: boolean;
  hasNext: boolean;
  /** Shows the previous or next item in the list the page was opened from. */
  onStep: (delta: -1 | 1) => void;
  /** Leaves the page. Esc does this once the zoom is reset. */
  onClose: () => void;
}

/** The shortcuts that Track Inspector and Check inspection have in common. */
export function useSpectrogramHotkeys({
  isActive,
  inspection: { log, setLogScale, zoomed, zoomBy, resetViewport },
  hasPrev,
  hasNext,
  onStep,
  onClose,
}: SpectrogramHotkeysOptions): void {
  useHotkeys("l", () => setLogScale(!log), {
    scopes: "inspector",
    enabled: isActive,
  });
  useHotkeys("0", resetViewport, {
    scopes: "inspector",
    enabled: isActive,
  });
  // Typing + usually takes Shift, and the default splitKey is + itself.
  useHotkeys(["+", "shift|+", "="], () => zoomBy(1.5), {
    scopes: "inspector",
    enabled: isActive,
    splitKey: "|",
    useKey: true,
    preventDefault: true,
  });
  useHotkeys("-", () => zoomBy(1 / 1.5), {
    scopes: "inspector",
    enabled: isActive,
    useKey: true,
    preventDefault: true,
  });
  useHotkeys("[", () => onStep(-1), {
    scopes: "inspector",
    enabled: isActive && hasPrev,
    useKey: true,
  });
  useHotkeys("]", () => onStep(1), {
    scopes: "inspector",
    enabled: isActive && hasNext,
    useKey: true,
  });
  useHotkeys(
    "escape",
    () => {
      if (zoomed) resetViewport();
      else onClose();
    },
    { scopes: "inspector", enabled: isActive },
  );
}
