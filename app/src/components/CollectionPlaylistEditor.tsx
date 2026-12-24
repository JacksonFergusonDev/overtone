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
  folder: "Use vibe",
  existing: "Use vibe",
};

const reasons = {
  name: "Matching name",
  genre_alias: "Genre alias",
  tracks: "Track overlap only",
};

function namedMatch(group: PlaylistGroup) {
  return group.suggestion && group.suggestion.basis !== "tracks"
    ? group.suggestion
    : undefined;
}

function proposal(group: PlaylistGroup): PlaylistAction | undefined {
  if (group.exported || group.skipped || group.unavailable.length) return;
  const match = namedMatch(group);
  if (match) return match.action;
  if (group.can_create) return { kind: "new", path: group.suggested_path };
}

function pendingLabel(group: PlaylistGroup, proposed?: PlaylistAction) {
  if (group.exported) return "Synced by Overtone";
  if (proposed && namedMatch(group)) return "Vibe match";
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
  sourcesChanged,
  vibes,
  setRules,
  replaces,
  continueFrom,
}: {
  kind: "serato" | "rekordbox";
  preview: PlaylistPreview;
  rules: PlaylistRules;
  folders: readonly CollectionPreview[];
  /** Another source was edited, so the suggestions here are out of date. */
  sourcesChanged: boolean;
  vibes: readonly Vibe[];
  setRules: (rules: PlaylistRules) => void;
  /** The earlier export whose saved choices this one takes over. */
  replaces?: string;
  continueFrom: (path: string | undefined) => void;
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
    const proposed = action || sourcesChanged ? undefined : proposal(group);
    const status = action
      ? playlistActionLabels[action.kind]
      : sourcesChanged
        ? "Updating preview"
        : pendingLabel(group, proposed);
    const matched = Boolean(proposed && namedMatch(group));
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
          detail: leaf && matched ? group.suggestion?.destination : undefined,
          tone: leaf
            ? (action?.kind ??
              (matched ? "match" : group.exported ? "ignore" : "pending"))
            : undefined,
          tracks: leaf ? group.tracks : undefined,
        });
      }
      parent = id;
    }
    return {
      group,
      action,
      proposed,
      matched,
      status,
      id: JSON.stringify(parts),
    };
  });
  const matches = rows.filter((row) => row.matched);
  const separate = rows.filter((row) => row.proposed && !row.matched);
  const undecided = rows.filter((row) => !row.action && row.group.tracks > 0);
  const pending = undecided.filter((row) => !row.group.exported);
  const exported = undecided.length - pending.length;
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
    { group, action, status, proposed, matched }: (typeof rows)[number],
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
    const suggestion = sourcesChanged ? null : group.suggestion;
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
          {!action && group.exported && (
            <p>
              Overtone made this from your vibes. It stays out unless you choose
              a mapping.
            </p>
          )}
          {action && group.shared_with.length > 0 && (
            <p>Shares its vibe with {group.shared_with.join(", ")}</p>
          )}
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
          {!action && !matched && proposed?.kind === "new" && (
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
                {suggestion.vibe_tracks} in{" "}
                {suggestion.basis === "tracks" ? "vibe" : "branch"})
              </p>
              <button
                className="btn btn-small collection-choice"
                type="button"
                onClick={() => edit(group.key, suggestion.action)}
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
      {replaces ? (
        <p className="small">
          Continuing from {replaces}. Its saved choices move to this export when
          you apply the import.{" "}
          <button
            type="button"
            className="btn btn-small"
            onClick={() => continueFrom(undefined)}
          >
            Start fresh instead
          </button>
        </p>
      ) : (
        preview.earlier_exports.length > 0 && (
          <section
            className="collection-proposals"
            aria-label="Earlier Rekordbox exports"
          >
            <strong>Is this a newer copy of an export you imported?</strong>
            <p className="small">
              Continue from it to keep the choices you made for each playlist.
            </p>
            {preview.earlier_exports.map(({ path, playlists }) => (
              <button
                key={path}
                type="button"
                className="btn btn-small collection-choice"
                onClick={() => continueFrom(path)}
              >
                Continue from {path} · {playlists}{" "}
                {playlists === 1 ? "playlist" : "playlists"} in common
              </button>
            ))}
          </section>
        )
      )}
      {exported > 0 && (
        <p className="dim small">
          {exported} {noun}
          {exported === 1 ? "" : "s"} synced by Overtone{" "}
          {exported === 1 ? "is" : "are"} left out, because{" "}
          {exported === 1 ? "it came" : "they came"} from your vibes.
        </p>
      )}
      {sourcesChanged && (
        <p className="dim small">Comparing the updated rules…</p>
      )}
      {pending.length > 0 && !sourcesChanged && (
        <section
          className="collection-proposals"
          aria-label="Suggested mappings"
        >
          <strong>
            {pending.length} {noun}
            {pending.length === 1 ? "" : "s"} awaiting a decision
          </strong>
          <p className="small">
            Matches share most of their tracks and a name or genre alias with a
            vibe you have, or one this import would create. Create separate
            vibes to keep additional memberships. Unconfirmed {noun}s stay out
            of this import.
          </p>
          <div className="collection-toolbar">
            {matches.length > 0 && (
              <button
                type="button"
                className="btn btn-small btn-primary"
                onClick={() => accept(matches)}
              >
                Use {matches.length} vibe{" "}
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
