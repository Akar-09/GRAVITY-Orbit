import { useEffect, useMemo, useState } from "react";
import {
  ArrowUpRight,
  FileText,
  Filter,
  Folder,
  FolderOpen,
  Gamepad2,
  Info,
  LayoutGrid,
  Loader2,
  RefreshCw,
  Scan,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import { StorageTreemapChart } from "../components/charts/StorageTreemapChart";
import {
  detectGameFolderGuidance,
  FileOrFolderBadgeIcon,
  formatOrbitDriveTitle,
  OrbitDrivePicker,
} from "../components/orbit/OrbitVisuals";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import { Skeleton } from "../components/ui/Skeleton";
import {
  buildVolumeScanKey,
  joinWinPath,
  type ManualFileSelectionItem,
  normalizeWinPathKey,
  useManualDeleteStore,
} from "../features/cleanup/manualDeleteStore";
import { ExplorerBreadcrumbs } from "../features/explorer/ExplorerBreadcrumbs";
import { FileCategoryFilterBar } from "../features/explorer/FileCategoryFilterBar";
import { useExplorerStore } from "../features/explorer/explorerStore";
import { StorageExplorerTable } from "../features/explorer/StorageExplorerTable";
import { SkippedPathsDisclosure } from "../features/scanner/SkippedPathsDisclosure";
import { useEffectiveReducedMotion } from "../features/settings/useReducedMotion";
import {
  formatBytes,
  formatBytesCompact,
  formatExactBytes,
} from "../services/format/bytes";
import type { VolumeInfo } from "../types/drive";
import { FILE_CATEGORY_META, type FileCategory } from "../types/explorer";
import type { GravityIpcError } from "../types/ipc";
import type { ScanProgressEvent, ScanSummary } from "../types/scan";
import type { UserSettings } from "../types/settings";

export interface StorageExplorerPageProps {
  readonly volumes?: readonly VolumeInfo[] | undefined;
  readonly selectedVolume: VolumeInfo | null;
  readonly activeScan: ScanProgressEvent | null;
  readonly usableScanSummary: ScanSummary | null;
  readonly lastScanAttempt: ScanSummary | null;
  readonly isLoadingScanSummary: boolean;
  readonly isStartingScan: boolean;
  readonly isCancellingScan: boolean;
  readonly isCleanupScanRunning?: boolean | undefined;
  readonly scanError: GravityIpcError | null;
  readonly settings: UserSettings;
  readonly onSelectVolume?: ((volumeId: string) => void) | undefined;
  readonly onStartScan: (volumeId: string) => void;
  readonly onCancelScan: () => void;
  readonly isScanSavedAsSnapshot?: boolean | undefined;
  readonly hasVolumeBaseline?: boolean | undefined;
  readonly isSavingSnapshot?: boolean | undefined;
  readonly skippedSnapshotNotice?: string | null | undefined;
  readonly onSaveSnapshot?: (() => void) | undefined;
}

export function StorageExplorerPage({
  volumes = [],
  selectedVolume,
  activeScan,
  usableScanSummary,
  isStartingScan,
  isCancellingScan,
  isCleanupScanRunning = false,
  scanError,
  settings,
  onSelectVolume,
  onStartScan,
  onCancelScan,
  isScanSavedAsSnapshot = false,
  hasVolumeBaseline = false,
  isSavingSnapshot = false,
  skippedSnapshotNotice = null,
  onSaveSnapshot,
}: StorageExplorerPageProps) {
  const unitSystem = settings.unitSystem;
  const reducedMotion = useEffectiveReducedMotion(settings.motionPreference);
  const cap = selectedVolume?.capacity ?? null;
  const [showInlineMap, setShowInlineMap] = useState(false);

  const viewsByVolume = useExplorerStore((s) => s.viewsByVolume);
  const largestFilesByVolume = useExplorerStore((s) => s.largestFilesByVolume);
  const browseModeByVolume = useExplorerStore((s) => s.browseModeByVolume);
  const setBrowseMode = useExplorerStore((s) => s.setBrowseMode);
  const loadLargestFiles = useExplorerStore((s) => s.loadLargestFiles);
  const openDirectoryAndReveal = useExplorerStore(
    (s) => s.openDirectoryAndReveal,
  );
  const showInExplorer = useExplorerStore((s) => s.showInExplorer);
  const syncVolumeScan = useExplorerStore((s) => s.syncVolumeScan);
  const navigateToDir = useExplorerStore((s) => s.navigateToDir);
  const setCategoryFilter = useExplorerStore((s) => s.setCategoryFilter);
  const setSort = useExplorerStore((s) => s.setSort);
  const revealItemInTable = useExplorerStore((s) => s.revealItemInTable);
  const showMapAggregateNotice = useExplorerStore(
    (s) => s.showMapAggregateNotice,
  );
  const loadMoreItems = useExplorerStore((s) => s.loadMoreItems);
  const loadEarlierItems = useExplorerStore((s) => s.loadEarlierItems);
  const setHighlightedKey = useExplorerStore((s) => s.setHighlightedKey);

  const selectedFilesByVolume = useManualDeleteStore(
    (s) => s.selectedByVolume,
  );
  const deletedByVolumeScan = useManualDeleteStore(
    (s) => s.deletedByVolumeScan,
  );
  const toggleFileSelection = useManualDeleteStore(
    (s) => s.toggleFileSelection,
  );
  const selectSingleFile = useManualDeleteStore((s) => s.selectSingleFile);
  const selectFileRange = useManualDeleteStore((s) => s.selectFileRange);
  const clearVolumeSelection = useManualDeleteStore(
    (s) => s.clearVolumeSelection,
  );
  const openContextMenuForFile = useManualDeleteStore(
    (s) => s.openContextMenuForFile,
  );
  const openConfirmationForSelectedFiles = useManualDeleteStore(
    (s) => s.openConfirmationForSelectedFiles,
  );

  const volumeId = selectedVolume?.volumeId ?? null;
  const scanId = usableScanSummary?.scanId ?? null;
  const hasNestedTree = Boolean(usableScanSummary?.hasNestedTree);
  const browseMode =
    volumeId !== null ? (browseModeByVolume[volumeId] ?? "folders") : "folders";

  useEffect(() => {
    if (volumeId !== null && scanId !== null) {
      void syncVolumeScan(volumeId, scanId, hasNestedTree);
    }
  }, [volumeId, scanId, hasNestedTree, syncVolumeScan]);

  const largestView =
    volumeId !== null ? largestFilesByVolume[volumeId] : undefined;

  useEffect(() => {
    if (
      browseMode === "largest_files" &&
      volumeId !== null &&
      scanId !== null &&
      hasNestedTree &&
      largestView?.scanId !== scanId &&
      !largestView?.isLoading
    ) {
      void loadLargestFiles(volumeId, scanId, null, 200);
    }
  }, [
    browseMode,
    volumeId,
    scanId,
    hasNestedTree,
    largestView?.scanId,
    largestView?.isLoading,
    loadLargestFiles,
  ]);

  const currentView =
    volumeId !== null &&
    scanId !== null &&
    viewsByVolume[volumeId]?.scanId === scanId
      ? viewsByVolume[volumeId]
      : undefined;

  const listing = currentView?.listing ?? null;
  const isExplorerLoading = currentView?.isLoading ?? false;
  const explorerError = currentView?.error ?? null;

  const deletedForActiveScan = useMemo(
    () =>
      volumeId !== null && scanId !== null
        ? (deletedByVolumeScan[buildVolumeScanKey(volumeId, scanId)] ?? {})
        : {},
    [deletedByVolumeScan, scanId, volumeId],
  );
  const selectedFilesForVolume = useMemo(
    () => (volumeId !== null ? (selectedFilesByVolume[volumeId] ?? {}) : {}),
    [selectedFilesByVolume, volumeId],
  );
  const selectedFilesList = useMemo(
    () => Object.values(selectedFilesForVolume),
    [selectedFilesForVolume],
  );
  const selectedTotalBytes = useMemo(
    () => selectedFilesList.reduce((acc, f) => acc + f.estimatedBytes, 0),
    [selectedFilesList],
  );

  const visibleTableItems = useMemo(
    () =>
      listing !== null
        ? (currentView?.items ?? listing.items).filter((row) => {
            if (row.kind !== "file") {
              return true;
            }
            const fullKey = normalizeWinPathKey(
              joinWinPath(listing.currentPath, row.name),
            );
            return !deletedForActiveScan[fullKey];
          })
        : [],
    [currentView?.items, deletedForActiveScan, listing],
  );

  const visibleTreemapTiles = useMemo(
    () =>
      listing !== null
        ? listing.treemapTiles.filter((tile) => {
            if (tile.kind !== "file" || tile.isMapOnlyAggregate) {
              return true;
            }
            const fullKey = normalizeWinPathKey(
              joinWinPath(listing.currentPath, tile.name),
            );
            return !deletedForActiveScan[fullKey];
          })
        : [],
    [deletedForActiveScan, listing],
  );

  const visibleLargestFiles = useMemo(
    () =>
      (largestView?.items ?? []).filter(
        (item) => !deletedForActiveScan[normalizeWinPathKey(item.path)],
      ),
    [deletedForActiveScan, largestView?.items],
  );

  // Support Alt+ArrowUp anywhere on Files to ascend to parent folder
  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      if (
        ev.defaultPrevented ||
        isExplorerLoading ||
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
        scanId !== null &&
        listing?.parentDirId !== null &&
        listing?.parentDirId !== undefined
      ) {
        ev.preventDefault();
        void navigateToDir(volumeId, scanId, listing.parentDirId);
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [volumeId, scanId, isExplorerLoading, listing?.parentDirId, navigateToDir]);

  const isVolumeReadableForScan =
    selectedVolume !== null &&
    (selectedVolume.status === "ready" ||
      selectedVolume.unavailableReason === "unreliable_volume_total");
  const isScanningThisVolume =
    selectedVolume !== null &&
    activeScan !== null &&
    activeScan.volumeId === selectedVolume.volumeId &&
    (activeScan.status === "running" || activeScan.status === "cancelling");
  const canStartScan =
    isVolumeReadableForScan &&
    activeScan === null &&
    !isStartingScan &&
    !isCancellingScan &&
    !isCleanupScanRunning;

  const gameGuidance = useMemo(() => {
    if (!listing) return null;
    const directFiles = visibleTableItems
      .filter((r) => r.kind === "file")
      .map((r) => r.name);
    return detectGameFolderGuidance(listing.currentPath, directFiles);
  }, [listing, visibleTableItems]);

  const selectionGameWarning = useMemo(() => {
    for (const file of selectedFilesList) {
      const parentIdx = Math.max(
        file.path.lastIndexOf("\\"),
        file.path.lastIndexOf("/"),
      );
      const parentDir = parentIdx > 0 ? file.path.slice(0, parentIdx) : file.path;
      const g = detectGameFolderGuidance(parentDir);
      if (g) {
        return g.deleteBreakWarning;
      }
    }
    return gameGuidance ? gameGuidance.deleteBreakWarning : null;
  }, [gameGuidance, selectedFilesList]);

  // Largest direct file in the current folder for the folder detail pane (`games.png`)
  const largestDirectFileInDir = useMemo(() => {
    if (!listing) return null;
    let best: { name: string; key: string; bytes: number; path: string } | null =
      null;
    for (const row of visibleTableItems) {
      if (row.kind === "file" && (row.allocatedBytes ?? 0) > (best?.bytes ?? 0)) {
        best = {
          name: row.name,
          key: row.key,
          bytes: row.allocatedBytes ?? 0,
          path: joinWinPath(listing.currentPath, row.name),
        };
      }
    }
    return best;
  }, [listing, visibleTableItems]);

  const currentFolderDisplayName = useMemo(() => {
    if (!listing) {
      return selectedVolume ? formatOrbitDriveTitle(selectedVolume) : "Drive";
    }
    if (listing.currentDirId === 0) {
      return selectedVolume
        ? formatOrbitDriveTitle(selectedVolume)
        : listing.currentPath;
    }
    const lastSeg = listing.breadcrumbs[listing.breadcrumbs.length - 1];
    return lastSeg?.name ?? listing.currentPath;
  }, [listing, selectedVolume]);

  const projectedFreeBytes =
    cap !== null
      ? Math.min(cap.totalBytes, cap.freeBytes + selectedTotalBytes)
      : null;

  const freeNowPct =
    cap && cap.totalBytes > 0 ? (cap.freeBytes / cap.totalBytes) * 100 : 0;
  const gainPct =
    cap && cap.totalBytes > 0
      ? Math.min(
          100 - freeNowPct,
          (selectedTotalBytes / cap.totalBytes) * 100,
        )
      : 0;

  return (
    <div className="space-y-5">
      {/* Page Header matching games.png & game.png */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3.5">
          <h1 className="text-xl font-semibold tracking-tight text-[var(--color-text-primary)]">
            Files
          </h1>
          {onSelectVolume && volumes.length > 0 ? (
            <OrbitDrivePicker
              volumes={volumes}
              selectedVolume={selectedVolume}
              unitSystem={unitSystem}
              onSelectVolume={onSelectVolume}
            />
          ) : selectedVolume ? (
            <span className="rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--color-text-primary)]">
              {formatOrbitDriveTitle(selectedVolume)}
            </span>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {volumeId !== null && hasNestedTree ? (
            <div
              role="group"
              aria-label="Files browse mode"
              className="inline-flex rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] p-0.5 text-xs"
            >
              <button
                type="button"
                aria-pressed={browseMode === "folders"}
                onClick={() => setBrowseMode(volumeId, "folders")}
                className={`cursor-pointer rounded-lg px-2.5 py-1.5 font-medium transition-colors ${
                  browseMode === "folders"
                    ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                    : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                Folders
              </button>
              <button
                type="button"
                aria-pressed={browseMode === "largest_files"}
                onClick={() => setBrowseMode(volumeId, "largest_files")}
                className={`cursor-pointer rounded-lg px-2.5 py-1.5 font-medium transition-colors ${
                  browseMode === "largest_files"
                    ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                    : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                Largest files
              </button>
            </div>
          ) : null}

          {hasNestedTree && browseMode === "folders" ? (
            <Button
              variant="secondary"
              size="md"
              aria-pressed={showInlineMap}
              onClick={() => setShowInlineMap((prev) => !prev)}
              icon={<LayoutGrid className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Size map
            </Button>
          ) : null}

          {onSaveSnapshot &&
          usableScanSummary?.hasNestedTree &&
          !isScanSavedAsSnapshot ? (
            <Button
              variant="secondary"
              size="md"
              disabled={isSavingSnapshot}
              onClick={onSaveSnapshot}
            >
              {isSavingSnapshot
                ? "Saving…"
                : hasVolumeBaseline
                  ? "Save scan"
                  : "Save as Baseline"}
            </Button>
          ) : null}

          {isScanningThisVolume ? (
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
              {usableScanSummary ? "Scan drive" : "Analyze Storage"}
            </Button>
          )}
        </div>
      </div>

      {scanError ? (
        <ErrorBanner
          title="Scan could not run"
          message={scanError.message}
          details={scanError.details}
        />
      ) : null}

      {skippedSnapshotNotice ? (
        <div
          role="status"
          className="rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-3.5 py-2 text-xs text-[var(--color-text-secondary)]"
        >
          {skippedSnapshotNotice}
        </div>
      ) : null}

      {isScanningThisVolume && activeScan ? (
        <Card className="flex flex-wrap items-center justify-between gap-3 py-3 text-xs">
          <div className="flex items-center gap-2.5">
            <Loader2
              className="h-4 w-4 animate-spin text-[var(--color-accent-text)]"
              aria-hidden="true"
            />
            <span className="font-medium text-[var(--color-text-primary)]">
              Scanning {activeScan.mountPoint}…
            </span>
            <span className="text-[var(--color-text-secondary)] tabular-nums">
              {activeScan.filesCount.toLocaleString()} files ·{" "}
              {activeScan.foldersCount.toLocaleString()} folders ·{" "}
              {formatBytes(activeScan.scannedAllocatedBytes, unitSystem)}
            </span>
          </div>
        </Card>
      ) : null}

      {/* Unscanned drive state */}
      {selectedVolume && !usableScanSummary && !isScanningThisVolume ? (
        <Card className="flex flex-col items-center justify-center gap-3 py-12 text-center">
          <Folder
            className="h-8 w-8 text-[var(--color-accent-text)]"
            aria-hidden="true"
          />
          <div className="space-y-1">
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Scan {formatOrbitDriveTitle(selectedVolume)} to browse folders and
              files
            </h2>
            <p className="max-w-md text-xs text-[var(--color-text-secondary)]">
              Scanning is strictly read-only and lets you explore folders, filter
              by file type, inspect sizes, or select files to remove.
            </p>
          </div>
          <Button
            variant="primary"
            size="lg"
            disabled={!canStartScan}
            onClick={() => onStartScan(selectedVolume.volumeId)}
            icon={<Scan className="h-4 w-4" aria-hidden="true" />}
          >
            Analyze Storage
          </Button>
        </Card>
      ) : null}

      {/* Main Master-Detail Workspace (games.png & game.png) */}
      {selectedVolume && usableScanSummary ? (
        usableScanSummary.hasNestedTree ? (
          <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-12">
            {/* Left Column (~66%): Breadcrumbs, Filters, Game Banner, Table / Largest Files / Optional Map */}
            <Card className="space-y-4 lg:col-span-8">
              {explorerError ? (
                <ErrorBanner
                  title="Could not load folder contents"
                  message={explorerError.message}
                  details={explorerError.details}
                  onRetry={
                    volumeId !== null && scanId !== null
                      ? () => {
                          const retryDirId =
                            listing?.currentDirId ??
                            currentView?.currentDirId ??
                            0;
                          void navigateToDir(volumeId, scanId, retryDirId);
                        }
                      : undefined
                  }
                />
              ) : null}

              {browseMode === "largest_files" ? (
                <div className="space-y-3.5">
                  <div className="flex flex-wrap items-center justify-between gap-2">
                    <div>
                      <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                        Largest files on {formatOrbitDriveTitle(selectedVolume)}
                      </h2>
                      <p className="text-xs text-[var(--color-text-secondary)]">
                        Top individual files across all scanned folders, sorted
                        largest first.
                      </p>
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5">
                      {(
                        [
                          null,
                          "videos",
                          "apps_and_libraries",
                          "archives",
                          "disk_and_vm_images",
                        ] as readonly (FileCategory | null)[]
                      ).map((cat) => {
                        const active =
                          (largestView?.categoryFilter ?? null) === cat;
                        return (
                          <button
                            key={cat ?? "all"}
                            type="button"
                            aria-pressed={active}
                            onClick={() => {
                              if (volumeId !== null && scanId !== null) {
                                void loadLargestFiles(
                                  volumeId,
                                  scanId,
                                  cat,
                                  200,
                                );
                              }
                            }}
                            className={`cursor-pointer rounded-full border px-2.5 py-1 text-[11px] font-medium transition-colors ${
                              active
                                ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                                : "border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                            }`}
                          >
                            {cat === null
                              ? "All types"
                              : FILE_CATEGORY_META[cat].shortLabel}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {largestView?.isLoading ? (
                    <div className="space-y-2">
                      <Skeleton className="h-12 w-full" />
                      <Skeleton className="h-12 w-full" />
                      <Skeleton className="h-12 w-full" />
                    </div>
                  ) : visibleLargestFiles.length === 0 ? (
                    <div className="py-8 text-center text-xs text-[var(--color-text-secondary)]">
                      No matching files in this category.
                    </div>
                  ) : (
                    <div className="max-h-[520px] divide-y divide-[var(--color-border-subtle)] overflow-y-auto rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
                      {visibleLargestFiles.map((item) => {
                        const fTarget: ManualFileSelectionItem = {
                          path: item.path,
                          name: item.name,
                          estimatedBytes: item.allocatedBytes,
                        };
                        const fKey = normalizeWinPathKey(item.path);
                        const isChecked = Boolean(selectedFilesForVolume[fKey]);
                        const itemGame = detectGameFolderGuidance(
                          item.parentPath,
                        );
                        return (
                          <div
                            key={item.path}
                            onContextMenu={(ev) => {
                              if (volumeId === null) return;
                              ev.preventDefault();
                              void openContextMenuForFile({
                                x: ev.clientX,
                                y: ev.clientY,
                                volumeId,
                                clickedFile: fTarget,
                              });
                            }}
                            className={`flex items-center justify-between gap-3 px-3.5 py-2.5 text-xs transition-colors ${
                              isChecked
                                ? "bg-[var(--color-accent-soft)]"
                                : "hover:bg-[var(--color-bg-elevated)]/70"
                            }`}
                          >
                            <div className="flex min-w-0 items-center gap-3">
                              <input
                                type="checkbox"
                                checked={isChecked}
                                onChange={() => {
                                  if (volumeId !== null) {
                                    toggleFileSelection(volumeId, fTarget);
                                  }
                                }}
                                aria-label={`Select ${item.name} (${item.path})`}
                                className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--color-accent)]"
                              />
                              <FileOrFolderBadgeIcon
                                isDirectory={false}
                                name={item.name}
                                category={item.category}
                                isGameContext={Boolean(itemGame)}
                              />
                              <div className="min-w-0">
                                <div className="truncate font-semibold text-[var(--color-text-primary)]">
                                  {item.name}
                                </div>
                                <div className="selectable truncate font-mono text-[11px] text-[var(--color-text-secondary)]">
                                  {item.parentPath}
                                </div>
                              </div>
                            </div>

                            <div className="flex shrink-0 items-center gap-2.5">
                              <button
                                type="button"
                                title="Open containing folder in Files"
                                onClick={() => {
                                  if (volumeId !== null && scanId !== null) {
                                    void openDirectoryAndReveal(
                                      volumeId,
                                      scanId,
                                      item.parentDirId,
                                      item.key,
                                    );
                                  }
                                }}
                                className="cursor-pointer rounded-md border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-2 py-1 text-[11px] text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                              >
                                Folder
                              </button>
                              <span className="min-w-[74px] text-right font-semibold text-[var(--color-text-primary)] tabular-nums">
                                {formatBytes(item.allocatedBytes, unitSystem)}
                              </span>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  )}
                </div>
              ) : !listing && !explorerError ? (
                <div className="space-y-3">
                  <Skeleton className="h-10 w-full" />
                  <Skeleton className="h-12 w-full" />
                  <Skeleton className="h-[340px] w-full" />
                </div>
              ) : listing && volumeId !== null && scanId !== null ? (
                <div className="space-y-3.5">
                  <ExplorerBreadcrumbs
                    breadcrumbs={listing.breadcrumbs}
                    currentDirId={listing.currentDirId}
                    parentDirId={listing.parentDirId}
                    dirTotalAllocatedBytes={listing.dirTotalAllocatedBytes}
                    dirTotalLogicalBytes={listing.dirTotalLogicalBytes}
                    dirTotalFilesCount={listing.dirTotalFilesCount}
                    dirTotalFoldersCount={listing.dirTotalFoldersCount}
                    isLoading={isExplorerLoading}
                    unitSystem={unitSystem}
                    onNavigateDir={(dirId: number) => {
                      void navigateToDir(volumeId, scanId, dirId);
                    }}
                  />

                  {/* Contextual Game Launcher Uninstall Guidance (game.png: "To uninstall Call of Duty, use the Xbox app.") */}
                  {gameGuidance ? (
                    <div
                      role="note"
                      className="flex items-center gap-2.5 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3.5 py-2.5 text-xs font-medium text-[var(--color-warning)]"
                    >
                      <TriangleAlert
                        className="h-4 w-4 shrink-0"
                        aria-hidden="true"
                      />
                      <span>{gameGuidance.uninstallBanner}</span>
                    </div>
                  ) : null}

                  <FileCategoryFilterBar
                    categories={listing.categoryBreakdown}
                    activeCategory={currentView?.categoryFilter ?? null}
                    totalFilesCount={listing.dirTotalFilesCount}
                    filteredAllocatedBytes={listing.filteredAllocatedBytes}
                    filteredFilesCount={listing.filteredFilesCount}
                    isLoading={isExplorerLoading}
                    unitSystem={unitSystem}
                    onSelectCategory={(cat) => {
                      void setCategoryFilter(volumeId, scanId, cat);
                    }}
                  />

                  {showInlineMap ? (
                    <StorageTreemapChart
                      currentPath={listing.currentPath}
                      tiles={visibleTreemapTiles}
                      totalBytes={listing.filteredAllocatedBytes}
                      highlightedKey={currentView?.highlightedKey ?? null}
                      mapNotice={currentView?.mapNotice ?? null}
                      unitSystem={unitSystem}
                      reducedMotion={reducedMotion}
                      onOpenDirectory={(dirId) => {
                        void navigateToDir(volumeId, scanId, dirId);
                      }}
                      onRevealItem={(key) => {
                        void revealItemInTable(volumeId, scanId, key);
                      }}
                      onSelectMapAggregate={(tileName) => {
                        showMapAggregateNotice(volumeId, tileName);
                      }}
                      onOpenFileContextMenu={(x, y, file) => {
                        void openContextMenuForFile({
                          x,
                          y,
                          volumeId,
                          clickedFile: file,
                        });
                      }}
                    />
                  ) : null}

                  <StorageExplorerTable
                    currentDirId={listing.currentDirId}
                    currentPath={listing.currentPath}
                    windowOffset={currentView?.windowOffset ?? listing.offset}
                    items={visibleTableItems}
                    totalMeasuredItems={listing.totalMeasuredItems}
                    totalSkippedItems={listing.totalSkippedItems}
                    dirTotalAllocatedBytes={listing.filteredAllocatedBytes}
                    parentDirId={listing.parentDirId}
                    sortField={currentView?.sortField ?? "estimated_bytes"}
                    sortDirection={currentView?.sortDirection ?? "desc"}
                    highlightedKey={currentView?.highlightedKey ?? null}
                    revealRequest={currentView?.revealRequest ?? null}
                    isLoading={isExplorerLoading}
                    isLoadingMore={currentView?.isLoadingMore ?? false}
                    isLoadingEarlier={currentView?.isLoadingEarlier ?? false}
                    unitSystem={unitSystem}
                    isGameFolder={Boolean(gameGuidance)}
                    selectedFilesByKey={selectedFilesForVolume}
                    onOpenDirectory={(dirId) => {
                      void navigateToDir(volumeId, scanId, dirId);
                    }}
                    onSortChange={(field) => {
                      void setSort(volumeId, scanId, field);
                    }}
                    onHighlightKey={(key) => {
                      setHighlightedKey(volumeId, key);
                    }}
                    onLoadMore={() => {
                      void loadMoreItems(volumeId, scanId);
                    }}
                    onLoadEarlier={() => {
                      void loadEarlierItems(volumeId, scanId);
                    }}
                    onToggleFileSelection={(file) => {
                      toggleFileSelection(volumeId, file);
                    }}
                    onSelectFileRange={(visibleFiles, targetFile) => {
                      selectFileRange(volumeId, visibleFiles, targetFile);
                    }}
                    onClearFileSelection={() => {
                      clearVolumeSelection(volumeId);
                    }}
                    onRequestDeleteSelectedFiles={() => {
                      void openConfirmationForSelectedFiles(volumeId);
                    }}
                    onOpenFileContextMenu={(x, y, file) => {
                      void openContextMenuForFile({
                        x,
                        y,
                        volumeId,
                        clickedFile: file,
                      });
                    }}
                  />
                </div>
              ) : null}
            </Card>

            {/* Right Column (~34%): Sticky Detail Pane (games.png & game.png) */}
            <aside
              aria-label="Folder and selection details"
              className="lg:sticky lg:top-4 lg:col-span-4"
            >
              <Card className="space-y-4">
                {selectedFilesList.length > 0 && volumeId !== null ? (
                  <>
                    <div className="flex items-start justify-between gap-2.5">
                      <div className="flex min-w-0 items-center gap-3">
                        <span
                          aria-hidden="true"
                          className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
                        >
                          {selectionGameWarning ? (
                            <Gamepad2 className="h-5 w-5" />
                          ) : (
                            <FileText className="h-5 w-5" />
                          )}
                        </span>
                        <div className="min-w-0">
                          <h2 className="truncate text-[15px] font-semibold text-[var(--color-text-primary)]">
                            {selectedFilesList.length === 1
                              ? selectedFilesList[0]!.name
                              : `${selectedFilesList.length.toLocaleString()} files selected`}
                          </h2>
                          <div className="selectable truncate font-mono text-[11px] text-[var(--color-text-secondary)]">
                            {selectedFilesList.length === 1
                              ? selectedFilesList[0]!.path
                              : `${formatOrbitDriveTitle(selectedVolume)} · multiple paths`}
                          </div>
                        </div>
                      </div>

                      <button
                        type="button"
                        onClick={() => clearVolumeSelection(volumeId)}
                        className="shrink-0 cursor-pointer text-xs font-medium text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      >
                        Clear
                      </button>
                    </div>

                    {selectedFilesList.length > 1 ? (
                      <div className="max-h-28 overflow-y-auto rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 py-2 text-[11px]">
                        {selectedFilesList.slice(0, 12).map((f) => (
                          <div
                            key={f.path}
                            className="selectable truncate py-0.5 font-mono text-[var(--color-text-secondary)]"
                          >
                            {f.path}
                          </div>
                        ))}
                        {selectedFilesList.length > 12 ? (
                          <div className="pt-1 text-[var(--color-text-muted)]">
                            +{(selectedFilesList.length - 12).toLocaleString()}{" "}
                            more selected…
                          </div>
                        ) : null}
                      </div>
                    ) : null}

                    <div>
                      <div className="text-xs text-[var(--color-text-secondary)]">
                        Estimated size
                      </div>
                      <div className="mt-0.5 text-[28px] leading-tight font-bold text-[var(--color-text-primary)] tabular-nums">
                        {formatBytesCompact(selectedTotalBytes, unitSystem)}
                      </div>
                    </div>

                    {/* Free now vs. Estimated free space after removal */}
                    {cap ? (
                      <div className="space-y-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3.5 text-xs tabular-nums">
                        <div className="flex items-center justify-between">
                          <span className="text-[var(--color-text-secondary)]">
                            Free now
                          </span>
                          <span className="font-semibold text-[var(--color-text-primary)]">
                            {formatBytesCompact(cap.freeBytes, unitSystem)}
                          </span>
                        </div>

                        <div className="flex h-2 w-full overflow-hidden rounded-full bg-[var(--color-bg-elevated)]">
                          <div
                            style={{ width: `${freeNowPct}%` }}
                            className="h-full bg-[var(--color-accent)]"
                          />
                          <div
                            style={{ width: `${gainPct}%` }}
                            className="h-full bg-[var(--color-cleanup-accent)]"
                          />
                        </div>

                        <div className="flex items-center justify-between">
                          <span className="text-[var(--color-text-secondary)]">
                            After deletion (estimated)
                          </span>
                          <span className="font-semibold text-[var(--color-cleanup-accent)]">
                            {"\u2248 "}
                            {formatBytesCompact(
                              projectedFreeBytes ?? cap.freeBytes,
                              unitSystem,
                            )}
                          </span>
                        </div>
                      </div>
                    ) : null}

                    {selectionGameWarning ? (
                      <div
                        role="note"
                        className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3 py-2.5 text-xs font-medium text-[var(--color-warning)]"
                      >
                        <TriangleAlert
                          className="mt-0.5 h-4 w-4 shrink-0"
                          aria-hidden="true"
                        />
                        <span>{selectionGameWarning}</span>
                      </div>
                    ) : null}

                    {/* Action stays visible without scrolling (lilac trigger; red is reserved for final confirm dialog) */}
                    <div className="space-y-2">
                      <Button
                        variant="primary"
                        size="lg"
                        onClick={() => {
                          void openConfirmationForSelectedFiles(volumeId);
                        }}
                        icon={
                          <Trash2 className="h-4 w-4" aria-hidden="true" />
                        }
                        className="w-full"
                      >
                        Delete permanently…
                      </Button>

                      {selectedFilesList.length === 1 ? (
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => {
                            void showInExplorer(
                              volumeId,
                              selectedFilesList[0]!.path,
                              true,
                            );
                          }}
                          icon={
                            <FolderOpen
                              className="h-3.5 w-3.5"
                              aria-hidden="true"
                            />
                          }
                          className="w-full"
                        >
                          Show in Explorer
                        </Button>
                      ) : null}
                    </div>
                  </>
                ) : (
                  /* Current Folder Summary Pane (games.png) */
                  <>
                    <div className="space-y-2.5">
                      <FileOrFolderBadgeIcon
                        isDirectory={true}
                        name={currentFolderDisplayName}
                        category={null}
                        isGameContext={Boolean(gameGuidance)}
                      />
                      <div>
                        <h2 className="truncate text-[16px] font-semibold text-[var(--color-text-primary)]">
                          {currentFolderDisplayName}
                        </h2>
                        {listing ? (
                          <div className="selectable mt-0.5 break-all font-mono text-[11px] text-[var(--color-text-secondary)]">
                            {listing.currentPath}
                          </div>
                        ) : null}
                      </div>
                    </div>

                    <div>
                      <div className="text-xs text-[var(--color-text-secondary)]">
                        Estimated size
                      </div>
                      <div className="mt-0.5 text-[28px] leading-tight font-bold text-[var(--color-accent-text)] tabular-nums">
                        {formatBytesCompact(
                          listing?.dirTotalAllocatedBytes ??
                            usableScanSummary.scannedAllocatedBytes,
                          unitSystem,
                        )}
                      </div>
                      <div className="mt-0.5 text-xs text-[var(--color-text-secondary)] tabular-nums">
                        {(
                          listing?.dirTotalFilesCount ??
                          usableScanSummary.filesCount
                        ).toLocaleString()}{" "}
                        files
                        {listing && listing.dirTotalFoldersCount > 0
                          ? ` · ${listing.dirTotalFoldersCount.toLocaleString()} subfolders`
                          : ""}
                      </div>
                    </div>

                    {cap && cap.totalBytes > 0 && listing ? (
                      <div className="space-y-1.5">
                        <div className="h-2 w-full overflow-hidden rounded-full bg-[var(--color-bg-elevated)]">
                          <div
                            style={{
                              width: `${Math.min(
                                100,
                                Math.max(
                                  1.5,
                                  (listing.dirTotalAllocatedBytes /
                                    cap.totalBytes) *
                                    100,
                                ),
                              )}%`,
                            }}
                            className="h-full rounded-full bg-[var(--color-accent)]"
                          />
                        </div>
                        <div className="flex items-center justify-between text-xs text-[var(--color-text-secondary)] tabular-nums">
                          <span>
                            {Math.round(
                              (listing.dirTotalAllocatedBytes /
                                cap.totalBytes) *
                                100,
                            )}
                            % of{" "}
                            {selectedVolume.driveLetter
                              ? `${selectedVolume.driveLetter}:`
                              : selectedVolume.mountPoint}{" "}
                            (estimated)
                          </span>
                          <span>
                            {formatBytesCompact(cap.freeBytes, unitSystem)} free
                            now
                          </span>
                        </div>
                      </div>
                    ) : null}

                    {largestDirectFileInDir && volumeId !== null ? (
                      <div className="border-t border-[var(--color-border-subtle)] pt-3">
                        <div className="text-[11px] text-[var(--color-text-secondary)]">
                          Largest file in this folder
                        </div>
                        <button
                          type="button"
                          onClick={() => {
                            selectSingleFile(volumeId, {
                              path: largestDirectFileInDir.path,
                              name: largestDirectFileInDir.name,
                              estimatedBytes: largestDirectFileInDir.bytes,
                            });
                            if (scanId !== null) {
                              void revealItemInTable(
                                volumeId,
                                scanId,
                                largestDirectFileInDir.key,
                              );
                            }
                          }}
                          className="mt-1 inline-flex max-w-full cursor-pointer items-center gap-1 text-left text-xs font-semibold text-[var(--color-accent-text)] hover:underline"
                        >
                          <span className="truncate">
                            {largestDirectFileInDir.name}
                          </span>
                          <ArrowUpRight
                            className="h-3.5 w-3.5 shrink-0"
                            aria-hidden="true"
                          />
                        </button>
                        <div className="mt-0.5 text-xs text-[var(--color-text-secondary)] tabular-nums">
                          {formatBytesCompact(
                            largestDirectFileInDir.bytes,
                            unitSystem,
                          )}
                        </div>
                      </div>
                    ) : null}

                    {listing ? (
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => {
                          void showInExplorer(
                            volumeId,
                            listing.currentPath,
                            false,
                          );
                        }}
                        icon={
                          <FolderOpen
                            className="h-3.5 w-3.5"
                            aria-hidden="true"
                          />
                        }
                        className="w-full"
                      >
                        Show in Explorer
                      </Button>
                    ) : null}
                  </>
                )}
              </Card>
            </aside>
          </div>
        ) : (
          /* Older Saved Phase 02 Summary-Only Fallback */
          <Card className="space-y-3.5">
            <div
              role="status"
              className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] p-3.5 text-xs"
            >
              <div className="flex max-w-3xl items-start gap-2.5">
                <Info
                  className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
                  aria-hidden="true"
                />
                <div className="space-y-1">
                  <p className="font-semibold text-[var(--color-text-primary)]">
                    Saved scan includes top-level summary only
                  </p>
                  <p className="leading-relaxed text-[var(--color-text-secondary)]">
                    Run{" "}
                    <strong className="text-[var(--color-text-primary)]">
                      Re-analyze Storage
                    </strong>{" "}
                    once to index nested subfolders, individual files, and
                    file-type breakdowns for interactive drill-down.
                  </p>
                </div>
              </div>

              <Button
                variant="primary"
                size="sm"
                disabled={!canStartScan}
                onClick={() => onStartScan(selectedVolume.volumeId)}
                icon={<RefreshCw className="h-3.5 w-3.5" aria-hidden="true" />}
              >
                Re-analyze Storage
              </Button>
            </div>

            <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs text-[var(--color-text-secondary)]">
              <span className="inline-flex items-center gap-1.5">
                <Filter className="h-3.5 w-3.5 opacity-60" aria-hidden="true" />
                File-type filtering unavailable for summary-only scans
              </span>
              <span>Re-analyze storage to unlock category filters</span>
            </div>

            {usableScanSummary.topEntries.length > 0 ? (
              <div className="overflow-hidden rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)]">
                <table
                  aria-label="Saved top-level summary items"
                  className="w-full border-collapse text-left text-xs tabular-nums"
                >
                  <thead className="border-b border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-[11px] text-[var(--color-text-secondary)]">
                    <tr>
                      <th scope="col" className="px-3 py-2 font-medium">
                        Root Item ({usableScanSummary.mountPointAtScan})
                      </th>
                      <th scope="col" className="px-2.5 py-2 font-medium">
                        Nested Drill-Down
                      </th>
                      <th
                        scope="col"
                        className="px-3 py-2 text-right font-medium"
                      >
                        Estimated on-disk size
                      </th>
                      <th
                        scope="col"
                        className="hidden px-3 py-2 text-right font-medium sm:table-cell"
                      >
                        Logical file size
                      </th>
                    </tr>
                  </thead>
                  <tbody className="divide-y divide-[var(--color-border-subtle)]">
                    {usableScanSummary.topEntries
                      .filter((entry) => {
                        if (entry.kind !== "file") {
                          return true;
                        }
                        const fullKey = normalizeWinPathKey(
                          joinWinPath(
                            usableScanSummary.mountPointAtScan,
                            entry.relativePath,
                          ),
                        );
                        return !deletedForActiveScan[fullKey];
                      })
                      .map((entry) => (
                        <tr
                          key={entry.relativePath}
                          onContextMenu={(ev) => {
                            if (entry.kind !== "file" || volumeId === null) {
                              return;
                            }
                            ev.preventDefault();
                            void openContextMenuForFile({
                              x: ev.clientX,
                              y: ev.clientY,
                              volumeId,
                              clickedFile: {
                                path: joinWinPath(
                                  usableScanSummary.mountPointAtScan,
                                  entry.relativePath,
                                ),
                                name: entry.name,
                                estimatedBytes: entry.allocatedBytes,
                              },
                            });
                          }}
                        >
                          <td className="px-3 py-2">
                            <div className="flex items-center gap-2">
                              {entry.kind === "directory" ? (
                                <Folder
                                  className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                                  aria-hidden="true"
                                />
                              ) : (
                                <FileText
                                  className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-secondary)]"
                                  aria-hidden="true"
                                />
                              )}
                              <span className="font-medium text-[var(--color-text-primary)]">
                                {entry.name}
                              </span>
                              <span className="text-[10px] text-[var(--color-text-secondary)]">
                                ({entry.filesCount.toLocaleString()} files)
                              </span>
                            </div>
                          </td>
                          <td className="px-2.5 py-2 text-[11px] text-[var(--color-text-secondary)]">
                            {entry.kind === "directory"
                              ? "Re-scan required to open subfolders"
                              : "Root file"}
                          </td>
                          <td
                            title={formatExactBytes(entry.allocatedBytes)}
                            className="px-3 py-2 text-right font-semibold text-[var(--color-text-primary)]"
                          >
                            {formatBytes(entry.allocatedBytes, unitSystem)}
                          </td>
                          <td className="hidden px-3 py-2 text-right text-[11px] text-[var(--color-text-secondary)] sm:table-cell">
                            {formatBytes(entry.logicalBytes, unitSystem)}
                          </td>
                        </tr>
                      ))}
                  </tbody>
                </table>
              </div>
            ) : null}
          </Card>
        )
      ) : null}

      {/* Technical Scan Comparison & Skipped Paths Disclosure tucked cleanly in Details */}
      {usableScanSummary ? (
        <details className="rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-4 py-3 text-xs text-[var(--color-text-secondary)]">
          <summary className="cursor-pointer font-medium text-[var(--color-text-primary)] select-none">
            Details · Windows used-space comparison &amp; skipped paths
          </summary>
          <div className="mt-3 space-y-3 border-t border-[var(--color-border-subtle)] pt-3">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <div>
                <div className="text-[11px] text-[var(--color-text-muted)]">
                  Estimated on-disk size
                </div>
                <div className="font-mono font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {formatBytes(
                    usableScanSummary.scannedAllocatedBytes,
                    unitSystem,
                  )}
                </div>
                <div className="text-[11px]">
                  Logical:{" "}
                  {formatBytes(
                    usableScanSummary.scannedLogicalBytes,
                    unitSystem,
                  )}
                </div>
              </div>
              <div>
                <div className="text-[11px] text-[var(--color-text-muted)]">
                  Windows used space at scan time
                </div>
                <div className="font-mono font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {usableScanSummary.volumeUsedBytesAtScan !== null
                    ? formatBytes(
                        usableScanSummary.volumeUsedBytesAtScan,
                        unitSystem,
                      )
                    : "Unavailable"}
                </div>
              </div>
              <div>
                <div className="text-[11px] text-[var(--color-text-muted)]">
                  Comparison with Windows
                </div>
                <div className="font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {usableScanSummary.windowsComparison.relation ===
                    "lower_than_windows" &&
                  usableScanSummary.windowsComparison.differenceBytes !== null
                    ? `${formatBytes(usableScanSummary.windowsComparison.differenceBytes, unitSystem)} lower than Windows`
                    : usableScanSummary.windowsComparison.relation ===
                          "higher_than_windows" &&
                        usableScanSummary.windowsComparison.differenceBytes !==
                          null
                      ? `${formatBytes(usableScanSummary.windowsComparison.differenceBytes, unitSystem)} higher than Windows`
                      : usableScanSummary.windowsComparison.relation ===
                          "equal_to_windows"
                        ? "Matches Windows used space"
                        : "Windows total unavailable"}
                </div>
              </div>
            </div>
            <SkippedPathsDisclosure
              key={usableScanSummary.scanId}
              summary={usableScanSummary}
            />
          </div>
        </details>
      ) : null}
    </div>
  );
}
