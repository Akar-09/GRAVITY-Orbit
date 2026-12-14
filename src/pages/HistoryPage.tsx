import { useState } from "react";
import {
  BellRing,
  Bookmark,
  BookmarkPlus,
  Database,
  GitCompareArrows,
  Pin,
  Radar,
  Trash2,
  TriangleAlert,
} from "lucide-react";
import { FreeSpaceHistoryChart } from "../components/charts/FreeSpaceHistoryChart";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { EmptyState } from "../components/ui/EmptyState";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import type { VolumeDetectiveView } from "../features/detective/detectiveStore";
import { RunwayForecastCard } from "../features/cleanup/RunwayForecastCard";
import { MonitoringControlPanel } from "../features/monitoring/MonitoringControlPanel";
import { useEffectiveReducedMotion } from "../features/settings/useReducedMotion";
import { formatBytes, formatSignedBytes } from "../services/format/bytes";
import {
  formatObservedDateTime,
  formatPeriodBrief,
} from "../services/format/time";
import type {
  HistoryRange,
  VolumeInfo,
  VolumeObservation,
} from "../types/drive";
import type { GravityIpcError } from "../types/ipc";
import type { MonitoringStatusSnapshot } from "../types/monitoring";
import type { RunwayForecast } from "../types/runway";
import type { ScanSummary } from "../types/scan";
import type { UserSettings } from "../types/settings";

export interface HistoryPageProps {
  readonly selectedVolume: VolumeInfo | null;
  readonly observations: readonly VolumeObservation[];
  readonly range: HistoryRange;
  readonly isLoadingHistory: boolean;
  readonly usableScanSummary: ScanSummary | null;
  readonly detectiveView: VolumeDetectiveView | undefined;
  readonly monitoringStatus?: MonitoringStatusSnapshot | null | undefined;
  readonly isMutatingMonitoring?: boolean | undefined;
  readonly isSamplingNow?: boolean | undefined;
  readonly monitoringError?: GravityIpcError | null | undefined;
  readonly monitoringBanner?: string | null | undefined;
  readonly runwayForecast?: RunwayForecast | null | undefined;
  readonly isScanRunning?: boolean | undefined;
  readonly settings: UserSettings;
  readonly onRangeChange: (range: HistoryRange) => void;
  readonly onSaveSnapshot: (
    volumeId: string,
    scanId: string,
    options?: { label?: string | null; setAsBaseline?: boolean },
  ) => void;
  readonly onSetBaseline: (volumeId: string, snapshotId: string) => void;
  readonly onDeleteSnapshot: (volumeId: string, snapshotId: string) => void;
  readonly onOpenDetective: () => void;
  readonly onToggleVolumeMonitoring?:
    | ((volumeId: string, enabled: boolean) => void)
    | undefined;
  readonly onSetMonitoringPaused?: ((paused: boolean) => void) | undefined;
  readonly onSampleNow?: (() => void) | undefined;
  readonly onAnalyzeAlertVolume?:
    | ((volumeId: string, alertId: string) => void)
    | undefined;
  readonly onAcknowledgeAlert?: ((alertId: string) => void) | undefined;
  readonly onQuitApp?: (() => void) | undefined;
}

