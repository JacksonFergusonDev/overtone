import { useRef, useState, type ReactNode } from "react";
import type { CollectionFolder } from "../bindings/CollectionFolder";
import type { CollectionRules } from "../bindings/CollectionRules";
import type { FolderAction } from "../bindings/FolderAction";

const labels = {
  skip: "Skip branch",
  index_only: "Index only",
  vibe: "Make vibe",
  existing: "Use vibe",
  flatten: "Skip level",
};

function parent(path: string) {
  return path.slice(0, Math.max(0, path.lastIndexOf("/")));
}

// The planner emits parents first. Show pending actions immediately, but leave
// destination resolution (including saved vibe IDs) to the next preview.
export function pendingActions(
  folders: CollectionFolder[],
  rules: CollectionRules,
) {
  const actions = new Map<string, FolderAction["kind"]>();
  for (const { relative } of folders) {
    const inherited =
      actions.get(parent(relative)) ??
      (rules.mirror ? "flatten" : "index_only");
    actions.set(
      relative,
      Object.hasOwn(rules.folders, relative)
        ? rules.folders[relative].action.kind
        : inherited === "skip" || inherited === "index_only" || !relative
          ? inherited
          : "vibe",
    );
  }
  return actions;
}

export function CollectionTree({
  folders,
  actions,
  selected,
  select,
}: {
  folders: CollectionFolder[];
  actions: Map<string, FolderAction["kind"]>;
  selected: string;
  select: (path: string) => void;
}) {
  const [zoom, setZoom] = useState(100);
  const viewport = useRef<HTMLDivElement>(null);
  const drag = useRef<{
    x: number;
    y: number;
    left: number;
    top: number;
  } | null>(null);
  const children = new Map<string, CollectionFolder[]>();
  const paths = new Set(folders.map((folder) => folder.relative));
  const roots = [];
  for (const folder of folders) {
    const key = parent(folder.relative);
    if (!folder.relative || !paths.has(key)) roots.push(folder);
    else {
      const group = children.get(key) ?? [];
      group.push(folder);
      children.set(key, group);
    }
  }
  function branch(folder: CollectionFolder): ReactNode {
    const path = folder.relative;
    const kind = actions.get(path) ?? folder.action.kind;
    const group = children.get(path);
    return (
      <li key={path}>
        <button
          type="button"
          className="collection-node"
          data-kind={kind}
          aria-pressed={selected === path}
          title={path || folder.label}
          onClick={() => select(path)}
        >
          <strong>{folder.label}</strong> <span>{labels[kind]}</span> ·{" "}
          {folder.total} {folder.total === 1 ? "track" : "tracks"}
        </button>
        {group && <ul>{group.map(branch)}</ul>}
      </li>
    );
  }
  return (
    <>
      <div className="collection-toolbar">
        <button
          type="button"
          className="btn btn-small"
          aria-label="Zoom out"
          disabled={zoom <= 40}
          onClick={() => setZoom(zoom - 20)}
        >
          −
        </button>
        <button
          type="button"
          className="btn btn-small"
          aria-label="Reset tree view"
          onClick={() => {
            setZoom(100);
            viewport.current?.scrollTo(0, 0);
          }}
        >
          {zoom}%
        </button>
        <button
          type="button"
          className="btn btn-small"
          aria-label="Zoom in"
          disabled={zoom >= 180}
          onClick={() => setZoom(zoom + 20)}
        >
          +
        </button>
        <span className="small dim">
          Drag the background to pan. Select a folder to edit it below.
        </span>
      </div>
      <div
        className="collection-tree"
        role="region"
        aria-label="Folder tree"
        ref={viewport}
        onPointerDown={(e) => {
          if (e.button !== 0 || (e.target as Element).closest("button")) return;
          const el = e.currentTarget;
          el.setPointerCapture(e.pointerId);
          drag.current = {
            x: e.clientX,
            y: e.clientY,
            left: el.scrollLeft,
            top: el.scrollTop,
          };
        }}
        onPointerMove={(e) => {
          const start = drag.current;
          if (!start || !e.currentTarget.hasPointerCapture(e.pointerId)) return;
          e.currentTarget.scrollLeft = start.left + start.x - e.clientX;
          e.currentTarget.scrollTop = start.top + start.y - e.clientY;
        }}
        onLostPointerCapture={() => {
          drag.current = null;
        }}
      >
        <ul style={{ zoom: zoom / 100 }}>{roots.map(branch)}</ul>
      </div>
    </>
  );
}
