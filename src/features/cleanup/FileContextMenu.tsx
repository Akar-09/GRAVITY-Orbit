import { useEffect, useRef } from "react";
import { Copy, FolderOpen, Loader2, ShieldAlert, Trash2 } from "lucide-react";
import { useExplorerStore } from "../explorer/explorerStore";
import { formatBytes } from "../../services/format/bytes";
import type { UnitSystem } from "../../types/settings";
import type { FileContextMenuState } from "./manualDeleteStore";

export interface FileContextMenuProps {
  readonly menu: FileContextMenuState | null;
  readonly unitSystem: UnitSystem;
  readonly onDeletePermanently: () => void;
  readonly onClose: () => void;
}

const MENU_WIDTH_PX = 280;
const MENU_ESTIMATED_HEIGHT_PX = 196;

export function FileContextMenu({
  menu,
  unitSystem,
  onDeletePermanently,
  onClose,
}: FileContextMenuProps) {
  const menuRef = useRef<HTMLDivElement | null>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const showInExplorer = useExplorerStore((s) => s.showInExplorer);

  useEffect(() => {
    if (!menu) {
      return;
    }

    const handlePointerDown = (ev: MouseEvent) => {
      const target = ev.target as Node | null;
      if (target && menuRef.current?.contains(target)) {
        return;
      }
      onClose();
    };

    const handleKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        onClose();
      }
    };

    const handleBlur = () => onClose();

    window.addEventListener("mousedown", handlePointerDown, true);
    window.addEventListener("keydown", handleKeyDown, true);
    window.addEventListener("blur", handleBlur);
    window.addEventListener("resize", handleBlur);
    return () => {
      window.removeEventListener("mousedown", handlePointerDown, true);
      window.removeEventListener("keydown", handleKeyDown, true);
      window.removeEventListener("blur", handleBlur);
      window.removeEventListener("resize", handleBlur);
    };
  }, [menu, onClose]);

  useEffect(() => {
    if (!menu || menu.isInspecting) {
      return;
    }
    const firstActive = itemRefs.current.find(
      (el): el is HTMLButtonElement =>
        el !== null && el !== undefined && !el.disabled,
    );
    firstActive?.focus();
  }, [menu]);

  if (!menu) {
    return null;
  }

  const vw = typeof window !== "undefined" ? window.innerWidth : 1280;
  const vh = typeof window !== "undefined" ? window.innerHeight : 800;
  const clampedX = Math.max(8, Math.min(menu.x, vw - MENU_WIDTH_PX - 12));
  const clampedY = Math.max(
    8,
    Math.min(menu.y, vh - MENU_ESTIMATED_HEIGHT_PX - 12),
  );

  const count = menu.targetFiles.length;
  const singleFile = count === 1 ? menu.targetFiles[0] : undefined;
  const inspection = menu.inspection;
  const canShowDelete = Boolean(inspection && inspection.removableCount > 0);
  const blockedMessage =
    inspection && inspection.removableCount === 0
      ? (inspection.targets[0]?.blockMessage ??
        "Current Windows user is not allowed to remove this file.")
      : (menu.error?.message ?? null);

  const handleMenuKeyDown = (ev: React.KeyboardEvent<HTMLDivElement>) => {
    const focusable = itemRefs.current.filter(
      (el): el is HTMLButtonElement =>
        el !== null && el !== undefined && !el.disabled,
    );
    if (focusable.length === 0) {
      return;
    }
    const curIdx = focusable.findIndex((el) => el === document.activeElement);
    if (ev.key === "ArrowDown") {
      ev.preventDefault();
      const next = curIdx < 0 ? 0 : (curIdx + 1) % focusable.length;
      focusable[next]?.focus();
    } else if (ev.key === "ArrowUp") {
      ev.preventDefault();
      const prev =
        curIdx <= 0 ? focusable.length - 1 : (curIdx - 1) % focusable.length;
      focusable[prev]?.focus();
    } else if (ev.key === "Home") {
      ev.preventDefault();
      focusable[0]?.focus();
    } else if (ev.key === "End") {
      ev.preventDefault();
      focusable[focusable.length - 1]?.focus();
    }
  };

  const handleShowInExplorer = () => {
    if (singleFile) {
      void showInExplorer(menu.volumeId, singleFile.path, true);
    }
    onClose();
  };

  const handleCopyPaths = () => {
    const joined = menu.targetFiles.map((f) => f.path).join("\r\n");
    void navigator.clipboard?.writeText?.(joined);
    onClose();
  };

  itemRefs.current = [];

  return (
    <div
      ref={menuRef}
      role="menu"
      aria-label="File actions"
      onKeyDown={handleMenuKeyDown}
      onContextMenu={(ev) => ev.preventDefault()}
      style={{
        left: `${clampedX}px`,
        top: `${clampedY}px`,
        width: `${MENU_WIDTH_PX}px`,
      }}
      className="fixed z-50 overflow-hidden rounded-[var(--radius-md)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] py-1.5 text-xs text-[var(--color-text-primary)] shadow-2xl"
    >
      {/* Target summary header */}
      <div className="border-b border-[var(--color-border-subtle)] px-3 py-1.5">
        <div className="truncate font-semibold text-[var(--color-text-primary)]">
          {count === 1
            ? singleFile?.name
            : `${count.toLocaleString()} files selected`}
        </div>
        {inspection && inspection.removableCount > 0 ? (
          <div className="mt-0.5 font-mono text-[11px] text-[var(--color-text-secondary)] tabular-nums">
            {formatBytes(inspection.totalEstimatedBytes, unitSystem)} estimated
          </div>
        ) : null}
      </div>

      <div className="py-1">
        {menu.isInspecting ? (
          <div
            role="status"
            className="flex items-center gap-2 px-3 py-2 text-[11px] text-[var(--color-text-secondary)]"
          >
            <Loader2
              className="h-3.5 w-3.5 animate-spin text-[var(--color-accent-text)]"
              aria-hidden="true"
            />
            <span>Checking Windows permissions…</span>
          </div>
        ) : canShowDelete ? (
          <button
            ref={(el) => {
              itemRefs.current[0] = el;
            }}
            type="button"
            role="menuitem"
            onClick={onDeletePermanently}
            className="flex w-full cursor-pointer items-center justify-between gap-2 px-3 py-2 text-left font-medium text-[var(--color-text-primary)] hover:bg-[var(--color-accent-soft)] focus-visible:bg-[var(--color-accent-soft)] focus-visible:outline-none"
          >
            <span className="inline-flex items-center gap-2">
              <Trash2
                className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                aria-hidden="true"
              />
              <span>Delete permanently…</span>
            </span>
            {inspection && inspection.removableCount > 1 ? (
              <span className="rounded bg-[var(--color-accent-soft)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--color-accent-text)]">
                {inspection.removableCount}
              </span>
            ) : null}
          </button>
        ) : blockedMessage ? (
          <div
            role="note"
            className="flex items-start gap-2 px-3 py-2 text-[11px] text-[var(--color-text-secondary)]"
          >
            <ShieldAlert
              className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
              aria-hidden="true"
            />
            <span>{blockedMessage}</span>
          </div>
        ) : null}

        {singleFile ? (
          <button
            ref={(el) => {
              itemRefs.current[1] = el;
            }}
            type="button"
            role="menuitem"
            onClick={handleShowInExplorer}
            className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[var(--color-text-primary)] hover:bg-[var(--color-bg-elevated)] focus-visible:bg-[var(--color-bg-elevated)] focus-visible:outline-none"
          >
            <FolderOpen
              className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
              aria-hidden="true"
            />
            <span>Show in Explorer</span>
          </button>
        ) : null}

        <button
          ref={(el) => {
            itemRefs.current[2] = el;
          }}
          type="button"
          role="menuitem"
          onClick={handleCopyPaths}
          className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left text-[var(--color-text-primary)] hover:bg-[var(--color-bg-elevated)] focus-visible:bg-[var(--color-bg-elevated)] focus-visible:outline-none"
        >
          <Copy
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
            aria-hidden="true"
          />
          <span>{count > 1 ? "Copy full paths" : "Copy full path"}</span>
        </button>
      </div>
    </div>
  );
}
