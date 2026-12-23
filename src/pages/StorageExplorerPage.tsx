import { useEffect, useMemo, useState } from "react";
import {
  ArrowUpRight,
  CheckSquare,
  Copy,
  ExternalLink,
  FileText,
  Filter,
  Folder,
  FolderOpen,
  Gamepad2,
  Info,
  LayoutGrid,
  Loader2,
  Lock,
  RefreshCw,
  RotateCcw,
  Scan,
  ShieldAlert,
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
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import { Skeleton } from "../components/ui/Skeleton";
import { AppsGamesView } from "../features/apps/AppsGamesView";
import {
  findMatchingInstalledAppForPath,
  useInstalledAppsStore,
} from "../features/apps/installedAppsStore";
import {
  buildVolumeScanKey,
  type FocusedFileInspectionTarget,
  formatNonProtectedFileBadge,
  joinWinPath,
  type ManualFileSelectionItem,
  normalizeWinPathKey,
  useManualDeleteStore,
} from "../features/cleanup/manualDeleteStore";
import { tauriCleanupApi } from "../services/ipc/cleanupApi";
import { ExplorerBreadcrumbs } from "../features/explorer/ExplorerBreadcrumbs";
import { FileCategoryFilterBar } from "../features/explorer/FileCategoryFilterBar";
import { useExplorerStore } from "../features/explorer/explorerStore";
import { StorageExplorerTable } from "../features/explorer/StorageExplorerTable";
import { SkippedPathsDisclosure } from "../features/scanner/SkippedPathsDisclosure";
import { useSettingsStore } from "../features/settings/settingsStore";
import { useEffectiveReducedMotion } from "../features/settings/useReducedMotion";
import {
  formatBytes,
  formatBytesCompact,
  formatExactBytes,
} from "../services/format/bytes";
import {
  parentPlatformFolderPath,
  resolvePlatformProfile,
} from "../services/platform/platform";
import type { VolumeInfo } from "../types/drive";
import {
  FILE_CATEGORY_META,
  type FileCategory,
  type LargestFilesScope,
  type ScannedSafetyHint,
} from "../types/explorer";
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
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);
  const isManualDeleteSupported = platformProfile.supportsVerifiedManualDelete;
  const isWindowsAppUninstallSupported =
    platformProfile.supportsWindowsAppUninstall;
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
  const safetyByVolume = useManualDeleteStore((s) => s.safetyByVolume);
  const checkingPathsByVolume = useManualDeleteStore(
    (s) => s.checkingPathsByVolume,
  );
  const focusedFileByVolume = useManualDeleteStore(
    (s) => s.focusedFileByVolume,
  );
  const mixedSelectionNotice = useManualDeleteStore(
    (s) => s.mixedSelectionNotice,
  );
  const inspectVisibleFilesSafety = useManualDeleteStore(
    (s) => s.inspectVisibleFilesSafety,
  );
  const focusFileForInspection = useManualDeleteStore(
    (s) => s.focusFileForInspection,
  );
  const toggleFileSelection = useManualDeleteStore(
    (s) => s.toggleFileSelection,
  );
  const selectSingleFile = useManualDeleteStore((s) => s.selectSingleFile);
  const selectFileRange = useManualDeleteStore((s) => s.selectFileRange);
  const selectAllEligibleFiles = useManualDeleteStore(
    (s) => s.selectAllEligibleFiles,
  );
  const clearVolumeSelection = useManualDeleteStore(
    (s) => s.clearVolumeSelection,
  );
  const openContextMenuForFile = useManualDeleteStore(
    (s) => s.openContextMenuForFile,
  );
  const openConfirmationForSelectedFiles = useManualDeleteStore(
    (s) => s.openConfirmationForSelectedFiles,
  );
  const dismissMixedSelectionNotice = useManualDeleteStore(
    (s) => s.dismissMixedSelectionNotice,
  );
  const setReadOnlyProtectedView = useManualDeleteStore(
    (s) => s.setReadOnlyProtectedView,
  );
  const revokeBackendAuthorizations = useManualDeleteStore(
    (s) => s.revokeBackendAuthorizations,
  );

  const installedAppEntries = useInstalledAppsStore((s) => s.entries);
  const installedAppsProtectedCount = useInstalledAppsStore(
    (s) => s.protectedOrFilteredCount,
  );
  const installedAppsWarnings = useInstalledAppsStore((s) => s.warnings);
  const isLoadingInstalledApps = useInstalledAppsStore((s) => s.isLoading);
  const hasLoadedInstalledApps = useInstalledAppsStore((s) => s.hasLoaded);
  const installedAppsError = useInstalledAppsStore((s) => s.error);
  const activeUninstallSession = useInstalledAppsStore((s) => s.activeSession);
  const loadInstalledApps = useInstalledAppsStore((s) => s.loadInstalledApps);
  const openUninstallReview = useInstalledAppsStore((s) => s.openReview);

  const [isVerifyingPersonalFolder, setIsVerifyingPersonalFolder] =
    useState(false);
  const [personalFolderNotice, setPersonalFolderNotice] = useState<
    string | null
  >(null);

  const volumeId = selectedVolume?.volumeId ?? null;
  const scanId = usableScanSummary?.scanId ?? null;
  const hasNestedTree = Boolean(usableScanSummary?.hasNestedTree);
  const rawBrowseMode =
    volumeId !== null ? (browseModeByVolume[volumeId] ?? "folders") : "folders";
  const browseMode =
    rawBrowseMode === "apps_and_games" && !isWindowsAppUninstallSupported
      ? "folders"
      : rawBrowseMode;

  useEffect(() => {
    if (
      isWindowsAppUninstallSupported &&
      !hasLoadedInstalledApps &&
      !isLoadingInstalledApps
    ) {
      void loadInstalledApps();
    }
  }, [
    hasLoadedInstalledApps,
    isLoadingInstalledApps,
    isWindowsAppUninstallSupported,
    loadInstalledApps,
  ]);

  useEffect(() => {
    if (volumeId !== null && scanId !== null) {
      void syncVolumeScan(volumeId, scanId, hasNestedTree);
    }
  }, [volumeId, scanId, hasNestedTree, syncVolumeScan]);

  const largestView =
    volumeId !== null ? largestFilesByVolume[volumeId] : undefined;
  const activeLargestScope: LargestFilesScope =
    largestView?.scope ?? "user_files";
  const isReadOnlyProtectedView =
    browseMode === "largest_files" &&
    activeLargestScope === "system_and_protected";

  // Independently lock the entire `System & protected` view read-only: clear prior selections,
  // close menus/confirmations, revoke backend sessions, and block late inspection responses!
  useEffect(() => {
    if (volumeId !== null) {
      setReadOnlyProtectedView(volumeId, isReadOnlyProtectedView);
    }
  }, [isReadOnlyProtectedView, setReadOnlyProtectedView, volumeId]);

  const handleSelectLargestScope = (nextScope: LargestFilesScope) => {
    if (volumeId === null || scanId === null) {
      return;
    }
    setReadOnlyProtectedView(volumeId, nextScope === "system_and_protected");
    revokeBackendAuthorizations({ volumeId });
    clearVolumeSelection(volumeId);
    focusFileForInspection(volumeId, null);
    void loadLargestFiles(
      volumeId,
      scanId,
      largestView?.categoryFilter ?? null,
      200,
      nextScope,
    );
  };

  const handleVerifyPersonalFolder = async (folderPath: string) => {
    if (
      volumeId === null ||
      scanId === null ||
      !folderPath ||
      isVerifyingPersonalFolder ||
      !tauriCleanupApi.addVerifiedPersonalRoot
    ) {
      return;
    }
    setIsVerifyingPersonalFolder(true);
    setPersonalFolderNotice(null);
    try {
      await tauriCleanupApi.addVerifiedPersonalRoot(folderPath, volumeId);
      setPersonalFolderNotice(
        `Verified '${folderPath}' as a personal data folder for manual file review.`,
      );
      if (listing !== null) {
        await navigateToDir(volumeId, scanId, listing.currentDirId);
      }
      await loadLargestFiles(
        volumeId,
        scanId,
        largestView?.categoryFilter ?? null,
        200,
        activeLargestScope === "system_and_protected"
          ? "user_files"
          : activeLargestScope,
      );
      const nextPaths = visiblePathsToInspect;
      if (nextPaths.length > 0) {
        await inspectVisibleFilesSafety(volumeId, scanId, nextPaths, {
          forceRevalidate: true,
        });
      }
    } catch (err: unknown) {
      const msg =
        err instanceof Error
          ? err.message
          : "Folder could not be verified as a personal data directory.";
      setPersonalFolderNotice(msg);
    } finally {
      setIsVerifyingPersonalFolder(false);
    }
  };

  useEffect(() => {
    if (
      browseMode === "largest_files" &&
      volumeId !== null &&
      scanId !== null &&
      hasNestedTree &&
      largestView?.scanId !== scanId &&
      !largestView?.isLoading
    ) {
      void loadLargestFiles(volumeId, scanId, null, 200, "user_files");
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
  const liveSafetyForVolume = useMemo(
    () => (volumeId !== null ? (safetyByVolume[volumeId] ?? {}) : {}),
    [safetyByVolume, volumeId],
  );
  const checkingForVolume = useMemo(
    () => (volumeId !== null ? (checkingPathsByVolume[volumeId] ?? {}) : {}),
    [checkingPathsByVolume, volumeId],
  );
  const focusedFile =
    volumeId !== null ? (focusedFileByVolume[volumeId] ?? null) : null;
  const focusedFilePathKey = focusedFile
    ? normalizeWinPathKey(focusedFile.path)
    : null;

  // Strictly count ONLY live-verified eligible files in selection and reclaim totals (and 0 in read-only protected view or read-only OS mode)!
  const selectedFilesForVolume = useMemo(() => {
    if (
      volumeId === null ||
      isReadOnlyProtectedView ||
      !isManualDeleteSupported
    ) {
      return {};
    }
    const rawMap = selectedFilesByVolume[volumeId] ?? {};
    const verifiedMap: Record<string, ManualFileSelectionItem> = {};
    for (const [k, item] of Object.entries(rawMap)) {
      if (liveSafetyForVolume[k]?.canManualDelete === true) {
        verifiedMap[k] = item;
      }
    }
    return verifiedMap;
  }, [
    isManualDeleteSupported,
    isReadOnlyProtectedView,
    liveSafetyForVolume,
    selectedFilesByVolume,
    volumeId,
  ]);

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
            if (row.kind !== "file" && row.kind !== "directory") {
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
            if (
              (tile.kind !== "file" && tile.kind !== "directory") ||
              tile.isMapOnlyAggregate
            ) {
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

  // Bounded visible-row paths for live backend safety inspection (zero disk walk, <= 200 paths; skipped completely in `System & protected`)
  const visiblePathsToInspect = useMemo(() => {
    if (isReadOnlyProtectedView) {
      return [];
    }
    const paths: string[] = [];
    if (browseMode === "largest_files") {
      for (const item of visibleLargestFiles) {
        if (paths.length >= 200) {
          break;
        }
        paths.push(item.path);
      }
    } else if (listing !== null) {
      for (const row of visibleTableItems) {
        if (row.kind !== "file" && row.kind !== "directory") {
          continue;
        }
        if (paths.length >= 200) {
          break;
        }
        paths.push(joinWinPath(listing.currentPath, row.name));
      }
    }
    if (focusedFile && !paths.includes(focusedFile.path)) {
      paths.unshift(focusedFile.path);
    }
    return paths.slice(0, 200);
  }, [
    browseMode,
    focusedFile,
    isReadOnlyProtectedView,
    listing,
    visibleLargestFiles,
    visibleTableItems,
  ]);

  useEffect(() => {
    if (
      volumeId !== null &&
      scanId !== null &&
      visiblePathsToInspect.length > 0
    ) {
      void inspectVisibleFilesSafety(volumeId, scanId, visiblePathsToInspect);
    }
  }, [inspectVisibleFilesSafety, scanId, visiblePathsToInspect, volumeId]);

  // Revalidate visible paths upon window focus or resuming from system tray
  useEffect(() => {
    if (
      volumeId === null ||
      scanId === null ||
      visiblePathsToInspect.length === 0
    ) {
      return;
    }
    const revalidate = () => {
      if (
        typeof document !== "undefined" &&
        document.visibilityState === "hidden"
      ) {
        return;
      }
      void inspectVisibleFilesSafety(volumeId, scanId, visiblePathsToInspect, {
        forceRevalidate: true,
      });
    };
    window.addEventListener("focus", revalidate);
    document.addEventListener("visibilitychange", revalidate);
    return () => {
      window.removeEventListener("focus", revalidate);
      document.removeEventListener("visibilitychange", revalidate);
    };
  }, [inspectVisibleFilesSafety, scanId, visiblePathsToInspect, volumeId]);

  // Support Alt+ArrowUp (Windows/Linux) and ⌘↑ (macOS) anywhere on Files to ascend to parent folder
  useEffect(() => {
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.defaultPrevented || isExplorerLoading || ev.shiftKey || ev.ctrlKey) {
        return;
      }
      const isParentModifier = platformProfile.usesMacosWindowChrome
        ? (ev.metaKey && !ev.altKey) || (ev.altKey && !ev.metaKey)
        : ev.altKey && !ev.metaKey;
      if (!isParentModifier) {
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
  }, [
    volumeId,
    scanId,
    isExplorerLoading,
    listing?.parentDirId,
    navigateToDir,
    platformProfile.usesMacosWindowChrome,
  ]);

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

  const matchedFolderApp = useMemo(() => {
    if (!isWindowsAppUninstallSupported || !listing) {
      return null;
    }
    return findMatchingInstalledAppForPath(
      installedAppEntries,
      listing.currentPath,
    );
  }, [installedAppEntries, isWindowsAppUninstallSupported, listing]);

  const matchedFocusedApp = useMemo(() => {
    if (!isWindowsAppUninstallSupported || !focusedFile) {
      return null;
    }
    return findMatchingInstalledAppForPath(
      installedAppEntries,
      focusedFile.path,
    );
  }, [focusedFile, installedAppEntries, isWindowsAppUninstallSupported]);

  // Largest direct file in the current folder for the folder detail pane (focuses read-only on click!)
  const largestDirectFileInDir = useMemo(() => {
    if (!listing) return null;
    let best: {
      name: string;
      key: string;
      bytes: number;
      logicalBytes: number;
      path: string;
      category: FileCategory | null;
      safetyHint: ScannedSafetyHint | null;
    } | null = null;
    for (const row of visibleTableItems) {
      if (row.kind === "file" && (row.allocatedBytes ?? 0) > (best?.bytes ?? 0)) {
        best = {
          name: row.name,
          key: row.key,
          bytes: row.allocatedBytes ?? 0,
          logicalBytes: row.logicalBytes ?? row.allocatedBytes ?? 0,
          path: joinWinPath(listing.currentPath, row.name),
          category: row.category,
          safetyHint: row.safetyHint ?? null,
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

  // Resolve safety details for `focusedFile` when inspecting a single file in the right detail pane
  const focusedLiveSafety =
    !isReadOnlyProtectedView && focusedFilePathKey !== null
      ? liveSafetyForVolume[focusedFilePathKey]
      : undefined;
  const focusedIsStructurallyProtected =
    isReadOnlyProtectedView ||
    focusedFile?.safetyHint?.safetyClass === "protected";
  const focusedIsProtected =
    focusedIsStructurallyProtected ||
    focusedLiveSafety?.safetyClass === "protected";
  const focusedIsLiveEligible =
    isManualDeleteSupported &&
    !isReadOnlyProtectedView &&
    !focusedIsStructurallyProtected &&
    focusedLiveSafety?.canManualDelete === true;
  const focusedIsChecking =
    !isReadOnlyProtectedView &&
    Boolean(focusedFile) &&
    !focusedIsProtected &&
    !focusedLiveSafety &&
    Boolean(focusedFilePathKey && checkingForVolume[focusedFilePathKey]);
  const focusedIsUnverifiedPersonalFolder =
    isManualDeleteSupported &&
    !isReadOnlyProtectedView &&
    !focusedIsProtected &&
    (focusedLiveSafety?.reasonCode === "unverified_personal_location" ||
      (!focusedLiveSafety &&
        focusedFile?.safetyHint?.reasonCode === "unverified_personal_location"));
  const focusedParentFolderPath = useMemo(() => {
    if (!focusedFile) {
      return null;
    }
    return parentPlatformFolderPath(focusedFile.path);
  }, [focusedFile]);

  const currentFolderCanVerifyAsPersonal = useMemo(() => {
    if (
      !isManualDeleteSupported ||
      isReadOnlyProtectedView ||
      browseMode !== "folders" ||
      !listing ||
      listing.currentDirId === 0 ||
      Boolean(gameGuidance)
    ) {
      return false;
    }
    return visibleTableItems.some(
      (r) =>
        r.kind === "file" &&
        (r.safetyHint?.reasonCode === "unverified_personal_location" ||
          liveSafetyForVolume[
            normalizeWinPathKey(joinWinPath(listing.currentPath, r.name))
          ]?.reasonCode === "unverified_personal_location"),
    );
  }, [
    browseMode,
    gameGuidance,
    isManualDeleteSupported,
    isReadOnlyProtectedView,
    listing,
    liveSafetyForVolume,
    visibleTableItems,
  ]);

  const eligibleLargestSelectionItems: ManualFileSelectionItem[] = useMemo(
    () =>
      !isManualDeleteSupported || isReadOnlyProtectedView
        ? []
        : visibleLargestFiles
            .filter((item) => {
              if (item.safetyHint?.safetyClass === "protected") {
                return false;
              }
              const k = normalizeWinPathKey(item.path);
              const live = k ? liveSafetyForVolume[k] : undefined;
              return Boolean(
                live?.canManualDelete === true &&
                  live.safetyClass === "ordinary_eligible_user_file",
              );
            })
            .map((item) => ({
              path: item.path,
              name: item.name,
              estimatedBytes: item.allocatedBytes,
              category: item.category,
              safetyHint: item.safetyHint ?? null,
            })),
    [
      isManualDeleteSupported,
      isReadOnlyProtectedView,
      liveSafetyForVolume,
      visibleLargestFiles,
    ],
  );

  return (
    <div className="space-y-5">
      {/* Page Header */}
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
          {volumeId !== null &&
          (hasNestedTree || isWindowsAppUninstallSupported) ? (
            <div
              role="group"
              aria-label="Files browse mode"
              className="inline-flex rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] p-0.5 text-xs"
            >
              <button
                type="button"
                aria-pressed={browseMode === "folders"}
                onClick={() => {
                  setReadOnlyProtectedView(volumeId, false);
                  revokeBackendAuthorizations({ volumeId });
                  setBrowseMode(volumeId, "folders");
                }}
                className={`cursor-pointer rounded-lg px-2.5 py-1.5 font-medium transition-colors ${
                  browseMode === "folders"
                    ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                    : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                Folders
              </button>
              {hasNestedTree ? (
                <button
                  type="button"
                  aria-pressed={browseMode === "largest_files"}
                  onClick={() => {
                    setReadOnlyProtectedView(
                      volumeId,
                      activeLargestScope === "system_and_protected",
                    );
                    revokeBackendAuthorizations({ volumeId });
                    setBrowseMode(volumeId, "largest_files");
                  }}
                  className={`cursor-pointer rounded-lg px-2.5 py-1.5 font-medium transition-colors ${
                    browseMode === "largest_files"
                      ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                      : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                  }`}
                >
                  Large user files
                </button>
              ) : null}
              {isWindowsAppUninstallSupported ? (
                <button
                  type="button"
                  aria-pressed={browseMode === "apps_and_games"}
                  onClick={() => {
                    setReadOnlyProtectedView(volumeId, false);
                    revokeBackendAuthorizations({ volumeId });
                    clearVolumeSelection(volumeId);
                    focusFileForInspection(volumeId, null);
                    setBrowseMode(volumeId, "apps_and_games");
                    void loadInstalledApps();
                  }}
                  className={`cursor-pointer rounded-lg px-2.5 py-1.5 font-medium transition-colors ${
                    browseMode === "apps_and_games"
                      ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                      : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                  }`}
                >
                  Apps &amp; games
                </button>
              ) : null}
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

      {!isManualDeleteSupported && platformProfile.destructiveReadOnlyReason ? (
        <div
          role="note"
          data-testid="platform-readonly-files-banner"
          className="flex items-start gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]"
        >
          <Lock
            className="mt-0.5 h-3.5 w-3.5 shrink-0 text-[var(--color-text-muted)]"
            aria-hidden="true"
          />
          <span>{platformProfile.destructiveReadOnlyReason}</span>
        </div>
      ) : null}

      {mixedSelectionNotice ? (
        <div
          role="status"
          className="flex items-center justify-between gap-3 rounded-[var(--radius-md)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3.5 py-2 text-xs text-[var(--color-text-primary)]"
        >
          <div className="flex items-center gap-2">
            <ShieldAlert
              className="h-4 w-4 shrink-0 text-[var(--color-warning)]"
              aria-hidden="true"
            />
            <span>{mixedSelectionNotice}</span>
          </div>
          <button
            type="button"
            onClick={dismissMixedSelectionNotice}
            aria-label="Dismiss selection notice"
            className="cursor-pointer rounded p-0.5 text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
          >
            <X className="h-3.5 w-3.5" aria-hidden="true" />
          </button>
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
              {activeScan.filesCount.toLocaleString()} files &middot;{" "}
              {activeScan.foldersCount.toLocaleString()} folders &middot;{" "}
              {formatBytes(activeScan.scannedAllocatedBytes, unitSystem)}
            </span>
          </div>
        </Card>
      ) : null}

      {/* Compact Apps & games view (Windows only — hidden on Linux & macOS) */}
      {browseMode === "apps_and_games" && isWindowsAppUninstallSupported ? (
        <Card>
          <AppsGamesView
            volumes={volumes}
            selectedVolume={selectedVolume}
            entries={installedAppEntries}
            protectedOrFilteredCount={installedAppsProtectedCount}
            warnings={installedAppsWarnings}
            isLoading={isLoadingInstalledApps}
            error={installedAppsError}
            unitSystem={unitSystem}
            activeSessionAppId={
              activeUninstallSession &&
              activeUninstallSession.status !== "cancelled"
                ? activeUninstallSession.appId
                : null
            }
            onRefresh={() => {
              void loadInstalledApps();
            }}
            onStartUninstallReview={openUninstallReview}
          />
        </Card>
      ) : null}

      {/* Unscanned drive state */}
      {browseMode !== "apps_and_games" &&
      selectedVolume &&
      !usableScanSummary &&
      !isScanningThisVolume ? (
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
              by file type, inspect system usage safely, or review your own
              files.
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

      {/* Main Master-Detail Workspace */}
      {browseMode !== "apps_and_games" &&
      selectedVolume &&
      usableScanSummary ? (
        usableScanSummary.hasNestedTree ? (
          <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-12">
            {/* Left Column (~66%) */}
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
                  <div className="flex flex-wrap items-start justify-between gap-3">
                    <div>
                      <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                        {activeLargestScope === "user_files"
                          ? `Large user files on ${formatOrbitDriveTitle(selectedVolume)}`
                          : activeLargestScope === "system_and_protected"
                            ? `System & protected files on ${formatOrbitDriveTitle(selectedVolume)}`
                            : `All largest files on ${formatOrbitDriveTitle(selectedVolume)}`}
                      </h2>
                      <p className="text-xs text-[var(--color-text-secondary)]">
                        {activeLargestScope === "user_files"
                          ? "User-controlled files for manual review. System, app, and game files are excluded by default."
                          : `Read-only disk accounting for protected ${platformProfile.osDisplayName}, application, and game files.`}
                      </p>
                    </div>

                    {/* Safety Scope Filter: Large user files (default) | All files | System & protected */}
                    <div
                      role="group"
                      aria-label="Largest files safety scope"
                      className="inline-flex rounded-full border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-0.5 text-[11px]"
                    >
                      {(
                        [
                          { id: "user_files", label: "Large user files" },
                          { id: "all_files", label: "All files" },
                          {
                            id: "system_and_protected",
                            label: "System & protected",
                          },
                        ] as const
                      ).map((opt) => {
                        const active = activeLargestScope === opt.id;
                        return (
                          <button
                            key={opt.id}
                            type="button"
                            aria-pressed={active}
                            onClick={() => handleSelectLargestScope(opt.id)}
                            className={`cursor-pointer rounded-full px-2.5 py-1 font-medium transition-colors ${
                              active
                                ? "bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                                : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                            }`}
                          >
                            {opt.label}
                          </button>
                        );
                      })}
                    </div>
                  </div>

                  {/* File-type secondary pills + Select eligible user files */}
                  <div className="flex flex-wrap items-center justify-between gap-2">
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
                                  activeLargestScope,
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

                    {!isReadOnlyProtectedView &&
                    volumeId !== null &&
                    eligibleLargestSelectionItems.length > 1 ? (
                      <button
                        type="button"
                        onClick={() =>
                          selectAllEligibleFiles(
                            volumeId,
                            eligibleLargestSelectionItems,
                          )
                        }
                        className="inline-flex cursor-pointer items-center gap-1 text-[11px] font-medium text-[var(--color-accent-text)] hover:underline"
                      >
                        <CheckSquare className="h-3 w-3" aria-hidden="true" />
                        <span>
                          Select eligible user files (
                          {eligibleLargestSelectionItems.length})
                        </span>
                      </button>
                    ) : null}
                  </div>

                  {largestView?.isLoading ? (
                    <div className="space-y-2">
                      <Skeleton className="h-12 w-full" />
                      <Skeleton className="h-12 w-full" />
                      <Skeleton className="h-12 w-full" />
                    </div>
                  ) : visibleLargestFiles.length === 0 ? (
                    <div className="space-y-2 py-8 text-center text-xs text-[var(--color-text-secondary)]">
                      <div>
                        {activeLargestScope === "user_files"
                          ? "No large ordinary user files matched this view."
                          : "No matching files in this category."}
                      </div>
                      {activeLargestScope === "user_files" &&
                      (largestView?.protectedFilesMatched ?? 0) > 0 &&
                      volumeId !== null &&
                      scanId !== null ? (
                        <div>
                          <span>
                            {(
                              largestView?.protectedFilesMatched ?? 0
                            ).toLocaleString()}{" "}
                            system, app, or game{" "}
                            {largestView?.protectedFilesMatched === 1
                              ? "file is"
                              : "files are"}{" "}
                            present on this drive.{" "}
                          </span>
                          <button
                            type="button"
                            onClick={() =>
                              handleSelectLargestScope("system_and_protected")
                            }
                            className="cursor-pointer font-semibold text-[var(--color-accent-text)] hover:underline"
                          >
                            Inspect System &amp; protected (read-only)
                          </button>
                        </div>
                      ) : null}
                    </div>
                  ) : (
                    <div className="max-h-[520px] divide-y divide-[var(--color-border-subtle)] overflow-y-auto rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
                      {visibleLargestFiles.map((item) => {
                        const fTarget: ManualFileSelectionItem = {
                          path: item.path,
                          name: item.name,
                          estimatedBytes: item.allocatedBytes,
                          category: item.category,
                          safetyHint: item.safetyHint ?? null,
                        };
                        const fKey = normalizeWinPathKey(item.path);
                        const isStructProtected =
                          isReadOnlyProtectedView ||
                          item.safetyHint?.safetyClass === "protected";
                        const liveItem = isReadOnlyProtectedView
                          ? undefined
                          : liveSafetyForVolume[fKey];
                        const isEligible =
                          isManualDeleteSupported &&
                          !isReadOnlyProtectedView &&
                          !isStructProtected &&
                          liveItem?.canManualDelete === true;
                        const isProtected =
                          isStructProtected ||
                          liveItem?.safetyClass === "protected";
                        const isChecking =
                          !isReadOnlyProtectedView &&
                          !isProtected &&
                          !liveItem &&
                          Boolean(checkingForVolume[fKey]);

                        const isChecked = Boolean(
                          !isReadOnlyProtectedView &&
                            isEligible &&
                            selectedFilesForVolume[fKey],
                        );
                        const isFocused = focusedFilePathKey === fKey;
                        const statusLabel = isProtected
                          ? (liveItem?.badgeLabel ??
                            item.safetyHint?.badgeLabel ??
                            "Protected")
                          : formatNonProtectedFileBadge(
                              item.safetyHint,
                              liveItem,
                              isChecking,
                            );

                        return (
                          <div
                            key={item.path}
                            tabIndex={0}
                            onKeyDown={(ev) => {
                              if (ev.key === "Enter") {
                                ev.preventDefault();
                                if (volumeId !== null) {
                                  focusFileForInspection(volumeId, {
                                    path: item.path,
                                    name: item.name,
                                    allocatedBytes: item.allocatedBytes,
                                    logicalBytes: item.logicalBytes,
                                    category: item.category,
                                    safetyHint: item.safetyHint ?? null,
                                  });
                                }
                              } else if (
                                ev.key === " " &&
                                !isReadOnlyProtectedView &&
                                isEligible &&
                                volumeId !== null
                              ) {
                                ev.preventDefault();
                                toggleFileSelection(volumeId, fTarget);
                              } else if (ev.key === " " || ev.key === "Delete") {
                                if (isReadOnlyProtectedView) {
                                  ev.preventDefault();
                                }
                              }
                            }}
                            onClick={() => {
                              if (volumeId !== null) {
                                focusFileForInspection(volumeId, {
                                  path: item.path,
                                  name: item.name,
                                  allocatedBytes: item.allocatedBytes,
                                  logicalBytes: item.logicalBytes,
                                  category: item.category,
                                  safetyHint: item.safetyHint ?? null,
                                });
                              }
                            }}
                            onContextMenu={(ev) => {
                              if (volumeId === null) return;
                              ev.preventDefault();
                              if (isReadOnlyProtectedView) {
                                return;
                              }
                              void openContextMenuForFile({
                                x: ev.clientX,
                                y: ev.clientY,
                                volumeId,
                                clickedFile: fTarget,
                              });
                            }}
                            className={`flex cursor-pointer items-center justify-between gap-3 px-3.5 py-2.5 text-xs transition-colors ${
                              isChecked || isFocused
                                ? "bg-[var(--color-accent-soft)]"
                                : "hover:bg-[var(--color-bg-elevated)]/70"
                            }`}
                          >
                            <div className="flex min-w-0 items-center gap-3">
                              {isEligible ? (
                                <input
                                  type="checkbox"
                                  checked={isChecked}
                                  onClick={(ev) => ev.stopPropagation()}
                                  onChange={() => {
                                    if (volumeId !== null) {
                                      toggleFileSelection(volumeId, fTarget);
                                    }
                                  }}
                                  aria-label={`Select ${item.name} (${item.path})`}
                                  className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--color-accent)]"
                                />
                              ) : isProtected ? (
                                <span
                                  title={statusLabel}
                                  aria-label={statusLabel}
                                  className="flex h-4 w-4 shrink-0 items-center justify-center text-[var(--color-text-muted)]"
                                >
                                  <Lock className="h-3.5 w-3.5" aria-hidden="true" />
                                </span>
                              ) : isChecking ? (
                                <span
                                  title="Checking live file safety…"
                                  aria-label="Checking live file safety"
                                  className="flex h-4 w-4 shrink-0 items-center justify-center text-[var(--color-text-muted)]"
                                >
                                  <Loader2
                                    className="h-3.5 w-3.5 animate-spin"
                                    aria-hidden="true"
                                  />
                                </span>
                              ) : (
                                <span
                                  title={statusLabel}
                                  aria-label={statusLabel}
                                  className="flex h-4 w-4 shrink-0 items-center justify-center text-[var(--color-warning)]"
                                >
                                  <ShieldAlert
                                    className="h-3.5 w-3.5"
                                    aria-hidden="true"
                                  />
                                </span>
                              )}

                              <FileOrFolderBadgeIcon
                                isDirectory={false}
                                name={item.name}
                                category={item.category}
                                isGameContext={
                                  item.safetyHint?.reasonCode ===
                                  "managed_game_installation"
                                }
                              />
                              <div className="min-w-0">
                                <div className="flex flex-wrap items-center gap-1.5">
                                  <span className="truncate font-semibold text-[var(--color-text-primary)]">
                                    {item.name}
                                  </span>
                                  <span
                                    className={`inline-flex items-center gap-1 rounded-full px-2 py-0.5 text-[10px] font-medium ${
                                      isProtected
                                        ? "border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] text-[var(--color-text-secondary)]"
                                        : isEligible
                                          ? "bg-[var(--color-bg-elevated)] text-[var(--color-text-primary)]"
                                          : "bg-[var(--color-warning-soft)] text-[var(--color-warning)]"
                                    }`}
                                  >
                                    {isProtected ? (
                                      <Lock
                                        className="h-2.5 w-2.5 shrink-0"
                                        aria-hidden="true"
                                      />
                                    ) : null}
                                    <span>{statusLabel}</span>
                                  </span>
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
                                onClick={(ev) => {
                                  ev.stopPropagation();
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
                      revokeBackendAuthorizations({ volumeId });
                      void navigateToDir(volumeId, scanId, dirId);
                    }}
                  />

                  {/* Contextual Game / App Launcher Uninstall Guidance (upgraded to verified button when eligible) */}
                  {gameGuidance || matchedFolderApp ? (
                    <div
                      role="note"
                      className="flex flex-wrap items-center justify-between gap-2.5 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3.5 py-2.5 text-xs font-medium text-[var(--color-warning)]"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <TriangleAlert
                          className="h-4 w-4 shrink-0"
                          aria-hidden="true"
                        />
                        <span>
                          {gameGuidance?.uninstallBanner ??
                            `To uninstall ${matchedFolderApp!.displayName}, use ${matchedFolderApp!.launcherDisplayName}.`}
                        </span>
                      </div>
                      {matchedFolderApp ? (
                        matchedFolderApp.canUninstall ? (
                          <Button
                            variant="secondary"
                            size="sm"
                            onClick={() =>
                              openUninstallReview(matchedFolderApp)
                            }
                            icon={
                              <ExternalLink
                                className="h-3.5 w-3.5"
                                aria-hidden="true"
                              />
                            }
                          >
                            {matchedFolderApp.actionLabel}
                          </Button>
                        ) : (
                          <span className="text-[11px] font-normal text-[var(--color-text-secondary)]">
                            {matchedFolderApp.uninstallUnavailableReason ??
                              "Direct uninstall unavailable for this launcher."}
                          </span>
                        )
                      ) : null}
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
                      revokeBackendAuthorizations({ volumeId });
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
                    liveSafetyByKey={liveSafetyForVolume}
                    checkingSafetyByKey={checkingForVolume}
                    focusedFilePathKey={focusedFilePathKey}
                    onOpenDirectory={(dirId) => {
                      revokeBackendAuthorizations({ volumeId });
                      focusFileForInspection(volumeId, null);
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
                    onFocusFile={(target: FocusedFileInspectionTarget) => {
                      focusFileForInspection(volumeId, target);
                    }}
                    onToggleFileSelection={
                      isManualDeleteSupported
                        ? (file) => {
                            toggleFileSelection(volumeId, file);
                          }
                        : undefined
                    }
                    onSelectFileRange={
                      isManualDeleteSupported
                        ? (visibleFiles, targetFile) => {
                            selectFileRange(
                              volumeId,
                              visibleFiles,
                              targetFile,
                            );
                          }
                        : undefined
                    }
                    onSelectAllEligibleFiles={
                      isManualDeleteSupported
                        ? (visibleFiles) => {
                            selectAllEligibleFiles(volumeId, visibleFiles);
                          }
                        : undefined
                    }
                    onClearFileSelection={
                      isManualDeleteSupported
                        ? () => {
                            clearVolumeSelection(volumeId);
                          }
                        : undefined
                    }
                    onRequestRecycleSelectedFiles={
                      isManualDeleteSupported
                        ? () => {
                            void openConfirmationForSelectedFiles(
                              volumeId,
                              "recycle_bin",
                            );
                          }
                        : undefined
                    }
                    onRequestDeleteSelectedFiles={
                      isManualDeleteSupported
                        ? () => {
                            void openConfirmationForSelectedFiles(
                              volumeId,
                              "permanent_delete",
                            );
                          }
                        : undefined
                    }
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

            {/* Right Column (~34%): Sticky Detail Pane */}
            <aside
              aria-label="Folder and selection details"
              className="lg:sticky lg:top-4 lg:col-span-4"
            >
              <Card className="space-y-4">
                {personalFolderNotice ? (
                  <div
                    role="status"
                    className="flex items-start justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-[11px] text-[var(--color-text-secondary)]"
                  >
                    <span>{personalFolderNotice}</span>
                    <button
                      type="button"
                      onClick={() => setPersonalFolderNotice(null)}
                      aria-label="Dismiss folder verification notice"
                      className="cursor-pointer text-[var(--color-text-muted)] hover:text-[var(--color-text-primary)]"
                    >
                      <X className="h-3.5 w-3.5" aria-hidden="true" />
                    </button>
                  </div>
                ) : null}

                {!isReadOnlyProtectedView &&
                selectedFilesList.length > 0 &&
                volumeId !== null ? (
                  /* Mode 1: Verified Eligible User File Selection (neutral lilac styling — never green/disposable!) */
                  <>
                    <div className="flex items-start justify-between gap-2.5">
                      <div className="flex min-w-0 items-center gap-3">
                        <span
                          aria-hidden="true"
                          className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
                        >
                          {selectedFilesList.every(
                            (f) => f.entryKind === "directory",
                          ) ? (
                            <Folder className="h-5 w-5" />
                          ) : (
                            <FileText className="h-5 w-5" />
                          )}
                        </span>
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <h2 className="truncate text-[15px] font-semibold text-[var(--color-text-primary)]">
                              {selectedFilesList.length === 1
                                ? selectedFilesList[0]!.name
                                : `${selectedFilesList.length.toLocaleString()} ${
                                    selectedFilesList.every(
                                      (f) => f.entryKind === "directory",
                                    )
                                      ? "folders"
                                      : selectedFilesList.some(
                                            (f) => f.entryKind === "directory",
                                          )
                                        ? "items"
                                        : "user files"
                                  } selected`}
                            </h2>
                          </div>
                          <div className="selectable truncate font-mono text-[11px] text-[var(--color-text-secondary)]">
                            {selectedFilesList.length === 1
                              ? selectedFilesList[0]!.path
                              : `${formatOrbitDriveTitle(selectedVolume)} · verified selection`}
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

                    <div className="flex items-center gap-1.5">
                      <Badge variant="neutral">User files &middot; Manual selection</Badge>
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

                    {/* Free now vs. Estimated free space after removal (neutral lilac projection, never green) */}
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
                            className="h-full bg-[var(--color-accent-text)] opacity-55"
                          />
                        </div>

                        <div className="flex items-center justify-between">
                          <span className="text-[var(--color-text-secondary)]">
                            After deletion (estimated)
                          </span>
                          <span className="font-semibold text-[var(--color-accent-text)]">
                            {"\u2248 "}
                            {formatBytesCompact(
                              projectedFreeBytes ?? cap.freeBytes,
                              unitSystem,
                            )}
                          </span>
                        </div>
                      </div>
                    ) : null}

                    <div className="space-y-2">
                      <Button
                        variant="primary"
                        size="lg"
                        onClick={() => {
                          void openConfirmationForSelectedFiles(
                            volumeId,
                            "recycle_bin",
                          );
                        }}
                        icon={
                          <RotateCcw className="h-4 w-4" aria-hidden="true" />
                        }
                        className="w-full"
                      >
                        Move to Recycle Bin…
                      </Button>

                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => {
                          void openConfirmationForSelectedFiles(
                            volumeId,
                            "permanent_delete",
                          );
                        }}
                        icon={
                          <Trash2 className="h-3.5 w-3.5" aria-hidden="true" />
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
                              selectedFilesList[0]!.entryKind !== "directory",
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
                          {platformProfile.revealActionLabel}
                        </Button>
                      ) : null}
                    </div>
                  </>
                ) : focusedFile !== null && volumeId !== null ? (
                  /* Mode 2: Focused Single File Detail Pane (Read-Only for Protected/Unknown; Explicit Select for Eligible) */
                  <>
                    <div className="flex items-start justify-between gap-2.5">
                      <div className="flex min-w-0 items-center gap-3">
                        <span
                          aria-hidden="true"
                          className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-text-secondary)]"
                        >
                          {focusedIsProtected ? (
                            focusedFile.safetyHint?.reasonCode ===
                              "managed_game_installation" ||
                            focusedLiveSafety?.reasonCode ===
                              "managed_game_installation" ? (
                              <Gamepad2 className="h-5 w-5 text-[var(--color-accent-text)]" />
                            ) : (
                              <Lock className="h-5 w-5" />
                            )
                          ) : (
                            <FileText className="h-5 w-5 text-[var(--color-accent-text)]" />
                          )}
                        </span>
                        <div className="min-w-0">
                          <h2 className="truncate text-[15px] font-semibold text-[var(--color-text-primary)]">
                            {focusedFile.name}
                          </h2>
                          <div className="selectable break-all font-mono text-[11px] text-[var(--color-text-secondary)]">
                            {focusedFile.path}
                          </div>
                        </div>
                      </div>

                      <button
                        type="button"
                        onClick={() => focusFileForInspection(volumeId, null)}
                        className="shrink-0 cursor-pointer text-xs font-medium text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                      >
                        Close
                      </button>
                    </div>

                    <div className="flex flex-wrap items-center gap-1.5">
                      {focusedIsProtected ? (
                        <span className="inline-flex items-center gap-1.5 rounded-full border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 py-1 text-[11px] font-medium text-[var(--color-text-primary)]">
                          <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
                          <span>
                            {focusedLiveSafety?.badgeLabel ??
                              focusedFile.safetyHint?.badgeLabel ??
                              "Protected"}
                          </span>
                        </span>
                      ) : focusedIsChecking ? (
                        <span className="inline-flex items-center gap-1.5 rounded-full bg-[var(--color-bg-subtle)] px-2.5 py-1 text-[11px] text-[var(--color-text-secondary)]">
                          <Loader2
                            className="h-3 w-3 animate-spin"
                            aria-hidden="true"
                          />
                          <span>Checking safety…</span>
                        </span>
                      ) : focusedIsLiveEligible ? (
                        <Badge variant="neutral">
                          {formatNonProtectedFileBadge(
                            focusedFile.safetyHint,
                            focusedLiveSafety,
                            focusedIsChecking,
                          )}
                        </Badge>
                      ) : (
                        <Badge variant="warning">
                          {formatNonProtectedFileBadge(
                            focusedFile.safetyHint,
                            focusedLiveSafety,
                            focusedIsChecking,
                          )}
                        </Badge>
                      )}
                    </div>

                    <div>
                      <div className="text-xs text-[var(--color-text-secondary)]">
                        Measured on-disk size
                      </div>
                      <div className="mt-0.5 text-[28px] leading-tight font-bold text-[var(--color-text-primary)] tabular-nums">
                        {formatBytesCompact(
                          focusedFile.allocatedBytes,
                          unitSystem,
                        )}
                      </div>
                      <div className="mt-0.5 text-[11px] text-[var(--color-text-secondary)] tabular-nums">
                        Logical size:{" "}
                        {formatBytes(focusedFile.logicalBytes, unitSystem)}
                      </div>
                    </div>

                    {focusedIsChecking ? (
                      <div
                        role="status"
                        className="flex items-center gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3.5 text-xs text-[var(--color-text-secondary)]"
                      >
                        <Loader2
                          className="h-4 w-4 shrink-0 animate-spin text-[var(--color-accent-text)]"
                          aria-hidden="true"
                        />
                        <span>
                          Checking {platformProfile.osDisplayName} attributes,
                          hard links, and permissions…
                        </span>
                      </div>
                    ) : !focusedIsLiveEligible ? (
                      <div
                        role="note"
                        data-testid="readonly-file-detail-notice"
                        className="space-y-2 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3.5 text-xs"
                      >
                        <div className="flex items-center gap-2 font-semibold text-[var(--color-text-primary)]">
                          <Lock
                            className="h-4 w-4 shrink-0 text-[var(--color-text-secondary)]"
                            aria-hidden="true"
                          />
                          <span>This file can&rsquo;t be deleted in GRAVITY.</span>
                        </div>
                        <p className="leading-relaxed text-[var(--color-text-secondary)]">
                          {focusedLiveSafety?.detailReason ??
                            focusedFile.safetyHint?.detailReason ??
                            "Protected or unverified files are read-only in GRAVITY."}
                        </p>
                        {(focusedLiveSafety?.uninstallGuidance ??
                          focusedFile.safetyHint?.uninstallGuidance) ? (
                          <p className="rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-2.5 py-2 text-[11px] font-medium text-[var(--color-warning)]">
                            {focusedLiveSafety?.uninstallGuidance ??
                              focusedFile.safetyHint?.uninstallGuidance}
                          </p>
                        ) : null}
                        {matchedFocusedApp ? (
                          matchedFocusedApp.canUninstall ? (
                            <Button
                              variant="secondary"
                              size="sm"
                              onClick={() =>
                                openUninstallReview(matchedFocusedApp)
                              }
                              icon={
                                <ExternalLink
                                  className="h-3.5 w-3.5"
                                  aria-hidden="true"
                                />
                              }
                              className="w-full"
                            >
                              {matchedFocusedApp.actionLabel}
                            </Button>
                          ) : (
                            <p className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-2.5 py-2 text-[11px] text-[var(--color-text-secondary)]">
                              <strong className="text-[var(--color-text-primary)]">
                                Uninstall unavailable:
                              </strong>{" "}
                              {matchedFocusedApp.uninstallUnavailableReason ??
                                "No verified direct uninstall route exists for this provider."}
                            </p>
                          )
                        ) : null}
                        {isManualDeleteSupported &&
                        focusedIsUnverifiedPersonalFolder &&
                        focusedParentFolderPath &&
                        tauriCleanupApi.addVerifiedPersonalRoot ? (
                          <Button
                            variant="secondary"
                            size="sm"
                            disabled={isVerifyingPersonalFolder}
                            onClick={() => {
                              void handleVerifyPersonalFolder(
                                focusedParentFolderPath,
                              );
                            }}
                            className="w-full"
                          >
                            {isVerifyingPersonalFolder
                              ? "Verifying folder…"
                              : "Verify parent folder as personal files"}
                          </Button>
                        ) : null}
                      </div>
                    ) : (
                      <div className="space-y-2">
                        <p className="text-xs text-[var(--color-text-secondary)]">
                          Verified regular file in a user-controlled folder.
                          Select it explicitly if you want to remove it.
                        </p>
                        <Button
                          variant="secondary"
                          size="md"
                          onClick={() =>
                            selectSingleFile(volumeId, {
                              path: focusedFile.path,
                              name: focusedFile.name,
                              estimatedBytes: focusedFile.allocatedBytes,
                              category: focusedFile.category,
                              safetyHint: focusedFile.safetyHint,
                            })
                          }
                          icon={
                            <CheckSquare
                              className="h-4 w-4"
                              aria-hidden="true"
                            />
                          }
                          className="w-full"
                        >
                          Select file for removal
                        </Button>
                      </div>
                    )}

                    <div className="grid grid-cols-1 gap-2 sm:grid-cols-2">
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => {
                          void showInExplorer(volumeId, focusedFile.path, true);
                        }}
                        icon={
                          <FolderOpen
                            className="h-3.5 w-3.5"
                            aria-hidden="true"
                          />
                        }
                      >
                        {platformProfile.revealActionLabel}
                      </Button>
                      <Button
                        variant="secondary"
                        size="sm"
                        onClick={() => {
                          void navigator.clipboard?.writeText?.(
                            focusedFile.path,
                          );
                        }}
                        icon={
                          <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                        }
                      >
                        Copy path
                      </Button>
                    </div>
                  </>
                ) : (
                  /* Mode 3: Current Folder Summary Pane */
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
                            focusFileForInspection(volumeId, {
                              path: largestDirectFileInDir.path,
                              name: largestDirectFileInDir.name,
                              allocatedBytes: largestDirectFileInDir.bytes,
                              logicalBytes:
                                largestDirectFileInDir.logicalBytes,
                              category: largestDirectFileInDir.category,
                              safetyHint: largestDirectFileInDir.safetyHint,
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

                    {currentFolderCanVerifyAsPersonal &&
                    listing &&
                    tauriCleanupApi.addVerifiedPersonalRoot ? (
                      <Button
                        variant="secondary"
                        size="sm"
                        disabled={isVerifyingPersonalFolder}
                        onClick={() => {
                          void handleVerifyPersonalFolder(listing.currentPath);
                        }}
                        className="w-full"
                      >
                        {isVerifyingPersonalFolder
                          ? "Verifying folder…"
                          : "Verify folder as personal files"}
                      </Button>
                    ) : null}

                    {isReadOnlyProtectedView ? (
                      <div
                        role="note"
                        data-testid="readonly-protected-view-summary"
                        className="space-y-1.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3.5 text-xs"
                      >
                        <div className="flex items-center gap-2 font-semibold text-[var(--color-text-primary)]">
                          <Lock
                            className="h-4 w-4 shrink-0 text-[var(--color-text-secondary)]"
                            aria-hidden="true"
                          />
                          <span>Read-only protected view</span>
                        </div>
                        <p className="leading-relaxed text-[var(--color-text-secondary)]">
                          Operating system, installed application, and managed
                          game files are shown for accurate disk accounting and
                          cannot be selected or deleted in GRAVITY.
                        </p>
                      </div>
                    ) : null}

                    {matchedFolderApp && !isReadOnlyProtectedView ? (
                      matchedFolderApp.canUninstall ? (
                        <Button
                          variant="primary"
                          size="sm"
                          onClick={() => openUninstallReview(matchedFolderApp)}
                          icon={
                            <ExternalLink
                              className="h-3.5 w-3.5"
                              aria-hidden="true"
                            />
                          }
                          className="w-full"
                        >
                          {matchedFolderApp.actionLabel}
                        </Button>
                      ) : (
                        <div className="space-y-1.5 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-[11px] text-[var(--color-text-secondary)]">
                          <div className="font-semibold text-[var(--color-text-primary)]">
                            Uninstall unavailable ({matchedFolderApp.displayName})
                          </div>
                          <p className="leading-snug">
                            {matchedFolderApp.uninstallUnavailableReason ??
                              "No verified direct uninstall route is supported for this provider."}
                          </p>
                        </div>
                      )
                    ) : null}

                    {listing && !isReadOnlyProtectedView ? (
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
                        {platformProfile.revealActionLabel}
                      </Button>
                    ) : null}
                  </>
                )}
              </Card>
            </aside>
          </div>
        ) : (
          /* Older Saved Summary-Only Fallback */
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
            Details &middot; Windows used-space comparison &amp; skipped paths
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
