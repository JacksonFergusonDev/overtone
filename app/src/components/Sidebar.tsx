import { Pencil, Plus, Trash2 } from "lucide-react";
import {
  useEffect,
  useMemo,
  useState,
  type DragEvent,
  type ReactNode,
} from "react";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { errorMessage } from "../lib/backend";
import { isAndroid } from "../lib/platform";
import type { Vibe } from "../lib/types";
import {
  parseVibePath,
  vibeName,
  vibeTree,
  vibeWithDescendants,
} from "../lib/vibes";
import {
  addVibeToTracks,
  goTo,
  openTracksInQuickDouble,
} from "../store/actions";
import { confirmAction } from "../store/confirm";
import { isFlaggedVerdict, useCheck } from "../store/check";
import {
  createVibe,
  deleteVibe,
  renameVibe,
  useLibrary,
} from "../store/library";
import { useNeedsReviewCount, useVibeCounts } from "../store/selectors";
import { notify, notifyError } from "../store/toasts";
import { useTrackDrag } from "../store/trackDrag";
import { showVibe, useUi, type View } from "../store/ui";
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

function NavItem({
  view,
  icon,
  label,
  shortLabel,
  count,
  highlight,
}: {
  view: View;
  icon: ReactNode;
  label: string;
  /** What the phone's navigation bar shows, where there's little room. */
  shortLabel?: string;
  count?: number;
  highlight?: boolean;
}) {
  const current = useUi(
    (s) => s.view === view && (view !== "library" || s.vibeFilter === null),
  );
  const phone = useMediaQuery(PHONE_LAYOUT);
  const short = phone && shortLabel !== undefined;
  return (
    <button
      type="button"
      className="nav-item"
      aria-current={current ? "page" : undefined}
      aria-label={short ? label : undefined}
      onClick={() => goTo(view)}
    >
      {icon}
      <span className="nav-label">{short ? shortLabel : label}</span>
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

function VibeRow({
  vibe,
  depth,
  count,
  onRename,
}: {
  vibe: Vibe;
  depth: number;
  count: number;
  onRename: () => void;
}) {
  const selected = useUi(
    (s) => s.view === "library" && s.vibeFilter === vibe.id,
  );
  const [dropping, setDropping] = useState(false);

  const remove = async () => {
    const nested =
      vibeWithDescendants(useLibrary.getState().vibes, vibe.id).size - 1;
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
      if (useUi.getState().vibeFilter === vibe.id) showVibe(null);
    } catch (error) {
      notifyError(`Couldn't delete the vibe: ${errorMessage(error)}`);
    }
  };

  // Native drags report the vibe under the pointer through the store.
  const nativeOver = useTrackDrag((s) => s.overVibe === vibe.id);

  const onDrop = (event: DragEvent) => {
    setDropping(false);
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
        }
      }}
      onDragLeave={() => setDropping(false)}
      onDrop={onDrop}
    >
      <button
        type="button"
        className="vibe-button"
        aria-current={selected ? "page" : undefined}
        title={vibe.path}
        onClick={() => showVibe(vibe.id)}
      >
        <span className="truncate">{vibeName(vibe.path)}</span>
        <span className="nav-count num" aria-label={`${count} tracks`}>
          {count.toLocaleString()}
        </span>
      </button>
      <span className="vibe-actions">
        <button
          type="button"
          className="icon-button small"
          aria-label={`Rename ${vibe.path}`}
          onClick={onRename}
        >
          <Pencil size={12} aria-hidden="true" />
        </button>
        <button
          type="button"
          className="icon-button small"
          aria-label={`Delete ${vibe.path}`}
          onClick={() => void remove()}
        >
          <Trash2 size={12} aria-hidden="true" />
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

export function Sidebar() {
  const vibes = useLibrary((s) => s.vibes);
  const total = useLibrary((s) => s.order.length);
  const reviewCount = useNeedsReviewCount();
  const checkFlagged = useCheck((s) =>
    s.items.reduce(
      (acc, item) => acc + (isFlaggedVerdict(item.report.verdict) ? 1 : 0),
      0,
    ),
  );
  const counts = useVibeCounts();
  const tree = useMemo(() => vibeTree(vibes), [vibes]);
  const [creating, setCreating] = useState(false);
  const [renaming, setRenaming] = useState<number | null>(null);
  const phone = useMediaQuery(PHONE_LAYOUT);
  const [vibesOpen, setVibesOpen] = useState(false);

  // Choosing a vibe or another view puts the phone's vibes drawer away.
  useEffect(
    () =>
      useUi.subscribe((now, before) => {
        if (now.view !== before.view || now.vibeFilter !== before.vibeFilter)
          setVibesOpen(false);
      }),
    [],
  );

  return (
    <nav className="sidebar" aria-label="Main">
      <div className="brand" aria-label="Overtone">
        <img src="/overtone.svg" alt="" width={28} height={28} />
        <span>Overtone</span>
      </div>
      <NavItem
        view="library"
        icon={<LibraryIcon size={16} aria-hidden="true" />}
        label="Library"
        count={total}
      />
      <NavItem
        view="review"
        icon={<ReviewIcon size={16} aria-hidden="true" />}
        label="Needs review"
        shortLabel="Review"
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
      <QuickDoubleNavItem />
      <NavItem
        view="duplicates"
        icon={<DuplicatesIcon size={16} aria-hidden="true" />}
        label="Duplicates"
        shortLabel="Dupes"
      />
      {/* The player has a button for it, and a phone's bar is short. */}
      {!phone && (
        <NavItem
          view="visualizer"
          icon={<VisualizerIcon size={16} aria-hidden="true" />}
          label="Visualizer"
        />
      )}
      {phone && (
        <button
          type="button"
          className="nav-item"
          aria-expanded={vibesOpen}
          aria-controls="sidebar-vibes"
          onClick={() => setVibesOpen((open) => !open)}
        >
          <VibeIcon size={16} aria-hidden="true" />
          <span className="nav-label">Vibes</span>
        </button>
      )}
      {phone && vibesOpen && (
        <div
          className="sheet-backdrop"
          aria-hidden="true"
          onClick={() => setVibesOpen(false)}
        />
      )}
      <div
        id="sidebar-vibes"
        className={`sidebar-vibes${vibesOpen ? " open" : ""}`}
      >
        {phone && <div className="sheet-handle" aria-hidden="true" />}
        <div className="sidebar-section">
          <h2 className="sidebar-heading">Vibes</h2>
          <button
            type="button"
            className="icon-button small"
            aria-label="New vibe"
            onClick={() => setCreating(true)}
          >
            <Plus size={14} aria-hidden="true" />
          </button>
        </div>
        {creating && (
          <VibeNameInput
            initial=""
            label="New vibe name"
            onCancel={() => setCreating(false)}
            onSubmit={async (path) => {
              await createVibe(path);
              setCreating(false);
            }}
          />
        )}
        <ul className="vibe-tree" aria-label="Vibes">
          {tree.map((node) =>
            renaming === node.vibe.id ? (
              <li
                key={node.vibe.id}
                style={{ paddingLeft: 8 + node.depth * 14 }}
              >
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
                count={counts.get(node.vibe.id) ?? 0}
                onRename={() => setRenaming(node.vibe.id)}
              />
            ),
          )}
          {tree.length === 0 && !creating && (
            <li className="dim small sidebar-empty">
              {isAndroid()
                ? "No vibes yet. Add one with +, or hold a track and choose Tag Vibes."
                : "No vibes yet. Select tracks and press T."}
            </li>
          )}
        </ul>
      </div>
      <div className="sidebar-bottom">
        {!isAndroid() && (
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
