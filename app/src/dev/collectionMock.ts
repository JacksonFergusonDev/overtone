import type { CollectionReview } from "../bindings/CollectionReview";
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

export function mockCollectionReview(
  root: string,
  rules: CollectionRules = { mirror: false, folders: {}, combine: [] },
  revision = 1,
): CollectionReview {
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
      disc_folder_hint: false,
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
    revision,
    preview: {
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
      new_tracks: folders
        .filter((folder) => folder.action.kind !== "skip")
        .reduce((sum, folder) => sum + folder.direct, 0),
      assignments: folders
        .filter((folder) => folder.destination)
        .reduce((sum, folder) => sum + folder.direct, 0),
      index_only: folders
        .filter(
          (folder) => !folder.destination && folder.action.kind !== "skip",
        )
        .reduce((sum, folder) => sum + folder.direct, 0),
      skipped: folders
        .filter((folder) => folder.action.kind === "skip")
        .reduce((sum, folder) => sum + folder.direct, 0),
      previously_present: [],
      collisions: [],
      issues: [],
      unreadable: [],
      blocked_paths: 0,
    },
  };
}
