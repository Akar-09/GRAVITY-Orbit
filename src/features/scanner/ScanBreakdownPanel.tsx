import {
  Ban,
  BookmarkCheck,
  BookmarkPlus,
  CheckCircle2,
  ChevronRight,
  FileText,
  Folder,
  FolderSearch,
  Layers,
  LayoutGrid,
  Loader2,
  RefreshCw,
  Square,
  TriangleAlert,
} from "lucide-react";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { EmptyState } from "../../components/ui/EmptyState";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { Skeleton } from "../../components/ui/Skeleton";
import { formatBytes, formatExactBytes } from "../../services/format/bytes";
import { formatObservedDateTime } from "../../services/format/time";
import {
  joinWinPath,
  useManualDeleteStore,
} from "../cleanup/manualDeleteStore";
import type { VolumeInfo } from "../../types/drive";
import type { GravityIpcError } from "../../types/ipc";
import {
  compareEstimateWithWindowsUsed,
  type EstimateVsWindowsComparison,
  type ScanProgressEvent,
  type ScanSummary,
} from "../../types/scan";
import type { UnitSystem } from "../../types/settings";
import { SkippedPathsDisclosure } from "./SkippedPathsDisclosure";

export interface ScanBreakdownPanelProps {
  readonly volume: VolumeInfo | null;
  readonly activeScan: ScanProgressEvent | null;
  readonly usableSummary: ScanSummary | null;
  readonly lastAttempt: ScanSummary | null;
  readonly isLoadingSummary: boolean;
  readonly isStarting: boolean;
  readonly isCancelling: boolean;
  readonly error: GravityIpcError | null;
  readonly unitSystem: UnitSystem;
  readonly mode: "compact" | "detailed";
  readonly hideRootConsumers?: boolean;
  readonly hideSkippedDisclosure?: boolean;
  readonly onStartScan: (volumeId: string) => void;
  readonly onCancelScan: () => void;
  readonly onOpenExplorer?: () => void;
  readonly onOpenRootFolder?: (folderName: string) => void;
  readonly isScanSavedAsSnapshot?: boolean | undefined;
  readonly hasVolumeBaseline?: boolean | undefined;
  readonly isSavingSnapshot?: boolean | undefined;
  readonly skippedSnapshotNotice?: string | null | undefined;
  readonly onSaveSnapshot?: (() => void) | undefined;
}

function formatDurationSeconds(durationMs: number): string {
  if (durationMs < 1000) {
    return `${durationMs} ms`;
  }
  return `${(durationMs / 1000).toFixed(1)}s`;
}

function describeWindowsComparison(
  comparison: EstimateVsWindowsComparison,
  unitSystem: UnitSystem,
): {
  readonly headline: string;
  readonly detail: string;
  readonly exactTitle: string | undefined;
} {
  switch (comparison.relation) {
    case "higher_than_windows": {
      const diff = comparison.differenceBytes ?? 0;
      return {
        headline: `${formatBytes(diff, unitSystem)} higher than Windows`,
        detail: "Estimate is above Windows’ figure",
        exactTitle: formatExactBytes(diff),
      };
    }
    case "lower_than_windows": {
      const diff = comparison.differenceBytes ?? 0;
      return {
        headline: `${formatBytes(diff, unitSystem)} lower than Windows`,
        detail: "Estimate is below Windows’ figure",
        exactTitle: formatExactBytes(diff),
      };
    }
    case "equal_to_windows":
      return {
        headline: "Matches Windows’ figure (0 B)",
        detail: "Estimate equals Windows’ figure",
        exactTitle: "0 bytes",
      };
    case "windows_unavailable":
      return {
        headline: "Comparison unavailable",
        detail: "Windows’ figure was unavailable at scan time",
        exactTitle: undefined,
      };
  }
}

