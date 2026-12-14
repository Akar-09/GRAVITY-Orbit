import { useEffect, useState } from "react";
import {
  BookmarkPlus,
  Camera,
  CheckCircle2,
  FolderSearch,
  GitCompareArrows,
  HardDrive,
  Info,
  Loader2,
  Pin,
  Radar,
  RefreshCw,
  RotateCcw,
  Square,
  TriangleAlert,
} from "lucide-react";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { EmptyState } from "../components/ui/EmptyState";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import { Skeleton } from "../components/ui/Skeleton";
import { DetectiveDiffTable } from "../features/detective/DetectiveDiffTable";
import { DetectiveHotspotsPanel } from "../features/detective/DetectiveHotspotsPanel";
import { DetectiveReconciliationCards } from "../features/detective/DetectiveReconciliationCards";
import type { VolumeDetectiveView } from "../features/detective/detectiveStore";
import { useManualDeleteStore } from "../features/cleanup/manualDeleteStore";
import { StorageSummaryPanel } from "../features/summary/StorageSummaryPanel";
import type { VolumeSummaryView } from "../features/summary/summaryStore";
import {
  formatBytes,
  formatSignedBytes,
} from "../services/format/bytes";
import { formatObservedDateTime } from "../services/format/time";
import type { DetectiveDiffSortField, SnapshotSummary } from "../types/detective";
import type { VolumeInfo } from "../types/drive";
import type { GravityIpcError } from "../types/ipc";
import type { ScanProgressEvent, ScanSummary } from "../types/scan";
import type { UserSettings } from "../types/settings";
import type { StorageSummaryRequest } from "../types/summary";

export interface StorageDetectivePageProps {
  readonly selectedVolume: VolumeInfo | null;
  readonly activeScan: ScanProgressEvent | null;
  readonly usableScanSummary: ScanSummary | null;
  readonly isStartingScan: boolean;
  readonly isCancellingScan: boolean;
  readonly scanError: GravityIpcError | null;
  readonly detectiveView: VolumeDetectiveView | undefined;
  readonly summaryView?: VolumeSummaryView | undefined;
  readonly settings: UserSettings;
  readonly onStartScan: (volumeId: string) => void;
  readonly onCancelScan: () => void;
  readonly onSaveSnapshot: (
    volumeId: string,
    scanId: string,
    options?: { label?: string | null; setAsBaseline?: boolean },
  ) => void;
  readonly onSetBaseline: (volumeId: string, snapshotId: string) => void;
  readonly onSelectComparisonPair: (
    volumeId: string,
    fromSnapshotId: string,
    toSnapshotId: string,
  ) => void;
  readonly onResetComparisonPair: (volumeId: string) => void;
  readonly onInspectFolder: (volumeId: string, relativePath: string) => void;
  readonly onSortChange: (
    volumeId: string,
    sortField: DetectiveDiffSortField,
  ) => void;
  readonly onLoadMoreRows: (volumeId: string) => void;
  readonly onAskSummaryQuestion?:
    | ((request: StorageSummaryRequest) => void)
    | undefined;
  readonly onRequestAiPreview?:
    | ((request: StorageSummaryRequest) => void)
    | undefined;
  readonly onCancelAiPreview?: (() => void) | undefined;
  readonly onApproveAiSend?: (() => void) | undefined;
  readonly onDismissAiError?: (() => void) | undefined;
  readonly onOpenSettings?: (() => void) | undefined;
}

function formatSnapshotOptionLabel(
  snap: SnapshotSummary,
  unitSystem: UserSettings["unitSystem"],
): string {
  const tag = snap.isBaseline ? "[Baseline] " : "";
  const title = snap.label ? `${snap.label} · ` : "";
  const time = formatObservedDateTime(snap.capturedAt);
  const freePart =
    snap.volumeFreeBytesAtScan !== null
      ? ` · ${formatBytes(snap.volumeFreeBytesAtScan, unitSystem)} free`
      : "";
  return `${tag}${title}${time} (${snap.mountPointAtScan}${freePart})`;
}

