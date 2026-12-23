import { ArrowLeft, FolderOpen } from "lucide-react";
import { isTauri } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import type { CollectionImportResult } from "../bindings/CollectionImportResult";
import type { CollectionReview } from "../bindings/CollectionReview";
import type { CollectionSource } from "../bindings/CollectionSource";
import type { PlaylistAction } from "../bindings/PlaylistAction";
import { backend, errorMessage } from "../lib/backend";
import { goTo } from "../store/actions";
import { reloadTracks, reloadVibes, useLibrary } from "../store/library";
import { CollectionFolderEditor } from "./CollectionFolderEditor";
import { CollectionPlaylistEditor } from "./CollectionPlaylistEditor";

const sourceOptions = {
  folder: {
    button: "Add music folders",
    title: "Choose music folders",
    mock: "/mock/Collection",
  },
  serato: {
    button: "Add Serato crates",
    title: "Choose Serato Subcrates folders",
    mock: "/mock/_Serato_/Subcrates",
  },
  rekordbox: {
    button: "Add Rekordbox XML",
    title: "Choose Rekordbox XML exports",
    mock: "/mock/rekordbox.xml",
  },
};

export function CollectionImportView() {
  const vibes = useLibrary((state) => state.vibes);
  const [sources, setSources] = useState<CollectionSource[]>([]);
  const [active, setActive] = useState(0);
  const [combine, setCombine] = useState<string[]>([]);
  const [review, setReview] = useState<CollectionReview | null>(null);
  const [result, setResult] = useState<CollectionImportResult | null>(null);
  const [busy, setBusy] = useState<"preview" | "apply" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshRequired, setRefreshRequired] = useState(false);
  const preview = review?.preview;
  const changed =
    sources !== preview?.sources || combine !== preview?.combine_folders;
  const blocked =
    !preview ||
    preview.folder_collisions.some((path) => !combine.includes(path)) ||
    preview.folders.some(
      (folder) =>
        folder.issues.length > 0 ||
        folder.collisions.length > 0 ||
        folder.blocked_paths > 0,
    ) ||
    preview.playlists.some(
      (playlist) => playlist && playlist.issues.length > 0,
    );
  const source = sources[active];
  const reviewedSource = preview?.sources[active];
  const sameSource =
    source &&
    reviewedSource?.kind === source.kind &&
    reviewedSource.path === source.path;
  const folder =
    sameSource && source.kind === "folder"
      ? preview?.folders.find((folder) => folder.root === source.path)
      : undefined;
  const playlist = sameSource ? preview?.playlists[active] : undefined;

  const refresh = async (
    requested: CollectionSource[],
    combineFolders: string[],
  ) => {
    if (requested.length === 0) {
      setReview(null);
      setResult(null);
      setError(null);
      return;
    }
    setBusy("preview");
    setError(null);
    setResult(null);
    try {
      const next = await backend.previewCollection(requested, combineFolders);
      setReview(next);
      setSources(next.preview.sources);
      setCombine(next.preview.combine_folders);
      setRefreshRequired(false);
    } catch (err) {
      setError(errorMessage(err));
      setRefreshRequired(true);
    } finally {
      setBusy(null);
    }
  };

  const pick = async (kind: CollectionSource["kind"]) => {
    const option = sourceOptions[kind];
    setBusy("preview");
    try {
      const selected = isTauri()
        ? await open({
            directory: kind !== "rekordbox",
            multiple: true,
            title: option.title,
            filters:
              kind === "rekordbox"
                ? [{ name: "Rekordbox XML", extensions: ["xml"] }]
                : undefined,
          })
        : [option.mock];
      if (selected === null) return;
      const paths = typeof selected === "string" ? [selected] : selected;
      const next = [...sources];
      for (const path of paths) {
        if (
          !next.some((source) => source.kind === kind && source.path === path)
        )
          next.push({ kind, path, rules: null });
      }
      if (next.length === sources.length) return;
      setSources(next);
      setActive(sources.length);
      setCombine([]);
      await refresh(next, []);
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(null);
    }
  };

  const remove = async () => {
    const next = sources.filter((_, index) => index !== active);
    setSources(next);
    setActive(Math.min(active, Math.max(0, next.length - 1)));
    setCombine([]);
    await refresh(next, []);
  };

  const apply = async () => {
    if (!review || changed || blocked || busy || refreshRequired) return;
    setBusy("apply");
    setError(null);
    try {
      const next = await backend.importCollection(review.revision);
      setResult(next);
      setRefreshRequired(true);
      await Promise.all([reloadTracks(), reloadVibes()]);
    } catch (err) {
      setError(errorMessage(err));
      setRefreshRequired(true);
    } finally {
      setBusy(null);
    }
  };

  const acceptSuggestions = () => {
    if (!preview || changed) return;
    setSources(
      sources.map((source, index) => {
        if (source.kind === "folder") return source;
        const groups = new Map<string, PlaylistAction>(
          Object.entries(source.rules?.groups ?? {}),
        );
        for (const group of preview.playlists[index]?.groups ?? []) {
          if (group.suggestion && !groups.has(group.key)) {
            groups.set(group.key, {
              kind: "folder",
              root: group.suggestion.root,
              relative: group.suggestion.relative,
            });
          }
        }
        return { ...source, rules: { groups: Object.fromEntries(groups) } };
      }),
    );
  };

  return (
    <div className="view collection-view scroll-view">
      <header className="view-header">
        <h1 className="view-title">Import Collection</h1>
        <button
          type="button"
          className="btn btn-small view-header-action"
          disabled={busy === "apply"}
          onClick={() => goTo("library")}
        >
          <ArrowLeft size={14} aria-hidden="true" /> All Tracks
        </button>
      </header>
      {busy && (
        <p className="dim" role="status">
          {busy === "preview"
            ? "Planning collection import…"
            : "Indexing tracks and applying vibe assignments…"}
        </p>
      )}
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      {sources.length === 0 && !busy && (
        <div className="empty">
          <p>
            Add music folders, Serato crates, or Rekordbox XML playlists to
            review how they map to vibes together. Your files stay where they
            are.
          </p>
          <div className="collection-toolbar">
            {(Object.keys(sourceOptions) as CollectionSource["kind"][]).map(
              (kind) => (
                <button
                  type="button"
                  className={kind === "folder" ? "btn btn-primary" : "btn"}
                  key={kind}
                  onClick={() => void pick(kind)}
                >
                  {kind === "folder" && (
                    <FolderOpen size={14} aria-hidden="true" />
                  )}{" "}
                  {sourceOptions[kind].button}
                </button>
              ),
            )}
          </div>
        </div>
      )}
      {sources.length > 0 && (
        <div className="collection-workspace" inert={busy !== null}>
          <div className="collection-toolbar">
            {(Object.keys(sourceOptions) as CollectionSource["kind"][]).map(
              (kind) => (
                <button
                  type="button"
                  className="btn btn-small"
                  key={kind}
                  onClick={() => void pick(kind)}
                >
                  {sourceOptions[kind].button}
                </button>
              ),
            )}
          </div>
          {sources.length > 0 && (
            <div className="collection-toolbar">
              <label className="collection-toolbar">
                Source
                <select
                  value={active}
                  onChange={(event) =>
                    setActive(Number(event.currentTarget.value))
                  }
                >
                  {sources.map(({ kind, path }, index) => (
                    <option key={`${kind}:${path}`} value={index}>
                      {path}
                    </option>
                  ))}
                </select>
              </label>
              <button
                type="button"
                className="btn btn-small"
                onClick={() => void remove()}
              >
                Remove source
              </button>
            </div>
          )}
          {result ? (
            <div role="status">
              <p>
                {result.indexed} tracks indexed · {result.assigned} vibe
                assignments added
              </p>
              {result.warnings.length > 0 && (
                <details>
                  <summary>
                    {result.warnings.length} files indexed with read warnings
                  </summary>
                  <ul>
                    {result.warnings.map(({ path, reason }) => (
                      <li key={path}>
                        {path} · {reason}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
              {result.indexed === 0 &&
                result.assigned === 0 &&
                !result.saved_rules && <p>No changes to apply.</p>}
              <button
                type="button"
                className="btn"
                onClick={() =>
                  void refresh(
                    sources.map((source) => ({ ...source, rules: null })),
                    combine,
                  )
                }
              >
                Preview again
              </button>
            </div>
          ) : (
            sources.length > 0 && (
              <>
                <div className="collection-toolbar">
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() => void refresh(sources, combine)}
                  >
                    Refresh preview
                  </button>
                  <button
                    type="button"
                    className="btn btn-primary btn-small"
                    disabled={
                      changed || blocked || refreshRequired || busy !== null
                    }
                    onClick={() => void apply()}
                  >
                    Apply import
                  </button>
                  {!changed &&
                    preview?.playlists.some((playlist) =>
                      playlist?.groups.some((group) => group.suggestion),
                    ) && (
                      <button
                        type="button"
                        className="btn btn-small"
                        onClick={acceptSuggestions}
                      >
                        Accept all suggested matches
                      </button>
                    )}
                </div>
                {preview?.folder_collisions.map((path) => (
                  <label className="collection-checkbox" key={path}>
                    <input
                      type="checkbox"
                      checked={combine.includes(path)}
                      onChange={(event) =>
                        setCombine(
                          event.currentTarget.checked
                            ? [...combine, path]
                            : combine.filter((item) => item !== path),
                        )
                      }
                    />
                    Combine folders across sources mapped to {path}
                  </label>
                ))}
                {changed ? (
                  <p className="dim small" role="status">
                    Refresh the preview to review your changes.
                  </p>
                ) : (
                  preview && (
                    <p className="dim small" role="status">
                      {preview.new_tracks} new tracks · {preview.assignments}{" "}
                      new assignments · {preview.index_only} index only
                    </p>
                  )
                )}
                {preview && blocked && (
                  <p className="error-text small">
                    Review sources with unresolved mappings or unreadable
                    folders before applying.
                  </p>
                )}
                {folder && source.kind === "folder" && source.rules && (
                  <CollectionFolderEditor
                    key={folder.root}
                    preview={folder}
                    rules={source.rules}
                    vibes={vibes}
                    setRules={(rules) => {
                      setCombine([]);
                      setSources(
                        sources.map((item, index) =>
                          index === active ? { ...source, rules } : item,
                        ),
                      );
                    }}
                  />
                )}
                {playlist && source.kind !== "folder" && source.rules && (
                  <CollectionPlaylistEditor
                    preview={playlist}
                    rules={source.rules}
                    folders={preview?.folders ?? []}
                    vibes={vibes}
                    setRules={(rules) =>
                      setSources(
                        sources.map((item, index) =>
                          index === active ? { ...source, rules } : item,
                        ),
                      )
                    }
                  />
                )}
              </>
            )
          )}
        </div>
      )}
    </div>
  );
}
