import { FolderMinus, FolderX } from "lucide-react";
import { useLayoutEffect, useRef, useState, type ReactNode } from "react";
import type { CollectionFolder } from "../bindings/CollectionFolder";
import type { CollectionRules } from "../bindings/CollectionRules";
import type { FolderAction } from "../bindings/FolderAction";
import { useUi } from "../store/ui";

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
  const frame = useRef<HTMLDialogElement>(null);
  const fullscreenButton = useRef<HTMLButtonElement>(null);
  const [fullscreen, setFullscreen] = useState(false);
  // The browser lets you use nothing but this dialog while it's open. So it
  // can't stay behind a view that hides it, or cover a dialog of the app.
  const uncovered = useUi((s) => s.view === "collection" && s.modal === null);
  if (fullscreen && !uncovered) setFullscreen(false);
  useLayoutEffect(() => {
    if (!fullscreen) return;
    useUi.setState({ treeFullscreen: true });
    return () => useUi.setState({ treeFullscreen: false });
  }, [fullscreen]);
  useLayoutEffect(() => {
    const dialog = frame.current;
    if (!dialog) return;
    if (fullscreen) {
      dialog.removeAttribute("open");
      dialog.showModal();
      fullscreenButton.current?.focus();
    } else {
      if (dialog.matches(":modal")) dialog.close();
      dialog.setAttribute("open", "");
    }
  }, [fullscreen]);
  const viewport = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const element = viewport.current;
    if (!element) return;
    const content = element.firstElementChild as HTMLElement;
    let scale = 100;
    let lastGestureScale = 1;
    const zoomAt = (factor: number, x: number, y: number) => {
      scale = Number.parseFloat(content.style.zoom) * 100;
      const next = Math.min(240, Math.max(25, scale * factor));
      const bounds = element.getBoundingClientRect();
      const left = x - bounds.left - element.clientLeft;
      const top = y - bounds.top - element.clientTop;
      const ratio = next / scale;
      const scrollX = (element.scrollLeft + left) * ratio - left;
      const scrollY = (element.scrollTop + top) * ratio - top;
      content.style.zoom = String(next / 100);
      element.scrollTo(scrollX, scrollY);
      setZoom(next);
    };
    const wheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      const pixels = event.deltaMode === 1 ? event.deltaY * 16 : event.deltaY;
      zoomAt(Math.exp(-pixels / 180), event.clientX, event.clientY);
    };
    const gestureStart = (event: Event) => {
      event.preventDefault();
      lastGestureScale = 1;
    };
    const gestureChange = (event: Event) => {
      event.preventDefault();
      const pinch = event as MouseEvent & { scale: number };
      if (!(pinch.scale > 0)) return;
      zoomAt(pinch.scale / lastGestureScale, pinch.clientX, pinch.clientY);
      lastGestureScale = pinch.scale;
    };
    element.addEventListener("wheel", wheel, { passive: false });
    element.addEventListener("gesturestart", gestureStart);
    element.addEventListener("gesturechange", gestureChange);
    return () => {
      element.removeEventListener("wheel", wheel);
      element.removeEventListener("gesturestart", gestureStart);
      element.removeEventListener("gesturechange", gestureChange);
    };
  }, []);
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
    <dialog
      ref={frame}
      className="collection-tree-frame"
      aria-label="Collection tree controls"
      onCancel={(event) => {
        event.preventDefault();
        setFullscreen(false);
      }}
    >
      <div className="collection-toolbar">
        <button
          type="button"
          className="btn btn-small"
          aria-label="Zoom out"
          disabled={zoom <= 25}
          onClick={() => setZoom(Math.max(25, zoom - 20))}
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
          {Math.round(zoom)}%
        </button>
        <button
          type="button"
          className="btn btn-small"
          aria-label="Zoom in"
          disabled={zoom >= 240}
          onClick={() => setZoom(Math.min(240, zoom + 20))}
        >
          +
        </button>
        <button
          type="button"
          className="btn btn-small"
          ref={fullscreenButton}
          onClick={() => setFullscreen(!fullscreen)}
        >
          {fullscreen ? "Exit full screen" : "Full screen"}
        </button>
        <span className="small dim">
          Drag to pan. Pinch or Ctrl/⌘ scroll to zoom. Select a {item} to edit.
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
    </dialog>
  );
}