export function StorageDetectivePage({
  selectedVolume,
  activeScan,
  usableScanSummary,
  isStartingScan,
  isCancellingScan,
  scanError,
  detectiveView,
  summaryView,
  settings,
  onStartScan,
  onCancelScan,
  onSaveSnapshot,
  onSetBaseline,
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
}: StorageDetectivePageProps) {
  const [labelDraft, setLabelDraft] = useState("");
  const openContextMenuForFile = useManualDeleteStore(
    (s) => s.openContextMenuForFile,
  );
  const unitSystem = settings.unitSystem;
  const volumeId = selectedVolume?.volumeId ?? null;

  const snapshots = detectiveView?.snapshots ?? [];
  const hasVolumeBaseline = snapshots.some((s) => s.isBaseline);
  const comparison = detectiveView?.comparison ?? null;
  const inspector = detectiveView?.inspector ?? null;
  const isLoadingSnapshots = detectiveView?.isLoadingSnapshots ?? false;
  const isSavingSnapshot = detectiveView?.isSavingSnapshot ?? false;
  const isComparing = detectiveView?.isComparing ?? false;
  const isInspecting = detectiveView?.isInspectingFolder ?? false;
  const detectiveError = detectiveView?.error ?? null;
  const statusMessage = detectiveView?.statusMessage ?? null;
  const skippedNotice =
    detectiveView?.skippedSnapshotNotice ??
    (usableScanSummary &&
    !snapshots.some((s) => s.scanId === usableScanSummary.scanId)
      ? (usableScanSummary.snapshotSkippedReason ?? null)
      : null);

  const isScanningThisVolume =
    selectedVolume !== null && activeScan?.volumeId === selectedVolume.volumeId;
  const isVolumeReadableForScan =
    selectedVolume !== null &&
    (selectedVolume.status === "ready" ||
      selectedVolume.unavailableReason === "unreliable_volume_total");
  const canStartScan =
    isVolumeReadableForScan &&
    activeScan === null &&
    !isStartingScan &&
    !isCancellingScan;

  const unsavedScanId =
    detectiveView?.latestUnsavedScanId ??
    (usableScanSummary?.hasNestedTree &&
    !snapshots.some((s) => s.scanId === usableScanSummary.scanId)
      ? usableScanSummary.scanId
      : null);

  // Support Alt+ArrowUp inside Storage Detective to ascend folder diff inspector
  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      if (
        ev.defaultPrevented ||
        isInspecting ||
        !ev.altKey ||
        ev.ctrlKey ||
        ev.metaKey ||
        ev.shiftKey
      ) {
        return;
      }
      if (
        ev.key === "ArrowUp" &&
        volumeId !== null &&
        inspector?.parentRelativePath !== null &&
        inspector?.parentRelativePath !== undefined
      ) {
        ev.preventDefault();
        onInspectFolder(volumeId, inspector.parentRelativePath);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [volumeId, isInspecting, inspector?.parentRelativePath, onInspectFolder]);

  const singleBaseline = snapshots.length === 1 ? snapshots[0]! : null;
  const liveFreeDriftSinceSingleBaseline =
    singleBaseline &&
    singleBaseline.volumeFreeBytesAtScan !== null &&
    selectedVolume?.capacity
      ? selectedVolume.capacity.freeBytes - singleBaseline.volumeFreeBytesAtScan
      : null;

  return (
    <div className="space-y-4">
      <div className="flex flex-wrap items-end justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold tracking-tight text-[var(--color-text-primary)]">
            Storage Detective
          </h1>
          <p className="text-xs text-[var(--color-text-secondary)]">
            Evidence-based snapshot comparisons reconciling Windows free-space changes, ranked folder growth, and coverage uncertainty.
          </p>
        </div>
        <Badge variant="positive">Phase 07 Summaries Active</Badge>
      </div>

      {!selectedVolume ? (
        <Card>
          <EmptyState
            icon={<Radar className="h-4 w-4" />}
            title="No drive selected"
            description="Select a local Windows drive to save a baseline snapshot or compare dated snapshots."
          />
        </Card>
      ) : (
        <>
          {/* Selected Drive & Active Scan Strip */}
          <Card className="flex flex-wrap items-center justify-between gap-3">
            <div className="flex items-center gap-2.5">
              <HardDrive
                className="h-4 w-4 text-[var(--color-accent)]"
                aria-hidden="true"
              />
              <div className="text-xs">
                <span className="font-semibold text-[var(--color-text-primary)]">
                  Target Drive: {selectedVolume.displayName}
                </span>
                <span className="ml-2 font-mono text-[11px] text-[var(--color-text-secondary)]">
                  {selectedVolume.volumeId}
                </span>
              </div>
            </div>

            <div className="flex flex-wrap items-center gap-2 text-xs">
              {detectiveView?.storageStats ? (
                <span className="tabular-nums text-[var(--color-text-secondary)]">
                  <strong>
                    {detectiveView.storageStats.volumeSnapshotCount}
                  </strong>{" "}
                  of {detectiveView.storageStats.maxSnapshotsPerVolume} snapshots ·{" "}
                  {formatBytes(
                    detectiveView.storageStats.volumeBlobBytes,
                    unitSystem,
                  )}{" "}
                  stored
                </span>
              ) : null}

              {isScanningThisVolume && activeScan ? (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={isCancellingScan || activeScan.status === "cancelling"}
                  onClick={onCancelScan}
                  icon={<Square className="h-3 w-3" aria-hidden="true" />}
                >
                  {isCancellingScan || activeScan.status === "cancelling"
                    ? "Stopping…"
                    : `Cancel Scan (${activeScan.filesCount.toLocaleString()} files)`}
                </Button>
              ) : (
                <Button
                  variant="secondary"
                  size="sm"
                  disabled={!canStartScan}
                  onClick={() => onStartScan(selectedVolume.volumeId)}
                  icon={
                    isStartingScan ? (
                      <Loader2
                        className="h-3.5 w-3.5 animate-spin"
                        aria-hidden="true"
                      />
                    ) : (
                      <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                    )
                  }
                >
                  {hasVolumeBaseline
                    ? "Run New Scan & Snapshot"
                    : "Analyze Storage"}
                </Button>
              )}
            </div>
          </Card>

          {scanError ? (
            <ErrorBanner
              title="Storage scan request failed"
              message={scanError.message}
              details={scanError.details}
            />
          ) : null}

          {detectiveError ? (
            <ErrorBanner
              title="Snapshot operation could not complete"
              message={detectiveError.message}
              details={detectiveError.details}
            />
          ) : null}

          {statusMessage ? (
            <div
              role="status"
              className="flex items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-positive)]/40 bg-[var(--color-positive-muted)] px-3 py-2 text-xs text-[var(--color-text-primary)]"
            >
              <CheckCircle2
                className="h-4 w-4 shrink-0 text-[var(--color-positive)]"
                aria-hidden="true"
              />
              <span>{statusMessage}</span>
            </div>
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

          {onAskSummaryQuestion ? (
            <StorageSummaryPanel
              volume={selectedVolume}
              summaryView={summaryView}
              settings={settings}
              fromSnapshotId={detectiveView?.fromSnapshotId ?? null}
              toSnapshotId={detectiveView?.toSnapshotId ?? null}
              hasActiveSnapshotPair={Boolean(
                detectiveView?.fromSnapshotId &&
                  detectiveView.toSnapshotId &&
                  detectiveView.fromSnapshotId !== detectiveView.toSnapshotId,
              )}
              onAskQuestion={onAskSummaryQuestion}
              onRequestAiPreview={onRequestAiPreview ?? (() => {})}
              onCancelAiPreview={onCancelAiPreview ?? (() => {})}
              onApproveAiSend={onApproveAiSend ?? (() => {})}
              onDismissAiError={onDismissAiError ?? (() => {})}
              onInspectLocalFolder={
                comparison
                  ? (relPath) => onInspectFolder(selectedVolume.volumeId, relPath)
                  : undefined
              }
              onOpenSettings={onOpenSettings}
            />
          ) : null}

          {isLoadingSnapshots && snapshots.length === 0 ? (
            <Skeleton className="h-[220px] w-full" />
          ) : snapshots.length === 0 ? (
            /* State 0: Zero Snapshots Saved Yet */
            <Card className="space-y-4">
              {usableScanSummary?.hasNestedTree ? (
                <div className="space-y-3">
                  <div className="flex items-start gap-2.5">
                    <Camera
                      className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-accent)]"
                      aria-hidden="true"
                    />
                    <div className="space-y-1 text-xs">
                      <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                        Save your current scan as a Baseline Snapshot
                      </h2>
                      <p className="leading-relaxed text-[var(--color-text-secondary)]">
                        {selectedVolume.displayName} already has a compatible nested scan from{" "}
                        <strong className="text-[var(--color-text-primary)]">
                          {formatObservedDateTime(usableScanSummary.finishedAt)}
                        </strong>{" "}
                        ({usableScanSummary.filesCount.toLocaleString()} files ·{" "}
                        {formatBytes(
                          usableScanSummary.scannedAllocatedBytes,
                          unitSystem,
                        )}{" "}
                        estimated on-disk size). You can promote it directly into your baseline without re-scanning.
                      </p>
                    </div>
                  </div>

                  <div className="flex flex-wrap items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3">
                    <label
                      htmlFor="detective-baseline-label"
                      className="sr-only"
                    >
                      Optional baseline label
                    </label>
                    <input
                      id="detective-baseline-label"
                      type="text"
                      maxLength={80}
                      value={labelDraft}
                      onChange={(e) => setLabelDraft(e.target.value)}
                      placeholder="Optional label (e.g. Before Windows Update)"
                      className="h-8 min-w-[240px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 text-xs text-[var(--color-text-primary)] placeholder:text-[var(--color-text-muted)]"
                    />
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={isSavingSnapshot}
                      onClick={() => {
                        onSaveSnapshot(
                          selectedVolume.volumeId,
                          usableScanSummary.scanId,
                          {
                            label: labelDraft,
                            setAsBaseline: true,
                          },
                        );
                        setLabelDraft("");
                      }}
                      icon={
                        <BookmarkPlus
                          className="h-3.5 w-3.5"
                          aria-hidden="true"
                        />
                      }
                    >
                      {isSavingSnapshot
                        ? "Saving Baseline…"
                        : "Save Current Scan as Baseline"}
                    </Button>
                  </div>
                </div>
              ) : usableScanSummary && !usableScanSummary.hasNestedTree ? (
                <EmptyState
                  icon={<Info className="h-4 w-4" />}
                  badge="Summary-Only Scan"
                  title="Saved scan predates nested folder indexing"
                  description="Older Phase 02 summary-only scans store at most 12 root items and cannot support nested Storage Detective comparisons. Run Re-analyze Storage once to index nested folders, then save your baseline."
                  footer={
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={!canStartScan}
                      onClick={() => onStartScan(selectedVolume.volumeId)}
                      icon={
                        <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                      }
                    >
                      Re-analyze Storage
                    </Button>
                  }
                />
              ) : (
                <EmptyState
                  icon={<Radar className="h-4 w-4" />}
                  badge={selectedVolume.displayName}
                  title="No baseline snapshot saved for this drive yet"
                  description="Run a read-only manual scan of this drive first, then save it as your baseline. Later scans on the same Volume ID will compare measured Windows free-space changes and rank the folders that grew or shrank."
                  footer={
                    <Button
                      variant="primary"
                      size="md"
                      disabled={!canStartScan}
                      onClick={() => onStartScan(selectedVolume.volumeId)}
                      icon={
                        <FolderSearch className="h-4 w-4" aria-hidden="true" />
                      }
                    >
                      Analyze Storage to Create Baseline
                    </Button>
                  }
                />
              )}
            </Card>
          ) : snapshots.length === 1 && singleBaseline ? (
            /* State 1: Exactly One Baseline Snapshot Saved */
            <Card className="space-y-4">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="space-y-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <Badge
                      variant={singleBaseline.isBaseline ? "accent" : "neutral"}
                    >
                      {singleBaseline.isBaseline
                        ? "Baseline Saved"
                        : "1 Snapshot Saved"}
                    </Badge>
                    <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                      {singleBaseline.label ??
                        (singleBaseline.isBaseline
                          ? "Baseline Snapshot"
                          : "Saved Snapshot")}{" "}
                      · {formatObservedDateTime(singleBaseline.capturedAt)}
                    </h2>
                  </div>
                  <p className="text-xs text-[var(--color-text-secondary)]">
                    {singleBaseline.isBaseline ? (
                      <>
                        Snapshot comparisons unlock as soon as a second compatible snapshot exists on{" "}
                        <code className="font-mono text-[11px]">
                          {selectedVolume.volumeId}
                        </code>
                        . Running another manual scan automatically records a dated snapshot.
                      </>
                    ) : (
                      <>
                        Pin this snapshot as your Baseline so future manual scans record dated snapshots automatically, or save another manual scan to compare on{" "}
                        <code className="font-mono text-[11px]">
                          {selectedVolume.volumeId}
                        </code>
                        .
                      </>
                    )}
                  </p>
                </div>

                {!singleBaseline.isBaseline ? (
                  <Button
                    variant="secondary"
                    size="sm"
                    disabled={detectiveView?.isMutatingSnapshot ?? false}
                    onClick={() =>
                      onSetBaseline(
                        selectedVolume.volumeId,
                        singleBaseline.snapshotId,
                      )
                    }
                    icon={<Pin className="h-3.5 w-3.5" aria-hidden="true" />}
                  >
                    Pin as Baseline
                  </Button>
                ) : null}
              </div>

              <div className="grid grid-cols-1 gap-3 tabular-nums sm:grid-cols-3">
                <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs">
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    Baseline Windows free space
                  </div>
                  <div className="mt-0.5 text-sm font-semibold text-[var(--color-text-primary)]">
                    {singleBaseline.volumeFreeBytesAtScan !== null
                      ? formatBytes(
                          singleBaseline.volumeFreeBytesAtScan,
                          unitSystem,
                        )
                      : "Unavailable"}
                  </div>
                  <div className="text-[10px] text-[var(--color-text-secondary)]">
                    Mount {singleBaseline.mountPointAtScan}
                  </div>
                </div>

                <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs">
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    Baseline estimated on-disk size
                  </div>
                  <div className="mt-0.5 text-sm font-semibold text-[var(--color-text-primary)]">
                    {formatBytes(singleBaseline.scannedAllocatedBytes, unitSystem)}
                  </div>
                  <div className="text-[10px] text-[var(--color-text-secondary)]">
                    {singleBaseline.filesCount.toLocaleString()} files ·{" "}
                    {singleBaseline.foldersCount.toLocaleString()} folders
                  </div>
                </div>

                <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs">
                  <div className="text-[11px] text-[var(--color-text-secondary)]">
                    Live Windows free-space drift today
                  </div>
                  <div
                    className={`mt-0.5 text-sm font-semibold ${
                      liveFreeDriftSinceSingleBaseline === null
                        ? "text-[var(--color-text-secondary)]"
                        : liveFreeDriftSinceSingleBaseline < 0
                          ? "text-[var(--color-negative)]"
                          : liveFreeDriftSinceSingleBaseline > 0
                            ? "text-[var(--color-positive)]"
                            : "text-[var(--color-text-primary)]"
                    }`}
                  >
                    {liveFreeDriftSinceSingleBaseline !== null
                      ? formatSignedBytes(
                          liveFreeDriftSinceSingleBaseline,
                          unitSystem,
                        )
                      : "Unavailable"}
                  </div>
                  <div className="text-[10px] text-[var(--color-text-secondary)]">
                    Run a second scan to explain folder-level changes
                  </div>
                </div>
              </div>

              <div className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs">
                <span className="text-[var(--color-text-secondary)]">
                  Compare Snapshots requires at least 2 saved snapshots on this volume (1 currently saved).
                </span>

                <div className="flex flex-wrap items-center gap-2">
                  {unsavedScanId ? (
                    <Button
                      variant="primary"
                      size="sm"
                      disabled={isSavingSnapshot}
                      onClick={() =>
                        onSaveSnapshot(selectedVolume.volumeId, unsavedScanId, {
                          setAsBaseline: false,
                        })
                      }
                      icon={
                        <GitCompareArrows
                          className="h-3.5 w-3.5"
                          aria-hidden="true"
                        />
                      }
                    >
                      {isSavingSnapshot
                        ? "Saving…"
                        : "Save Latest Scan & Compare"}
                    </Button>
                  ) : null}

                  <Button
                    variant={unsavedScanId ? "secondary" : "primary"}
                    size="sm"
                    disabled={!canStartScan}
                    onClick={() => onStartScan(selectedVolume.volumeId)}
                    icon={
                      <RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />
                    }
                  >
                    Run Second Scan to Compare
                  </Button>
                </div>
              </div>
            </Card>
          ) : (
            /* State 2: Two or More Compatible Snapshots Exist */
            <div className="space-y-4">
              {/* Snapshot Pair Selector Card */}
              <Card className="space-y-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <GitCompareArrows
                      className="h-4 w-4 text-[var(--color-accent)]"
                      aria-hidden="true"
                    />
                    <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                      Compare Dated Snapshots
                    </h2>
                  </div>

                  <div className="flex flex-wrap items-center gap-2">
                    {unsavedScanId ? (
                      <Button
                        variant="secondary"
                        size="sm"
                        disabled={isSavingSnapshot}
                        onClick={() =>
                          onSaveSnapshot(selectedVolume.volumeId, unsavedScanId)
                        }
                        icon={
                          <BookmarkPlus
                            className="h-3.5 w-3.5"
                            aria-hidden="true"
                          />
                        }
                      >
                        Save Latest Scan
                      </Button>
                    ) : null}

                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={isComparing}
                      onClick={() =>
                        onResetComparisonPair(selectedVolume.volumeId)
                      }
                      icon={
                        <RotateCcw className="h-3.5 w-3.5" aria-hidden="true" />
                      }
                    >
                      Baseline → Latest
                    </Button>
                  </div>
                </div>

                <div className="grid grid-cols-1 gap-3 md:grid-cols-2">
                  <div className="space-y-1">
                    <label
                      htmlFor="detective-from-snapshot"
                      className="block text-[11px] font-medium text-[var(--color-text-secondary)]"
                    >
                      Baseline / Older Snapshot (From)
                    </label>
                    <select
                      id="detective-from-snapshot"
                      value={detectiveView?.fromSnapshotId ?? ""}
                      disabled={isComparing}
                      onChange={(e) => {
                        const nextFrom = e.target.value;
                        const curTo = detectiveView?.toSnapshotId ?? "";
                        if (nextFrom && curTo) {
                          onSelectComparisonPair(
                            selectedVolume.volumeId,
                            nextFrom,
                            curTo,
                          );
                        }
                      }}
                      className="h-8 w-full rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 text-xs text-[var(--color-text-primary)]"
                    >
                      {snapshots.map((snap) => (
                        <option key={snap.snapshotId} value={snap.snapshotId}>
                          {formatSnapshotOptionLabel(snap, unitSystem)}
                        </option>
                      ))}
                    </select>
                  </div>

                  <div className="space-y-1">
                    <label
                      htmlFor="detective-to-snapshot"
                      className="block text-[11px] font-medium text-[var(--color-text-secondary)]"
                    >
                      Target / Newer Snapshot (To)
                    </label>
                    <select
                      id="detective-to-snapshot"
                      value={detectiveView?.toSnapshotId ?? ""}
                      disabled={isComparing}
                      onChange={(e) => {
                        const nextTo = e.target.value;
                        const curFrom = detectiveView?.fromSnapshotId ?? "";
                        if (curFrom && nextTo) {
                          onSelectComparisonPair(
                            selectedVolume.volumeId,
                            curFrom,
                            nextTo,
                          );
                        }
                      }}
                      className="h-8 w-full rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-canvas)] px-2.5 text-xs text-[var(--color-text-primary)]"
                    >
                      {snapshots.map((snap) => (
                        <option key={snap.snapshotId} value={snap.snapshotId}>
                          {formatSnapshotOptionLabel(snap, unitSystem)}
                        </option>
                      ))}
                    </select>
                  </div>
                </div>
              </Card>

              {isComparing && !comparison ? (
                <div className="space-y-3">
                  <Skeleton className="h-[130px] w-full" />
                  <Skeleton className="h-[260px] w-full" />
                </div>
              ) : comparison ? (
                <>
                  <Card className="space-y-3">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                        Windows Free-Space &amp; Scan Reconciliation
                      </h2>
                      <span className="font-mono text-[11px] text-[var(--color-text-secondary)]">
                        {formatObservedDateTime(
                          comparison.fromSnapshot.capturedAt,
                        )}{" "}
                        →{" "}
                        {formatObservedDateTime(
                          comparison.toSnapshot.capturedAt,
                        )}
                      </span>
                    </div>
                    <DetectiveReconciliationCards
                      comparison={comparison}
                      unitSystem={unitSystem}
                    />
                  </Card>

                  <Card className="space-y-3">
                    <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                      Ranked Folder Changes &amp; Coverage Hotspots
                    </h2>
                    <DetectiveHotspotsPanel
                      comparison={comparison}
                      unitSystem={unitSystem}
                      onInspectFolder={(relPath) =>
                        onInspectFolder(selectedVolume.volumeId, relPath)
                      }
                    />
                  </Card>

                  {inspector ? (
                    <Card className="space-y-3">
                      <div className="flex flex-wrap items-center justify-between gap-2">
                        <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                          Folder &amp; File Evidence Inspector
                        </h2>
                        <Badge variant="neutral">Read-Only Diff</Badge>
                      </div>
                      <DetectiveDiffTable
                        inspector={inspector}
                        mountPoint={selectedVolume.mountPoint}
                        items={detectiveView?.inspectorItems ?? inspector.items}
                        windowOffset={
                          detectiveView?.inspectorWindowOffset ??
                          inspector.offset
                        }
                        sortField={
                          detectiveView?.inspectorSortField ?? "abs_delta_desc"
                        }
                        isLoading={isInspecting}
                        isLoadingMore={
                          detectiveView?.isLoadingMoreDiffRows ?? false
                        }
                        renamePolicyNote={
                          comparison.coverageSummary.renamePolicyNote
                        }
                        unitSystem={unitSystem}
                        onNavigateFolder={(relPath) =>
                          onInspectFolder(selectedVolume.volumeId, relPath)
                        }
                        onSortChange={(field) =>
                          onSortChange(selectedVolume.volumeId, field)
                        }
                        onLoadMore={() =>
                          onLoadMoreRows(selectedVolume.volumeId)
                        }
                        onOpenFileContextMenu={(x, y, file) => {
                          void openContextMenuForFile({
                            x,
                            y,
                            volumeId: selectedVolume.volumeId,
                            clickedFile: file,
                          });
                        }}
                      />
                    </Card>
                  ) : null}
                </>
              ) : null}
            </div>
          )}
        </>
      )}
    </div>
  );
}
