import { AlertCircle, HardDrive, RefreshCw, Usb } from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { Skeleton } from "../../components/ui/Skeleton";
import { formatBytes, formatPercent } from "../../services/format/bytes";
import type { VolumeInfo } from "../../types/drive";
import type { UnitSystem } from "../../types/settings";

export interface DriveSelectorProps {
  readonly volumes: readonly VolumeInfo[];
  readonly selectedVolumeId: string | null;
  readonly activeScanVolumeId?: string | null;
  readonly unitSystem: UnitSystem;
  readonly isInitialLoading: boolean;
  readonly isRefreshing: boolean;
  readonly onSelectVolume: (volumeId: string) => void;
  readonly onRefresh: () => void;
}

export function DriveSelector({
  volumes,
  selectedVolumeId,
  activeScanVolumeId = null,
  unitSystem,
  isInitialLoading,
  isRefreshing,
  onSelectVolume,
  onRefresh,
}: DriveSelectorProps) {
  return (
    <section aria-labelledby="drive-selector-heading" className="space-y-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <h2
            id="drive-selector-heading"
            className="text-xs font-semibold tracking-wider text-[var(--color-text-secondary)] uppercase"
          >
            Local Volumes
          </h2>
          {!isInitialLoading ? (
            <Badge variant="neutral">{volumes.length} detected</Badge>
          ) : null}
        </div>

        <Button
          variant="secondary"
          size="sm"
          onClick={onRefresh}
          disabled={isInitialLoading || isRefreshing}
          icon={
            <RefreshCw
              className={`h-3.5 w-3.5 ${isRefreshing ? "animate-spin" : ""}`}
              aria-hidden="true"
            />
          }
        >
          {isRefreshing ? "Refreshing…" : "Refresh Drives"}
        </Button>
      </div>

      {isInitialLoading ? (
        <div className="grid grid-cols-1 gap-3 sm:grid-cols-2 lg:grid-cols-3">
          <Skeleton className="h-[98px] w-full" />
          <Skeleton className="h-[98px] w-full" />
        </div>
      ) : volumes.length === 0 ? (
        <div className="rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] p-4 text-xs text-[var(--color-text-secondary)]">
          No local fixed or removable volumes were returned by Windows. Click{" "}
          <strong className="text-[var(--color-text-primary)]">Refresh Drives</strong> to probe again.
        </div>
      ) : (
        <div
          role="group"
          aria-label="Available local Windows drives"
          className="grid grid-cols-1 gap-3 sm:grid-cols-2 xl:grid-cols-3"
        >
          {volumes.map((vol) => {
            const isSelected = vol.volumeId === selectedVolumeId;
            const cap = vol.capacity;
            const barColor =
              cap && cap.percentUsed >= 90
                ? "bg-[var(--color-negative)]"
                : cap && cap.percentUsed >= 80
                  ? "bg-[var(--color-warning)]"
                  : "bg-[var(--color-accent)]";

            return (
              <button
                key={vol.volumeId}
                type="button"
                aria-pressed={isSelected}
                onClick={() => onSelectVolume(vol.volumeId)}
                className={`flex flex-col justify-between gap-2.5 rounded-[var(--radius-md)] border p-3.5 text-left transition-colors duration-[var(--transition-fast)] ${
                  isSelected
                    ? "border-[var(--color-accent)] bg-[#1B2234] shadow-[0_0_0_1px_rgba(162,148,255,0.28)]"
                    : "border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] hover:border-[var(--color-border-strong)] hover:bg-[var(--color-bg-elevated)]"
                }`}
              >
                <div className="flex w-full items-start justify-between gap-2">
                  <div className="flex min-w-0 items-center gap-2.5">
                    <div
                      className={`flex h-8 w-8 shrink-0 items-center justify-center rounded-lg border ${
                        isSelected
                          ? "border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] text-[var(--color-accent)]"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] text-[var(--color-text-secondary)]"
                      }`}
                      aria-hidden="true"
                    >
                      {vol.isRemovable ? (
                        <Usb className="h-4 w-4" />
                      ) : (
                        <HardDrive className="h-4 w-4" />
                      )}
                    </div>
                    <div className="min-w-0">
                      <div className="truncate text-sm font-semibold text-[var(--color-text-primary)]">
                        {vol.displayName}
                      </div>
                      <div className="flex items-center gap-1.5 text-[11px] text-[var(--color-text-secondary)]">
                        <span>{vol.fileSystem ?? "Unformatted / Unknown"}</span>
                        <span aria-hidden="true">·</span>
                        <span className="capitalize">{vol.driveType}</span>
                      </div>
                    </div>
                  </div>

                  <div className="flex shrink-0 items-center gap-1.5">
                    {activeScanVolumeId === vol.volumeId ? (
                      <Badge variant="accent">Scanning…</Badge>
                    ) : null}
                    {vol.status === "ready" && cap ? (
                      <Badge
                        variant={
                          cap.percentUsed >= 90
                            ? "negative"
                            : cap.percentUsed >= 80
                              ? "warning"
                              : "positive"
                        }
                      >
                        {formatPercent(cap.percentUsed, 1)}
                      </Badge>
                    ) : (
                      <Badge variant="negative">Unavailable</Badge>
                    )}
                  </div>
                </div>

                {vol.status === "ready" && cap ? (
                  <div className="w-full space-y-1.5 tabular-nums">
                    <div className="h-1.5 w-full overflow-hidden rounded-full bg-[#0D111A]">
                      <div
                        className={`h-full rounded-full transition-all duration-[var(--transition-normal)] ${barColor}`}
                        style={{ width: `${Math.min(100, Math.max(2, cap.percentUsed))}%` }}
                      />
                    </div>
                    <div className="flex items-center justify-between text-[11px]">
                      <span className="font-medium text-[var(--color-positive)]">
                        {formatBytes(cap.freeBytes, unitSystem)} free
                      </span>
                      <span className="text-[var(--color-text-secondary)]">
                        of {formatBytes(cap.totalBytes, unitSystem)}
                      </span>
                    </div>
                  </div>
                ) : (
                  <div className="flex items-center gap-1.5 text-[11px] text-[var(--color-negative)]">
                    <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
                    <span className="truncate">
                      {vol.statusMessage ?? "Volume metrics unavailable"}
                    </span>
                  </div>
                )}
              </button>
            );
          })}
        </div>
      )}
    </section>
  );
}
