import { useEffect, useState } from "react";
import { AlertTriangle, FolderOpen, RotateCcw, X } from "lucide-react";
import { Button } from "../../components/ui/Button";
import type {
  QuarantineItemRecord,
  RestoreItemResponse,
  RestoreResolutionStrategy,
} from "../../types/cleanup";

export interface RestoreConflictModalProps {
  readonly conflictState: {
    readonly item: QuarantineItemRecord;
    readonly response: RestoreItemResponse;
  } | null;
  readonly isRestoring: boolean;
  readonly onBrowseFolder: () => Promise<string | null>;
  readonly onResolve: (
    item: QuarantineItemRecord,
    resolution: RestoreResolutionStrategy,
  ) => void;
  readonly onClose: () => void;
}

export function RestoreConflictModal({
  conflictState,
  isRestoring,
  onBrowseFolder,
  onResolve,
  onClose,
}: RestoreConflictModalProps) {
  const [customDir, setCustomDir] = useState("");

  useEffect(() => {
    if (!conflictState) {
      setCustomDir("");
      return;
    }
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape" && !isRestoring) {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [conflictState, isRestoring, onClose]);

  if (!conflictState) {
    return null;
  }

  const { item, response } = conflictState;
  const kind = response.conflict;
  const conflictTarget = response.conflictTargetPath ?? item.originalPath;
  const isCustomTargetConflict =
    conflictTarget.toLowerCase() !== item.originalPath.toLowerCase();
  const conflictParentDir = (() => {
    const idx = Math.max(
      conflictTarget.lastIndexOf("\\"),
      conflictTarget.lastIndexOf("/"),
    );
    return idx > 0 ? conflictTarget.slice(0, idx) : undefined;
  })();

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="restore-conflict-dialog-title"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4"
    >
      <div className="w-full max-w-xl space-y-4 rounded-[var(--radius-lg)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] p-5 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div className="flex items-start gap-2.5">
            <AlertTriangle
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
              aria-hidden="true"
            />
            <div className="space-y-1">
              <h2
                id="restore-conflict-dialog-title"
                className="text-base font-semibold text-[var(--color-text-primary)]"
              >
                Restore Conflict — Existing Files Protected
              </h2>
              <p className="break-words text-xs text-[var(--color-text-secondary)]">
                {response.message}
              </p>
            </div>
          </div>

          <button
            type="button"
            onClick={onClose}
            disabled={isRestoring}
            aria-label="Close restore conflict dialog"
            className="rounded p-1 text-[var(--color-text-secondary)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)]"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <div className="space-y-2 overflow-hidden rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] p-3 text-xs">
          <div>
            <span className="text-[var(--color-text-secondary)]">
              Original Path:{" "}
            </span>
            <span className="selectable break-all font-mono text-[11px] text-[var(--color-text-primary)]">
              {item.originalPath}
            </span>
          </div>
          {isCustomTargetConflict ? (
            <div>
              <span className="text-[var(--color-text-secondary)]">
                Conflicting Target:{" "}
              </span>
              <span className="selectable break-all font-mono text-[11px] text-[var(--color-warning)]">
                {conflictTarget}
              </span>
            </div>
          ) : null}
          {response.suggestedSuffixPath ? (
            <div>
              <span className="text-[var(--color-text-secondary)]">
                Safe Sibling Path:{" "}
              </span>
              <span className="selectable break-all font-mono text-[11px] text-[var(--color-accent)]">
                {response.suggestedSuffixPath}
              </span>
            </div>
          ) : null}
        </div>

        {kind !== "payload_missing" ? (
          <div className="space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs">
            <label
              htmlFor="restore-custom-folder-input"
              className="block font-medium text-[var(--color-text-primary)]"
            >
              Or restore into a different folder on the same drive:
            </label>
            <div className="flex flex-wrap items-center gap-2">
              <input
                id="restore-custom-folder-input"
                type="text"
                value={customDir}
                onChange={(e) => setCustomDir(e.target.value)}
                placeholder="Choose a folder on the same drive (cross-drive restore is disabled)"
                className="min-w-0 flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-strong)] bg-[var(--color-bg-canvas)] px-2.5 py-1.5 font-mono text-xs text-[var(--color-text-primary)] focus:border-[var(--color-accent)] focus:outline-none"
              />
              <Button
                variant="secondary"
                size="sm"
                disabled={isRestoring}
                onClick={() => {
                  void onBrowseFolder().then((picked) => {
                    if (picked) {
                      setCustomDir(picked);
                    }
                  });
                }}
                icon={<FolderOpen className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Browse…
              </Button>
              <Button
                variant="secondary"
                size="sm"
                disabled={isRestoring || customDir.trim().length === 0}
                onClick={() =>
                  onResolve(item, {
                    strategy: "custom_directory",
                    directoryPath: customDir.trim(),
                  })
                }
              >
                Restore to Folder
              </Button>
            </div>
          </div>
        ) : null}

        <div className="flex flex-wrap items-center justify-end gap-2">
          <Button variant="ghost" onClick={onClose} disabled={isRestoring}>
            Keep in Quarantine
          </Button>
          {kind === "parent_directory_missing" ? (
            <Button
              variant="primary"
              disabled={isRestoring}
              onClick={() =>
                onResolve(item, { strategy: "recreate_missing_parents" })
              }
              icon={<RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Recreate Parent Folders &amp; Restore
            </Button>
          ) : null}
          {kind === "destination_already_exists" ? (
            <Button
              variant="primary"
              disabled={isRestoring}
              onClick={() =>
                onResolve(
                  item,
                  isCustomTargetConflict && conflictParentDir
                    ? {
                        strategy: "rename_with_suffix",
                        directoryPath: conflictParentDir,
                      }
                    : { strategy: "rename_with_suffix" },
                )
              }
              icon={<RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Restore Alongside with Suffix
            </Button>
          ) : null}
        </div>
      </div>
    </div>
  );
}
