import {
  ChevronDown,
  ChevronRight,
  Headphones,
  FolderInput,
  History,
  MoreHorizontal,
  Plus,
  Wrench,
} from "lucide-react";
import {
  useMemo,
  useEffect,
  useState,
  type DragEvent,
  type ReactNode,
} from "react";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { errorMessage } from "../lib/backend";
import { fuzzyRank } from "../lib/fuzzy";
import { isAndroid, keyLabel } from "../lib/platform";
import type { Vibe, VibeId } from "../lib/types";
import {
  parseVibePath,
  vibeName,
  vibeSlug,
  vibeTree,
  vibeWithDescendants,
} from "../lib/vibes";
import {
  addVibeToTracks,
  goTo,
  openTracksInQuickDouble,
} from "../store/actions";
import { confirmAction } from "../store/confirm";
import { openContextMenu } from "../store/contextMenu";
import { isFlaggedVerdict, useCheck } from "../store/check";
import {
  createVibe,
  deleteVibe,
  moveVibe,
  renameVibe,
  useLibrary,
} from "../store/library";
import { useNeedsReviewCount, useVibeCounts } from "../store/selectors";
import { notify, notifyError } from "../store/toasts";
import { useTrackDrag } from "../store/trackDrag";
import { isTool, navView, showVibe, useUi, type View } from "../store/ui";
import { TRACK_DRAG_TYPE } from "./TrackTable";
import {
  CheckIcon,
  DuplicatesIcon,
  LibraryIcon,
  QuickDoubleIcon,
  ReviewIcon,
  SettingsIcon,
  SyncIcon,
  VibeIcon,
  VisualizerIcon,
} from "./icons";

/** Shown when the pointer rests on a view. Keep in step with useAppHotkeys. */
const VIEW_SHORTCUTS: Partial<Record<View, string>> = {
  library: "⌘ 1",
  review: "⌘ 2",
  sync: "⌘ 3",
  settings: "⌘ 4",
  double: "⌘ 5",
  sets: "⌘ 6",
  check: "⌘ 7",
  duplicates: "⌘ 8",
  visualizer: "⌘ 9",
};

function NavItem({
  view,
  icon,
  label,
  count,
  highlight,
  section,
}: {
  view: View;
  icon: ReactNode;
  label: string;
  count?: number;
  highlight?: boolean;
  section?: "library";
}) {
  const current = useUi((s) => {
    const shown = navView(s);
    return (
      (shown === view && (view !== "library" || s.vibeFilter === null)) ||
      (view === "tools" && isTool(shown)) ||
      shown === section
    );
  });
  const shortcut = VIEW_SHORTCUTS[view];
  return (
    <button
      type="button"
      className="nav-item"
      aria-current={current ? "page" : undefined}
      title={shortcut && !isAndroid() ? keyLabel(shortcut) : undefined}
      onClick={() => goTo(view)}
    >
      {icon}
      <span className="nav-label">{label}</span>
      {count !== undefined && (
        <span
          className={`nav-count num${highlight && count > 0 ? " attention" : ""}`}
        >
          {count.toLocaleString()}
        </span>
      )}
    </button>
  );
}

/** Inline text field for creating or renaming a vibe. */
function VibeNameInput({
  initial,
  label,
  onSubmit,
  onCancel,
}: {
  initial: string;
  label: string;
  onSubmit: (path: string) => Promise<void>;
  onCancel: () => void;
}) {
  const [value, setValue] = useState(initial);
  const [error, setError] = useState<string | null>(null);
  const submit = async () => {
    const parsed = parseVibePath(value);
    if (!parsed.ok) {
      setError(parsed.error);
      return;
    }
    try {
      await onSubmit(parsed.path);
    } catch (err) {
      setError(errorMessage(err));
    }
  };
  return (
    <div className="vibe-input">
      <input
        autoFocus
        aria-label={label}
        aria-invalid={error ? true : undefined}
        aria-describedby={error ? "vibe-input-error" : undefined}
        value={value}
        placeholder="Name, or Parent/Child"
        onChange={(event) => {
          setValue(event.target.value);
          setError(null);
        }}
        onKeyDown={(event) => {
          if (event.key === "Enter") void submit();
          if (event.key === "Escape") onCancel();
        }}
        onBlur={() => {
          if (!value.trim() || value === initial) onCancel();
        }}
      />
      {error && (
        <p id="vibe-input-error" className="error-text small" role="alert">
          {error}
        </p>
      )}
    </div>
  );
}

