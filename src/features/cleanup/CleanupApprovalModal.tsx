import { useEffect, useRef } from "react";
import { Archive, ShieldCheck, X } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { formatBytes } from "../../services/format/bytes";
import type {
  CleanupCandidate,
  QuarantineVaultStatus,
} from "../../types/cleanup";
import type { UnitSystem } from "../../types/settings";

export interface CleanupApprovalModalProps {
  readonly open: boolean;
  readonly selectedCandidates: readonly CleanupCandidate[];
  readonly quarantineVault: QuarantineVaultStatus;
  readonly unitSystem: UnitSystem;
  readonly isMoving: boolean;
  readonly isPreparing?: boolean;
  readonly canConfirm?: boolean;
  readonly onCancel: () => void;
  readonly onConfirmMove: () => void;
}

export function CleanupApprovalModal({
  open,
  selectedCandidates,
  quarantineVault,
  unitSystem,
  isMoving,
  isPreparing = false,
  canConfirm = true,
  onCancel,
  onConfirmMove,
}: CleanupApprovalModalProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);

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
      if (ev.key === "Escape" && !isMoving) {
        ev.preventDefault();
        ev.stopPropagation();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [open, isMoving, onCancel]);

  if (!open || selectedCandidates.length === 0) {
    return null;
  }

  const totalBytes = selectedCandidates.reduce(
    (sum, item) => sum + item.allocatedBytes,
    0,
  );
  const srcVolumeId = selectedCandidates[0]?.volumeId ?? null;
  const sameVolume =
    srcVolumeId !== null && quarantineVault.volumeId === srcVolumeId;

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="cleanup-approval-dialog-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4"
    >
      <div className="w-full max-w-2xl space-y-4 rounded-[var(--radius-lg)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] p-5 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div className="space-y-1">
            <div className="flex items-center gap-2">
              <Archive
                className="h-4 w-4 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              <h2
                id="cleanup-approval-dialog-title"
                className="text-base font-semibold text-[var(--color-text-primary)]"
              >
                Confirm Reversible Quarantine Move
              </h2>
              <Badge variant="accent">
                {selectedCandidates.length}{" "}
                {selectedCandidates.length === 1 ? "item" : "items"} ·{" "}
                {formatBytes(totalBytes, unitSystem)}
              </Badge>
            </div>
            <p className="text-xs text-[var(--color-text-secondary)]">
              Every approved item is rechecked right before moving and relocated
              atomically into your Quarantine Vault with a manifest so you can
              restore it anytime. Moving files to Quarantine on the same drive
              usually leaves free space unchanged.
            </p>
          </div>

          <button
            type="button"
            onClick={onCancel}
            disabled={isMoving}
            aria-label="Close approval dialog"
            className="rounded p-1 text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <div className="max-h-56 overflow-y-auto divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] text-xs">
          {selectedCandidates.map((cand) => (
            <div
              key={cand.candidateId}
              className="flex items-center justify-between gap-3 px-3 py-2"
            >
              <div className="min-w-0">
                <div className="truncate font-medium text-[var(--color-text-primary)]">
                  {cand.name}
                </div>
                <div className="selectable truncate font-mono text-[11px] text-[var(--color-text-secondary)]">
                  {cand.path}
                </div>
                <div className="truncate text-[11px] text-[var(--color-text-secondary)]">
                  {cand.reason}
                </div>
              </div>
              <span className="shrink-0 font-mono text-[11px] font-semibold text-[var(--color-text-primary)] tabular-nums">
                {formatBytes(cand.allocatedBytes, unitSystem)}
              </span>
            </div>
          ))}
        </div>

        <div className="space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs text-[var(--color-text-secondary)]">
          <div>
            <strong className="text-[var(--color-text-primary)]">
              Quarantine Vault Destination:
            </strong>{" "}
            <span className="selectable break-all font-mono text-[11px]">
              {quarantineVault.rootPath}
            </span>
          </div>
          <div>
            <strong className="text-[var(--color-text-primary)]">
              Free-Space Impact:
            </strong>{" "}
            {sameVolume
              ? "Same-drive atomic move: GRAVITY relocates approved items into the Quarantine Vault on this drive without copying or deleting directory trees. Because items remain on the same volume for 1-click restore, a same-drive move normally leaves free space unchanged."
              : "Cross-drive quarantine moves are disabled. Switch your Quarantine Vault folder to a location on the same drive before moving these items."}
          </div>
          <div className="flex items-center gap-1.5 text-[11px] text-[var(--color-positive)]">
            <ShieldCheck className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              Pre-move guard: any item modified, opened, or replaced by a
              junction/symlink since preview will be skipped automatically.
            </span>
          </div>
        </div>

        <div className="flex flex-wrap items-center justify-end gap-2">
          <Button
            ref={cancelBtnRef}
            variant="secondary"
            onClick={onCancel}
            disabled={isMoving}
          >
            Cancel
          </Button>
          <Button
            variant="primary"
            onClick={onConfirmMove}
            disabled={isMoving || !sameVolume || isPreparing || !canConfirm}
            icon={<Archive className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            {isMoving
              ? "Rechecking & Moving…"
              : isPreparing
                ? "Verifying…"
                : `Confirm Move (${selectedCandidates.length})`}
          </Button>
        </div>
      </div>
    </div>
  );
}
