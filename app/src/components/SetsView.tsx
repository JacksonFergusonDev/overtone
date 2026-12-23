import { open } from "@tauri-apps/plugin-dialog";
import { Play } from "lucide-react";
import { useMemo, useState } from "react";
import type { DjSet } from "../bindings/DjSet";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { backend, errorMessage } from "../lib/backend";
import { formatClock } from "../lib/format";
import {
  hasAndroidSetsFolderPicker,
  hasStorageAccess,
  isAndroid,
  openAndroidSetsFolder,
  requestStorageAccess,
} from "../lib/platform";
import { playSet, usePlayer } from "../store/player";
import {
  chaptersOf,
  notesFor,
  refreshSets,
  setGenreOptions,
  selectSet,
  useSets,
} from "../store/sets";
import { SetDetail } from "./SetDetail";

function folderName(path: string): string {
  return path.split("/").filter(Boolean).at(-1) ?? path;
}

function FolderSettings({
  folders,
  unavailable,
}: {
  folders: string[];
  unavailable: string[];
}) {
  const [path, setPath] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const android = isAndroid();

  const change = async (source: string, remove = false) => {
    if (!source.trim()) return;
    setBusy(true);
    setError(null);
    try {
      if (remove) await backend.setRemoveFolder(source);
      else await backend.setAddFolder(source.trim());
      await refreshSets(true);
      setPath("");
    } catch (err) {
      setError(errorMessage(err));
    } finally {
      setBusy(false);
    }
  };

  const pick = async () => {
    try {
      if (android) {
        if (hasStorageAccess()) openAndroidSetsFolder();
        else requestStorageAccess();
        return;
      }
      const folder = await open({
        directory: true,
        multiple: false,
        title: "Add a DJ sets folder",
      });
      if (typeof folder === "string") await change(folder);
    } catch (err) {
      setError(errorMessage(err));
    }
  };

  return (
    <details
      className="card sets-folders"
      open={folders.length === 0 || undefined}
    >
      <summary>Sets folders</summary>
      <p className="dim">Choose the folder where you keep your recordings.</p>
      {folders.map((folder) => (
        <div className="sets-folder-row" key={folder}>
          <span title={folder}>
            {folder}
            {unavailable.includes(folder) ? " (unavailable)" : ""}
          </span>
          <button
            type="button"
            className="btn btn-small"
            disabled={busy}
            onClick={() => void change(folder, true)}
          >
            Remove
          </button>
        </div>
      ))}
      {(!android || hasAndroidSetsFolderPicker()) && (
        <button
          type="button"
          className="btn"
          disabled={busy}
          onClick={() => void pick()}
        >
          Add folder
        </button>
      )}
      {android && (
        <form
          className="sets-folder-form"
          onSubmit={(event) => {
            event.preventDefault();
            void change(path);
          }}
        >
          <input
            value={path}
            onChange={(event) => setPath(event.target.value)}
            aria-label="Sets folder path"
            placeholder="/storage/emulated/0/DJ Sets"
          />
          <button type="submit" className="btn" disabled={!path.trim() || busy}>
            Add path
          </button>
        </form>
      )}
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
    </details>
  );
}