const VIBE_DRAG_TYPE = "application/x-overtone-vibe";

function VibeRow({
  vibe,
  depth,
  count,
  directCount,
  hasChildren,
  collapsed,
  canDropVibe,
  onCollapse,
  onRename,
  onMove,
  onNest,
  onDragVibe,
  onDropVibe,
}: {
  vibe: Vibe;
  depth: number;
  count: number;
  directCount: number;
  hasChildren: boolean;
  collapsed: boolean;
  canDropVibe: boolean;
  onCollapse: () => void;
  onRename: () => void;
  onMove: () => void;
  /** Starts a new vibe below this one. */
  onNest: () => void;
  onDragVibe: (id: VibeId | null) => void;
  onDropVibe: (parentId: VibeId) => void;
}) {
  const selected = useUi(
    (s) =>
      s.view !== "collection" &&
      navView(s) === "library" &&
      s.vibeFilter === vibe.id,
  );
  const [dropping, setDropping] = useState(false);

  const remove = async () => {
    const removed = vibeWithDescendants(useLibrary.getState().vibes, vibe.id);
    const nested = removed.size - 1;
    const ok = await confirmAction({
      title: `Delete “${vibe.path}”?`,
      body:
        (nested > 0
          ? `This also deletes ${nested} nested ${nested === 1 ? "vibe" : "vibes"}. `
          : "") +
        "Tracks stay in your library; only this grouping is removed. Crates synced from it are removed on the next sync.",
      confirmLabel: "Delete vibe",
      danger: true,
    });
    if (!ok) return;
    try {
      await deleteVibe(vibe.id);
      const selectedId = useUi.getState().vibeFilter;
      if (selectedId !== null && removed.has(selectedId)) showVibe(null);
    } catch (error) {
      notifyError(`Couldn't delete the vibe: ${errorMessage(error)}`);
    }
  };

  const openMenu = (x: number, y: number) =>
    openContextMenu(x, y, [
      { label: "New Vibe Inside…", onSelect: onNest },
      { label: "Rename…", onSelect: onRename },
      { label: "Move To…", onSelect: onMove },
      { type: "separator" },
      { label: "Delete…", danger: true, onSelect: () => void remove() },
    ]);

  // Native drags report the vibe under the pointer through the store.
  const nativeOver = useTrackDrag((s) => s.overVibe === vibe.id);

  const onDrop = (event: DragEvent) => {
    setDropping(false);
    if (event.dataTransfer.types.includes(VIBE_DRAG_TYPE)) {
      event.preventDefault();
      if (canDropVibe) onDropVibe(vibe.id);
      return;
    }
    const data = event.dataTransfer.getData(TRACK_DRAG_TYPE);
    if (!data) return;
    event.preventDefault();
    try {
      const ids = JSON.parse(data) as number[];
      void addVibeToTracks(ids, vibe.id);
    } catch {
      // Not our drag.
    }
  };

  return (
    <li
      className={`vibe-row${dropping || nativeOver ? " drop-target" : ""}`}
      data-vibe-id={vibe.id}
      style={{ paddingLeft: 8 + depth * 14 }}
      onDragOver={(event) => {
        if (event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) {
          event.preventDefault();
          event.dataTransfer.dropEffect = "copy";
          setDropping(true);
        } else if (
          canDropVibe &&
          event.dataTransfer.types.includes(VIBE_DRAG_TYPE)
        ) {
          event.preventDefault();
          event.dataTransfer.dropEffect = "move";
          setDropping(true);
        }
      }}
      onDragLeave={() => setDropping(false)}
      onDrop={onDrop}
      onContextMenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
        openMenu(event.clientX, event.clientY);
      }}
    >
      {hasChildren ? (
        <button
          type="button"
          className="icon-button small vibe-toggle"
          aria-expanded={!collapsed}
          aria-label={`${collapsed ? "Expand" : "Collapse"} ${vibe.path}`}
          onClick={onCollapse}
        >
          {collapsed ? <ChevronRight size={13} /> : <ChevronDown size={13} />}
        </button>
      ) : (
        <span className="vibe-toggle" />
      )}
      <button
        type="button"
        className="vibe-button"
        draggable
        onDragStart={(event) => {
          event.dataTransfer.setData(VIBE_DRAG_TYPE, String(vibe.id));
          event.dataTransfer.effectAllowed = "move";
          onDragVibe(vibe.id);
        }}
        onDragEnd={() => onDragVibe(null)}
        aria-current={selected ? "page" : undefined}
        title={vibe.path}
        onClick={() => showVibe(vibe.id)}
      >
        <span className="truncate">{vibeName(vibe.path)}</span>
        <span
          className="nav-count num"
          aria-label={`${count} tracks`}
          title={
            hasChildren
              ? `${directCount} direct · ${count} in branch`
              : undefined
          }
        >
          {count.toLocaleString()}
        </span>
      </button>
      <span className="vibe-actions">
        <button
          type="button"
          className="icon-button small"
          aria-label={`Actions for ${vibe.path}`}
          aria-haspopup="menu"
          title="Rename, move, or delete"
          onClick={(event) => {
            const { left, bottom } =
              event.currentTarget.getBoundingClientRect();
            openMenu(left, bottom + 2);
          }}
        >
          <MoreHorizontal size={14} aria-hidden="true" />
        </button>
      </span>
    </li>
  );
}

