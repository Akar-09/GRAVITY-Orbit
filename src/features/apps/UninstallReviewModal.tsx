import { useEffect, useRef } from "react";
import {
  AppWindow,
  ExternalLink,
  Gamepad2,
  HardDrive,
  Info,
  Loader2,
  X,
} from "lucide-react";
import { Button } from "../../components/ui/Button";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { formatBytes } from "../../services/format/bytes";
import type { InstalledAppEntry } from "../../types/installedApps";
import type { GravityIpcError } from "../../types/ipc";
import type { UnitSystem } from "../../types/settings";

export interface UninstallReviewModalProps {
  readonly entry: InstalledAppEntry | null;
  readonly isStarting: boolean;
  readonly error: GravityIpcError | null;
  readonly unitSystem: UnitSystem;
  readonly onCancel: () => void;
  readonly onConfirmHandoff: () => void;
}

export function UninstallReviewModal({
  entry,
  isStarting,
  error,
  unitSystem,
  onCancel,
  onConfirmHandoff,
}: UninstallReviewModalProps) {
  const cancelBtnRef = useRef<HTMLButtonElement | null>(null);

  useEffect(() => {
    if (!entry) return;
    cancelBtnRef.current?.focus();
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape" && !isStarting) {
        ev.preventDefault();
        ev.stopPropagation();
        onCancel();
      }
    };
    window.addEventListener("keydown", onKeyDown, true);
    return () => window.removeEventListener("keydown", onKeyDown, true);
  }, [entry, isStarting, onCancel]);

  if (
    !entry ||
    !entry.canUninstall ||
    entry.routeKind === "unsupported_route" ||
    entry.routeKind === "xbox_package_manager"
  ) {
    return null;
  }

  const routeMethodLabel =
    entry.routeSummary ??
    (entry.routeKind === "msi_uninstall"
      ? "Windows Installer (MSI)"
      : entry.routeKind === "verified_vendor_uninstaller"
        ? "Official app uninstaller"
        : entry.routeKind === "steam_uninstall"
          ? "Steam uninstall dialog"
          : entry.launcherDisplayName);

  const confirmButtonLabel =
    entry.routeKind === "steam_uninstall"
      ? "Uninstall through Steam"
      : "Start official uninstaller";

  const startingButtonLabel =
    entry.routeKind === "steam_uninstall"
      ? "Opening Steam…"
      : "Running uninstaller…";

  return (
    <div
      role="dialog"
      aria-modal="true"
      aria-labelledby="uninstall-review-title"
      data-testid="uninstall-review-modal"
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/60 p-4 backdrop-blur-xs"
      onClick={(ev) => {
        if (ev.target === ev.currentTarget && !isStarting) {
          onCancel();
        }
      }}
    >
      <div className="w-full max-w-lg rounded-[var(--radius-lg)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] p-5 shadow-2xl">
        <div className="flex items-start justify-between gap-3">
          <div className="flex min-w-0 items-center gap-3">
            <span
              aria-hidden="true"
              className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
            >
              {entry.kind === "managed_game" ? (
                <Gamepad2 className="h-5 w-5" />
              ) : (
                <AppWindow className="h-5 w-5" />
              )}
            </span>
            <div className="min-w-0">
              <h2
                id="uninstall-review-title"
                className="truncate text-base font-semibold text-[var(--color-text-primary)]"
              >
                Uninstall {entry.displayName}?
              </h2>
              <p className="truncate text-xs text-[var(--color-text-secondary)]">
                {entry.launcherDisplayName}
                {entry.displayVersion ? ` · v${entry.displayVersion}` : ""}
              </p>
            </div>
          </div>

          <button
            type="button"
            disabled={isStarting}
            onClick={onCancel}
            aria-label="Close uninstall review"
            className="cursor-pointer rounded-md p-1 text-[var(--color-text-muted)] hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)] disabled:opacity-50"
          >
            <X className="h-4 w-4" aria-hidden="true" />
          </button>
        </div>

        <div className="mt-4 space-y-3 text-xs">
          <div className="grid grid-cols-1 gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3.5 sm:grid-cols-2">
            <div>
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Selected item
              </div>
              <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                {entry.displayName}
              </div>
              {entry.publisher ? (
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  {entry.publisher}
                </div>
              ) : null}
            </div>

            <div>
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Affected drive
              </div>
              <div className="mt-0.5 inline-flex items-center gap-1.5 font-semibold text-[var(--color-text-primary)]">
                <HardDrive
                  className="h-3.5 w-3.5 text-[var(--color-accent-text)]"
                  aria-hidden="true"
                />
                <span>{entry.driveLabel ?? "Location unknown"}</span>
              </div>
              {entry.launcherDriveLabel ? (
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  {entry.launcherDisplayName} installed on{" "}
                  {entry.launcherDriveLabel}
                </div>
              ) : null}
            </div>

            <div>
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Verified uninstall route
              </div>
              <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                {routeMethodLabel}
              </div>
            </div>

            <div>
              <div className="text-[11px] text-[var(--color-text-muted)]">
                Estimated on-disk size
              </div>
              <div className="mt-0.5 font-semibold text-[var(--color-text-primary)] tabular-nums">
                {entry.estimatedOnDiskBytes !== null
                  ? formatBytes(entry.estimatedOnDiskBytes, unitSystem)
                  : "Size unavailable"}
              </div>
              <div className="text-[10px] text-[var(--color-text-muted)]">
                Estimate only — measured after rescan
              </div>
            </div>
          </div>

          {entry.installLocation ? (
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2">
              <div className="text-[10px] text-[var(--color-text-muted)]">
                Verified install location
              </div>
              <div className="selectable mt-0.5 break-all font-mono text-[11px] text-[var(--color-text-secondary)]">
                {entry.installLocation}
              </div>
            </div>
          ) : null}

          <div className="flex items-start gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)]/60 p-3 text-xs leading-relaxed text-[var(--color-text-secondary)]">
            <Info
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-accent-text)]"
              aria-hidden="true"
            />
            <div className="space-y-1">
              <p className="font-medium text-[var(--color-text-primary)]">
                {entry.handoffInstructions}
              </p>
              <p className="text-[11px]">
                GRAVITY records fresh free space on{" "}
                {entry.driveLabel ?? "your drive"} first, starts only the
                verified official uninstaller or supported removal flow, never
                deletes installation folders directly, and preserves saves and
                personal data by default.
              </p>
            </div>
          </div>

          {error ? (
            <ErrorBanner
              title="Could not start uninstall"
              message={error.message}
              details={error.details}
            />
          ) : null}
        </div>

        <div className="mt-5 flex items-center justify-end gap-2.5">
          <Button
            ref={cancelBtnRef}
            variant="secondary"
            size="md"
            disabled={isStarting}
            onClick={onCancel}
          >
            Cancel
          </Button>
          <Button
            variant="primary"
            size="md"
            disabled={isStarting}
            onClick={onConfirmHandoff}
            icon={
              isStarting ? (
                <Loader2
                  className="h-3.5 w-3.5 animate-spin"
                  aria-hidden="true"
                />
              ) : (
                <ExternalLink className="h-3.5 w-3.5" aria-hidden="true" />
              )
            }
          >
            {isStarting ? startingButtonLabel : confirmButtonLabel}
          </Button>
        </div>
      </div>
    </div>
  );
}
