import { getCurrentWebview } from "@tauri-apps/api/webview";
import { Upload } from "lucide-react";
import { useEffect, useState } from "react";
import { backend, errorMessage } from "../lib/backend";
import { reloadTracks, useLibrary } from "../store/library";
import { playTrack, usePlayer } from "../store/player";
import { notify, notifyError } from "../store/toasts";
import { useUi } from "../store/ui";

/**
 * Listens for native OS file/folder drops (e.g. from macOS Finder) anywhere
 * on the window, indexes them in place, and reloads the library.
 */
export function FileDropZone() {
  const [hovering, setHovering] = useState(false);

  useEffect(() => {
    if (typeof window === "undefined" || !("__TAURI_INTERNALS__" in window)) {
      return;
    }

    let unlisten: (() => void) | undefined;
    let active = true;

    void getCurrentWebview()
      .onDragDropEvent((event) => {
        if (!active) return;
        const payload = event.payload;
        if (payload.type === "enter" || payload.type === "over") {
          setHovering(true);
        } else if (payload.type === "leave") {
          setHovering(false);
        } else if (payload.type === "drop") {
          setHovering(false);
          const paths = payload.paths;
          if (!paths || paths.length === 0) return;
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

  if (!hovering) return null;

  return (
    <div className="file-drop-overlay" aria-live="polite">
      <div className="file-drop-card">
        <Upload size={28} aria-hidden="true" />
        <p className="file-drop-title">Drop audio files or folders to import</p>
        <p className="dim small">
          Files are indexed in place and never moved or copied.
        </p>
      </div>
    </div>
  );
}

async function handleDroppedPaths(paths: string[]): Promise<void> {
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
        `Couldn't import ${report.failed.length} item(s): ${report.failed[0]?.reason ?? "unknown error"}`,
      );
      return;
    } else {
      notify("No supported audio files found in dropped items");
      return;
    }

    // If dropped while in the Visualizer (or nothing is playing), start playing the first new/matched track.
    const view = useUi.getState().view;
    const playing = usePlayer.getState().playing;
    if (view === "visualizer" || !playing) {
      const tracks = useLibrary.getState().tracks;
      let targetId: number | null = null;
      for (const [id, track] of tracks) {
        if (!beforeIds.has(id)) {
          targetId = id;
          break;
        }
        if (
          paths.some(
            (p) =>
              track.path === p || track.path.endsWith(`/${p.split("/").pop()}`),
          )
        ) {
          targetId = id;
        }
      }
      if (targetId !== null) {
        playTrack(targetId);
      }
    }
  } catch (err) {
    notifyError(`Import failed: ${errorMessage(err)}`);
  }
}
