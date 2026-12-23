import { ArrowLeft, FolderOpen } from "lucide-react";
import { isTauri } from "@tauri-apps/api/core";
import { open } from "@tauri-apps/plugin-dialog";
import { useState } from "react";
import type { CollectionFolder } from "../bindings/CollectionFolder";
import type { CollectionImportResult } from "../bindings/CollectionImportResult";
import type { CollectionReview } from "../bindings/CollectionReview";
import type { CollectionRules } from "../bindings/CollectionRules";
import type { FolderAction } from "../bindings/FolderAction";
import type { FolderRule } from "../bindings/FolderRule";
import { backend, errorMessage } from "../lib/backend";
import type { Vibe } from "../lib/types";
import { goTo } from "../store/actions";
import { reloadTracks, reloadVibes, useLibrary } from "../store/library";

const matchLabels = {
  same_name: "Same normalized name",
  genre_alias: "Known genre alias",
  possible_typo: "Possible typo",
};

const ruleNames = [
  ["vibe", "Create or reuse a vibe"],
  ["existing", "Use an existing vibe"],
  ["flatten", "Skip this level"],
  ["index_only", "Index only"],
  ["skip", "Skip branch"],
] as const;

function makeAction(
  kind: FolderAction["kind"],
  firstVibe: Vibe | undefined,
): FolderAction {
  switch (kind) {
    case "vibe":
      return { kind, name: null };
    case "existing":
      return firstVibe
        ? { kind, vibe_id: firstVibe.id }
        : { kind: "index_only" };
    case "flatten":
      return { kind, assign_direct: false };
    default:
      return { kind };
  }
}

function FolderRuleEditor({
  folder,
  rule,
  vibes,
  change,
}: {
  folder: CollectionFolder;
  rule: FolderRule | undefined;
  vibes: readonly Vibe[];
  change: (rule: FolderRule | null) => void;
}) {
  const action = rule?.action ?? folder.action;
  const updateAction = (action: FolderAction) =>
    change({ action, also: rule?.also ?? null });
  const source = folder.relative || folder.label;

  return (
    <div className="collection-rule">
      <select
        aria-label={`Import action for ${source}`}
        value={rule?.action.kind ?? "inherited"}
        onChange={(event) => {
          const kind = event.currentTarget.value;
          if (kind === "inherited") change(null);
          else updateAction(makeAction(kind as FolderAction["kind"], vibes[0]));
        }}
      >
        <option value="inherited">Use inherited rule</option>
        {ruleNames.map(([value, title]) => (
          <option
            value={value}
            key={value}
            disabled={value === "existing" && vibes.length === 0}
          >
            {title}
          </option>
        ))}
      </select>
      {rule && action.kind === "vibe" && (
        <input
          type="text"
          aria-label={`Vibe name for ${source}`}
          placeholder={folder.label}
          value={action.name ?? ""}
          onChange={(event) =>
            updateAction({
              kind: "vibe",
              name: event.currentTarget.value || null,
            })
          }
        />
      )}
      {rule && action.kind === "existing" && (
        <select
          aria-label={`Existing vibe for ${source}`}
          value={action.vibe_id}
          onChange={(event) =>
            updateAction({
              kind: "existing",
              vibe_id: Number(event.currentTarget.value),
            })
          }
        >
          {!vibes.some((vibe) => vibe.id === action.vibe_id) && (
            <option disabled value={action.vibe_id}>
              Choose another vibe
            </option>
          )}
          {vibes.map((vibe) => (
            <option key={vibe.id} value={vibe.id}>
              {vibe.path}
            </option>
          ))}
        </select>
      )}
      {rule && action.kind === "flatten" && folder.direct > 0 && (
        <label className="collection-checkbox">
          <input
            type="checkbox"
            checked={action.assign_direct}
            onChange={(event) =>
              updateAction({
                kind: "flatten",
                assign_direct: event.currentTarget.checked,
              })
            }
          />
          Assign direct tracks to parent
        </label>
      )}
      {rule &&
        (action.kind === "vibe" ||
          action.kind === "existing" ||
          action.kind === "flatten") &&
        vibes.length > 0 && (
          <select
            aria-label={`Second vibe for ${source}`}
            value={rule.also ?? ""}
            onChange={(event) =>
              change({
                action,
                also: event.currentTarget.value
                  ? Number(event.currentTarget.value)
                  : null,
              })
            }
          >
            <option value="">No second vibe</option>
            {rule.also !== null &&
              !vibes.some((vibe) => vibe.id === rule.also) && (
                <option disabled value={rule.also}>
                  Second vibe was deleted
                </option>
              )}
            {vibes.map((vibe) => (
              <option key={vibe.id} value={vibe.id}>
                {vibe.path}
              </option>
            ))}
          </select>
        )}
    </div>
  );
}