function QuickDoubleNavItem() {
  const current = useUi((s) => s.view === "double");
  const nativeOver = useTrackDrag((s) => s.overDoubleNav);
  const draggedIds = useTrackDrag((s) => s.ids);
  const [htmlOver, setHtmlOver] = useState<"accept" | "reject" | null>(null);

  const dropState = htmlOver ?? nativeOver;
  const phone = useMediaQuery(PHONE_LAYOUT);
  const draggedCount = draggedIds?.length ?? 0;

  const parseDraggedIds = (event: DragEvent): number[] | null => {
    const data = event.dataTransfer.getData(TRACK_DRAG_TYPE);
    if (data) {
      try {
        const parsed = JSON.parse(data) as number[];
        if (Array.isArray(parsed)) return parsed;
      } catch {
        // Ignore malformed payloads.
      }
    }
    return useTrackDrag.getState().ids;
  };

  return (
    <button
      type="button"
      className={`nav-item${
        dropState === "accept"
          ? " drop-target"
          : dropState === "reject"
            ? " drop-target-reject"
            : ""
      }`}
      data-drop-target="quick-double"
      aria-current={current ? "page" : undefined}
      aria-label={phone ? "Quick Double" : undefined}
      title={isAndroid() ? undefined : keyLabel("⌘ 5")}
      onClick={() => goTo("double")}
      onDragOver={(event) => {
        if (!event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) return;
        const count = useTrackDrag.getState().ids?.length ?? 1;
        event.preventDefault();
        if (count > 2) {
          event.dataTransfer.dropEffect = "none";
          setHtmlOver("reject");
        } else {
          event.dataTransfer.dropEffect = "copy";
          setHtmlOver("accept");
        }
      }}
      onDragLeave={() => setHtmlOver(null)}
      onDrop={(event) => {
        setHtmlOver(null);
        if (!event.dataTransfer.types.includes(TRACK_DRAG_TYPE)) return;
        event.preventDefault();
        const ids = parseDraggedIds(event);
        if (!ids || ids.length === 0) return;
        if (ids.length > 2) {
          notify("Quick Double accepts at most two tracks.");
          return;
        }
        openTracksInQuickDouble(ids);
      }}
    >
      <QuickDoubleIcon size={16} aria-hidden="true" />
      <span className="nav-label">{phone ? "Double" : "Quick Double"}</span>
      {dropState === "accept" && (
        <span className="nav-drop-pill">
          {draggedCount === 2 ? "Load A + B" : "Load A"}
        </span>
      )}
      {dropState === "reject" && (
        <span className="nav-drop-pill reject">Max 2</span>
      )}
    </button>
  );
}

