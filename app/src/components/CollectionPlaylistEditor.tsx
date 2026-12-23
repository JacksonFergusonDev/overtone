import { useState } from "react";
import {
  CollectionTree,
  CollectionViewToggle,
  type CollectionNode,
} from "./CollectionTree";
import type { CollectionPreview } from "../bindings/CollectionPreview";
import type { PlaylistGroup } from "../bindings/PlaylistGroup";
import type { PlaylistAction } from "../bindings/PlaylistAction";
import type { PlaylistPreview } from "../bindings/PlaylistPreview";
import type { PlaylistRules } from "../bindings/PlaylistRules";
import type { Vibe } from "../lib/types";

const playlistActionLabels = {
  ignore: "Ignored",
  index_only: "Index only",
  new: "Make vibe",
  folder: "Folder vibe",
  existing: "Use vibe",
};

const reasons = {
  name: "Matching name",
  genre_alias: "Genre alias",
  tracks: "Track overlap only",
};

function proposal(group: PlaylistGroup): PlaylistAction | undefined {
  if (group.skipped || group.unavailable.length) return;
  const match = group.suggestion;
  if (match && match.basis !== "tracks") {
    return { kind: "folder", root: match.root, relative: match.relative };
  }
  if (group.can_create) return { kind: "new", path: group.suggested_path };
}

function pendingLabel(group: PlaylistGroup, proposed?: PlaylistAction) {
  if (proposed?.kind === "folder") return "Folder match";
  if (group.skipped) return "Skipped tracks";
  if (group.unavailable.length) return "Unavailable";
  if (group.suggestion?.basis === "tracks")
    return proposed ? "Separate vibe" : "Overlap only";
  if (proposed) return "Separate vibe";
  return group.tracks ? "Review" : "Empty";
}

