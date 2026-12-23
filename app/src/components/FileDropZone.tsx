import { plural } from "../lib/format";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Upload } from "lucide-react";
import { useEffect, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { droppedTrackId } from "../lib/drop";
import { goTo } from "../store/actions";
import { isCheckDropPath, runCheck } from "../store/check";
import { reloadTracks, useLibrary } from "../store/library";
import { playTrack } from "../store/player";
import { dropTrackDrag, trackDragOver, useTrackDrag } from "../store/trackDrag";
import { notify, notifyError } from "../store/toasts";
import { useUi } from "../store/ui";
import { CheckIcon } from "./icons";

/**
 * Listens for native OS file/folder drops (e.g. from macOS Finder) anywhere
 * on the window, indexes them in place, and reloads the library.
 */
export function FileDropZone() {
  const [hoverMode, setHoverMode] = useState<"import" | "check" | null>(null);

  useEffect(() => {
    if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
      return;
    }

    let unlisten: (() => void) | undefined;
    let active = true;
    // Whether the drag in progress carries files from outside the app. A
    // drag of table rows carries none and goes to `trackDrag` instead.
    let files = false;
    // Tauri types the position as physical, but on macOS wry reports
    // AppKit points from the webview's top left, which are CSS pixels.
    const css = (p: { x: number; y: number }) => ({ x: p.x, y: p.y });

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (!active) return;
        const payload = event.payload;
        if (payload.type === "enter") {
          files = payload.paths.length > 0;
          if (files) {
            const shouldCheck =
              useUi.getState().view === "check" ||
              payload.paths.some(isCheckDropPath);
            setHoverMode(shouldCheck ? "check" : "import");
          } else {
            setHoverMode(null);
            const { x, y } = css(payload.position);
            trackDragOver(x, y);
          }
        } else if (payload.type === "over") {
          if (!files) {
            const { x, y } = css(payload.position);
            trackDragOver(x, y);
          }
        } else if (payload.type === "leave") {
          setHoverMode(null);
          useTrackDrag.setState({ overVibe: null });
        } else if (payload.type === "drop") {
          setHoverMode(null);
          if (!files) {
            const { x, y } = css(payload.position);
            dropTrackDrag(x, y);
            return;
          }
          const paths = payload.paths;
          if (!paths || paths.length === 0) return;
          if (
            useUi.getState().view === "check" ||
            paths.some(isCheckDropPath)
          ) {
            goTo("check");
            void runCheck(paths);
            return;
          }
          void handleDroppedPaths(paths);
        }
      })
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {
        // Ignore if drag-drop listener is unavailable in this environment.
      });

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  if (!hoverMode) return null;

  return (
    <div className="file-drop-overlay" aria-live="polite">
      <div className="file-drop-card">
        {hoverMode === "check" ? (
          <>
            <CheckIcon size={28} aria-hidden="true" />
            <p className="file-drop-title">
              Drop files, folders, or archives to check quality
            </p>
            <p className="dim small">
              Files are analyzed read-only and never imported into your library.
            </p>
          </>
        ) : (
          <>
            <Upload size={28} aria-hidden="true" />
            <p className="file-drop-title">
              Drop audio files or folders to import
            </p>
            <p className="dim small">
              Files are indexed in place and never moved or copied.
            </p>
          </>
        )}
      </div>
    </div>
  );
}

async function handleDroppedPaths(paths: string[]): Promise<void> {
  const droppedOnVisualizer = useUi.getState().view === "visualizer";
  try {
    const beforeIds = new Set(useLibrary.getState().tracks.keys());
    const report = await backend.importPaths(paths);
    await reloadTracks();

    const importedCount = report.added + report.updated;
    if (importedCount > 0) {
      notify(
        `Imported ${importedCount} ${importedCount === 1 ? "track" : "tracks"}`,
      );
    } else if (report.unchanged > 0) {
      notify("Dropped tracks are already in your library");
    } else if (report.failed.length > 0) {
      notifyError(
        `Couldn't import ${plural(report.failed.length, "item")}: ${report.failed[0]?.reason ?? "unknown error"}`,
      );
      return;
    } else {
      notify("No supported audio files found in dropped items");
      return;
    }

    // Dropping onto the Visualizer starts playing the dropped track.
    if (droppedOnVisualizer) {
      const targetId = droppedTrackId(
        paths,
        useLibrary.getState().tracks,
        beforeIds,
      );
      if (targetId !== null) playTrack(targetId);
    }
  } catch (err) {
    notifyError(`Import failed: ${errorMessage(err)}`);
  }
}
