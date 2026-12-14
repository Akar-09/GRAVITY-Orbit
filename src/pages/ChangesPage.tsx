import { useMemo } from "react";
import {
  Activity,
  BookmarkPlus,
  ChevronRight,
  Folder,
  GitCompareArrows,
  Loader2,
  Scan,
  X,
} from "lucide-react";
import {
  FileOrFolderBadgeIcon,
  formatOrbitDriveTitle,
  OrbitDrivePicker,
} from "../components/orbit/OrbitVisuals";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import type { VolumeDetectiveView } from "../features/detective/detectiveStore";
import type { VolumeSummaryView } from "../features/summary/summaryStore";
import {
  formatBytes,
  formatBytesCompact,
  formatSignedBytesCompact,
} from "../services/format/bytes";
import { formatShortDateRange } from "../services/format/time";
import type { SaveSnapshotRequest } from "../types/detective";
import type {
  HistoryRange,
  VolumeInfo,
  VolumeObservation,
} from "../types/drive";
import type { GravityIpcError } from "../types/ipc";
import type { MonitoringStatusSnapshot } from "../types/monitoring";
import type { RunwayForecast } from "../types/runway";
import type { ScanProgressEvent, ScanSummary } from "../types/scan";
import type { UserSettings } from "../types/settings";
import type { StorageSummaryRequest } from "../types/summary";
import { HistoryPage } from "./HistoryPage";
import { StorageDetectivePage } from "./StorageDetectivePage";

export interface ChangesPageProps {
  readonly volumes: readonly VolumeInfo[];
  readonly selectedVolume: VolumeInfo | null;
  readonly observations: readonly VolumeObservation[];
  readonly range: HistoryRange;
  readonly isLoadingHistory: boolean;
  readonly activeScan: ScanProgressEvent | null;
  readonly usableScanSummary: ScanSummary | null;
  readonly isStartingScan: boolean;
  readonly isCancellingScan: boolean;
  readonly isCleanupScanRunning?: boolean | undefined;
  readonly scanError: GravityIpcError | null;
  readonly detectiveView: VolumeDetectiveView | undefined;
  readonly summaryView: VolumeSummaryView | undefined;
  readonly monitoringStatus: MonitoringStatusSnapshot | null;
  readonly isMutatingMonitoring: boolean;
  readonly isSamplingNow: boolean;
  readonly monitoringError: GravityIpcError | null;
  readonly monitoringBanner: string | null;
  readonly runwayForecast: RunwayForecast | null;
  readonly settings: UserSettings;
  readonly activeSubView: "overview" | "detective" | "history";
  readonly onSelectSubView: (sub: "overview" | "detective" | "history") => void;
  readonly onSelectVolume: (volumeId: string) => void;
  readonly onRangeChange: (range: HistoryRange) => void;
  readonly onStartScan: (volumeId: string) => void;
  readonly onCancelScan: () => void;
  readonly onOpenRootFolder: (folderName: string) => void;
  readonly onSaveSnapshot: (
    volumeId: string,
    scanId: string,
    opts?: { label?: string; setAsBaseline?: boolean },
  ) => void;
  readonly onSetBaseline: (volumeId: string, snapshotId: string) => void;
  readonly onDeleteSnapshot: (volumeId: string, snapshotId: string) => void;
  readonly onSelectComparisonPair: (
    volumeId: string,
    fromSnapshotId: string,
    toSnapshotId: string,
  ) => void;
  readonly onResetComparisonPair: (volumeId: string) => void;
  readonly onInspectFolder: (volumeId: string, relativePath: string) => void;
  readonly onSortChange: (
    volumeId: string,
    field: "growth_desc" | "shrinkage_asc" | "abs_delta_desc" | "name_asc",
  ) => void;
  readonly onLoadMoreRows: (volumeId: string) => void;
  readonly onAskSummaryQuestion: (req: StorageSummaryRequest) => void;
  readonly onRequestAiPreview: (req: StorageSummaryRequest) => void;
  readonly onCancelAiPreview: () => void;
  readonly onApproveAiSend: () => void;
  readonly onDismissAiError: () => void;
  readonly onOpenSettings: () => void;
  readonly onToggleVolumeMonitoring: (
    volumeId: string,
    enabled: boolean,
  ) => void;
  readonly onSetMonitoringPaused: (paused: boolean) => void;
  readonly onSampleNow: () => void;
  readonly onAnalyzeAlertVolume: (volumeId: string, alertId: string) => void;
  readonly onAcknowledgeAlert: (alertId?: string) => void;
  readonly onQuitApp: () => void;
}

