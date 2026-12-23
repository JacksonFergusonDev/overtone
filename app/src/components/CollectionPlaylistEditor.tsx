import { useState } from "react";
import {
  CollectionTree,
  CollectionViewToggle,
  type CollectionNode,
} from "./CollectionTree";
import type { CollectionPreview } from "../bindings/CollectionPreview";
import type { PlaylistAction } from "../bindings/PlaylistAction";
import type { PlaylistPreview } from "../bindings/PlaylistPreview";
import type { PlaylistRules } from "../bindings/PlaylistRules";
import type { Vibe } from "../lib/types";

const playlistActionLabels = {
  pending: "Left out",
  ignore: "Ignored",
  index_only: "Index only",
  new: "Make vibe",
  folder: "Use folder mapping",
  existing: "Use vibe",
};

export function CollectionPlaylistEditor({
  kind,
  preview,
  rules,
  folders,
  vibes,
  setRules,
}: {
  kind: "serato" | "rekordbox";
  preview: PlaylistPreview;
  rules: PlaylistRules;
  folders: readonly CollectionPreview[];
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
          status: leaf
            ? playlistActionLabels[action?.kind ?? "pending"]
            : "Folder",
          tone: leaf
            ? action?.kind === "ignore" || !action
              ? "skip"
              : action.kind === "index_only"
                ? "index_only"
                : "vibe"
            : undefined,
          tracks: leaf ? group.tracks : undefined,
        });
      }
      parent = id;
    }
    return { group, action, id: JSON.stringify(parts) };
  });
  const focused = rows.find((row) => row.id === selectedGroup) ?? rows[0];
  const visible = tree && focused ? [focused] : rows;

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
      {focused && (
        <>
          <div className="collection-toolbar">
            <CollectionViewToggle tree={tree} setTree={setTree} />
          </div>
          <div hidden={!tree}>
            <CollectionTree
              nodes={[...pathNodes.values()]}
              item={kind === "serato" ? "crate" : "playlist"}
              selected={focused.id}
              select={selectGroup}
            />
          </div>
        </>
      )}
      <div className="collection-folders">
        {visible.map(({ group, action }) => {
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
          const suggestion = group.suggestion;
          return (
            <section
              className="collection-folder"
              key={group.key}
              aria-label={group.label}
            >
              <div>
                <strong>{group.label}</strong>
                <p className="dim small">{group.tracks} tracks</p>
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
                      {group.removed.length} previously imported references
                      missing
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
                        path: group.label.replaceAll(" / ", "/"),
                      });
                    else if (value === "index_only")
                      edit(group.key, { kind: "index_only" });
                    else if (value === "ignore")
                      edit(group.key, { kind: "ignore" });
                    else edit(group.key, null);
                  }}
                >
                  <option value="pending">Leave out for now</option>
                  <option value="ignore">Ignore this group</option>
                  <option value="index_only">Index tracks only</option>
                  <option value="new">Create a new vibe</option>
                  {action?.kind === "folder" &&
                    !folderOptions.has(selected) && (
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
                {action && group.destination && (
                  <p>Assign to {group.destination}</p>
                )}
                {!action && suggestion && (
                  <>
                    <p>
                      {suggestion.shared} shared tracks ·{" "}
                      {suggestion.folder_tracks} in folder · {group.tracks} in
                      group
                    </p>
                    <button
                      className="btn btn-small"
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
        })}
      </div>
    </div>
  );
}