export function CollectionPlaylistEditor({
  kind,
  preview,
  rules,
  folders,
  foldersChanged,
  vibes,
  setRules,
}: {
  kind: "serato" | "rekordbox";
  preview: PlaylistPreview;
  rules: PlaylistRules;
  folders: readonly CollectionPreview[];
  foldersChanged: boolean;
  vibes: readonly Vibe[];
  setRules: (rules: PlaylistRules) => void;
}) {
  const [tree, setTree] = useState(true);
  const [selectedGroup, selectGroup] = useState<string>();
  const pathNodes = new Map<string, CollectionNode>();
  const rows = preview.groups.map((group) => {
    const parts: string[] =
      kind === "serato"
        ? group.key.replace(/\.crate$/, "").split("%%")
        : JSON.parse(group.key);
    const action = Object.hasOwn(rules.groups, group.key)
      ? rules.groups[group.key]
      : undefined;
    const proposed = action || foldersChanged ? undefined : proposal(group);
    const status = action
      ? playlistActionLabels[action.kind]
      : foldersChanged
        ? "Refresh preview"
        : pendingLabel(group, proposed);
    let parent: string | null = null;
    for (let index = 0; index < parts.length; index++) {
      const id = JSON.stringify(parts.slice(0, index + 1));
      const leaf = index === parts.length - 1;
      if (leaf || !pathNodes.has(id)) {
        pathNodes.set(id, {
          id,
          parent,
          label: parts[index],
          title: parts.slice(0, index + 1).join(" / "),
          status: leaf ? status : "Folder",
          detail:
            leaf && proposed?.kind === "folder"
              ? group.suggestion?.destination
              : undefined,
          tone: leaf
            ? (action?.kind ??
              (proposed?.kind === "folder" ? "match" : "pending"))
            : undefined,
          tracks: leaf ? group.tracks : undefined,
        });
      }
      parent = id;
    }
    return { group, action, proposed, status, id: JSON.stringify(parts) };
  });
  const matches = rows.filter((row) => row.proposed?.kind === "folder");
  const separate = rows.filter((row) => row.proposed?.kind === "new");
  const pending = rows.filter((row) => !row.action && row.group.tracks > 0);
  const individual = pending.length - matches.length - separate.length;
  const noun = kind === "serato" ? "crate" : "playlist";
  const accept = (choices: typeof rows) => {
    const groups = new Map(Object.entries(rules.groups));
    for (const { group, proposed } of choices) {
      if (proposed && !groups.has(group.key)) groups.set(group.key, proposed);
    }
    setRules({ groups: Object.fromEntries(groups) });
  };
  const focused = rows.find((row) => row.id === selectedGroup);

  const folderOptions = new Map<
    string,
    { action: PlaylistAction; label: string }
  >();
  for (const { root, folders: rows } of folders) {
    for (const row of rows) {
      if (!row.destination) continue;
      const action: PlaylistAction = {
        kind: "folder",
        root,
        relative: row.relative,
      };
      folderOptions.set(JSON.stringify(action), {
        action,
        label: `${row.destination} · ${root}/${row.relative}`,
      });
    }
  }
  const edit = (key: string, action: PlaylistAction | null) => {
    const groups = new Map(Object.entries(rules.groups));
    if (action) groups.set(key, action);
    else groups.delete(key);
    setRules({ groups: Object.fromEntries(groups) });
  };

  const groupEditor = (
    { group, action, status, proposed }: (typeof rows)[number],
    inTree: boolean,
  ) => {
    const selected =
      action?.kind === "folder"
        ? JSON.stringify({
            kind: "folder",
            root: action.root,
            relative: action.relative,
          })
        : action?.kind === "existing"
          ? `vibe:${action.vibe_id}`
          : (action?.kind ?? "pending");
    const suggestion = foldersChanged ? null : group.suggestion;
    return (
      <section
        className={inTree ? undefined : "collection-folder"}
        key={group.key}
        aria-label={group.label}
      >
        <div>
          {!inTree && <strong>{group.label}</strong>}
          {!inTree && <p className="dim small">{group.tracks} tracks</p>}
          {group.skipped > 0 && (
            <p className="small collection-caution">
              {group.skipped} in skipped folders. Including this group imports
              those tracks too.
            </p>
          )}
          {group.unavailable.length > 0 && (
            <details>
              <summary>{group.unavailable.length} unavailable</summary>
              <ul>
                {group.unavailable.map(({ path, reason }) => (
                  <li key={path}>
                    {path} · {reason}
                  </li>
                ))}
              </ul>
            </details>
          )}
          {group.removed.length > 0 && (
            <details>
              <summary>
                {group.removed.length} previously imported references missing
              </summary>
              <ul>
                {group.removed.map((path) => (
                  <li key={path}>{path}</li>
                ))}
              </ul>
            </details>
          )}
        </div>
        <div className="collection-rule">
          <select
            aria-label={`Import action for ${group.label}`}
            value={selected}
            onChange={(event) => {
              const value = event.currentTarget.value;
              const folder = folderOptions.get(value);
              if (folder) edit(group.key, folder.action);
              else if (value.startsWith("vibe:"))
                edit(group.key, {
                  kind: "existing",
                  vibe_id: Number(value.slice(5)),
                });
              else if (value === "new")
                edit(group.key, {
                  kind: "new",
                  path: group.suggested_path,
                });
              else if (value === "index_only")
                edit(group.key, { kind: "index_only" });
              else if (value === "ignore") edit(group.key, { kind: "ignore" });
              else edit(group.key, null);
            }}
          >
            <option value="pending">Choose a mapping…</option>
            <option value="ignore">Ignore this group</option>
            <option value="index_only">Index tracks only</option>
            <option value="new">Create a new vibe</option>
            {action?.kind === "folder" && !folderOptions.has(selected) && (
              <option value={selected} disabled>
                {group.destination ?? "Choose another folder mapping"}
              </option>
            )}
            {action?.kind === "existing" &&
              !vibes.some((vibe) => vibe.id === action.vibe_id) && (
                <option value={selected} disabled>
                  Choose another vibe
                </option>
              )}
            {folderOptions.size > 0 && (
              <optgroup label="Use a folder mapping">
                {[...folderOptions].map(([key, option]) => (
                  <option key={key} value={key}>
                    {option.label}
                  </option>
                ))}
              </optgroup>
            )}
            {vibes.length > 0 && (
              <optgroup label="Use an existing vibe">
                {vibes.map((vibe) => (
                  <option key={vibe.id} value={`vibe:${vibe.id}`}>
                    {vibe.path}
                  </option>
                ))}
              </optgroup>
            )}
          </select>
          {action?.kind === "new" && (
            <input
              aria-label={`Vibe path for ${group.label}`}
              value={action.path}
              onChange={(event) =>
                edit(group.key, {
                  kind: "new",
                  path: event.currentTarget.value,
                })
              }
            />
          )}
        </div>
        <div className="small">
          {!action && !inTree && <strong>{status}</strong>}
          {action?.kind === "folder" && (
            <p>
              Assign to{" "}
              {folderOptions.get(selected)?.label ?? group.destination}
            </p>
          )}
          {action?.kind === "existing" && (
            <p>
              Assign to{" "}
              {vibes.find((v) => v.id === action.vibe_id)?.path ??
                group.destination}
            </p>
          )}
          {!action && proposed?.kind === "new" && (
            <button
              type="button"
              className="btn btn-small collection-choice"
              onClick={() => edit(group.key, proposed)}
            >
              Create {proposed.path}
            </button>
          )}
          {!action && suggestion && (
            <>
              <p>
                {reasons[suggestion.basis]} · {suggestion.shared} of{" "}
                {group.tracks} tracks shared with {suggestion.destination} (
                {suggestion.folder_tracks} in{" "}
                {suggestion.basis === "tracks" ? "folder" : "branch"})
              </p>
              <button
                className="btn btn-small collection-choice"
                type="button"
                onClick={() =>
                  edit(group.key, {
                    kind: "folder",
                    root: suggestion.root,
                    relative: suggestion.relative,
                  })
                }
              >
                Use {suggestion.destination}
              </button>
            </>
          )}
        </div>
      </section>
    );
  };

  return (
    <div className="collection-workspace">
      {preview.groups.length === 0 && (
        <p className="dim">No playlists or crates found.</p>
      )}
      {preview.notices.map((notice) => (
        <p className="dim small" key={notice}>
          {notice}
        </p>
      ))}
      {preview.issues.map((issue) => (
        <p className="error-text" key={issue}>
          {issue}
        </p>
      ))}
      {folders.length > 0 && folderOptions.size === 0 && (
        <p className="dim small">
          Map a music folder to a vibe and refresh the preview to find matches
          here.
        </p>
      )}
      {foldersChanged && (
        <p className="dim small">
          Refresh the preview to compare the updated folder rules.
        </p>
      )}
      {pending.length > 0 && !foldersChanged && (
        <section
          className="collection-proposals"
          aria-label="Suggested mappings"
        >
          <strong>
            {pending.length} {noun}
            {pending.length === 1 ? "" : "s"} awaiting a decision
          </strong>
          <p className="small">
            Folder matches share tracks and a name or genre alias. Create
            separate vibes to keep additional memberships. Unconfirmed {noun}s
            stay out of this import.
          </p>
          <div className="collection-toolbar">
            {matches.length > 0 && (
              <button
                type="button"
                className="btn btn-small btn-primary"
                onClick={() => accept(matches)}
              >
                Use {matches.length} folder{" "}
                {matches.length === 1 ? "match" : "matches"}
              </button>
            )}
            {separate.length > 0 && (
              <button
                type="button"
                className="btn btn-small"
                onClick={() => accept(separate)}
              >
                Create {separate.length} separate{" "}
                {separate.length === 1 ? "vibe" : "vibes"}
              </button>
            )}
          </div>
          {individual > 0 && (
            <p className="small dim">
              Review {individual} {noun}
              {individual === 1 ? "" : "s"} individually for skipped tracks,
              unavailable files or naming conflicts.
            </p>
          )}
        </section>
      )}
      {rows.length > 0 && (
        <>
          <div className="collection-toolbar">
            <CollectionViewToggle tree={tree} setTree={setTree} />
          </div>
          <div hidden={!tree}>
            <CollectionTree
              nodes={[...pathNodes.values()]}
              item={kind === "serato" ? "crate" : "playlist"}
              selected={focused?.id}
              editor={tree && focused && groupEditor(focused, true)}
              select={selectGroup}
            />
          </div>
        </>
      )}
      {!tree && (
        <div className="collection-folders">
          {rows.map((row) => groupEditor(row, false))}
        </div>
      )}
    </div>
  );
}
