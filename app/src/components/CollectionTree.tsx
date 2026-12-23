import { FolderMinus, FolderX } from "lucide-react";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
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

export function folderParent(path: string) {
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
      actions.get(folderParent(relative)) ??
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

export const folderActionLabels = labels;

export type CollectionNode = {
  id: string;
  parent: string | null;
  label: string;
  title: string;
  status: string;
  detail?: string;
  tone?: string;
  tracks?: number;
};

export function CollectionViewToggle({
  tree,
  setTree,
}: {
  tree: boolean;
  setTree: (tree: boolean) => void;
}) {
  return (
    <>
      <button
        type="button"
        className="btn btn-small"
        aria-pressed={tree}
        onClick={() => setTree(true)}
      >
        Tree
      </button>
      <button
        type="button"
        className="btn btn-small"
        aria-pressed={!tree}
        onClick={() => setTree(false)}
      >
        List
      </button>
    </>
  );
}

export function CollectionTree({
  nodes,
  item,
  selected,
  select,
  editor,
}: {
  nodes: CollectionNode[];
  item: "folder" | "crate" | "playlist";
  selected: string | undefined;
  select: (path: string | undefined) => void;
  editor: ReactNode;
}) {
  const [zoom, setZoom] = useState(100);
  const viewport = useRef<HTMLDivElement>(null);
  const panel = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (!viewport.current || !panel.current) return;
    const bounds = viewport.current.getBoundingClientRect();
    const editorBounds = panel.current.getBoundingClientRect();
    const clipped = editorBounds.bottom - bounds.bottom + 8;
    if (clipped > 0) {
      viewport.current.scrollTop += Math.max(
        0,
        Math.min(clipped, editorBounds.top - bounds.top - 8),
      );
    }
  }, [selected]);
  const drag = useRef<{
    x: number;
    y: number;
    left: number;
    top: number;
  } | null>(null);
  const children = new Map<string, CollectionNode[]>();
  const paths = new Set(nodes.map((node) => node.id));
  const roots: CollectionNode[] = [];
  for (const node of nodes) {
    if (node.parent === null || !paths.has(node.parent)) roots.push(node);
    else {
      const siblings = children.get(node.parent) ?? [];
      siblings.push(node);
      children.set(node.parent, siblings);
    }
  }
  function branch(node: CollectionNode): ReactNode {
    const group = children.get(node.id);
    const content = (
      <>
        <strong>
          {node.tone === "flatten" && (
            <FolderMinus size={14} aria-hidden="true" />
          )}
          {node.tone === "skip" && <FolderX size={14} aria-hidden="true" />}
          {node.label}
        </strong>{" "}
        <span>{node.status}</span>
        {node.tracks === undefined
          ? null
          : ` · ${node.tracks} ${node.tracks === 1 ? "track" : "tracks"}`}
        {node.detail && (
          <small className="collection-match-target" title={node.detail}>
            → {node.detail}
          </small>
        )}
      </>
    );
    return (
      <li key={node.id}>
        {node.tracks === undefined ? (
          <div
            className="collection-node collection-node-folder"
            title={node.title}
          >
            {content}
          </div>
        ) : (
          <div className="collection-node-column">
            <button
              type="button"
              className="collection-node"
              data-kind={node.tone}
              aria-expanded={selected === node.id}
              title={node.title}
              onClick={() => select(selected === node.id ? undefined : node.id)}
            >
              {content}
            </button>
            {selected === node.id && editor && (
              <div className="collection-node-editor" ref={panel}>
                {editor}
              </div>
            )}
          </div>
        )}
        {group && <ul className="collection-branches">{group.map(branch)}</ul>}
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
          Drag the background to pan. Select a {item} to edit its rule.
        </span>
      </div>
      <div
        className="collection-tree"
        role="region"
        aria-label={`${item[0].toUpperCase()}${item.slice(1)} tree`}
        ref={viewport}
        onPointerDown={(e) => {
          if (
            e.button !== 0 ||
            (e.target as Element).closest("button, .collection-node-editor")
          )
            return;
          e.preventDefault();
          const el = e.currentTarget;
          el.setPointerCapture(e.pointerId);
          drag.current = {
            x: e.clientX,
            y: e.clientY,
            left: el.scrollLeft,
            top: el.scrollTop,
          };
        }}
        onDragStart={(event) => event.preventDefault()}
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
        <ul className="collection-branches" style={{ zoom: zoom / 100 }}>
          {roots.map(branch)}
        </ul>
      </div>
    </>
  );
}