function ChangesAreaChart({
  observations,
  unitSystem,
}: {
  readonly observations: readonly VolumeObservation[];
  readonly unitSystem: UserSettings["unitSystem"];
}) {
  if (observations.length < 2) {
    return (
      <div className="flex h-[132px] items-center justify-center rounded-xl border border-dashed border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-4 text-center text-xs text-[var(--color-text-secondary)]">
        Enable monitoring or run a second scan later to plot your free-space
        trend over time.
      </div>
    );
  }

  const pts = observations.slice(-48);
  const vals = pts.map((p) => p.freeBytes);
  const minVal = Math.min(...vals);
  const maxVal = Math.max(...vals);
  const span = Math.max(1, maxVal - minVal);
  const w = 360;
  const h = 112;
  const padX = 8;
  const padY = 12;

  const coords = pts.map((pt, idx) => {
    const x = padX + (idx / Math.max(1, pts.length - 1)) * (w - padX * 2);
    const norm = maxVal === minVal ? 0.5 : (pt.freeBytes - minVal) / span;
    const y = h - padY - norm * (h - padY * 2);
    return { x, y };
  });

  const line = coords
    .map(
      (c, idx) =>
        `${idx === 0 ? "M" : "L"}${c.x.toFixed(1)},${c.y.toFixed(1)}`,
    )
    .join(" ");
  const first = coords[0]!;
  const last = coords[coords.length - 1]!;
  const area = `${line} L${last.x.toFixed(1)},${h} L${first.x.toFixed(1)},${h} Z`;

  const firstReading = pts[0]!;
  const lastReading = pts[pts.length - 1]!;
  const dateLabel = formatShortDateRange(
    firstReading.observedAt,
    lastReading.observedAt,
  );

  return (
    <div className="space-y-2">
      <svg
        viewBox={`0 0 ${w} ${h}`}
        className="h-[112px] w-full overflow-visible"
        role="img"
        aria-label={`Free space from ${formatBytesCompact(firstReading.freeBytes, unitSystem)} to ${formatBytesCompact(lastReading.freeBytes, unitSystem)} (${dateLabel})`}
      >
        <defs>
          <linearGradient id="gravityChangesAreaGrad" x1="0" y1="0" x2="0" y2="1">
            <stop offset="0%" stopColor="#A99BFF" stopOpacity="0.32" />
            <stop offset="100%" stopColor="#A99BFF" stopOpacity="0.0" />
          </linearGradient>
        </defs>
        <path d={area} fill="url(#gravityChangesAreaGrad)" />
        <path
          d={line}
          fill="none"
          stroke="#B3A6FF"
          strokeWidth="2.4"
          strokeLinecap="round"
          strokeLinejoin="round"
        />
        <circle
          cx={last.x}
          cy={last.y}
          r="4.2"
          fill="#F4F3FF"
          stroke="#8978E8"
          strokeWidth="2"
        />
      </svg>

      <div className="flex items-center justify-between text-xs text-[var(--color-text-secondary)] tabular-nums">
        <span>{formatBytesCompact(firstReading.freeBytes, unitSystem)}</span>
        <span>{formatBytesCompact(lastReading.freeBytes, unitSystem)}</span>
      </div>
      <div className="text-[11px] text-[var(--color-text-muted)]">
        Saved readings &middot; {dateLabel}
      </div>
    </div>
  );
}

