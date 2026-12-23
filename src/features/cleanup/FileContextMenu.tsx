import { useEffect, useRef } from "react";
import {
  Copy,
  FolderOpen,
  Loader2,
  Lock,
  PackageX,
  RotateCcw,
  ShieldAlert,
  Trash2,
} from "lucide-react";
import { useExplorerStore } from "../explorer/explorerStore";
import { useSettingsStore } from "../settings/settingsStore";
import { formatBytes } from "../../services/format/bytes";
import { resolvePlatformProfile } from "../../services/platform/platform";
import type { InstalledAppEntry } from "../../types/installedApps";
import type { UnitSystem } from "../../types/settings";
import type { FileContextMenuState } from "./manualDeleteStore";

export interface FileContextMenuProps {
  readonly menu: FileContextMenuState | null;
  readonly unitSystem: UnitSystem;
  readonly matchedInstalledApp?: InstalledAppEntry | null | undefined;
  readonly onMoveToRecycleBin?: (() => void) | undefined;
  readonly onDeletePermanently: () => void;
  readonly onUninstallApp?: ((entry: InstalledAppEntry) => void) | undefined;
  readonly onClose: () => void;
}

const MENU_WIDTH_PX = 306;
const MENU_ESTIMATED_HEIGHT_PX = 264;

