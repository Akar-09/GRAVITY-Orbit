import { useEffect, useRef } from "react";
import { Folder, Info, ShieldAlert } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { formatBytes } from "../../services/format/bytes";
import type { ManualDeleteInspectionSummary } from "../../types/cleanup";
import type { UnitSystem } from "../../types/settings";

export interface ManualDeleteModalProps {
  readonly open: boolean;
  readonly inspection: ManualDeleteInspectionSummary | null;
  readonly mixedSelectionNotice?: string | null | undefined;
  readonly unitSystem: UnitSystem;
  readonly isDeleting: boolean;
  readonly onCancel: () => void;
  readonly onConfirmDelete: () => void;
}

export function ManualDeleteModal({
  open,
  inspection,
  mixedSelectionNotice = null,
  unitSystem,
  isDeleting,
  onCancel,
  onConfirmDelete,
}: ManualDeleteModalProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);

  // Focus Cancel initially so pressing Enter accidentally can never remove files or folders
  useEffect(() => {
    if (open) {
      cancelBtnRef.current?.focus();
    }
  }, [open, inspection?.sessionId]);

  useEffect(() => {
    if (!open) {
      return;
    }
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape" && !isDeleting) {
        ev.preventDefault();
        ev.stopPropagation();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open, isDeleting, onCancel]);

  if (!open || !inspection) {
    return null;
  }

  const eligibleTargets =
    inspection.eligibleTargets ??
    inspection.targets.filter((t) => t.canRemove);
  const excludedTargets =
    inspection.excludedTargets ??
    inspection.targets.filter((t) => !t.canRemove);
  const count = eligibleTargets.length;

  if (count === 0) {
    return null;
  }

  const isRecycleBin = inspection.removalMode === "recycle_bin";
  const hasDirectories = eligibleTargets.some(
    (t) => t.entryKind === "directory",
  );
  const allDirectories = eligibleTargets.every(
    (t) => t.entryKind === "directory",
  );

  const singularNoun = allDirectories ? "folder" : "file";
  const pluralNoun = allDirectories
    ? "folders"
    : hasDirectories
      ? "items"
      : "files";

  const heading = isRecycleBin
    ? count === 1
      ? `Move 1 ${singularNoun} to Recycle Bin?`
      : `Move ${count.toLocaleString()} ${pluralNoun} to Recycle Bin?`
    : count === 1
      ? `Permanently delete 1 ${singularNoun}?`
      : `Permanently delete ${count.toLocaleString()} ${pluralNoun}?`;

  const confirmButtonText = isDeleting
    ? isRecycleBin
      ? "Moving to Recycle Bin…"
      : "Deleting…"
    : isRecycleBin
      ? `Move to Recycle Bin (${count})`
      : `Delete permanently (${count})`;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="manual-delete-dialog-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--color-bg-modal-backdrop)] p-4"
    >
      <div className="w-full max-w-xl space-y-4 rounded-[var(--radius-lg)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] p-6 shadow-2xl">
        {/* Heading & clear action notice */}
        <div className="space-y-1.5">
          <h2
            id="manual-delete-dialog-title"
            className="text-lg font-semibold tracking-tight text-[var(--color-text-primary)]"
          >
            {heading}
          </h2>
          {isRecycleBin ? (
            <p
              role="status"
              className="text-xs text-[var(--color-text-secondary)] tabular-nums"
            >
              <strong className="font-semibold text-[var(--color-text-primary)]">
                {formatBytes(inspection.totalEstimatedBytes, unitSystem)}
              </strong>{" "}
              estimated &middot; Sends the selected{" "}
              {count === 1 ? singularNoun : pluralNoun} to the Windows Recycle
              Bin so you can restore them if needed. Free space usually does not
              increase until the Recycle Bin is emptied.
            </p>
          ) : (
            <p
              role="alert"
              className="text-xs text-[var(--color-text-secondary)] tabular-nums"
            >
              <strong className="font-semibold text-[var(--color-text-primary)]">
                {formatBytes(inspection.totalEstimatedBytes, unitSystem)}
              </strong>{" "}
              estimated &middot; This skips the Recycle Bin and can&rsquo;t be
              undone. Permanent deletion cannot be undone.
            </p>
          )}
        </div>

        {/* Mixed-selection pruning banner when protected/unknown items were removed */}
        {excludedTargets.length > 0 || mixedSelectionNotice ? (
          <div
            role="status"
            data-testid="mixed-selection-pruned-banner"
            className="space-y-1.5 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-primary)]"
          >
            <div className="flex items-start gap-2">
              <ShieldAlert
                className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
                aria-hidden="true"
              />
              <div className="space-y-1">
                <div className="font-semibold text-[var(--color-warning)]">
                  {excludedTargets.length === 1
                    ? "1 protected or unavailable item was removed from this action"
                    : `${excludedTargets.length.toLocaleString()} protected or unavailable items were removed from this action`}
                </div>
                {excludedTargets.length > 0 ? (
                  <ul className="space-y-0.5 text-[11px] text-[var(--color-text-secondary)]">
                    {excludedTargets.slice(0, 5).map((item) => (
                      <li key={item.targetId} className="truncate">
                        <strong className="text-[var(--color-text-primary)]">
                          {item.name}
                        </strong>{" "}
                        &mdash;{" "}
                        {item.badgeLabel ??
                          item.blockMessage ??
                          "Protected in GRAVITY"}
                      </li>
                    ))}
                    {excludedTargets.length > 5 ? (
                      <li>
                        +{(excludedTargets.length - 5).toLocaleString()} more
                        excluded
                      </li>
                    ) : null}
                  </ul>
                ) : mixedSelectionNotice ? (
                  <p className="text-[11px] text-[var(--color-text-secondary)]">
                    {mixedSelectionNotice}
                  </p>
                ) : null}
                <div className="flex items-center gap-1 pt-0.5 text-[11px] text-[var(--color-text-secondary)]">
                  <Info className="h-3 w-3 shrink-0" aria-hidden="true" />
                  <span>
                    Confirm below only if you want to{" "}
                    {isRecycleBin ? "move" : "permanently delete"} the remaining
                    verified eligible{" "}
                    {count === 1 ? singularNoun : pluralNoun}
                    {isRecycleBin ? " to the Recycle Bin" : ""}.
                  </span>
                </div>
              </div>
            </div>
          </div>
        ) : null}

        {/* Verified eligible filenames/folders, full paths, and estimated sizes ONLY */}
        <div className="max-h-60 divide-y divide-[var(--color-border-subtle)] overflow-y-auto rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs">
          {eligibleTargets.map((target) => {
            const isDir = target.entryKind === "directory";
            const itemCount = target.itemCount ?? 1;
            return (
              <div
                key={target.targetId}
                className="flex items-start justify-between gap-3 px-3.5 py-2.5"
              >
                <div className="min-w-0 space-y-0.5">
                  <div className="flex flex-wrap items-center gap-1.5">
                    {isDir ? (
                      <Folder
                        className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                        aria-hidden="true"
                      />
                    ) : null}
                    <span className="font-semibold text-[var(--color-text-primary)]">
                      {target.name}
                    </span>
                    <Badge variant="neutral">
                      {target.badgeLabel ??
                        (isDir ? "User folder" : "User file")}
                    </Badge>
                    {isDir && itemCount > 1 ? (
                      <span className="text-[10px] text-[var(--color-text-muted)] tabular-nums">
                        {itemCount.toLocaleString()} items
                      </span>
                    ) : null}
                  </div>
                  <div className="selectable break-all font-mono text-[11px] text-[var(--color-text-secondary)]">
                    {target.path}
                  </div>
                </div>
                <div className="shrink-0 text-right font-mono text-xs font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {formatBytes(target.allocatedBytes, unitSystem)}
                </div>
              </div>
            );
          })}
        </div>

        <details className="text-[11px] text-[var(--color-text-secondary)]">
          <summary className="cursor-pointer font-medium select-none">
            Details &middot; Safety checks before{" "}
            {isRecycleBin ? "recycling" : "deletion"}
          </summary>
          <p className="mt-1.5 leading-relaxed">
            GRAVITY rechecks each item&rsquo;s NTFS identity, canonical path,
            single hard-link count, absence of junctions/symlinks or protected
            contents, Windows permissions, and central OS/app/game protection on{" "}
            <strong>
              {inspection.driveDisplayName} ({inspection.mountPoint})
            </strong>{" "}
            immediately before acting. If the Recycle Bin is unavailable on this
            drive, GRAVITY leaves items untouched rather than permanently
            deleting them silently.
          </p>
        </details>

        <div className="flex flex-wrap items-center justify-end gap-2.5 pt-1">
          <Button
            ref={cancelBtnRef}
            variant="secondary"
            onClick={onCancel}
            disabled={isDeleting}
          >
            Cancel
          </Button>
          <Button
            variant={isRecycleBin ? "primary" : "danger"}
            onClick={onConfirmDelete}
            disabled={isDeleting || count === 0}
          >
            {confirmButtonText}
          </Button>
        </div>
      </div>
    </div>
  );
}