export function CollectionImportView() {
  const vibes = useLibrary((state) => state.vibes);
  const [review, setReview] = useState<CollectionReview | null>(null);
  const [rules, setRules] = useState<CollectionRules | null>(null);
  const [result, setResult] = useState<CollectionImportResult | null>(null);
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState<"preview" | "apply" | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [refreshRequired, setRefreshRequired] = useState(false);
  const preview = review?.preview;
  const changed = !!review && rules !== review.preview.rules;
  const blocked =
    !preview ||
    preview.issues.length > 0 ||
    preview.collisions.length > 0 ||
    preview.blocked_paths > 0;
  const filtered = preview?.folders.filter(
    (folder) =>
      !query.trim() ||
      (folder.relative || folder.label)
        .toLowerCase()
        .includes(query.trim().toLowerCase()),
  );

  const refresh = async (source: string, requested: CollectionRules | null) => {
    setBusy("preview");
    setError(null);
    try {
      const next = await backend.previewCollection(source, requested);
      setReview(next);
      setRules(next.preview.rules);
      setResult(null);
      setRefreshRequired(false);
    } catch (err) {
      setError(errorMessage(err));
      setRefreshRequired(true);
    } finally {
      setBusy(null);
    }
  };

  const pick = async () => {
    try {
      const source = isTauri()
        ? await open({
            directory: true,
            multiple: false,
            title: "Choose a collection folder",
          })
        : "/mock/Collection";
      if (typeof source !== "string") return;
      setQuery("");
      await refresh(source, null);
    } catch (err) {
      setError(errorMessage(err));
    }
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

  const setFolder = (relative: string, rule: FolderRule | null) => {
    setRules((previous) => {
      if (!previous) return previous;
      const folders = new Map(Object.entries(previous.folders));
      if (rule) folders.set(relative, rule);
      else folders.delete(relative);
      return { ...previous, folders: Object.fromEntries(folders) };
    });
  };

  const setPattern = (
    matches: readonly string[][],
    column: number,
    kind: FolderAction["kind"],
  ) => {
    setRules((previous) => {
      if (!previous) return previous;
      const folders = new Map(Object.entries(previous.folders));
      for (const match of matches) {
        const key = match[column];
        folders.set(key, {
          action: makeAction(kind, undefined),
          also: folders.get(key)?.also ?? null,
        });
      }
      return { ...previous, folders: Object.fromEntries(folders) };
    });
  };

  return (
    <div className="view collection-view scroll-view">
      <header className="view-header">
        <h1 className="view-title">Import Collection</h1>
        {preview && (
          <button
            type="button"
            className="btn btn-small view-header-action"
            disabled={busy !== null}
            onClick={() => void pick()}
          >
            <FolderOpen size={14} aria-hidden="true" /> Choose folder
          </button>
        )}
        <button
          type="button"
          className={`btn btn-small${preview ? "" : " view-header-action"}`}
          disabled={busy === "apply"}
          onClick={() => goTo("library")}
        >
          <ArrowLeft size={14} aria-hidden="true" /> All Tracks
        </button>
      </header>
      {busy && (
        <p className="dim" role="status">
          {busy === "preview"
            ? "Planning folder import…"
            : "Indexing tracks and applying vibe assignments…"}
        </p>
      )}
      {error && (
        <p className="error-text" role="alert">
          {error}
        </p>
      )}
      {!preview && !busy && (
        <div className="empty">
          <p>
            Choose a folder that is already sorted into subfolders. You see the
            vibe each one would become before anything is imported, and your
            files stay where they are.
          </p>
          <button
            type="button"
            className="btn btn-primary"
            onClick={() => void pick()}
          >
            <FolderOpen size={14} aria-hidden="true" /> Choose folder
          </button>
        </div>
      )}
      {preview && rules && (
        <div className="collection-workspace" inert={busy !== null}>
          <p className="collection-source" title={preview.root}>
            {preview.root}
          </p>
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
                disabled={busy !== null}
                onClick={() => void refresh(preview.root, null)}
              >
                Preview again
              </button>
            </div>
          ) : (
            <>
              <div className="collection-toolbar">
                <label className="collection-checkbox">
                  <input
                    type="checkbox"
                    checked={rules.mirror}
                    onChange={(event) =>
                      setRules({
                        ...rules,
                        mirror: event.currentTarget.checked,
                      })
                    }
                  />
                  Mirror the folder tree by default
                </label>
                <button
                  type="button"
                  className="btn btn-small"
                  disabled={busy !== null}
                  onClick={() => void refresh(preview.root, rules)}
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
              </div>
              <p className="dim small">
                Skipped branches are omitted from this import. Ordinary scans of
                already registered folders can still index them.
              </p>
              {changed ? (
                <p className="dim small" role="status">
                  Refresh the preview to review your changes.
                </p>
              ) : (
                <p className="dim small" role="status">
                  {preview.new_tracks} new tracks · {preview.assignments} new
                  assignments · {preview.index_only} index only ·{" "}
                  {preview.skipped} skipped
                </p>
              )}
              {preview.previously_present.length > 0 && (
                <details>
                  <summary>
                    {preview.previously_present.length} previously imported
                    files are missing from this scan
                  </summary>
                  <ul>
                    {preview.previously_present.map((path) => (
                      <li key={path}>{path}</li>
                    ))}
                  </ul>
                </details>
              )}
              {preview.unreadable.length > 0 && (
                <details>
                  <summary>
                    {preview.unreadable.length} unreadable source paths ·{" "}
                    {preview.blocked_paths} block import
                  </summary>
                  <ul>
                    {preview.unreadable.map(({ path, reason }) => (
                      <li key={path}>
                        {path} · {reason}
                      </li>
                    ))}
                  </ul>
                </details>
              )}
              {preview.issues.length > 0 && (
                <ul className="error-text small">
                  {preview.issues.map((issue, index) => (
                    <li key={`${index}-${issue}`}>{issue}</li>
                  ))}
                </ul>
              )}
              {preview.collisions.map((path) => (
                <label className="collection-checkbox" key={path}>
                  <input
                    type="checkbox"
                    checked={rules.combine.includes(path)}
                    onChange={(event) => {
                      const checked = event.currentTarget.checked;
                      setRules({
                        ...rules,
                        combine: checked
                          ? [...rules.combine, path]
                          : rules.combine.filter((item) => item !== path),
                      });
                    }}
                  />
                  Combine folders mapped to {path}
                </label>
              ))}
              {preview.patterns.length > 0 && (
                <section
                  className="collection-patterns"
                  aria-label="Repeated folder layouts"
                >
                  <h2>Repeated folder layouts</h2>
                  {preview.patterns.map(({ labels, matches, partial }) => (
                    <details key={matches[0].join("/")}>
                      <summary>
                        {labels.join(" / ")} under {matches.length} folders
                      </summary>
                      <ul>
                        {matches.map((match) => (
                          <li key={match[0]}>{match.join(" · ")}</li>
                        ))}
                      </ul>
                      {partial.length > 0 && (
                        <p className="dim small">
                          Partial matches to review separately ·{" "}
                          {partial.join(", ")}
                        </p>
                      )}
                      {labels.map((label, column) => (
                        <label className="collection-pattern-rule" key={label}>
                          <span>{label}</span>
                          <select
                            aria-label={`Batch action for ${label}`}
                            value=""
                            onChange={(event) =>
                              setPattern(
                                matches,
                                column,
                                event.currentTarget
                                  .value as FolderAction["kind"],
                              )
                            }
                          >
                            <option value="">
                              Apply a rule to all matches…
                            </option>
                            {ruleNames
                              .filter(([kind]) => kind !== "existing")
                              .map(([kind, title]) => (
                                <option key={kind} value={kind}>
                                  {title}
                                </option>
                              ))}
                          </select>
                        </label>
                      ))}
                    </details>
                  ))}
                </section>
              )}
              <input
                type="search"
                aria-label="Filter source folders"
                placeholder="Filter source folders"
                value={query}
                onChange={(event) => setQuery(event.currentTarget.value)}
              />
              <div
                className="collection-folders"
                role="region"
                aria-label="Folder mappings"
              >
                {filtered?.map((folder) => (
                  <section
                    className="collection-folder"
                    key={folder.relative}
                    aria-label={folder.relative || folder.label}
                  >
                    <div>
                      <strong title={folder.relative}>
                        {folder.relative || folder.label}
                      </strong>
                      <p className="dim small">
                        {folder.direct} direct · {folder.total} in branch
                      </p>
                    </div>
                    <FolderRuleEditor
                      folder={folder}
                      rule={
                        Object.hasOwn(rules.folders, folder.relative)
                          ? rules.folders[folder.relative]
                          : undefined
                      }
                      vibes={vibes}
                      change={(rule) => setFolder(folder.relative, rule)}
                    />
                    <p className="small">
                      {folder.destination
                        ? `${folder.existing === null ? "Create" : "Use"} ${folder.destination}`
                        : ruleNames.find(
                            ([kind]) => kind === folder.action.kind,
                          )?.[1]}
                      {folder.index_only_hint &&
                        !Object.hasOwn(rules.folders, folder.relative) && (
                          <span className="collection-hint">
                            {folder.index_only_hint === "numbered_discs"
                              ? "Numbered disc folders suggest an album."
                              : "Indexed tracks share the album in this folder name."}
                            <button
                              type="button"
                              className="btn btn-small"
                              onClick={() =>
                                setFolder(folder.relative, {
                                  action: { kind: "index_only" },
                                  also: null,
                                })
                              }
                            >
                              Index only
                            </button>
                          </span>
                        )}
                      {!Object.hasOwn(rules.folders, folder.relative) &&
                        folder.label_matches.length > 0 && (
                          <span className="collection-hint">
                            {folder.label_matches.map(
                              ({ kind, label, target }) => (
                                <button
                                  type="button"
                                  className="btn btn-small"
                                  key={`${kind}-${target ?? label}`}
                                  onClick={() =>
                                    setFolder(folder.relative, {
                                      action:
                                        target === null
                                          ? { kind: "vibe", name: label }
                                          : {
                                              kind: "existing",
                                              vibe_id: target,
                                            },
                                      also: null,
                                    })
                                  }
                                >
                                  {matchLabels[kind]} · Use {label}
                                </button>
                              ),
                            )}
                            <button
                              type="button"
                              className="btn btn-small"
                              onClick={() =>
                                setFolder(folder.relative, {
                                  action: folder.action,
                                  also: null,
                                })
                              }
                            >
                              Keep current mapping
                            </button>
                          </span>
                        )}
                      {folder.also !== null && (
                        <>
                          <br />
                          Also assign to{" "}
                          {vibes.find((vibe) => vibe.id === folder.also)
                            ?.path ?? "deleted vibe"}
                        </>
                      )}
                    </p>
                  </section>
                ))}
                {filtered?.length === 0 && (
                  <p className="dim small">No folders match this search.</p>
                )}
              </div>
            </>
          )}
        </div>
      )}
    </div>
  );
}