function MoveVibePicker({
  vibe,
  destinations,
  onMove,
  onCancel,
}: {
  vibe: Vibe;
  destinations: readonly Vibe[];
  onMove: (parentId: VibeId | null) => Promise<void>;
  onCancel: () => void;
}) {
  const [query, setQuery] = useState("");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const options = query.trim()
    ? fuzzyRank(query, destinations, (v) => v.path)
    : destinations;
  const move = async (id: VibeId | null) => {
    setBusy(true);
    setError(null);
    try {
      await onMove(id);
    } catch (err) {
      setError(errorMessage(err));
      setBusy(false);
    }
  };

  return (
    <div
      className="vibe-move-picker"
      role="group"
      aria-label={`Move ${vibe.path} to…`}
    >
      <input
        type="search"
        autoFocus
        aria-label="Search vibe destinations"
        placeholder="Search destinations"
        value={query}
        onChange={(event) => setQuery(event.target.value)}
        onKeyDown={(event) => {
          if (event.key === "Escape" && !busy) onCancel();
          if (
            event.key === "Enter" &&
            !busy &&
            query.trim() &&
            options.length === 1
          )
            void move(options[0].id);
        }}
      />
      {error && (
        <p className="error-text small" role="alert">
          {error} Choose another destination, or cancel and rename the vibe.
        </p>
      )}
      <div className="vibe-move-options">
        {!query.trim() && (
          <button
            type="button"
            className="btn btn-small"
            disabled={busy}
            onClick={() => void move(null)}
          >
            Top level
          </button>
        )}
        {options.map(({ id, path }) => (
          <button
            type="button"
            className="btn btn-small"
            key={id}
            disabled={busy}
            onClick={() => void move(id)}
          >
            {path}
          </button>
        ))}
        {query.trim() && options.length === 0 && (
          <p className="dim small">No matching destinations.</p>
        )}
      </div>
      <button
        type="button"
        className="btn btn-small"
        disabled={busy}
        onClick={onCancel}
      >
        Cancel
      </button>
    </div>
  );
}