export function HistoryPage({
  selectedVolume,
  observations,
  range,
  isLoadingHistory,
  usableScanSummary,
  detectiveView,
  monitoringStatus = null,
  isMutatingMonitoring = false,
  isSamplingNow = false,
  monitoringError = null,
  monitoringBanner = null,
  runwayForecast = null,
  isScanRunning = false,
  settings,
  onRangeChange,
  onSaveSnapshot,
  onSetBaseline,
  onDeleteSnapshot,
  onOpenDetective,
  onToggleVolumeMonitoring,
  onSetMonitoringPaused,
  onSampleNow,
  onAnalyzeAlertVolume,
  onAcknowledgeAlert,
  onQuitApp,
}: HistoryPageProps) {
  const [labelDraft, setLabelDraft] = useState("");
  const reducedMotion = useEffectiveReducedMotion(settings.motionPreference);
  const unitSystem = settings.unitSystem;

  const snapshots = detectiveView?.snapshots ?? [];
  const stats = detectiveView?.storageStats ?? null;
  const isSaving = detectiveView?.isSavingSnapshot ?? false;
  const isMutating = detectiveView?.isMutatingSnapshot ?? false;
  const error = detectiveView?.error ?? null;
  const skippedNotice =
    detectiveView?.skippedSnapshotNotice ??
    (usableScanSummary &&
    !snapshots.some((s) => s.scanId === usableScanSummary.scanId)
      ? (usableScanSummary.snapshotSkippedReason ?? null)
      : null);

  const unsavedScanId =
    detectiveView?.latestUnsavedScanId ??
    (usableScanSummary?.hasNestedTree &&
    !snapshots.some((s) => s.scanId === usableScanSummary.scanId)
      ? usableScanSummary.scanId
      : null);

  const activeBaseline =
    snapshots.find((s) => s.isBaseline) ?? snapshots[0] ?? null;
  const liveFreeDriftSinceBaseline =
    activeBaseline &&
    activeBaseline.volumeFreeBytesAtScan !== null &&
    selectedVolume?.capacity
      ? selectedVolume.capacity.freeBytes - activeBaseline.volumeFreeBytesAtScan
      : null;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--color-text-primary)]">
            Volume History
          </h1>
          <p className="text-xs text-[var(--color-text-secondary)]">
            Saved baselines, bounded point-in-time snapshots, and free-space observations keyed to stable Windows volume IDs.
          </p>
        </div>
        <Badge
          variant={
            monitoringStatus?.anyEnabled
              ? monitoringStatus.monitoringPaused
                ? "warning"
                : "positive"
              : "accent"
          }
        >
          {monitoringStatus?.anyEnabled
            ? monitoringStatus.monitoringPaused
              ? `Monitoring Paused (${monitoringStatus.enabledCount})`
              : `Monitoring Active (${monitoringStatus.enabledCount} drive${monitoringStatus.enabledCount === 1 ? "" : "s"})`
            : "Snapshots & Opt-In Monitoring"}
        </Badge>
      </div>

      {error ? (
        <ErrorBanner
          title="Snapshot history error"
          message={error.message}
          details={error.details}
        />
      ) : null}

      {skippedNotice ? (
        <div
          role="status"
          className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[#F5C469]/40 bg-[var(--color-warning-soft)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
        >
          <TriangleAlert
            className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span>{skippedNotice}</span>
        </div>
      ) : null}

      <Card>
        <FreeSpaceHistoryChart
          driveDisplayName={selectedVolume?.displayName ?? "Selected Volume"}
          observations={observations}
          currentFreeBytes={selectedVolume?.capacity?.freeBytes ?? null}
          range={range}
          onRangeChange={onRangeChange}
          unitSystem={unitSystem}
          isLoading={isLoadingHistory}
          reducedMotion={reducedMotion}
        />
      </Card>

      {runwayForecast ? (
        <RunwayForecastCard
          forecast={runwayForecast}
          unitSystem={unitSystem}
        />
      ) : null}

      {onToggleVolumeMonitoring && onSetMonitoringPaused && onSampleNow ? (
        <MonitoringControlPanel
          status={monitoringStatus}
          unitSystem={unitSystem}
          isMutating={isMutatingMonitoring}
          isSamplingNow={isSamplingNow}
          error={monitoringError}
          statusBanner={monitoringBanner}
          onToggleVolume={onToggleVolumeMonitoring}
          onSetPaused={onSetMonitoringPaused}
          onSampleNow={onSampleNow}
          onQuitApp={onQuitApp}
        />
      ) : null}

      {monitoringStatus && monitoringStatus.recentAlerts.length > 0 ? (
        <Card className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <BellRing
                className="h-4 w-4 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                Recent Free-Space Drop Alerts
              </h2>
            </div>
            <Badge variant="neutral">
              {monitoringStatus.recentAlerts.length} recorded
            </Badge>
          </div>

          <div className="divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs tabular-nums">
            {monitoringStatus.recentAlerts.slice(0, 10).map((alert) => (
              <div
                key={alert.alertId}
                className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5"
              >
                <div className="space-y-0.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-[var(--color-text-primary)]">
                      {alert.driveDisplayName}
                    </span>
                    <Badge
                      variant={alert.acknowledged ? "neutral" : "negative"}
                    >
                      -{formatBytes(alert.droppedBytes, unitSystem)} over{" "}
                      {formatPeriodBrief(alert.windowDurationSecs)}
                    </Badge>
                    {alert.acknowledged ? (
                      <span className="text-[11px] text-[var(--color-text-secondary)]">
                        Dismissed
                      </span>
                    ) : null}
                  </div>
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    {formatBytes(alert.previousFreeBytes, unitSystem)} →{" "}
                    {formatBytes(alert.currentFreeBytes, unitSystem)} free ·
                    Detected {formatObservedDateTime(alert.detectedAt)}
                  </div>
                </div>

                <div className="flex items-center gap-2">
                  {onAnalyzeAlertVolume ? (
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={isScanRunning}
                      onClick={() =>
                        onAnalyzeAlertVolume(alert.volumeId, alert.alertId)
                      }
                      icon={<Radar className="h-3.5 w-3.5" aria-hidden="true" />}
                    >
                      Analyze Drive
                    </Button>
                  ) : null}
                  {!alert.acknowledged && onAcknowledgeAlert ? (
                    <Button
                      variant="ghost"
                      size="sm"
                      onClick={() => onAcknowledgeAlert(alert.alertId)}
                    >
                      Dismiss
                    </Button>
                  ) : null}
                </div>
              </div>
            ))}
          </div>
        </Card>
      ) : null}

      {/* Saved Baselines & Bounded Snapshot History */}
      {selectedVolume ? (
        <Card className="space-y-4">
          <div className="flex flex-wrap items-center justify-between gap-3">
            <div>
              <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                Saved Baselines &amp; Dated Snapshots ({selectedVolume.displayName})
              </h2>
              <p className="text-xs text-[var(--color-text-secondary)]">
                Anchored to <code className="font-mono text-[11px]">{selectedVolume.volumeId}</code>{" "}
                {stats ? (
                  <>
                    · Retention:{" "}
                    <strong className="text-[var(--color-text-primary)]">
                      {stats.volumeSnapshotCount}
                    </strong>{" "}
                    of {stats.maxSnapshotsPerVolume} snapshots (
                    {formatBytes(stats.volumeBlobBytes, unitSystem)} compressed · DB{" "}
                    {formatBytes(stats.databaseFileBytes, unitSystem)})
                  </>
                ) : null}
              </p>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <Button
                variant={snapshots.length >= 2 ? "primary" : "secondary"}
                size="sm"
                disabled={snapshots.length < 2}
                title={
                  snapshots.length < 2
                    ? "Save at least two compatible snapshots on this volume to compare changes"
                    : undefined
                }
                onClick={onOpenDetective}
                icon={
                  <GitCompareArrows className="h-3.5 w-3.5" aria-hidden="true" />
                }
              >
                {snapshots.length >= 2
                  ? "Compare Snapshots"
                  : "Compare (Needs 2 Snapshots)"}
              </Button>
            </div>
          </div>

          {/* Save Unsaved Scan as Baseline / Snapshot */}
          {unsavedScanId ? (
            <div className="flex flex-wrap items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] p-3 text-xs">
              <span className="text-[var(--color-text-primary)]">
                Latest manual scan (<code>{unsavedScanId}</code>) is ready to save:
              </span>
              <label htmlFor="history-snapshot-label" className="sr-only">
                Optional snapshot label
              </label>
              <input
                id="history-snapshot-label"
                type="text"
                maxLength={80}
                value={labelDraft}
                onChange={(e) => setLabelDraft(e.target.value)}
                placeholder="Optional label (e.g. Clean Baseline)"
                className="h-8 min-w-[200px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 text-xs text-[var(--color-text-primary)] placeholder:text-[var(--color-text-muted)]"
              />
              <Button
                variant="primary"
                size="sm"
                disabled={isSaving}
                onClick={() => {
                  onSaveSnapshot(selectedVolume.volumeId, unsavedScanId, {
                    label: labelDraft,
                    setAsBaseline: snapshots.length === 0,
                  });
                  setLabelDraft("");
                }}
                icon={
                  <BookmarkPlus className="h-3.5 w-3.5" aria-hidden="true" />
                }
              >
                {isSaving
                  ? "Saving…"
                  : snapshots.length === 0
                    ? "Save as Baseline"
                    : "Save Snapshot"}
              </Button>
            </div>
          ) : null}

          {/* Useful Single-Baseline Live Reference Summary (Active with >= 1 Snapshot) */}
          {activeBaseline ? (
            <div className="grid grid-cols-1 gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 tabular-nums text-xs sm:grid-cols-3">
              <div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Active reference ({activeBaseline.isBaseline ? "Pinned Baseline" : "Latest Snapshot"})
                </div>
                <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                  {activeBaseline.label ?? formatObservedDateTime(activeBaseline.capturedAt)}
                </div>
                <div className="text-[10px] text-[var(--color-text-secondary)]">
                  {formatObservedDateTime(activeBaseline.capturedAt)} · Mount{" "}
                  {activeBaseline.mountPointAtScan}
                </div>
              </div>

              <div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Reference Windows free / estimated scan
                </div>
                <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                  {activeBaseline.volumeFreeBytesAtScan !== null
                    ? `${formatBytes(activeBaseline.volumeFreeBytesAtScan, unitSystem)} free`
                    : "Free space unavailable"}
                </div>
                <div className="text-[10px] text-[var(--color-text-secondary)]">
                  Estimated on-disk:{" "}
                  {formatBytes(activeBaseline.scannedAllocatedBytes, unitSystem)}
                </div>
              </div>

              <div>
                <div className="text-[11px] text-[var(--color-text-secondary)]">
                  Live Windows free-space change since reference
                </div>
                <div
                  className={`mt-0.5 font-semibold ${
                    liveFreeDriftSinceBaseline === null
                      ? "text-[var(--color-text-secondary)]"
                      : liveFreeDriftSinceBaseline < 0
                        ? "text-[var(--color-negative)]"
                        : liveFreeDriftSinceBaseline > 0
                          ? "text-[var(--color-positive)]"
                          : "text-[var(--color-text-primary)]"
                  }`}
                >
                  {liveFreeDriftSinceBaseline !== null
                    ? formatSignedBytes(liveFreeDriftSinceBaseline, unitSystem)
                    : "Unavailable"}
                </div>
                <div className="text-[10px] text-[var(--color-text-secondary)]">
                  {snapshots.length === 1
                    ? "Run a second scan later to rank folder changes"
                    : `${snapshots.length} snapshots ready for comparison`}
                </div>
              </div>
            </div>
          ) : null}

          {snapshots.length === 0 ? (
            <EmptyState
              icon={<Database className="h-4 w-4" />}
              badge={selectedVolume.volumeId}
              title="No saved snapshots for this volume yet"
              description="Save a baseline from a manual scan on Overview, Storage Explorer, or Storage Detective. Even if a removable USB drive changes letters from E: to F: later, GRAVITY keeps its baseline history intact."
            />
          ) : (
            <div className="overflow-x-auto rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)]">
              <table
                aria-label="Saved volume snapshots"
                className="w-full border-collapse text-left text-xs tabular-nums"
              >
                <thead className="border-b border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[11px] text-[var(--color-text-secondary)]">
                  <tr>
                    <th scope="col" className="px-3 py-2 font-medium">
                      Snapshot
                    </th>
                    <th scope="col" className="px-2.5 py-2 font-medium">
                      Captured
                    </th>
                    <th scope="col" className="px-2.5 py-2 text-right font-medium">
                      Windows Free
                    </th>
                    <th scope="col" className="px-2.5 py-2 text-right font-medium">
                      Estimated On-Disk
                    </th>
                    <th
                      scope="col"
                      className="hidden px-2.5 py-2 text-right font-medium md:table-cell"
                    >
                      Stored Size
                    </th>
                    <th scope="col" className="px-3 py-2 text-right font-medium">
                      Actions
                    </th>
                  </tr>
                </thead>
                <tbody className="divide-y divide-[var(--color-border-subtle)]">
                  {snapshots.map((snap) => (
                    <tr key={snap.snapshotId} className="hover:bg-[var(--color-bg-hover)]">
                      <td className="px-3 py-2">
                        <div className="flex flex-wrap items-center gap-2">
                          {snap.isBaseline ? (
                            <Badge variant="accent">
                              <Bookmark className="h-3 w-3" aria-hidden="true" />
                              Baseline
                            </Badge>
                          ) : null}
                          <span className="font-medium text-[var(--color-text-primary)]">
                            {snap.label ?? "Dated Snapshot"}
                          </span>
                          <span className="font-mono text-[10px] text-[var(--color-text-secondary)]">
                            ({snap.mountPointAtScan})
                          </span>
                        </div>
                      </td>

                      <td className="px-2.5 py-2 text-[var(--color-text-secondary)]">
                        <div>{formatObservedDateTime(snap.capturedAt)}</div>
                        <div className="text-[10px]">
                          {snap.filesCount.toLocaleString()} files ·{" "}
                          {snap.skippedTotalCount.toLocaleString()} skipped
                        </div>
                      </td>

                      <td className="px-2.5 py-2 text-right text-[var(--color-text-primary)]">
                        {snap.volumeFreeBytesAtScan !== null
                          ? formatBytes(snap.volumeFreeBytesAtScan, unitSystem)
                          : "Unavailable"}
                      </td>

                      <td className="px-2.5 py-2 text-right font-semibold text-[var(--color-text-primary)]">
                        {formatBytes(snap.scannedAllocatedBytes, unitSystem)}
                      </td>

                      <td className="hidden px-2.5 py-2 text-right text-[var(--color-text-secondary)] md:table-cell">
                        {formatBytes(snap.blobBytes, unitSystem)}
                      </td>

                      <td className="px-3 py-2 text-right">
                        <div className="inline-flex items-center gap-1.5">
                          {!snap.isBaseline ? (
                            <Button
                              variant="secondary"
                              size="sm"
                              disabled={isMutating}
                              aria-label={`Set snapshot ${snap.label ?? formatObservedDateTime(snap.capturedAt)} as baseline`}
                              onClick={() =>
                                onSetBaseline(
                                  selectedVolume.volumeId,
                                  snap.snapshotId,
                                )
                              }
                              icon={
                                <Pin className="h-3 w-3" aria-hidden="true" />
                              }
                            >
                              Set Baseline
                            </Button>
                          ) : null}

                          <Button
                            variant="secondary"
                            size="sm"
                            disabled={isMutating}
                            aria-label={`Delete snapshot ${snap.label ?? formatObservedDateTime(snap.capturedAt)}`}
                            onClick={() =>
                              onDeleteSnapshot(
                                selectedVolume.volumeId,
                                snap.snapshotId,
                              )
                            }
                            icon={
                              <Trash2 className="h-3 w-3" aria-hidden="true" />
                            }
                          >
                            Delete
                          </Button>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          )}
        </Card>
      ) : null}
    </div>
  );
}