export function FileContextMenu({
  menu,
  unitSystem,
  matchedInstalledApp = null,
  onMoveToRecycleBin,
  onDeletePermanently,
  onUninstallApp,
  onClose,
}: FileContextMenuProps) {
  const menuRef = useRef<HTMLDivElement | null>(null);
  const itemRefs = useRef<Array<HTMLButtonElement | null>>([]);
  const showInExplorer = useExplorerStore((s) => s.showInExplorer);
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);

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
  const singleItem = count === 1 ? menu.targetFiles[0] : undefined;
  const singleIsDir = singleItem?.entryKind === "directory";
  const inspection = menu.inspection;
  const canShowRemove = Boolean(
    inspection && inspection.removableCount > 0 && inspection.sessionId,
  );
  const firstTarget = inspection?.targets[0];
  const isProtectedBlock = firstTarget?.safetyClass === "protected";
  const blockedBadge =
    inspection && inspection.removableCount === 0
      ? (firstTarget?.badgeLabel ?? "Protected")
      : null;
  const blockedMessage = !platformProfile.supportsVerifiedManualDelete
    ? platformProfile.destructiveReadOnlyReason
    : inspection && inspection.removableCount === 0
      ? (firstTarget?.blockMessage ??
        (singleIsDir
          ? "This folder can't be removed in GRAVITY."
          : "This file can't be deleted in GRAVITY."))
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
    if (singleItem) {
      void showInExplorer(menu.volumeId, singleItem.path, !singleIsDir);
    }
    onClose();
  };

  const handleCopyPaths = () => {
    const joined = menu.targetFiles.map((f) => f.path).join("\r\n");
    void navigator.clipboard?.writeText?.(joined);
    onClose();
  };

  itemRefs.current = [];
  let nextRefIdx = 0;

  return (
    <div
      ref={menuRef}
      role="menu"
      aria-label={singleIsDir ? "Folder actions" : "File actions"}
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
            ? singleItem?.name
            : `${count.toLocaleString()} items selected`}
        </div>
        {canShowRemove && inspection ? (
          <div className="mt-0.5 font-mono text-[11px] text-[var(--color-text-secondary)] tabular-nums">
            {formatBytes(inspection.totalEstimatedBytes, unitSystem)} estimated
            {inspection.blockedCount > 0
              ? ` · ${inspection.blockedCount} protected skipped`
              : ""}
          </div>
        ) : blockedBadge ? (
          <div className="mt-0.5 flex items-center gap-1 text-[11px] font-medium text-[var(--color-text-secondary)]">
            <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span className="truncate">{blockedBadge}</span>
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
            <span>Checking safety…</span>
          </div>
        ) : canShowRemove ? (
          <>
            {onMoveToRecycleBin ? (
              <button
                ref={(el) => {
                  itemRefs.current[nextRefIdx++] = el;
                }}
                type="button"
                role="menuitem"
                onClick={onMoveToRecycleBin}
                className="flex w-full cursor-pointer items-center justify-between gap-2 px-3 py-2 text-left font-medium text-[var(--color-text-primary)] hover:bg-[var(--color-accent-soft)] focus-visible:bg-[var(--color-accent-soft)] focus-visible:outline-none"
              >
                <span className="inline-flex items-center gap-2">
                  <RotateCcw
                    className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                    aria-hidden="true"
                  />
                  <span>Move to Recycle Bin…</span>
                </span>
                {inspection && inspection.removableCount > 1 ? (
                  <span className="rounded bg-[var(--color-accent-soft)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--color-accent-text)]">
                    {inspection.removableCount}
                  </span>
                ) : null}
              </button>
            ) : null}

            <button
              ref={(el) => {
                itemRefs.current[nextRefIdx++] = el;
              }}
              type="button"
              role="menuitem"
              onClick={onDeletePermanently}
              className="flex w-full cursor-pointer items-center justify-between gap-2 px-3 py-2 text-left text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)] focus-visible:bg-[var(--color-bg-elevated)] focus-visible:outline-none"
            >
              <span className="inline-flex items-center gap-2">
                <Trash2
                  className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                  aria-hidden="true"
                />
                <span>Delete permanently…</span>
              </span>
              {inspection && inspection.removableCount > 1 ? (
                <span className="rounded bg-[var(--color-bg-elevated)] px-1.5 py-0.5 font-mono text-[10px] font-semibold text-[var(--color-text-secondary)]">
                  {inspection.removableCount}
                </span>
              ) : null}
            </button>
          </>
        ) : (
          <>
            {matchedInstalledApp &&
            matchedInstalledApp.canUninstall &&
            onUninstallApp ? (
              <button
                ref={(el) => {
                  itemRefs.current[nextRefIdx++] = el;
                }}
                type="button"
                role="menuitem"
                onClick={() => {
                  onClose();
                  onUninstallApp(matchedInstalledApp);
                }}
                className="flex w-full cursor-pointer items-center gap-2 px-3 py-2 text-left font-medium text-[var(--color-text-primary)] hover:bg-[var(--color-accent-soft)] focus-visible:bg-[var(--color-accent-soft)] focus-visible:outline-none"
              >
                <PackageX
                  className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                  aria-hidden="true"
                />
                <span className="truncate">
                  {matchedInstalledApp.actionLabel} ({matchedInstalledApp.displayName})…
                </span>
              </button>
            ) : null}

            {blockedMessage ? (
              <div
                role="note"
                className="space-y-0.5 border-b border-[var(--color-border-subtle)] px-3 py-2 text-[11px]"
              >
                <div className="flex items-center gap-1.5 font-semibold text-[var(--color-text-primary)]">
                  {isProtectedBlock ? (
                    <Lock
                      className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
                      aria-hidden="true"
                    />
                  ) : (
                    <ShieldAlert
                      className="h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                      aria-hidden="true"
                    />
                  )}
                  <span>
                    {singleIsDir
                      ? "This folder can't be removed in GRAVITY."
                      : "This file can't be deleted in GRAVITY."}
                  </span>
                </div>
                <p className="leading-snug text-[var(--color-text-secondary)]">
                  {blockedMessage}
                </p>
                {matchedInstalledApp &&
                !matchedInstalledApp.canUninstall &&
                matchedInstalledApp.uninstallUnavailableReason ? (
                  <p className="pt-0.5 leading-snug text-[var(--color-warning)]">
                    {matchedInstalledApp.uninstallUnavailableReason}
                  </p>
                ) : null}
              </div>
            ) : null}
          </>
        )}

        {singleItem ? (
          <button
            ref={(el) => {
              itemRefs.current[nextRefIdx++] = el;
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
            <span>{platformProfile.revealActionLabel}</span>
          </button>
        ) : null}

        <button
          ref={(el) => {
            itemRefs.current[nextRefIdx++] = el;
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
