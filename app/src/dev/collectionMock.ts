import type { CollectionReview } from "../bindings/CollectionReview";
import type { CollectionPreview } from "../bindings/CollectionPreview";
import type { CollectionSource } from "../bindings/CollectionSource";
import type { CollectionRules } from "../bindings/CollectionRules";
import type { FolderAction } from "../bindings/FolderAction";

const sources = [
  { relative: "", label: "Collection", direct: 1, total: 11 },
  { relative: "Bass", label: "Bass", direct: 0, total: 4 },
  {
    relative: "Bass/Everything Else",
    label: "Everything Else",
    direct: 1,
    total: 1,
  },
  { relative: "Bass/My Favourite", label: "My Favourite", direct: 0, total: 3 },
  {
    relative: "Bass/My Favourite/Rollers",
    label: "Rollers",
    direct: 3,
    total: 3,
  },
  { relative: "DnB", label: "DnB", direct: 0, total: 6 },
  {
    relative: "DnB/Everything Else",
    label: "Everything Else",
    direct: 2,
    total: 2,
  },
  { relative: "DnB/My Favourite", label: "My Favourite", direct: 1, total: 4 },
  {
    relative: "DnB/My Favourite/Rollers",
    label: "Rollers",
    direct: 3,
    total: 3,
  },
];

function mockFolderPreview(
  root: string,
  rules: CollectionRules = { mirror: true, folders: {}, combine: [] },
): CollectionPreview {
  const actions = new Map<string, FolderAction["kind"]>();
  const destinations = new Map<string, string>();
  const folders = sources.map((folder) => {
    const parent = folder.relative.split("/").slice(0, -1).join("/");
    const inherited =
      actions.get(parent) ?? (rules.mirror ? "vibe" : "index_only");
    const action: FolderAction =
      rules.folders[folder.relative]?.action ??
      (inherited === "skip"
        ? { kind: "skip" }
        : inherited === "index_only"
          ? { kind: "index_only" }
          : folder.relative === ""
            ? { kind: "flatten", assign_direct: false }
            : { kind: "vibe", name: null });
    const prefix = destinations.get(parent) ?? "";
    const next =
      action.kind === "vibe"
        ? [prefix, action.name ?? folder.label].filter(Boolean).join("/")
        : prefix;
    actions.set(folder.relative, action.kind);
    destinations.set(folder.relative, next);
    return {
      ...folder,
      action,
      issue: null,
      label_matches:
        folder.relative === "DnB" &&
        !Object.hasOwn(rules.folders, folder.relative)
          ? [
              {
                label: "Drum and Bass",
                target: null,
                kind: "genre_alias" as const,
              },
            ]
          : [],
      index_only_hint: null,
      destination:
        action.kind === "vibe"
          ? next
          : action.kind === "flatten" && action.assign_direct
            ? prefix || null
            : null,
      existing: action.kind === "existing" ? action.vibe_id : null,
      also: rules.folders[folder.relative]?.also ?? null,
    };
  });

  return {
    root,
    folders,
    rules,
    previously_imported: false,
    patterns: [
      {
        labels: ["everything else", "my favourite"],
        partial: [],
        matches: [
          ["Bass/Everything Else", "Bass/My Favourite"],
          ["DnB/Everything Else", "DnB/My Favourite"],
        ],
      },
    ],
    skipped: folders
      .filter((folder) => folder.action.kind === "skip")
      .reduce((sum, folder) => sum + folder.direct, 0),
    previously_present: [],
    collisions: [],
    issues: [],
    unreadable: [],
    blocked_paths: 0,
  };
}

export function mockCollectionReview(
  requested: CollectionSource[],
  combine_folders: string[] = [],
  revision = 1,
): CollectionReview {
  const folders: CollectionPreview[] = [];
  const playlists: CollectionReview["preview"]["playlists"] = [];
  const sources = requested.map((source) => {
    if (source.kind === "folder") {
      const folder = mockFolderPreview(source.path, source.rules ?? undefined);
      folders.push(folder);
      playlists.push(null);
      return { ...source, rules: folder.rules };
    }
    const rules = source.rules ?? { groups: {} };
    const folder = folders
      .flatMap(({ root, folders: rows }) =>
        rows.map((row) => ({ root, ...row })),
      )
      .find((row) => row.relative === "DnB" && row.destination);
    const labels =
      source.kind === "serato"
        ? ["D&B", "After Hours"]
        : ["Dance / After Hours"];
    playlists.push({
      issues: [],
      notices: [],
      earlier_exports:
        source.kind === "rekordbox" && !source.replaces
          ? [{ path: "/mock/november.xml", playlists: 1 }]
          : [],
      groups: labels.map((label) => {
        const key =
          source.kind === "serato"
            ? `${label}.crate`
            : JSON.stringify(label.split(" / "));
        const action = rules.groups[key];
        return {
          key,
          label,
          tracks: 3,
          exported: false,
          shared_with: [],
          skipped: 0,
          can_create: true,
          suggested_path: label.replaceAll(" / ", "/"),
          unavailable: [],
          removed: [],
          suggestion:
            folder?.destination && !action && label === "D&B"
              ? {
                  basis: "genre_alias",
                  action: {
                    kind: "folder",
                    root: folder.root,
                    relative: folder.relative,
                  },
                  destination: folder.destination,
                  shared: 3,
                  vibe_tracks: folder.total,
                }
              : null,
          destination:
            action?.kind === "new"
              ? action.path
              : action?.kind === "folder"
                ? (folder?.destination ?? null)
                : null,
        };
      }),
    });
    return { ...source, rules };
  });
  const rows = folders
    .flatMap((preview) => preview.folders)
    .filter((folder) => folder.action.kind !== "skip");
  const count = (list: typeof rows) =>
    list.reduce((sum, folder) => sum + folder.direct, 0);
  return {
    revision,
    preview: {
      sources,
      folders,
      playlists,
      combine_folders,
      folder_collisions: [],
      new_tracks: count(rows),
      assignments: count(rows.filter((folder) => folder.destination)),
      index_only: count(rows.filter((folder) => !folder.destination)),
    },
  };
}