export function VibesView({ phone = false }: { phone?: boolean }) {
  const total = useLibrary((s) => s.order.length);
  const vibes = useLibrary((s) => s.vibes);
  const counts = useVibeCounts();
  const tree = useMemo(() => vibeTree(vibes), [vibes]);
  /** The start of the new vibe's path, or null while none is being made. */
  const [creating, setCreating] = useState<string | null>(null);
  const [renaming, setRenaming] = useState<VibeId | null>(null);
  const [moving, setMoving] = useState<VibeId | null>(null);
  const [draggedVibe, setDraggedVibe] = useState<VibeId | null>(null);
  const [collapsed, setCollapsed] = useState<ReadonlySet<VibeId>>(new Set());
  const movingVibe = vibes.find((vibe) => vibe.id === moving);
  const draggingVibeIds = useMemo(
    () =>
      draggedVibe === null
        ? new Set<VibeId>()
        : vibeWithDescendants(vibes, draggedVibe),
    [vibes, draggedVibe],
  );
  const visibleTree = useMemo(() => {
    let hiddenBelow: number | null = null;
    const visible = [];
    for (const node of tree) {
      if (hiddenBelow !== null && node.depth > hiddenBelow) continue;
      visible.push(node);
      hiddenBelow = collapsed.has(node.vibe.id) ? node.depth : null;
    }
    return visible;
  }, [collapsed, tree]);

  const dropVibe = (parentId: VibeId | null) => {
    if (draggedVibe === null) return;
    setDraggedVibe(null);
    void moveVibe(draggedVibe, parentId).catch((error) =>
      notifyError(`Couldn't move the vibe. ${errorMessage(error)}`),
    );
  };

  return (
    <div className="sidebar-vibes">
      <div className="sidebar-section">
        {phone ? (
          <h1 className="sidebar-heading">Vibes</h1>
        ) : (
          <NavItem
            view="vibes"
            icon={<VibeIcon size={16} aria-hidden="true" />}
            label="Vibes"
          />
        )}
        <button
          type="button"
          className="icon-button small"
          aria-label="New vibe"
          title="New vibe"
          onClick={() => setCreating("")}
        >
          <Plus size={14} aria-hidden="true" />
        </button>
      </div>
      <div className="vibes-all-tracks">
        <NavItem
          view="library"
          icon={<LibraryIcon size={16} aria-hidden="true" />}
          label="All Tracks"
          count={total}
        />
      </div>
      {creating !== null && (
        <VibeNameInput
          key={creating}
          initial={creating}
          label="New vibe name"
          onCancel={() => setCreating(null)}
          onSubmit={async (path) => {
            await createVibe(path);
            setCreating(null);
          }}
        />
      )}
      {movingVibe && (
        <MoveVibePicker
          key={movingVibe.id}
          vibe={movingVibe}
          destinations={tree
            .filter(({ vibe }) => {
              const source = vibeSlug(movingVibe.path);
              const target = vibeSlug(vibe.path);
              return target !== source && !target.startsWith(`${source}/`);
            })
            .map(({ vibe }) => vibe)}
          onCancel={() => setMoving(null)}
          onMove={async (parentId) => {
            await moveVibe(movingVibe.id, parentId);
            setMoving(null);
          }}
        />
      )}
      {draggedVibe !== null && (
        <div
          className="vibe-root-drop"
          onDragOver={(event) => {
            if (!event.dataTransfer.types.includes(VIBE_DRAG_TYPE)) return;
            event.preventDefault();
            event.dataTransfer.dropEffect = "move";
          }}
          onDrop={(event) => {
            if (!event.dataTransfer.types.includes(VIBE_DRAG_TYPE)) return;
            event.preventDefault();
            dropVibe(null);
          }}
        >
          Move to top level
        </div>
      )}
      <ul className="vibe-tree" aria-label="Vibes">
        {visibleTree.map((node) =>
          renaming === node.vibe.id ? (
            <li key={node.vibe.id} style={{ paddingLeft: 8 + node.depth * 14 }}>
              <VibeNameInput
                initial={node.vibe.path}
                label={`New name for ${node.vibe.path}`}
                onCancel={() => setRenaming(null)}
                onSubmit={async (path) => {
                  await renameVibe(node.vibe.id, path);
                  setRenaming(null);
                }}
              />
            </li>
          ) : (
            <VibeRow
              key={node.vibe.id}
              vibe={node.vibe}
              depth={node.depth}
              count={counts.branch.get(node.vibe.id) ?? 0}
              directCount={counts.direct.get(node.vibe.id) ?? 0}
              hasChildren={node.hasChildren}
              collapsed={collapsed.has(node.vibe.id)}
              canDropVibe={
                draggedVibe !== null && !draggingVibeIds.has(node.vibe.id)
              }
              onCollapse={() =>
                setCollapsed((previous) => {
                  const next = new Set(previous);
                  if (next.has(node.vibe.id)) next.delete(node.vibe.id);
                  else next.add(node.vibe.id);
                  return next;
                })
              }
              onRename={() => setRenaming(node.vibe.id)}
              onMove={() => setMoving(node.vibe.id)}
              onNest={() => setCreating(`${node.vibe.path}/`)}
              onDragVibe={setDraggedVibe}
              onDropVibe={dropVibe}
            />
          ),
        )}
        {tree.length === 0 && creating === null && (
          <li className="dim small sidebar-empty">
            {isAndroid()
              ? "No vibes yet. Add one with +, or hold a track and choose Tag Vibes."
              : "No vibes yet. Select tracks and press T."}
          </li>
        )}
      </ul>
    </div>
  );
}