export function ChangesPage({
  volumes,
  selectedVolume,
  observations,
  range,
  isLoadingHistory,
  activeScan,
  usableScanSummary,
  isStartingScan,
  isCancellingScan,
  isCleanupScanRunning = false,
  scanError,
  detectiveView,
  summaryView,
  monitoringStatus,
  isMutatingMonitoring,
  isSamplingNow,
  monitoringError,
  monitoringBanner,
  runwayForecast,
  settings,
  activeSubView,
  onSelectSubView,
  onSelectVolume,
  onRangeChange,
  onStartScan,
  onCancelScan,
  onOpenRootFolder,
  onSaveSnapshot,
  onSetBaseline,
  onDeleteSnapshot,
  onSelectComparisonPair,
  onResetComparisonPair,
  onInspectFolder,
  onSortChange,
  onLoadMoreRows,
  onAskSummaryQuestion,
  onRequestAiPreview,
  onCancelAiPreview,
  onApproveAiSend,
  onDismissAiError,
  onOpenSettings,
  onToggleVolumeMonitoring,
  onSetMonitoringPaused,
  onSampleNow,
  onAnalyzeAlertVolume,
  onAcknowledgeAlert,
  onQuitApp,
}: ChangesPageProps) {
  const unitSystem = settings.unitSystem;
  const snapshots = detectiveView?.snapshots ?? [];
  const comparison = detectiveView?.comparison ?? null;
  const hasBaseline = snapshots.some((s) => s.isBaseline);
  const isCurrentScanSaved =
    usableScanSummary !== null &&
    snapshots.some((s) => s.scanId === usableScanSummary.scanId);

  const isScanningSelected =
    selectedVolume !== null &&
    activeScan !== null &&
    activeScan.volumeId === selectedVolume.volumeId &&
    (activeScan.status === "running" || activeScan.status === "cancelling");
  const isScanBusy =
    isStartingScan ||
    (activeScan !== null &&
      (activeScan.status === "running" || activeScan.status === "cancelling"));

  const canStartScan =
    selectedVolume !== null &&
    (selectedVolume.status === "ready" ||
      selectedVolume.unavailableReason === "unreliable_volume_total") &&
    !isScanBusy &&
    !isCleanupScanRunning;

  // Combine top growth & top shrinkage folders sorted by absolute delta (matching changes.png)
  const changedFolders = useMemo(() => {
    if (!comparison) return [];
    const merged = [
      ...comparison.topGrowthFolders,
      ...comparison.topShrinkageFolders,
    ];
    const seen = new Set<string>();
    return merged
      .filter((item) => {
        if (seen.has(item.relativePath)) return false;
        seen.add(item.relativePath);
        return Math.abs(item.allocatedDeltaBytes) > 0;
      })
      .sort(
        (a, b) =>
          Math.abs(b.allocatedDeltaBytes) - Math.abs(a.allocatedDeltaBytes),
      )
      .slice(0, 6);
  }, [comparison]);

  const largestContributor = comparison?.topGrowthFolders[0] ?? null;

  const measuredFreeHeadline = useMemo(() => {
    if (
      comparison &&
      comparison.windowsFreeDeltaBytes !== null &&
      Math.abs(comparison.windowsFreeDeltaBytes) >= 4 * 1024 * 1024
    ) {
      const abs = formatBytesCompact(
        Math.abs(comparison.windowsFreeDeltaBytes),
        unitSystem,
      );
      return comparison.windowsFreeDeltaBytes < 0
        ? `${abs} less free`
        : `${abs} more free`;
    }
    if (observations.length >= 2) {
      const first = observations[0]!;
      const last = observations[observations.length - 1]!;
      const delta = last.freeBytes - first.freeBytes;
      if (Math.abs(delta) >= 4 * 1024 * 1024) {
        const abs = formatBytesCompact(Math.abs(delta), unitSystem);
        return delta < 0 ? `${abs} less free` : `${abs} more free`;
      }
      return "Free space steady";
    }
    return "Not enough readings yet";
  }, [comparison, observations, unitSystem]);

  const extractRootFolderName = (relativePath: string): string => {
    const clean = relativePath.replace(/\//g, "\\").replace(/^\\+/, "");
    const firstSeg = clean.split("\\")[0];
    return firstSeg && firstSeg.length > 0 ? firstSeg : relativePath;
  };

  const selectedMonitoredEntry =
    selectedVolume !== null
      ? (monitoringStatus?.monitoredVolumes.find(
          (m) => m.volumeId === selectedVolume.volumeId,
        ) ?? null)
      : null;

  return (
    <div className="space-y-6">
      {/* Top Header Row matching changes.png */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3.5">
          <h1 className="text-xl font-semibold tracking-tight text-[var(--color-text-primary)]">
            What changed?
          </h1>
          <OrbitDrivePicker
            volumes={volumes}
            selectedVolume={selectedVolume}
            unitSystem={unitSystem}
            onSelectVolume={onSelectVolume}
          />
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {selectedVolume &&
          usableScanSummary?.hasNestedTree &&
          !isCurrentScanSaved ? (
            <Button
              variant="secondary"
              size="md"
              disabled={detectiveView?.isSavingSnapshot ?? false}
              onClick={() =>
                onSaveSnapshot(
                  selectedVolume.volumeId,
                  usableScanSummary.scanId,
                  { setAsBaseline: !hasBaseline },
                )
              }
              icon={<BookmarkPlus className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              {hasBaseline ? "Save scan" : "Save starting scan"}
            </Button>
          ) : null}

          {isScanningSelected ? (
            <Button
              variant="secondary"
              size="md"
              disabled={isCancellingScan}
              onClick={onCancelScan}
              icon={
                isCancellingScan ? (
                  <Loader2
                    className="h-3.5 w-3.5 animate-spin"
                    aria-hidden="true"
                  />
                ) : (
                  <X className="h-3.5 w-3.5" aria-hidden="true" />
                )
              }
            >
              {isCancellingScan ? "Cancelling…" : "Cancel"}
            </Button>
          ) : (
            <Button
              variant="secondary"
              size="md"
              disabled={!canStartScan}
              onClick={() => {
                if (selectedVolume) {
                  onStartScan(selectedVolume.volumeId);
                }
              }}
              icon={<Scan className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Scan drive
            </Button>
          )}
        </div>
      </div>

      {/* Main Two-Column Changes Summary (changes.png) */}
      <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-12">
        {/* Left Card (~58%): Folder changes */}
        <Card className="space-y-4 lg:col-span-7">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-[15px] font-semibold text-[var(--color-text-primary)]">
              Folder changes
            </h2>
            {comparison ? (
              <span className="text-xs text-[var(--color-text-secondary)] tabular-nums">
                {formatShortDateRange(
                  comparison.fromSnapshot.capturedAt,
                  comparison.toSnapshot.capturedAt,
                )}{" "}
                &middot; Saved scans
              </span>
            ) : (
              <span className="text-xs text-[var(--color-text-secondary)]">
                {snapshots.length === 0
                  ? "No saved scans yet"
                  : "1 saved scan · need 1 more to compare"}
              </span>
            )}
          </div>

          {comparison ? (
            <>
              {changedFolders.length > 0 ? (
                <div className="divide-y divide-[var(--color-border-subtle)] overflow-hidden rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
                  {changedFolders.map((folder) => {
                    const rootName = extractRootFolderName(folder.relativePath);
                    return (
                      <button
                        key={folder.relativePath}
                        type="button"
                        onClick={() => onOpenRootFolder(rootName)}
                        className="group flex w-full cursor-pointer items-center justify-between gap-3 px-4 py-3 text-left transition-colors hover:bg-[var(--color-bg-elevated)]"
                      >
                        <div className="flex min-w-0 items-center gap-3.5">
                          <FileOrFolderBadgeIcon
                            isDirectory={true}
                            name={folder.name}
                            category={null}
                          />
                          <div className="min-w-0">
                            <div className="truncate text-[14px] font-semibold text-[var(--color-text-primary)]">
                              {folder.displayPath || folder.name}
                            </div>
                            <div className="mt-0.5 text-xs text-[var(--color-text-secondary)] tabular-nums">
                              {folder.fromAllocatedBytes !== null &&
                              folder.toAllocatedBytes !== null
                                ? `${formatBytesCompact(folder.fromAllocatedBytes, unitSystem)} to ${formatBytesCompact(folder.toAllocatedBytes, unitSystem)} (estimated)`
                                : folder.changeKind === "added"
                                  ? "New folder since earlier scan"
                                  : "Removed since earlier scan"}
                            </div>
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-2">
                          <span className="font-mono text-[13px] font-semibold text-[var(--color-text-primary)] tabular-nums">
                            {formatSignedBytesCompact(
                              folder.allocatedDeltaBytes,
                              unitSystem,
                            )}
                          </span>
                          <ChevronRight
                            className="h-4 w-4 text-[var(--color-text-secondary)] transition-transform group-hover:translate-x-0.5"
                            aria-hidden="true"
                          />
                        </div>
                      </button>
                    );
                  })}
                </div>
              ) : (
                <div className="rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-4 py-6 text-center text-xs text-[var(--color-text-secondary)]">
                  No scanned folder size changes were detected between these two
                  saved scans.
                </div>
              )}

              {/* Explicit separation of measured Windows free-space change vs. estimated folder growth */}
              <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)] tabular-nums">
                <span>
                  Measured Windows free-space change:{" "}
                  <strong className="text-[var(--color-text-primary)]">
                    {comparison.windowsFreeDeltaBytes !== null
                      ? formatSignedBytesCompact(
                          comparison.windowsFreeDeltaBytes,
                          unitSystem,
                        )
                      : "Unavailable"}
                  </strong>
                </span>
                <span>
                  Estimated scanned folder change:{" "}
                  <strong className="text-[var(--color-text-primary)]">
                    {formatSignedBytesCompact(
                      comparison.scannedAllocatedDeltaBytes,
                      unitSystem,
                    )}
                  </strong>
                </span>
              </div>

              {comparison.hasCoverageUncertainty ? (
                <p className="text-[11px] text-[var(--color-warning)]">
                  Some protected or unreadable folders changed accessibility
                  between scans, so part of Windows&rsquo; measured change may lie
                  outside scanned folders.
                </p>
              ) : null}
            </>
          ) : (
            /* Helpful next action when < 2 saved scans exist */
            <div className="flex flex-col items-start gap-3 rounded-[var(--radius-md)] border border-dashed border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-5 text-xs">
              {!usableScanSummary ? (
                <>
                  <div className="text-sm font-semibold text-[var(--color-text-primary)]">
                    Step 1: Scan{" "}
                    {selectedVolume
                      ? formatOrbitDriveTitle(selectedVolume)
                      : "your drive"}
                  </div>
                  <p className="leading-relaxed text-[var(--color-text-secondary)]">
                    Run a read-only scan first, then save it as your starting
                    point so GRAVITY can show exactly which folders grew later.
                  </p>
                  <Button
                    variant="primary"
                    size="md"
                    disabled={!canStartScan}
                    onClick={() => {
                      if (selectedVolume) {
                        onStartScan(selectedVolume.volumeId);
                      }
                    }}
                    icon={<Scan className="h-4 w-4" aria-hidden="true" />}
                  >
                    Scan drive
                  </Button>
                </>
              ) : snapshots.length === 0 ? (
                <>
                  <div className="text-sm font-semibold text-[var(--color-text-primary)]">
                    Save your current scan as a starting point
                  </div>
                  <p className="leading-relaxed text-[var(--color-text-secondary)]">
                    Once you save a starting scan, future scans on this drive are
                    automatically compared against it to pinpoint folder growth.
                  </p>
                  <Button
                    variant="primary"
                    size="md"
                    disabled={
                      !usableScanSummary.hasNestedTree ||
                      (detectiveView?.isSavingSnapshot ?? false)
                    }
                    onClick={() => {
                      if (selectedVolume) {
                        onSaveSnapshot(
                          selectedVolume.volumeId,
                          usableScanSummary.scanId,
                          { setAsBaseline: true },
                        );
                      }
                    }}
                    icon={
                      <BookmarkPlus className="h-4 w-4" aria-hidden="true" />
                    }
                  >
                    Save starting scan
                  </Button>
                </>
              ) : (
                <>
                  <div className="text-sm font-semibold text-[var(--color-text-primary)]">
                    Starting scan saved &mdash; run a second scan anytime space
                    changes
                  </div>
                  <p className="leading-relaxed text-[var(--color-text-secondary)]">
                    You have 1 saved scan on this drive. Run{" "}
                    <strong>Scan drive</strong> whenever free space drops (or
                    save your latest scan if you just ran one) to compare before
                    and after.
                  </p>
                  <div className="flex flex-wrap gap-2">
                    {!isCurrentScanSaved && usableScanSummary.hasNestedTree ? (
                      <Button
                        variant="primary"
                        size="md"
                        onClick={() => {
                          if (selectedVolume) {
                            onSaveSnapshot(
                              selectedVolume.volumeId,
                              usableScanSummary.scanId,
                              { setAsBaseline: false },
                            );
                          }
                        }}
                      >
                        Compare with current scan
                      </Button>
                    ) : (
                      <Button
                        variant="primary"
                        size="md"
                        disabled={!canStartScan}
                        onClick={() => {
                          if (selectedVolume) {
                            onStartScan(selectedVolume.volumeId);
                          }
                        }}
                        icon={<Scan className="h-4 w-4" aria-hidden="true" />}
                      >
                        Scan drive now
                      </Button>
                    )}
                  </div>
                </>
              )}
            </div>
          )}
        </Card>

        {/* Right Column (~42%): Measured Free-Space Trend + Largest Contributor Card */}
        <div className="space-y-4 lg:col-span-5">
          <Card className="space-y-3.5">
            <div className="flex flex-wrap items-center justify-between gap-2">
              <h2 className="text-[16px] font-semibold text-[var(--color-text-primary)] tabular-nums">
                {measuredFreeHeadline}
              </h2>
              <div
                role="group"
                aria-label="Free-space history range"
                className="inline-flex rounded-lg border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-0.5 text-[11px]"
              >
                {(["24h", "7d", "30d"] as const).map((r) => (
                  <button
                    key={r}
                    type="button"
                    aria-pressed={range === r}
                    onClick={() => onRangeChange(r)}
                    className={`cursor-pointer rounded-md px-2 py-0.5 font-medium transition-colors ${
                      range === r
                        ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                        : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                    }`}
                  >
                    {r}
                  </button>
                ))}
              </div>
            </div>

            <ChangesAreaChart
              observations={observations}
              unitSystem={unitSystem}
            />
          </Card>

          <Card className="space-y-3">
            {largestContributor ? (
              <>
                <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                  {largestContributor.displayPath || largestContributor.name}{" "}
                  grew the most
                </h2>
                <p className="text-xs text-[var(--color-text-secondary)]">
                  It grew by{" "}
                  <strong className="text-[var(--color-text-primary)]">
                    {formatBytes(
                      largestContributor.allocatedDeltaBytes,
                      unitSystem,
                    )}
                  </strong>{" "}
                  (estimated) between your saved scans.
                </p>
                <Button
                  variant="primary"
                  size="lg"
                  onClick={() =>
                    onOpenRootFolder(
                      extractRootFolderName(largestContributor.relativePath),
                    )
                  }
                  icon={<Folder className="h-4 w-4" aria-hidden="true" />}
                  className="w-full"
                >
                  Open folder
                </Button>
              </>
            ) : selectedVolume ? (
              <>
                <div className="flex items-center justify-between gap-2">
                  <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                    Automatic drop monitoring
                  </h2>
                  <Badge
                    variant={
                      selectedMonitoredEntry?.enabled
                        ? "positive"
                        : "neutral"
                    }
                  >
                    {selectedMonitoredEntry?.enabled ? "On" : "Off"}
                  </Badge>
                </div>
                <p className="text-xs text-[var(--color-text-secondary)]">
                  Record Windows free space periodically in the background and
                  get alerted if{" "}
                  {formatOrbitDriveTitle(selectedVolume)} suddenly loses space.
                </p>
                <Button
                  variant={
                    selectedMonitoredEntry?.enabled
                      ? "secondary"
                      : "primary"
                  }
                  size="md"
                  disabled={isMutatingMonitoring}
                  onClick={() =>
                    onToggleVolumeMonitoring(
                      selectedVolume.volumeId,
                      !(selectedMonitoredEntry?.enabled ?? false),
                    )
                  }
                  icon={<Activity className="h-4 w-4" aria-hidden="true" />}
                  className="w-full"
                >
                  {selectedMonitoredEntry?.enabled
                    ? "Turn off monitoring for this drive"
                    : "Monitor free space on this drive"}
                </Button>
              </>
            ) : null}
          </Card>
        </div>
      </div>

      {/* Reachable Full Capabilities: Detailed Snapshot Comparison, Summary/AI, Saved Scans, Monitoring & Forecast */}
      <div className="space-y-4 border-t border-[var(--color-border-subtle)] pt-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div
            role="tablist"
            aria-label="Detailed changes and monitoring tools"
            className="inline-flex flex-wrap gap-1.5 rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] p-1 text-xs"
          >
            <button
              type="button"
              role="tab"
              aria-selected={activeSubView === "overview"}
              onClick={() => onSelectSubView("overview")}
              className={`cursor-pointer rounded-lg px-3 py-1.5 font-medium transition-colors ${
                activeSubView === "overview"
                  ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                  : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
              }`}
            >
              Summary
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeSubView === "detective"}
              onClick={() => onSelectSubView("detective")}
              className={`inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 font-medium transition-colors ${
                activeSubView === "detective"
                  ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                  : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
              }`}
            >
              <GitCompareArrows className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Compare saved scans &amp; AI explanation</span>
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeSubView === "history"}
              onClick={() => onSelectSubView("history")}
              className={`inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 font-medium transition-colors ${
                activeSubView === "history"
                  ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                  : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
              }`}
            >
              <Activity className="h-3.5 w-3.5" aria-hidden="true" />
              <span>Saved scans, monitoring &amp; forecast</span>
            </button>
          </div>
        </div>

        {activeSubView === "detective" ? (
          <StorageDetectivePage
            selectedVolume={selectedVolume}
            activeScan={activeScan}
            usableScanSummary={usableScanSummary}
            isStartingScan={isStartingScan}
            isCancellingScan={isCancellingScan}
            scanError={scanError}
            detectiveView={detectiveView}
            summaryView={summaryView}
            settings={settings}
            onStartScan={onStartScan}
            onCancelScan={onCancelScan}
            onSaveSnapshot={(
              volId: string,
              scanId: string,
              opts?: Pick<SaveSnapshotRequest, "label" | "setAsBaseline">,
            ) => {
              onSaveSnapshot(volId, scanId, {
                ...(opts?.label ? { label: opts.label } : {}),
                ...(opts?.setAsBaseline !== undefined
                  ? { setAsBaseline: opts.setAsBaseline }
                  : {}),
              });
            }}
            onSetBaseline={onSetBaseline}
            onSelectComparisonPair={onSelectComparisonPair}
            onResetComparisonPair={onResetComparisonPair}
            onInspectFolder={onInspectFolder}
            onSortChange={onSortChange}
            onLoadMoreRows={onLoadMoreRows}
            onAskSummaryQuestion={onAskSummaryQuestion}
            onRequestAiPreview={onRequestAiPreview}
            onCancelAiPreview={onCancelAiPreview}
            onApproveAiSend={onApproveAiSend}
            onDismissAiError={onDismissAiError}
            onOpenSettings={onOpenSettings}
          />
        ) : null}

        {activeSubView === "history" ? (
          <HistoryPage
            selectedVolume={selectedVolume}
            observations={observations}
            range={range}
            isLoadingHistory={isLoadingHistory}
            usableScanSummary={usableScanSummary}
            detectiveView={detectiveView}
            monitoringStatus={monitoringStatus}
            isMutatingMonitoring={isMutatingMonitoring}
            isSamplingNow={isSamplingNow}
            monitoringError={monitoringError}
            monitoringBanner={monitoringBanner}
            runwayForecast={runwayForecast}
            isScanRunning={isScanBusy}
            settings={settings}
            onRangeChange={onRangeChange}
            onSaveSnapshot={(volId, scanId, opts) => {
              onSaveSnapshot(volId, scanId, {
                ...(opts?.label ? { label: opts.label } : {}),
                ...(opts?.setAsBaseline !== undefined
                  ? { setAsBaseline: opts.setAsBaseline }
                  : {}),
              });
            }}
            onSetBaseline={onSetBaseline}
            onDeleteSnapshot={onDeleteSnapshot}
            onOpenDetective={() => onSelectSubView("detective")}
            onToggleVolumeMonitoring={onToggleVolumeMonitoring}
            onSetMonitoringPaused={onSetMonitoringPaused}
            onSampleNow={onSampleNow}
            onAnalyzeAlertVolume={onAnalyzeAlertVolume}
            onAcknowledgeAlert={onAcknowledgeAlert}
            onQuitApp={onQuitApp}
          />
        ) : null}
      </div>
    </div>
  );
}
