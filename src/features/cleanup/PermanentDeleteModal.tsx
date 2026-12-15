import { useEffect, useRef } from "react";
import { Button } from "../../components/ui/Button";
import { formatBytes } from "../../services/format/bytes";
import type { CleanupCandidate } from "../../types/cleanup";
import type { UnitSystem } from "../../types/settings";

export interface PermanentDeleteModalProps {
  readonly open: boolean;
  readonly selectedFiles: readonly CleanupCandidate[];
  readonly driveLabel: string;
  readonly unitSystem: UnitSystem;
  readonly isDeleting: boolean;
  readonly isPreparing?: boolean;
  readonly canConfirm?: boolean;
  readonly onCancel: () => void;
  readonly onConfirmDelete: () => void;
}

function formatModalAge(ageSecs: number): string {
  const days = Math.max(1, Math.floor(ageSecs / 86_400));
  return days === 1
    ? "last modified 1 day ago"
    : `last modified ${days} days ago`;
}

export function PermanentDeleteModal({
  open,
  selectedFiles,
  driveLabel,
  unitSystem,
  isDeleting,
  isPreparing = false,
  canConfirm = true,
  onCancel,
  onConfirmDelete,
}: PermanentDeleteModalProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);

  // Focus Cancel initially so accidental Enter never confirms destructive deletion
  useEffect(() => {
    if (open) {
      cancelBtnRef.current?.focus();
    }
  }, [open]);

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

  if (!open || selectedFiles.length === 0) {
    return null;
  }

  const totalEstimatedBytes = selectedFiles.reduce(
    (sum, item) => sum + item.allocatedBytes,
    0,
  );
  const count = selectedFiles.length;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="permanent-delete-dialog-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-[var(--color-bg-modal-backdrop)] p-4"
    >
      <div className="w-full max-w-xl space-y-4 rounded-[var(--radius-lg)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] p-6 shadow-2xl">
        <div className="space-y-1.5">
          <h2
            id="permanent-delete-dialog-title"
            className="text-lg font-semibold tracking-tight text-[var(--color-text-primary)]"
          >
            {count === 1
              ? "Permanently delete 1 file?"
              : `Permanently delete ${count.toLocaleString()} files?`}
          </h2>
          <p
            role="alert"
            className="text-xs text-[var(--color-text-secondary)] tabular-nums"
          >
            <strong className="font-semibold text-[var(--color-text-primary)]">
              {formatBytes(totalEstimatedBytes, unitSystem)}
            </strong>{" "}
            estimated on {driveLabel} · This skips the Recycle Bin and
            can&rsquo;t be undone. Permanent deletion cannot be undone.
          </p>
        </div>

        {/* Exact filenames, full paths, age, and estimated sizes */}
        <div className="max-h-60 overflow-y-auto divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs">
          {selectedFiles.map((file) => (
            <div
              key={file.candidateId}
              className="flex items-start justify-between gap-3 px-3.5 py-2.5"
            >
              <div className="min-w-0 space-y-0.5">
                <div className="flex flex-wrap items-center gap-2">
                  <span className="truncate font-semibold text-[var(--color-text-primary)]">
                    {file.name}
                  </span>
                  <span className="text-[11px] text-[var(--color-text-secondary)]">
                    ({formatModalAge(file.ageSecs)})
                  </span>
                </div>
                <div className="selectable break-all font-mono text-[11px] text-[var(--color-text-secondary)]">
                  {file.path}
                </div>
              </div>
              <span className="shrink-0 font-mono text-xs font-semibold text-[var(--color-text-primary)] tabular-nums">
                {formatBytes(file.allocatedBytes, unitSystem)}
              </span>
            </div>
          ))}
        </div>

        <details className="text-[11px] text-[var(--color-text-secondary)]">
          <summary className="cursor-pointer font-medium select-none">
            Details · Reversible Quarantine option &amp; handle checks
          </summary>
          <p className="mt-1.5 leading-relaxed">
            Want a reversible option instead? Cancel and choose{" "}
            <strong>Quarantine…</strong> (same-drive Quarantine keeps a
            restorable copy and usually leaves free space unchanged). Before
            permanent deletion, GRAVITY rechecks each file&rsquo;s NTFS
            identity, single hard-link count, timestamps, size, and exclusive
            lock state on the open file handle.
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
            variant="danger"
            onClick={onConfirmDelete}
            disabled={isDeleting || isPreparing || !canConfirm}
          >
            {isDeleting
              ? "Deleting…"
              : isPreparing
                ? "Verifying…"
                : `Confirm Permanent Delete (${count})`}
          </Button>
        </div>
      </div>
    </div>
  );
}
