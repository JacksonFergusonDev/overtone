import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { PHONE_LAYOUT, useMediaQuery } from "../hooks/useMediaQuery";
import { keyLabel } from "../lib/platform";
import { closeContextMenu, useContextMenu } from "../store/contextMenu";

const VIEWPORT_MARGIN = 8;

export function ContextMenu() {
  const open = useContextMenu((s) => s.open);
  const x = useContextMenu((s) => s.x);
  const y = useContextMenu((s) => s.y);
  const items = useContextMenu((s) => s.items);
  const menuRef = useRef<HTMLDivElement | null>(null);
  const [pos, setPos] = useState({ left: x, top: y });
  // A phone gets a sheet from the bottom edge, in reach of the thumb.
  const sheet = useMediaQuery(PHONE_LAYOUT);

  useLayoutEffect(() => {
    if (!open) return;
    const el = menuRef.current;
    if (!el) {
      setPos({ left: x, top: y });
      return;
    }
    const rect = el.getBoundingClientRect();
    const maxLeft = Math.max(
      VIEWPORT_MARGIN,
      window.innerWidth - rect.width - VIEWPORT_MARGIN,
    );
    const maxTop = Math.max(
      VIEWPORT_MARGIN,
      window.innerHeight - rect.height - VIEWPORT_MARGIN,
    );
    setPos({
      left: Math.max(VIEWPORT_MARGIN, Math.min(x, maxLeft)),
      top: Math.max(VIEWPORT_MARGIN, Math.min(y, maxTop)),
    });
  }, [open, x, y, items]);

  // The menu has the keyboard while it is open, and gives focus back after.
  useEffect(() => {
    if (!open) return;
    const previous = document.activeElement as HTMLElement | null;
    menuRef.current?.focus({ preventScroll: true });
    return () => {
      // An action may have moved focus itself, such as to a dialog.
      const active = document.activeElement;
      if (active === null || active === document.body)
        previous?.focus?.({ preventScroll: true });
    };
  }, [open, items]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (event: MouseEvent) => {
      if (menuRef.current?.contains(event.target as Node)) return;
      // The backdrop closes the sheet on click, so the tap doesn't land on
      // whatever is under it once the sheet is gone.
      if ((event.target as Element | null)?.closest?.(".sheet-backdrop")) {
        return;
      }
      closeContextMenu();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      // Space, J, and the rest of the app's shortcuts wait for the menu.
      event.stopPropagation();
      const entries = [
        ...(menuRef.current?.querySelectorAll<HTMLElement>(
          "[role=menuitem]:not(:disabled)",
        ) ?? []),
      ];
      const at = entries.indexOf(document.activeElement as HTMLElement);
      const last = entries.length - 1;
      switch (event.key) {
        case "Escape":
        case "Tab":
          event.preventDefault();
          closeContextMenu();
          return;
        case "ArrowDown":
          event.preventDefault();
          entries[at >= last ? 0 : at + 1]?.focus();
          return;
        case "ArrowUp":
          event.preventDefault();
          entries[at <= 0 ? last : at - 1]?.focus();
          return;
        case "Home":
          event.preventDefault();
          entries[0]?.focus();
          return;
        case "End":
          event.preventDefault();
          entries[last]?.focus();
      }
    };
    const onBlur = () => closeContextMenu();
    const onScroll = (event: Event) => {
      // A long menu scrolls on its own.
      if (menuRef.current?.contains(event.target as Node)) return;
      closeContextMenu();
    };

    window.addEventListener("mousedown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("blur", onBlur);
    window.addEventListener("scroll", onScroll, true);
    return () => {
      window.removeEventListener("mousedown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("blur", onBlur);
      window.removeEventListener("scroll", onScroll, true);
    };
  }, [open]);

  if (!open) return null;

  const menu = (
    <div
      ref={menuRef}
      role="menu"
      aria-label="Context actions"
      tabIndex={-1}
      className={`context-menu${sheet ? " sheet" : ""}`}
      style={sheet ? undefined : { left: pos.left, top: pos.top }}
      onContextMenu={(event) => event.preventDefault()}
    >
      {sheet && <div className="sheet-handle" aria-hidden="true" />}
      {items.map((item, idx) => {
        if (item.type === "separator") {
          return (
            <div
              key={`sep-${idx}`}
              role="separator"
              className="context-menu-sep"
            />
          );
        }
        return (
          <button
            key={`${item.label}-${idx}`}
            type="button"
            role="menuitem"
            className={`context-menu-item${item.danger ? " danger" : ""}`}
            disabled={item.disabled}
            onClick={() => {
              closeContextMenu();
              item.onSelect();
            }}
          >
            <span className="context-menu-label">{item.label}</span>
            {item.shortcut && (
              <kbd className="context-menu-shortcut">
                {keyLabel(item.shortcut)}
              </kbd>
            )}
          </button>
        );
      })}
    </div>
  );

  if (!sheet) return menu;
  return (
    <>
      <div
        className="sheet-backdrop"
        aria-hidden="true"
        onClick={closeContextMenu}
        onContextMenu={(event) => event.preventDefault()}
      />
      {menu}
    </>
  );
}
