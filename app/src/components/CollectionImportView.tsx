import {
  ArrowLeft,
  LoaderCircle,
  FolderOpen,
  ListMusic,
  FileCode2,
} from "lucide-react";
import { open } from "../lib/fileDialog";
import { isTauri } from "../lib/platform";
import type { CollectionCandidate } from "../bindings/CollectionCandidate";
import { useState, useEffect, useCallback, useRef } from "react";
import type { CollectionImportResult } from "../bindings/CollectionImportResult";
import type { CollectionReview } from "../bindings/CollectionReview";
import type { CollectionSource } from "../bindings/CollectionSource";
import { backend, errorMessage, isCommandError } from "../lib/backend";
import { plural } from "../lib/format";
import { goTo } from "../store/actions";
import { reloadTracks, reloadVibes, useLibrary } from "../store/library";
import { CollectionImportStats } from "./CollectionImportStats";
import { CollectionFolderEditor } from "./CollectionFolderEditor";
import { CollectionPlaylistEditor } from "./CollectionPlaylistEditor";

const sourceOptions = {
  folder: {
    name: "Music folders",
    icon: FolderOpen,
    found: "Possible music collection",
    missing: "No likely collection found",
    hint: "Choose the top folder containing your tracks and subfolders.",
    button: "Add music folders",
    title: "Choose music folders",
    mock: "/mock/Collection",
  },
  serato: {
    name: "Serato crates",
    icon: ListMusic,
    found: "Serato crates found!",
    missing: "No Serato crates found",
    hint: "Choose Music/_Serato_/Subcrates, or _Serato_/Subcrates on your DJ drive.",
    button: "Add Serato crates",
    title: "Choose Serato Subcrates folders",
    mock: "/mock/_Serato_/Subcrates",
  },
  rekordbox: {
    name: "Rekordbox XML",
    icon: FileCode2,
    found: "Possible Rekordbox export",
    missing: "No likely XML export found",
    hint: "Export your collection as XML from Rekordbox, then choose the saved .xml file.",
    button: "Add Rekordbox XML",
    title: "Choose Rekordbox XML exports",
    mock: "/mock/rekordbox.xml",
  },
};