export function SetsView() {
  const phone = useMediaQuery(PHONE_LAYOUT);
  const { catalog, selected, notes, error } = useSets();
  const playingSet = usePlayer((state) => state.currentSet);
  const playing = usePlayer((state) => state.playing);
  const [query, setQuery] = useState("");
  const [chosenFolder, setFolder] = useState("");
  const current = catalog?.recordings.find((set) => set.path === selected);
  const subfolders = useMemo(() => {
    const roots = new Map<string, Map<string, string>>();
    for (const set of catalog?.recordings ?? []) {
      const options = roots.get(set.folder) ?? new Map<string, string>();
      roots.set(set.folder, options);
      options.set(set.folder, folderName(set.folder));
      const slash = set.relative_path.lastIndexOf("/");
      if (slash >= 0) {
        options.set(
          set.path.slice(0, set.path.lastIndexOf("/")),
          set.relative_path.slice(0, slash),
        );
      }
    }
    return [...roots]
      .sort(([a], [b]) => a.localeCompare(b))
      .map(([root, options]) => ({
        root,
        options: [...options].sort(([a], [b]) => a.localeCompare(b)),
      }));
  }, [catalog]);
  // The chosen folder can be removed from Sets while it's the filter.
  const folder = subfolders.some(({ options }) =>
    options.some(([path]) => path === chosenFolder),
  )
    ? chosenFolder
    : "";

  const [genre, setGenre] = useState("");
  const genres = setGenreOptions(notes);
  const genreFilter = genres.includes(genre) ? genre : "";

  const search = query.trim().toLocaleLowerCase();
  const matches = (value: string) => value.toLocaleLowerCase().includes(search);
  const items = (catalog?.recordings ?? []).flatMap((set) => {
    if (
      folder &&
      !set.path.startsWith(folder.endsWith("/") ? folder : folder + "/")
    )
      return [];
    if (genreFilter && notes.get(set.path)?.genre !== genreFilter) return [];
    const chapters = search
      ? chaptersOf(set, notes.get(set.path)).filter((entry) =>
          matches(entry.title),
        )
      : [];
    if (
      search &&
      chapters.length === 0 &&
      !matches([set.title, set.tags.artist, set.relative_path].join(" "))
    )
      return [];
    return [{ set, chapters }];
  });
  const continueSet =
    !search && !folder && !genreFilter && catalog
      ? catalog.recordings
          .filter((set) => (notes.get(set.path)?.position ?? 0) > 0)
          .sort(
            (a, b) =>
              (notes.get(b.path)?.playedAt ?? 0) -
              (notes.get(a.path)?.playedAt ?? 0),
          )[0]
      : undefined;
  const openSet = (set: DjSet) => selectSet(set.path);

  return (
    <div className="view sets-view">
      <div className="sets-browser" hidden={phone && !!current}>
        <header className="view-header sets-header">
          <h1 className="view-title">Sets</h1>
          <button
            type="button"
            className="btn btn-small"
            onClick={() => void refreshSets()}
          >
            Refresh
          </button>
        </header>
        <FolderSettings
          folders={catalog?.folders ?? []}
          unavailable={catalog?.unavailable ?? []}
        />
        {error && (
          <p className="error-text" role="alert">
            {error}
          </p>
        )}
        {!catalog && !error && (
          <p className="dim" role="status">
            Reading sets…
          </p>
        )}
        {catalog && catalog.recordings.length > 0 && (
          <>
            <input
              type="search"
              aria-label="Find sets or chapters"
              placeholder="Find sets or chapters"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
            />
            {genres.length > 0 && (
              <select
                aria-label="Filter sets by genre"
                value={genreFilter}
                onChange={(event) => setGenre(event.target.value)}
              >
                <option value="">All genres</option>
                {genres.map((value) => (
                  <option key={value}>{value}</option>
                ))}
              </select>
            )}
            {(subfolders.length > 1 || subfolders[0]?.options.length > 1) && (
              <select
                aria-label="Browse sets folder"
                value={folder}
                onChange={(event) => setFolder(event.target.value)}
              >
                <option value="">All folders</option>
                {subfolders.map(({ root, options }) => {
                  const entries = options.map(([path, label]) => (
                    <option key={path} value={path}>
                      {path === root && subfolders.length > 1
                        ? "Entire folder"
                        : label}
                    </option>
                  ));
                  return subfolders.length > 1 ? (
                    <optgroup key={root} label={folderName(root)}>
                      {entries}
                    </optgroup>
                  ) : (
                    entries
                  );
                })}
              </select>
            )}
            {continueSet && (
              <section className="sets-continue">
                <h2>Continue listening</h2>
                <button
                  type="button"
                  className="btn"
                  onClick={() => {
                    openSet(continueSet);
                    playSet(continueSet);
                  }}
                >
                  <Play size={16} aria-hidden="true" /> {continueSet.title}{" "}
                  <span className="num">
                    {formatClock(notesFor(continueSet.path).position)}
                  </span>
                </button>
              </section>
            )}
            <h2 id="sets-list-heading">
              {search ? "Results" : "Recently added"}
            </h2>
            {!items.length && <p className="dim">No sets match.</p>}
            <ul className="sets-list" aria-labelledby="sets-list-heading">
              {items.map(({ set, chapters }) => {
                const inPlayer =
                  playingSet?.path === set.path &&
                  playingSet.revision === set.revision;
                return (
                  <li key={set.path}>
                    <button
                      type="button"
                      className="sets-list-item"
                      data-in-player={inPlayer || undefined}
                      aria-current={selected === set.path ? "page" : undefined}
                      onClick={() => openSet(set)}
                      onDoubleClick={() => {
                        if (!inPlayer || !usePlayer.getState().playing)
                          playSet(set);
                      }}
                    >
                      <strong>{set.title}</strong>
                      <span className="dim">
                        {set.tags.artist || set.relative_path}
                      </span>
                      {inPlayer && (
                        <span className="small">
                          {playing ? "Now playing" : "In player"}
                        </span>
                      )}
                    </button>
                    {chapters.map((chapter) => (
                      <button
                        key={chapter.start_sec}
                        type="button"
                        className="sets-jump"
                        onClick={() => {
                          openSet(set);
                          playSet(set, chapter.start_sec);
                        }}
                      >
                        <span className="num">
                          {formatClock(chapter.start_sec)}
                        </span>{" "}
                        <span>{chapter.title}</span>
                      </button>
                    ))}
                  </li>
                );
              })}
            </ul>
          </>
        )}
        {catalog &&
          catalog.folders.length > 0 &&
          catalog.recordings.length === 0 && (
            <p className="dim">
              No recordings found. Refresh after a download finishes.
            </p>
          )}
      </div>
      {current && <SetDetail key={current.path} set={current} phone={phone} />}
      {!phone && !current && (
        <div className="sets-detail sets-empty dim">
          {catalog?.recordings.length === 0
            ? "Your recordings appear here once you add the folder that holds them."
            : "Choose a set to see its tracklist and play it."}
        </div>
      )}
    </div>
  );
}