function ToolItems({ page = false }: { page?: boolean }) {
  const reviewCount = useNeedsReviewCount();
  const checkFlagged = useCheck((s) =>
    s.items.reduce(
      (acc, item) => acc + (isFlaggedVerdict(item.report.verdict) ? 1 : 0),
      0,
    ),
  );
  return (
    <>
      <NavItem
        view="review"
        icon={<ReviewIcon size={16} aria-hidden="true" />}
        label="Needs review"

        count={reviewCount}
        highlight
      />
      <NavItem
        view="check"
        icon={<CheckIcon size={16} aria-hidden="true" />}
        label="Check"
        count={checkFlagged > 0 ? checkFlagged : undefined}
        highlight
      />
      {!page && <QuickDoubleNavItem />}
      <NavItem
        view="duplicates"
        icon={<DuplicatesIcon size={16} aria-hidden="true" />}
        label="Duplicates"
      />
      <NavItem
        view="visualizer"
        icon={<VisualizerIcon size={16} aria-hidden="true" />}
        label="Visualizer"
      />
    </>
  );
}

export function ToolsView() {
  return (
    <div className="view scroll-view phone-tools">
      <header className="view-header">
        <h1 className="view-title">Tools</h1>
      </header>
      <ToolItems page />
      {!isAndroid() && (
        <NavItem
          view="sync"
          icon={<SyncIcon size={16} aria-hidden="true" />}
          label="Sync"
        />
      )}
    </div>
  );
}

export function Sidebar() {
  const phone = useMediaQuery(PHONE_LAYOUT);
  useEffect(() => {
    const { view } = useUi.getState();
    if (!phone && view === "tools") goTo("vibes");
  }, [phone]);
  return (
    <nav className="sidebar" aria-label="Main">
      <div className="brand" aria-label="Overtone">
        <img src="/overtone.svg" alt="" width={28} height={28} />
        <span>Overtone</span>
      </div>
      {phone ? (
        <>
          <NavItem
            view="vibes"
            icon={<VibeIcon size={24} aria-hidden="true" />}
            label="Vibes"
            section="library"
          />
          <NavItem
            view="sets"
            icon={<Headphones size={24} aria-hidden="true" />}
            label="Sets"
          />
          <QuickDoubleNavItem />
          <NavItem
            view="tools"
            icon={<Wrench size={24} aria-hidden="true" />}
            label="Tools"
          />
        </>
      ) : (
        <>
          <VibesView />
          <NavItem
            view="sets"
            icon={<Headphones size={16} aria-hidden="true" />}
            label="Sets"
          />
          {!isAndroid() && (
            <NavItem
              view="history"
              icon={<History size={16} aria-hidden="true" />}
              label="History"
            />
          )}
          <ToolItems />
        </>
      )}
      <div className="sidebar-bottom">
        {!isAndroid() && (
          <NavItem
            view="collection"
            icon={<FolderInput size={phone ? 24 : 16} aria-hidden="true" />}
            label="Import Collection"
          />
        )}
        {!phone && !isAndroid() && (
          <NavItem
            view="sync"
            icon={<SyncIcon size={16} aria-hidden="true" />}
            label="Sync"
          />
        )}
        <NavItem
          view="settings"
          icon={<SettingsIcon size={16} aria-hidden="true" />}
          label="Settings"
        />
      </div>
    </nav>
  );
}