export function CollectionImportView() {
  const [found, setFound] = useState<CollectionCandidate[] | null>(null);
  const [searchFailed, setSearchFailed] = useState(false);
  useEffect(() => {
    let live = true;
    void backend.discoverCollection().then(
      (items) => {
        if (live) setFound(items);
      },
      () => {
        if (live) {
          setSearchFailed(true);
          setFound([]);
        }
      },
    );
    return () => {
      live = false;
    };
  }, []);
  const vibes = useLibrary((state) => state.vibes);
  const [sources, setSources] = useState<CollectionSource[]>([]);
  const [active, setActive] = useState(0);
  const [combine, setCombine] = useState<string[]>([]);
  const [review, setReview] = useState<CollectionReview | null>(null);
  const [result, setResult] = useState<CollectionImportResult | null>(null);
  const [busy, setBusy] = useState<"pick" | "preview" | "apply" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshRequired, setRefreshRequired] = useState(false);
  const version = useRef(0);
  const [stale, setStale] = useState(false);
  const editPreview = () => {
    version.current += 1;
    setRefreshRequired(false);
  };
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

  const refresh = useCallback(
    async (
      requested: CollectionSource[],
      combineFolders: string[],
      rescan = false,
    ) => {
      if (requested.length === 0) {
        setReview(null);
        setResult(null);
        setError(null);
        return;
      }
      const requestedVersion = version.current;
      setBusy("preview");
      setError(null);
      setResult(null);
      try {
        const next = await backend.previewCollection(
          requested,
          combineFolders,
          rescan,
        );
        if (requestedVersion !== version.current) return;
        setReview(next);
        setSources(next.preview.sources);
        setCombine(next.preview.combine_folders);
        setRefreshRequired(false);
        setStale(false);
      } catch (err) {
        if (requestedVersion !== version.current) return;
        setError(errorMessage(err));
        setRefreshRequired(true);
      } finally {
        setBusy(null);
      }
    },
    [],
  );

  useEffect(() => {
    if (
      (!changed && !stale) ||
      !sources.length ||
      busy ||
      refreshRequired ||
      result
    )
      return;
    const timer = window.setTimeout(
      () => void refresh(sources, combine, stale),
      350,
    );
    return () => window.clearTimeout(timer);
  }, [
    changed,
    stale,
    sources,
    combine,
    busy,
    refreshRequired,
    result,
    refresh,
  ]);

  const pick = async (kind: CollectionSource["kind"], candidate?: string) => {
    const option = sourceOptions[kind];
    setBusy("pick");
    try {
      const selected = candidate
        ? [candidate]
        : isTauri()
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
    if (!review || changed || stale || blocked || busy || refreshRequired)
      return;
    setBusy("apply");
    setError(null);
    try {
      const next = await backend.importCollection(review.revision);
      setResult(next);
      // The saved rules now point at the vibes this import created, so the next
      // preview has to load them instead of creating the same vibes again.
      setSources(sources.map((source) => ({ ...source, rules: null })));
      setRefreshRequired(true);
      await Promise.all([reloadTracks(), reloadVibes()]);
    } catch (err) {
      if (isCommandError(err) && err.code === "collection_changed") {
        setStale(true);
      } else {
        setError(errorMessage(err));
        setRefreshRequired(true);
      }
    } finally {
      setBusy(null);
    }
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
      {busy && busy !== "pick" && (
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
      <div className="collection-workspace" inert={busy !== null}>
        {sources.length === 0 && (
          <p>
            Choose sources to preview together. Your files stay in place and
            nothing is imported until you choose <strong>Apply import</strong>.
          </p>
        )}
        {searchFailed && (
          <p role="alert">
            Couldn’t search for sources. Choose them manually below.
          </p>
        )}
        <div className="collection-sources">
          {(Object.keys(sourceOptions) as CollectionSource["kind"][]).map(
            (kind) => {
              const option = sourceOptions[kind];
              const Icon = option.icon;
              const matches = found?.filter((item) => item.kind === kind);
              const searching = !found && kind === "serato";
              return (
                <section key={kind} aria-label={option.name}>
                  <strong className="collection-toolbar">
                    <Icon size={16} />
                    {option.name}
                  </strong>
                  {searching && (
                    <span className="dim small" role="status">
                      <LoaderCircle
                        className="collection-spin"
                        size={14}
                        aria-hidden="true"
                      />{" "}
                      Searching for your Serato crates…
                    </span>
                  )}
                  {matches && !searchFailed && (
                    <span
                      className={
                        matches.length ? "collection-found" : "dim small"
                      }
                      role="status"
                    >
                      {matches.length ? option.found : option.missing}
                    </span>
                  )}
                  {matches?.map((item) => {
                    const added = sources.some(
                      (s) => s.path === item.path && s.kind === item.kind,
                    );
                    return (
                      <div key={item.path} className="collection-candidate">
                        <span className="collection-source small">
                          {item.path}
                        </span>
                        {item.kind !== "rekordbox" && (
                          <span className="small">
                            {item.limited ? "At least " : ""}
                            {plural(
                              item.count,
                              item.kind === "folder" ? "audio file" : "crate",
                            )}
                          </span>
                        )}
                        <button
                          type="button"
                          className="btn btn-small btn-primary"
                          disabled={added}
                          onClick={() => void pick(kind, item.path)}
                        >
                          {added ? "Added" : "Review"}{" "}
                          {item.kind === "folder"
                            ? "folder"
                            : item.kind === "serato"
                              ? "crates"
                              : "XML"}
                        </button>
                      </div>
                    );
                  })}
                  <p className="dim small">{option.hint}</p>
                  <button
                    type="button"
                    className="btn btn-small"
                    onClick={() => void pick(kind)}
                  >
                    {option.button}
                  </button>
                </section>
              );
            },
          )}
        </div>
      </div>
      {sources.length > 0 && (
        <div
          className="collection-workspace"
          inert={busy === "apply" || busy === "pick"}
        >
          <div
            className="collection-sources"
            role="group"
            aria-label="Selected sources"
          >
            {sources.map(({ kind, path }, index) => {
              const option = sourceOptions[kind];
              const Icon = option.icon;
              return (
                <button
                  type="button"
                  className="collection-source-card"
                  key={`${kind}:${path}`}
                  disabled={busy !== null}
                  aria-pressed={active === index}
                  onClick={() => setActive(index)}
                >
                  <strong className="collection-toolbar">
                    <Icon size={16} aria-hidden="true" />
                    {option.name}
                  </strong>
                  <span>{path}</span>
                </button>
              );
            })}
          </div>
          {result ? (
            <div role="status">
              <button
                type="button"
                className="btn btn-small"
                disabled={busy !== null}
                onClick={() => void remove()}
              >
                Remove source
              </button>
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
                onClick={() => void refresh(sources, combine, true)}
              >
                Preview again
              </button>
            </div>
          ) : (
            sources.length > 0 && (
              <>
                <div className="collection-toolbar collection-import-actions">
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={busy !== null}
                    onClick={() => void remove()}
                  >
                    Remove source
                  </button>
                  <button
                    type="button"
                    className="btn btn-small"
                    disabled={busy !== null}
                    onClick={() => void refresh(sources, combine, true)}
                  >
                    Refresh preview
                  </button>
                  <button
                    type="button"
                    className="btn btn-primary btn-small"
                    disabled={
                      changed ||
                      stale ||
                      blocked ||
                      refreshRequired ||
                      busy !== null
                    }
                    onClick={() => void apply()}
                  >
                    Apply import
                  </button>
                </div>
                {preview?.folder_collisions.map((path) => (
                  <label className="collection-checkbox" key={path}>
                    <input
                      type="checkbox"
                      checked={combine.includes(path)}
                      onChange={(event) => {
                        editPreview();
                        setCombine(
                          event.currentTarget.checked
                            ? [...combine, path]
                            : combine.filter((item) => item !== path),
                        );
                      }}
                    />
                    Combine folders across sources mapped to {path}
                  </label>
                ))}
                {changed || stale ? (
                  <p className="dim small" role="status">
                    {refreshRequired
                      ? "Use Refresh preview to retry."
                      : "Updating preview…"}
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
                    pending={source.rules !== reviewedSource?.rules}
                    preview={folder}
                    rules={source.rules}
                    vibes={vibes}
                    setRules={(rules) => {
                      editPreview();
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
                    key={source.path}
                    kind={source.kind}
                    preview={playlist}
                    sourcesChanged={sources.some(
                      (entry, index) =>
                        index !== active && entry !== preview?.sources[index],
                    )}
                    replaces={
                      source.kind === "rekordbox" ? source.replaces : undefined
                    }
                    continueFrom={(path) => {
                      if (source.kind !== "rekordbox") return;
                      editPreview();
                      // Without rules, the preview loads the saved ones.
                      setSources(
                        sources.map((item, index) =>
                          index === active
                            ? { ...source, rules: null, replaces: path }
                            : item,
                        ),
                      );
                    }}
                    rules={source.rules}
                    folders={preview?.folders ?? []}
                    vibes={vibes}
                    setRules={(rules) => {
                      editPreview();
                      setSources(
                        sources.map((item, index) =>
                          index === active ? { ...source, rules } : item,
                        ),
                      );
                    }}
                  />
                )}
                {review && (
                  <CollectionImportStats
                    revision={
                      changed || stale || refreshRequired || busy === "preview"
                        ? null
                        : review.revision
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
