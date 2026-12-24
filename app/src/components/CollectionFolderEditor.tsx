import {
  CollectionTree,
  CollectionViewToggle,
  folderActionLabels,
  folderParent,
  pendingActions,
} from "./CollectionTree";
import { useRef, useState } from "react";
import type { CollectionFolder } from "../bindings/CollectionFolder";
import type { CollectionPreview } from "../bindings/CollectionPreview";
import type { CollectionRules } from "../bindings/CollectionRules";
import type { FolderAction } from "../bindings/FolderAction";
import type { FolderRule } from "../bindings/FolderRule";
import type { Vibe } from "../lib/types";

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

export function CollectionFolderEditor({
  pending,
  preview,
  rules,
  vibes,
  setRules,
}: {
  pending: boolean;
  preview: CollectionPreview;
  rules: CollectionRules;
  vibes: readonly Vibe[];
  setRules: (rules: CollectionRules) => void;
}) {
  const [tree, setTree] = useState(true);
  const [selected, select] = useState<string>();
  const treeArea = useRef<HTMLDivElement>(null);
  const rootDetails = useRef<HTMLDetailsElement>(null);
  const actions = pendingActions(preview.folders, rules);

  const [hideSkipped, setHideSkipped] = useState(false);
  const root = preview.folders.find((folder) => !folder.relative);
  const [query, setQuery] = useState("");
  const filtered = preview.folders.filter(
    (folder) =>
      folder.relative &&
      (!hideSkipped || actions.get(folder.relative) !== "skip") &&
      folder.relative.toLowerCase().includes(query.trim().toLowerCase()),
  );
  const focus = filtered.find((folder) => folder.relative === selected);
  const visiblePaths = new Set(filtered.map((folder) => folder.relative));
  const updateRules = (edit: (rules: CollectionRules) => CollectionRules) =>
    setRules(edit(rules));

  const setFolder = (relative: string, rule: FolderRule | null) => {
    updateRules((previous) => {
      const folders = new Map(Object.entries(previous.folders));
      if (rule) folders.set(relative, rule);
      else folders.delete(relative);
      return { ...previous, folders: Object.fromEntries(folders) };
    });
  };

  function batchValue(matches: string[][], column: number) {
    const kinds = new Set(
      matches.map((match) => {
        const key = match[column];
        return Object.hasOwn(rules.folders, key)
          ? rules.folders[key].action.kind
          : "";
      }),
    );
    return kinds.size === 1 && !kinds.has("existing") ? [...kinds][0] : "mixed";
  }

  const setPattern = (
    matches: readonly string[][],
    column: number,
    kind: FolderAction["kind"],
  ) => {
    updateRules((previous) => {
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

  const editIssue = (relative: string) => {
    if (!relative) {
      if (rootDetails.current) {
        rootDetails.current.open = true;
        rootDetails.current.querySelector("select")?.focus();
      }
      return;
    }
    setTree(true);
    setQuery("");
    setHideSkipped(false);
    select(relative);
    requestAnimationFrame(() =>
      treeArea.current?.querySelector("select")?.focus(),
    );
  };

  const folderEditor = (folder: CollectionFolder) => (
    <>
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
      {folder.issue && !pending && (
        <p className="error-text small">{folder.issue}</p>
      )}
      <p className="small">
        {pending
          ? ruleNames.find(
              ([kind]) => kind === actions.get(folder.relative),
            )?.[1]
          : folder.destination
            ? `${folder.existing === null ? "Create" : "Use"} ${folder.destination}`
            : ruleNames.find(([kind]) => kind === folder.action.kind)?.[1]}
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
              {folder.label_matches.map(({ kind, label, target }) => (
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
              ))}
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
        {!pending && folder.also !== null && (
          <>
            <br />
            Also assign to{" "}
            {vibes.find((vibe) => vibe.id === folder.also)?.path ??
              "deleted vibe"}
          </>
        )}
      </p>
    </>
  );

  return (
    <div className="collection-workspace">
      <label className="collection-checkbox">
        <input
          type="checkbox"
          checked={rules.mirror}
          onChange={(event) =>
            setRules({ ...rules, mirror: event.currentTarget.checked })
          }
        />
        Mirror the folder tree by default
      </label>
      <p className="dim small">
        Index only adds tracks to your library without a vibe. Turn on mirroring
        to make vibes from subfolders, or choose a rule for each folder.
      </p>
      <p className="dim small">
        Skipped branches are omitted from this import. Ordinary scans of already
        registered folders can still index them.
      </p>
      <p className="dim small">
        {preview.skipped} files skipped in the last preview.
      </p>
      {preview.previously_present.length > 0 && (
        <details>
          <summary>
            {preview.previously_present.length} previously imported files are
            missing from this scan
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
          {preview.folders
            .filter((folder) => folder.issue)
            .map((folder) => (
              <li key={folder.relative}>
                {folder.relative || folder.label} · {folder.issue}{" "}
                <button
                  type="button"
                  className="btn btn-small"
                  onClick={() => editIssue(folder.relative)}
                >
                  Edit rule
                </button>
              </li>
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
            <details open key={matches[0].join("/")}>
              <summary>
                {labels.join(" / ")} under {matches.length} folders
              </summary>
              <ul className="collection-examples">
                {matches.map((match) => (
                  <li key={match[0]}>{match.join(" · ")}</li>
                ))}
              </ul>
              {partial.length > 0 && (
                <p className="dim small">
                  Partial matches to review separately · {partial.join(", ")}
                </p>
              )}
              {labels.map((label, column) => (
                <label className="collection-pattern-rule" key={label}>
                  <span>{label}</span>
                  <select
                    aria-label={`Batch action for ${label}`}
                    value={batchValue(matches, column)}
                    onChange={(event) =>
                      setPattern(
                        matches,
                        column,
                        event.currentTarget.value as FolderAction["kind"],
                      )
                    }
                  >
                    <option value="" disabled>
                      Apply a rule to all matches…
                    </option>
                    <option value="mixed" disabled>
                      Individual rules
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
      <div className="collection-toolbar">
        <CollectionViewToggle tree={tree} setTree={setTree} />
        <label className="collection-checkbox">
          <input
            type="checkbox"
            checked={hideSkipped}
            onChange={(event) => setHideSkipped(event.currentTarget.checked)}
          />
          Hide skipped branches
        </label>
        <input
          type="search"
          aria-label="Filter source folders"
          placeholder="Filter source folders"
          value={query}
          onChange={(event) => setQuery(event.currentTarget.value)}
        />
      </div>
      {root &&
        (root.direct > 0 || Object.hasOwn(rules.folders, "")) &&
        (!hideSkipped || actions.get("") !== "skip") && (
          <details ref={rootDetails}>
            <summary>
              Source folder rule · {root.direct} tracks directly in the source
            </summary>
            <FolderRuleEditor
              folder={root}
              rule={
                Object.hasOwn(rules.folders, "") ? rules.folders[""] : undefined
              }
              vibes={vibes}
              change={(rule) => setFolder("", rule)}
            />
          </details>
        )}
      <div ref={treeArea} hidden={!tree || filtered.length === 0}>
        <CollectionTree
          item="folder"
          nodes={filtered.map((folder) => {
            let parent = folderParent(folder.relative);
            while (parent && !visiblePaths.has(parent))
              parent = folderParent(parent);
            const action = actions.get(folder.relative) ?? folder.action.kind;
            return {
              id: folder.relative,
              parent: parent || null,
              label: folder.label,
              title: folder.relative,
              status: folderActionLabels[action],
              tone: action,
              tracks: folder.total,
            };
          })}
          selected={focus?.relative}
          select={select}
          editor={tree && focus && folderEditor(focus)}
        />
      </div>
      {!tree && filtered.length > 0 && (
        <div
          className="collection-folders"
          role="region"
          aria-label="Folder mappings"
        >
          {filtered.map((folder) => (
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
              {folderEditor(folder)}
            </section>
          ))}
        </div>
      )}
      {filtered.length === 0 && (
        <p className="dim small">No subfolders match these filters.</p>
      )}
    </div>
  );
}