export function ScanBreakdownPanel({
  volume,
  activeScan,
  usableSummary,
  lastAttempt,
  isLoadingSummary,
  isStarting,
  isCancelling,
  error,
  unitSystem,
  mode,
  hideRootConsumers = false,
  hideSkippedDisclosure = false,
  onStartScan,
  onCancelScan,
  onOpenExplorer,
  onOpenRootFolder,
  isScanSavedAsSnapshot = false,
  hasVolumeBaseline = false,
  isSavingSnapshot = false,
  skippedSnapshotNotice = null,
  onSaveSnapshot,
}: ScanBreakdownPanelProps) {
  const openContextMenuForFile = useManualDeleteStore(
    (s) => s.openContextMenuForFile,
  );

  if (!volume) {
    return (
      <EmptyState
        icon={<Layers className="h-4 w-4" />}
        title="No volume selected"
        description="Select a local Windows volume to run a read-only storage scan."
      />
    );
  }

  const isScanningThisVolume = activeScan?.volumeId === volume.volumeId;
  const isScanningAnotherVolume =
    activeScan !== null && activeScan.volumeId !== volume.volumeId;
  const isVolumeReadableForScan =
    volume.status === "ready" ||
    volume.unavailableReason === "unreliable_volume_total";
  const canStartScan =
    isVolumeReadableForScan &&
    activeScan === null &&
    !isStarting &&
    !isCancelling;

  const visibleEntriesLimit = mode === "compact" ? 6 : 12;
  const visibleEntries = usableSummary
    ? usableSummary.topEntries.slice(0, visibleEntriesLimit)
    : [];
  const maxVisibleEntryBytes = visibleEntries.reduce(
    (max, entry) => (entry.allocatedBytes > max ? entry.allocatedBytes : max),
    0,
  );

  const comparison = usableSummary
    ? (usableSummary.windowsComparison ??
      compareEstimateWithWindowsUsed(
        usableSummary.scannedAllocatedBytes,
        usableSummary.volumeUsedBytesAtScan,
      ))
    : null;
  const comparisonDisplay = comparison
    ? describeWindowsComparison(comparison, unitSystem)
    : null;

  return (
    <div className="space-y-3">
      {/* IPC Start / Cancel Error */}
      {error ? (
        <ErrorBanner
          title="Storage scan request failed"
          message={error.message}
          details={error.details}
        />
      ) : null}

      {/* Notice if another volume is currently scanning in background */}
      {isScanningAnotherVolume && activeScan ? (
        <div
          role="status"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] px-3 py-2 text-xs"
        >
          <span className="text-[var(--color-text-primary)]">
            Background scan in progress on{" "}
            <strong className="font-mono">{activeScan.mountPoint}</strong> (
            {activeScan.filesCount.toLocaleString()} files visited ·{" "}
            {formatBytes(activeScan.scannedAllocatedBytes, unitSystem)}{" "}
            estimated on-disk size). Results stay isolated to{" "}
            <span className="font-mono">{activeScan.mountPoint}</span>.
          </span>
          <Button
            variant="secondary"
            size="sm"
            disabled={isCancelling}
            onClick={onCancelScan}
          >
            {isCancelling ? "Cancelling…" : `Cancel ${activeScan.mountPoint} Scan`}
          </Button>
        </div>
      ) : null}

      {/* Active Progress Panel for THIS volume (aria-live scoped strictly to phase label) */}
      {isScanningThisVolume && activeScan ? (
        <div className="space-y-3 rounded-[var(--radius-sm)] border border-[var(--color-accent)] bg-[var(--color-accent-soft)] p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Loader2
                className="h-4 w-4 animate-spin text-[var(--color-accent)]"
                aria-hidden="true"
              />
              <span
                role="status"
                aria-live="polite"
                className="text-xs font-semibold text-[var(--color-text-primary)]"
              >
                {activeScan.status === "cancelling" || isCancelling
                  ? `Cancelling scan of ${volume.displayName}…`
                  : `Scanning ${volume.displayName} (Read-Only)…`}
              </span>
              <Badge variant="accent">
                {formatDurationSeconds(activeScan.elapsedMs)}
              </Badge>
            </div>

            <Button
              variant="secondary"
              size="sm"
              disabled={isCancelling || activeScan.status === "cancelling"}
              onClick={onCancelScan}
              icon={<Square className="h-3 w-3" aria-hidden="true" />}
            >
              {isCancelling || activeScan.status === "cancelling"
                ? "Stopping…"
                : "Cancel Scan"}
            </Button>
          </div>

          <div className="grid grid-cols-2 gap-2 tabular-nums sm:grid-cols-4">
            <div
              title={formatExactBytes(activeScan.scannedAllocatedBytes)}
              className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2"
            >
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Estimated on-disk size
              </div>
              <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                {formatBytes(activeScan.scannedAllocatedBytes, unitSystem)}
              </div>
              <div className="font-mono text-[10px] text-[var(--color-text-secondary)]">
                Logical: {formatBytes(activeScan.scannedLogicalBytes, unitSystem)}
              </div>
            </div>
            <div className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Files visited
              </div>
              <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                {activeScan.filesCount.toLocaleString()}
              </div>
            </div>
            <div className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Folders visited
              </div>
              <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                {activeScan.foldersCount.toLocaleString()}
              </div>
            </div>
            <div className="rounded bg-[var(--color-bg-canvas)] px-2.5 py-2">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Skipped / reparse
              </div>
              <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                {activeScan.skippedTotalCount.toLocaleString()}
              </div>
            </div>
          </div>

          {activeScan.currentPathSample ? (
            <p className="truncate font-mono text-[11px] text-[var(--color-text-secondary)]">
              Inspecting: {activeScan.currentPathSample}
            </p>
          ) : null}
        </div>
      ) : null}

      {/* Cancelled or Failed banner from most recent attempt on THIS volume */}
      {!isScanningThisVolume && lastAttempt?.outcome === "cancelled" ? (
        <div
          role="status"
          className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/40 bg-[var(--color-warning-soft)] px-3 py-2.5 text-xs"
        >
          <div className="flex items-center gap-2">
            <Ban className="h-4 w-4 shrink-0 text-[var(--color-warning)]" aria-hidden="true" />
            <span className="text-[var(--color-text-primary)]">
              Scan cancelled after {formatDurationSeconds(lastAttempt.durationMs)} (
              {lastAttempt.filesCount.toLocaleString()} files visited). Partial walk was not saved over completed results.
            </span>
          </div>
          <Button
            variant="secondary"
            size="sm"
            disabled={!canStartScan}
            onClick={() => onStartScan(volume.volumeId)}
          >
            Analyze Storage
          </Button>
        </div>
      ) : null}

      {!isScanningThisVolume && lastAttempt?.outcome === "failed" ? (
        <ErrorBanner
          title="Storage scan stopped before completion"
          message={
            lastAttempt.failureReason ??
            "The target volume became unavailable or disconnected during scanning."
          }
          onRetry={canStartScan ? () => onStartScan(volume.volumeId) : undefined}
        />
      ) : null}

      {/* Loading skeleton while fetching persisted SQLite scan summary */}
      {isLoadingSummary && !usableSummary && !isScanningThisVolume ? (
        <Skeleton className="h-[168px] w-full" />
      ) : null}

      {/* Usable Scan Summary (Completed or Partial — live or saved) */}
      {usableSummary && comparisonDisplay ? (
        <div className="space-y-3">
          {/* Summary Header + Outcome Badge + Re-analyze Action */}
          <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2.5">
            <div className="flex flex-wrap items-center gap-2 text-xs">
              {usableSummary.outcome === "completed" ? (
                <Badge variant="positive">
                  <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                  Completed
                </Badge>
              ) : (
                <Badge variant="warning">
                  <TriangleAlert className="h-3 w-3" aria-hidden="true" />
                  Partial — Restricted Paths Skipped
                </Badge>
              )}
              <span className="tabular-nums text-[var(--color-text-secondary)]">
                {usableSummary.filesCount.toLocaleString()} files ·{" "}
                {usableSummary.foldersCount.toLocaleString()} folders ·{" "}
                {formatDurationSeconds(usableSummary.durationMs)} ·{" "}
                {formatObservedDateTime(usableSummary.finishedAt)}
              </span>
            </div>

            {!isScanningThisVolume ? (
              <div className="flex flex-wrap items-center gap-2">
                {usableSummary.hasNestedTree && onSaveSnapshot ? (
                  isScanSavedAsSnapshot ? (
                    <Badge variant="accent">
                      <BookmarkCheck className="h-3 w-3" aria-hidden="true" />
                      Snapshot Saved
                    </Badge>
                  ) : (
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={isSavingSnapshot}
                      onClick={onSaveSnapshot}
                      icon={
                        <BookmarkPlus className="h-3.5 w-3.5" aria-hidden="true" />
                      }
                    >
                      {isSavingSnapshot
                        ? "Saving…"
                        : hasVolumeBaseline
                          ? "Save Snapshot"
                          : "Save as Baseline"}
                    </Button>
                  )
                ) : null}
                {onOpenExplorer ? (
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={onOpenExplorer}
                    icon={<LayoutGrid className="h-3.5 w-3.5" aria-hidden="true" />}
                  >
                    Open Storage Map
                  </Button>
                ) : null}
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={!canStartScan}
                  onClick={() => onStartScan(volume.volumeId)}
                  icon={<RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
                >
                  Re-analyze Storage
                </Button>
              </div>
            ) : null}
          </div>

          {/* Notice when historical snapshot was skipped due to byte/count budget while keeping scan in Storage Explorer */}
          {!isScanSavedAsSnapshot &&
          (skippedSnapshotNotice ?? usableSummary.snapshotSkippedReason) ? (
            <div
              role="status"
              className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/40 bg-[var(--color-warning-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
            >
              <TriangleAlert
                className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-warning)]"
                aria-hidden="true"
              />
              <span>
                {skippedSnapshotNotice ?? usableSummary.snapshotSkippedReason}
              </span>
            </div>
          ) : null}

          {/* Neutral Comparison: Estimated on-disk size vs. Windows used space at scan time */}
          <div className="space-y-2.5 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 tabular-nums">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="text-xs font-semibold text-[var(--color-text-primary)]">
                Estimated On-Disk Size vs. Windows Used Space
              </span>
            </div>

            <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
              <div
                title={formatExactBytes(usableSummary.scannedAllocatedBytes)}
                className="selectable rounded bg-[var(--color-bg-canvas)] px-2.5 py-2"
              >
                <div className="flex items-center gap-1.5 text-[11px] text-[var(--color-text-secondary)]">
                  <span className="h-2 w-2 rounded-full bg-[var(--color-accent)]" />
                  Estimated on-disk size
                </div>
                <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                  {formatBytes(usableSummary.scannedAllocatedBytes, unitSystem)}
                </div>
                <div className="font-mono text-[10px] text-[var(--color-text-secondary)]">
                  Logical file size: {formatBytes(usableSummary.scannedLogicalBytes, unitSystem)}
                </div>
              </div>

              <div
                title={
                  usableSummary.volumeUsedBytesAtScan !== null
                    ? formatExactBytes(usableSummary.volumeUsedBytesAtScan)
                    : undefined
                }
                className="selectable rounded bg-[var(--color-bg-canvas)] px-2.5 py-2"
              >
                <div className="flex items-center gap-1.5 text-[11px] text-[var(--color-text-secondary)]">
                  <span className="h-2 w-2 rounded-full bg-[#64748B]" />
                  Windows used space at scan time
                </div>
                <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                  {usableSummary.volumeUsedBytesAtScan !== null
                    ? formatBytes(usableSummary.volumeUsedBytesAtScan, unitSystem)
                    : "Unavailable"}
                </div>
                <div className="text-[10px] text-[var(--color-text-secondary)]">
                  {usableSummary.volumeUsedBytesAtScan !== null
                    ? "Volume-wide capacity measurement"
                    : "Reliable volume-wide figure unavailable"}
                </div>
              </div>

              <div
                title={comparisonDisplay.exactTitle}
                className="selectable rounded bg-[var(--color-bg-canvas)] px-2.5 py-2"
              >
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Comparison with Windows
                </div>
                <div className="mt-0.5 text-xs font-semibold text-[var(--color-text-primary)]">
                  {comparisonDisplay.headline}
                </div>
                <div className="text-[10px] text-[var(--color-text-secondary)]">
                  {comparisonDisplay.detail}
                </div>
              </div>
            </div>

            <p className="selectable text-[11px] leading-relaxed text-[var(--color-text-secondary)]">
              Shared files, skipped paths, and filesystem overhead can affect this comparison and make the estimated on-disk size higher or lower than Windows’ figure.
            </p>
          </div>

          {/* Top Root-Level Consumers */}
          {!hideRootConsumers && visibleEntries.length > 0 ? (
            <div className="space-y-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
              <div className="flex items-center justify-between">
                <h3 className="text-xs font-semibold text-[var(--color-text-primary)]">
                  Largest Root-Level Consumers ({usableSummary.mountPointAtScan})
                </h3>
                <span className="text-[11px] text-[var(--color-text-secondary)]">
                  Estimated on-disk size
                </span>
              </div>

              <ul className="space-y-1.5 tabular-nums">
                {visibleEntries.map((entry) => {
                  const barWidthPct =
                    maxVisibleEntryBytes > 0
                      ? Math.min(
                          100,
                          (entry.allocatedBytes / maxVisibleEntryBytes) * 100,
                        )
                      : 0;
                  const canJumpIntoFolder =
                    entry.kind === "directory" &&
                    Boolean(usableSummary.hasNestedTree) &&
                    onOpenRootFolder !== undefined;

                  return (
                    <li
                      key={entry.relativePath}
                      title={`Estimated on-disk size: ${formatExactBytes(entry.allocatedBytes)} · Logical file size: ${formatExactBytes(entry.logicalBytes)}`}
                      onContextMenu={(ev) => {
                        if (entry.kind !== "file") {
                          return;
                        }
                        ev.preventDefault();
                        void openContextMenuForFile({
                          x: ev.clientX,
                          y: ev.clientY,
                          volumeId: volume.volumeId,
                          clickedFile: {
                            path: joinWinPath(
                              usableSummary.mountPointAtScan,
                              entry.relativePath,
                            ),
                            name: entry.name,
                            estimatedBytes: entry.allocatedBytes,
                          },
                        });
                      }}
                      className="selectable rounded bg-[var(--color-bg-canvas)] px-2.5 py-1.5"
                    >
                      <div className="flex items-center justify-between gap-2 text-xs">
                        {canJumpIntoFolder ? (
                          <button
                            type="button"
                            onClick={() => onOpenRootFolder(entry.name)}
                            className="group flex min-w-0 items-center gap-2 rounded text-left hover:text-[var(--color-accent)]"
                          >
                            <Folder
                              className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                              aria-hidden="true"
                            />
                            <span className="truncate font-medium text-[var(--color-text-primary)] group-hover:text-[var(--color-accent)]">
                              {entry.name}
                            </span>
                            <span className="shrink-0 text-[10px] text-[var(--color-text-secondary)]">
                              {entry.filesCount.toLocaleString()} files
                            </span>
                            <ChevronRight
                              className="h-3 w-3 shrink-0 opacity-60 group-hover:translate-x-0.5 group-hover:opacity-100"
                              aria-hidden="true"
                            />
                          </button>
                        ) : (
                          <div className="flex min-w-0 items-center gap-2">
                            {entry.kind === "directory" ? (
                              <Folder
                                className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                                aria-hidden="true"
                              />
                            ) : (
                              <FileText
                                className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
                                aria-hidden="true"
                              />
                            )}
                            <span className="truncate font-medium text-[var(--color-text-primary)]">
                              {entry.name}
                            </span>
                            <span className="shrink-0 text-[10px] text-[var(--color-text-secondary)]">
                              {entry.kind === "directory"
                                ? `${entry.filesCount.toLocaleString()} files`
                                : "root file"}
                            </span>
                          </div>
                        )}
                        <div className="shrink-0 text-right">
                          <span className="font-semibold text-[var(--color-text-primary)]">
                            {formatBytes(entry.allocatedBytes, unitSystem)}
                          </span>
                        </div>
                      </div>
                      <div className="mt-1 h-1 w-full overflow-hidden rounded-full bg-[var(--color-bg-subtle)]">
                        <div
                          className="h-full rounded-full bg-[var(--color-accent)]"
                          style={{ width: `${Math.max(barWidthPct, 1)}%` }}
                        />
                      </div>
                    </li>
                  );
                })}
              </ul>
            </div>
          ) : null}

          {/* Skipped & Reparse Disclosure */}
          {!hideSkippedDisclosure ? (
            <SkippedPathsDisclosure
              key={usableSummary.scanId}
              summary={usableSummary}
            />
          ) : null}
        </div>
      ) : !isScanningThisVolume && !isLoadingSummary ? (
        /* Empty / Unscanned State with Active Analyze Storage CTA */
        <EmptyState
          icon={<Layers className="h-4 w-4" />}
          title={`No storage scan recorded for ${volume.displayName}`}
          description="Run an on-demand, read-only scan under standard Windows user privileges to measure estimated on-disk folder sizes, skip reparse loops safely, and compare the estimate with Windows used space at scan time."
          footer={
            <div className="flex flex-wrap items-center justify-between gap-3 pt-1">
              <Button
                variant="primary"
                size="md"
                disabled={!canStartScan}
                onClick={() => onStartScan(volume.volumeId)}
                icon={<FolderSearch className="h-4 w-4" aria-hidden="true" />}
              >
                {isStarting ? "Starting Scan…" : "Analyze Storage"}
              </Button>
              {!isVolumeReadableForScan ? (
                <span className="text-xs text-[var(--color-negative)]">
                  Cannot scan while volume is unavailable.
                </span>
              ) : (
                <span className="text-[11px] text-[var(--color-text-secondary)]">
                  Read-only · Cancellable anytime · Never hydrates cloud files
                </span>
              )}
            </div>
          }
        />
      ) : null}
    </div>
  );
}
