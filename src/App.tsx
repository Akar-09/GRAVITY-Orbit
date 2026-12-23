import { useEffect, useRef } from "react";
import { Power, TriangleAlert } from "lucide-react";
import { AppShell } from "./components/layout/AppShell";
import { Button } from "./components/ui/Button";
import {
  findMatchingInstalledAppForPath,
  useInstalledAppsStore,
} from "./features/apps/installedAppsStore";
import { UninstallReviewModal } from "./features/apps/UninstallReviewModal";
import { UninstallTrackingBanner } from "./features/apps/UninstallTrackingBanner";
import { useCleanupStore } from "./features/cleanup/cleanupStore";
import { FileContextMenu } from "./features/cleanup/FileContextMenu";
import { ManualDeleteModal } from "./features/cleanup/ManualDeleteModal";
import { ManualDeleteReportBanner } from "./features/cleanup/ManualDeleteReportBanner";
import {
  normalizeWinPathKey,
  useManualDeleteStore,
} from "./features/cleanup/manualDeleteStore";
import { useDetectiveStore } from "./features/detective/detectiveStore";
import { useDriveStore } from "./features/drives/driveStore";
import { useExplorerStore } from "./features/explorer/explorerStore";
import { useMonitoringStore } from "./features/monitoring/monitoringStore";
import { StorageDropAlertBanner } from "./features/monitoring/StorageDropAlertBanner";
import {
  normalizeOrbitPage,
  useNavigationStore,
} from "./features/navigation/navigationStore";
import { useScanStore } from "./features/scanner/scanStore";
import { useSettingsStore } from "./features/settings/settingsStore";
import { useSummaryStore } from "./features/summary/summaryStore";
import { resolvePlatformProfile } from "./services/platform/platform";
import { ChangesPage } from "./pages/ChangesPage";
import { CleanupPage } from "./pages/CleanupPage";
import { OverviewPage } from "./pages/OverviewPage";
import { SettingsPage } from "./pages/SettingsPage";
import { StorageExplorerPage } from "./pages/StorageExplorerPage";

export function App() {
  const activePage = useNavigationStore((s) => s.activePage);
  const changesSubView = useNavigationStore((s) => s.changesSubView);
  const setActivePage = useNavigationStore((s) => s.setActivePage);
  const setChangesSubView = useNavigationStore((s) => s.setChangesSubView);
  const resolvedPage = normalizeOrbitPage(activePage);

  const settings = useSettingsStore((s) => s.settings);
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);
  const isSavingSettings = useSettingsStore((s) => s.isSaving);
  const settingsError = useSettingsStore((s) => s.error);
  const statusBanner = useSettingsStore((s) => s.statusBanner);
  const initializeSettings = useSettingsStore((s) => s.initializeSettings);
  const updateSettingsPatch = useSettingsStore((s) => s.updateSettingsPatch);
  const restoreDefaults = useSettingsStore((s) => s.restoreDefaults);

  const volumes = useDriveStore((s) => s.volumes);
  const selectedVolume = useDriveStore((s) => s.selectedVolume);
  const selectedVolumeId = useDriveStore((s) => s.selectedVolumeId);
  const historyRange = useDriveStore((s) => s.historyRange);
  const observations = useDriveStore((s) => s.observations);
  const isInitialLoading = useDriveStore((s) => s.isInitialLoading);
  const isRefreshing = useDriveStore((s) => s.isRefreshing);
  const isSwitchingVolume = useDriveStore((s) => s.isSwitchingVolume);
  const isLoadingHistory = useDriveStore((s) => s.isLoadingHistory);
  const driveError = useDriveStore((s) => s.error);
  const volumeDetailError = useDriveStore((s) => s.volumeDetailError);
  const loadVolumes = useDriveStore((s) => s.loadVolumes);
  const selectVolume = useDriveStore((s) => s.selectVolume);
  const setHistoryRange = useDriveStore((s) => s.setHistoryRange);
  const refreshActiveVolume = useDriveStore((s) => s.refreshActiveVolume);

  const activeScan = useScanStore((s) => s.activeScan);
  const finishedScanIds = useScanStore((s) => s.finishedScanIds);
  const finishedSummariesById = useScanStore((s) => s.finishedSummariesById);
  const usableSummariesByVolume = useScanStore(
    (s) => s.usableSummariesByVolume,
  );
  const lastAttemptByVolume = useScanStore((s) => s.lastAttemptByVolume);
  const loadingSummaryByVolume = useScanStore((s) => s.loadingSummaryByVolume);
  const errorByVolume = useScanStore((s) => s.errorByVolume);
  const isStartingScan = useScanStore((s) => s.isStarting);
  const isCancellingScan = useScanStore((s) => s.isCancelling);
  const initScanEvents = useScanStore((s) => s.initScanEvents);
  const loadLatestSummaryForVolume = useScanStore(
    (s) => s.loadLatestSummaryForVolume,
  );
  const startScan = useScanStore((s) => s.startScan);
  const cancelActiveScan = useScanStore((s) => s.cancelActiveScan);

  const queueOpenRootFolder = useExplorerStore((s) => s.queueOpenRootFolder);
  const setBrowseMode = useExplorerStore((s) => s.setBrowseMode);
  const openDirectoryAndReveal = useExplorerStore(
    (s) => s.openDirectoryAndReveal,
  );

  const detectiveViewsByVolume = useDetectiveStore((s) => s.viewsByVolume);
  const loadSnapshotsForVolume = useDetectiveStore(
    (s) => s.loadSnapshotsForVolume,
  );
  const saveSnapshotForVolume = useDetectiveStore(
    (s) => s.saveSnapshotForVolume,
  );
  const setBaselineForVolume = useDetectiveStore((s) => s.setBaselineForVolume);
  const deleteSnapshotForVolume = useDetectiveStore(
    (s) => s.deleteSnapshotForVolume,
  );
  const selectComparisonPair = useDetectiveStore(
    (s) => s.selectComparisonPair,
  );
  const resetComparisonToBaselineAndLatest = useDetectiveStore(
    (s) => s.resetComparisonToBaselineAndLatest,
  );
  const inspectDiffFolder = useDetectiveStore((s) => s.inspectDiffFolder);
  const setInspectorSort = useDetectiveStore((s) => s.setInspectorSort);
  const loadMoreDiffRows = useDetectiveStore((s) => s.loadMoreDiffRows);

  const monitoringStatus = useMonitoringStore((s) => s.status);
  const isMutatingMonitoring = useMonitoringStore((s) => s.isMutating);
  const isSamplingNow = useMonitoringStore((s) => s.isSamplingNow);
  const monitoringError = useMonitoringStore((s) => s.error);
  const monitoringBanner = useMonitoringStore((s) => s.statusBanner);
  const loadMonitoringStatus = useMonitoringStore(
    (s) => s.loadMonitoringStatus,
  );
  const setVolumeMonitoring = useMonitoringStore((s) => s.setVolumeMonitoring);
  const setMonitoringPaused = useMonitoringStore((s) => s.setMonitoringPaused);
  const sampleNow = useMonitoringStore((s) => s.sampleNow);
  const acknowledgeAlert = useMonitoringStore((s) => s.acknowledgeAlert);
  const quitApplication = useMonitoringStore((s) => s.quitApplication);
  const initMonitoringEvents = useMonitoringStore(
    (s) => s.initMonitoringEvents,
  );

  const cleanupOverview = useCleanupStore((s) => s.overview);
  const runwayByVolume = useCleanupStore((s) => s.runwayByVolume);
  const cleanupPreview = useCleanupStore((s) => s.preview);
  const cleanupPreviewByVolume = useCleanupStore((s) => s.previewByVolume);
  const selectedCandidateIds = useCleanupStore((s) => s.selectedCandidateIds);
  const lastBatchReport = useCleanupStore((s) => s.lastBatchReport);
  const lastDeleteReport = useCleanupStore((s) => s.lastDeleteReport);
  const pendingRestoreConflict = useCleanupStore(
    (s) => s.pendingRestoreConflict,
  );
  const isLoadingCleanupOverview = useCleanupStore((s) => s.isLoadingOverview);
  const isMutatingCleanupScope = useCleanupStore((s) => s.isMutatingScope);
  const isPreviewingCleanup = useCleanupStore((s) => s.isPreviewing);
  const isScanningCleanupDrive = useCleanupStore((s) => s.isScanningDrive);
  const isMovingCleanup = useCleanupStore((s) => s.isMoving);
  const isDeletingCleanup = useCleanupStore((s) => s.isDeleting);
  const restoringItemId = useCleanupStore((s) => s.restoringItemId);
  const cleanupError = useCleanupStore((s) => s.error);
  const cleanupBanner = useCleanupStore((s) => s.statusBanner);
  const syncActiveVolumePreview = useCleanupStore(
    (s) => s.syncActiveVolumePreview,
  );
  const loadCleanupOverview = useCleanupStore((s) => s.loadOverview);
  const loadRunwayForVolume = useCleanupStore((s) => s.loadRunwayForVolume);
  const browseCleanupFolder = useCleanupStore((s) => s.browseFolderPath);
  const addCleanupScope = useCleanupStore((s) => s.addScope);
  const toggleCleanupScopeEnabled = useCleanupStore(
    (s) => s.toggleScopeEnabled,
  );
  const removeCleanupScope = useCleanupStore((s) => s.removeScope);
  const setCleanupQuarantineLocation = useCleanupStore(
    (s) => s.setQuarantineLocation,
  );
  const setCleanupStaleBuildDays = useCleanupStore((s) => s.setStaleBuildDays);
  const runCleanupPreview = useCleanupStore((s) => s.runPreview);
  const runDriveCleanupScan = useCleanupStore((s) => s.runDriveScan);
  const cancelCleanupOp = useCleanupStore((s) => s.cancelActiveOp);
  const toggleCandidateSelection = useCleanupStore(
    (s) => s.toggleCandidateSelection,
  );
  const selectSafeTempCandidates = useCleanupStore(
    (s) => s.selectSafeTempCandidates,
  );
  const clearCandidateSelection = useCleanupStore(
    (s) => s.clearCandidateSelection,
  );
  const executeApprovedCleanupMove = useCleanupStore(
    (s) => s.executeApprovedMove,
  );
  const executeApprovedCleanupDelete = useCleanupStore(
    (s) => s.executeApprovedDelete,
  );
  const restoreQuarantineItem = useCleanupStore((s) => s.restoreItem);
  const clearRestoreConflict = useCleanupStore((s) => s.clearRestoreConflict);
  const cancelCleanupConfirmation = useCleanupStore(
    (s) => s.cancelCleanupConfirmation,
  );
  const invalidateCleanupPreviewForScan = useCleanupStore(
    (s) => s.invalidateCleanupPreviewForScan,
  );

  const manualContextMenu = useManualDeleteStore((s) => s.contextMenu);
  const manualConfirmOpen = useManualDeleteStore((s) => s.confirmModalOpen);
  const manualActiveInspection = useManualDeleteStore(
    (s) => s.activeInspection,
  );
  const manualMixedNotice = useManualDeleteStore((s) => s.mixedSelectionNotice);
  const isManualDeleting = useManualDeleteStore((s) => s.isDeleting);
  const manualDeleteReport = useManualDeleteStore((s) => s.lastReport);
  const manualRemovalRescan = useManualDeleteStore((s) => s.removalRescan);
  const manualDeleteError = useManualDeleteStore((s) => s.error);
  const focusFileForInspection = useManualDeleteStore(
    (s) => s.focusFileForInspection,
  );
  const clearManualVolumeSelection = useManualDeleteStore(
    (s) => s.clearVolumeSelection,
  );
  const setReadOnlyProtectedView = useManualDeleteStore(
    (s) => s.setReadOnlyProtectedView,
  );
  const invalidateManualSafetyState = useManualDeleteStore(
    (s) => s.invalidateSafetyState,
  );
  const closeManualContextMenu = useManualDeleteStore(
    (s) => s.closeContextMenu,
  );
  const openManualConfirmFromMenu = useManualDeleteStore(
    (s) => s.openConfirmationFromContextMenu,
  );
  const openManualConfirmForPaths = useManualDeleteStore(
    (s) => s.openConfirmationForPaths,
  );
  const cancelManualConfirmation = useManualDeleteStore(
    (s) => s.cancelConfirmation,
  );
  const executeConfirmedManualDelete = useManualDeleteStore(
    (s) => s.executeConfirmedDelete,
  );
  const beginPostRemovalRescan = useManualDeleteStore(
    (s) => s.beginPostRemovalRescan,
  );
  const handleObservedRemovalScan = useManualDeleteStore(
    (s) => s.handleObservedRemovalScanResult,
  );
  const dismissManualDeleteReport = useManualDeleteStore(
    (s) => s.dismissReport,
  );
  const dismissManualDeleteError = useManualDeleteStore((s) => s.dismissError);

  const installedAppEntries = useInstalledAppsStore((s) => s.entries);
  const uninstallReviewEntry = useInstalledAppsStore((s) => s.reviewingEntry);
  const activeUninstallSession = useInstalledAppsStore((s) => s.activeSession);
  const isStartingUninstallHandoff = useInstalledAppsStore(
    (s) => s.isStartingHandoff,
  );
  const isRetryingUninstallHandoff = useInstalledAppsStore(
    (s) => s.isRetryingHandoff,
  );
  const isCompletingUninstallMeasurement = useInstalledAppsStore(
    (s) => s.isCompletingMeasurement,
  );
  const uninstallRescanWait = useInstalledAppsStore((s) => s.rescanWait);
  const uninstallSessionError = useInstalledAppsStore((s) => s.sessionError);
  const loadInstalledApps = useInstalledAppsStore((s) => s.loadInstalledApps);
  const syncActiveUninstallSession = useInstalledAppsStore(
    (s) => s.syncActiveSession,
  );
  const openUninstallReview = useInstalledAppsStore((s) => s.openReview);
  const closeUninstallReview = useInstalledAppsStore((s) => s.closeReview);
  const confirmAndStartUninstallHandoff = useInstalledAppsStore(
    (s) => s.confirmAndStartHandoff,
  );
  const retryUninstallHandoff = useInstalledAppsStore((s) => s.retryHandoff);
  const beginDoneUninstallRescan = useInstalledAppsStore(
    (s) => s.beginDoneRescan,
  );
  const handleObservedUninstallScan = useInstalledAppsStore(
    (s) => s.handleObservedScanResult,
  );
  const cancelUninstallTracking = useInstalledAppsStore(
    (s) => s.cancelTracking,
  );
  const dismissMeasuredUninstallSession = useInstalledAppsStore(
    (s) => s.dismissMeasuredSession,
  );

  const summaryViewsByVolume = useSummaryStore((s) => s.viewsByVolume);
  const aiProviderStatus = useSummaryStore((s) => s.providerStatus);
  const isUpdatingAiKey = useSummaryStore((s) => s.isUpdatingKey);
  const aiKeyStatusMessage = useSummaryStore((s) => s.keyStatusMessage);
  const aiKeyError = useSummaryStore((s) => s.keyError);
  const loadSummaryForVolume = useSummaryStore((s) => s.loadSummaryForVolume);
  const openAiPayloadPreview = useSummaryStore((s) => s.openAiPayloadPreview);
  const closeAiPayloadPreview = useSummaryStore((s) => s.closeAiPayloadPreview);
  const approveAndSendAiSummary = useSummaryStore(
    (s) => s.approveAndSendAiSummary,
  );
  const dismissAiError = useSummaryStore((s) => s.dismissAiError);
  const loadAiProviderStatus = useSummaryStore((s) => s.loadProviderStatus);
  const saveProviderApiKey = useSummaryStore((s) => s.saveProviderApiKey);
  const clearProviderApiKey = useSummaryStore((s) => s.clearProviderApiKey);

  // Startup initialization runs once outside React render calculations
  useEffect(() => {
    void initializeSettings();
    void loadVolumes();
    void loadMonitoringStatus();
    void loadAiProviderStatus();
    void syncActiveUninstallSession();

    let unlistenScan: (() => void) | undefined;
    let unlistenMonitor: (() => void) | undefined;
    let mounted = true;

    void initScanEvents().then((fn) => {
      if (mounted) {
        unlistenScan = fn;
      } else {
        fn();
      }
    });

    void initMonitoringEvents({
      onSampleCompleted: () => {
        void refreshActiveVolume();
      },
      onOpenVolumeRequested: (payload) => {
        void selectVolume(payload.volumeId);
        setActivePage("overview");
      },
    }).then((fn) => {
      if (mounted) {
        unlistenMonitor = fn;
      } else {
        fn();
      }
    });

    return () => {
      mounted = false;
      if (unlistenScan) {
        unlistenScan();
      }
      if (unlistenMonitor) {
        unlistenMonitor();
      }
    };
  }, [
    initializeSettings,
    loadVolumes,
    loadMonitoringStatus,
    loadAiProviderStatus,
    syncActiveUninstallSession,
    initScanEvents,
    initMonitoringEvents,
    refreshActiveVolume,
    selectVolume,
    setActivePage,
  ]);

  const prevSelectedVolumeIdRef = useRef<string | null>(selectedVolumeId);

  // Load persisted SQLite scan summary, snapshots, and runway state whenever the selected volume changes,
  // synchronize the temporary-file preview to the newly selected volume, and invalidate manual safety/selection state on drive switch.
  useEffect(() => {
    const prevVolumeId = prevSelectedVolumeIdRef.current;
    prevSelectedVolumeIdRef.current = selectedVolumeId;
    if (prevVolumeId !== null && prevVolumeId !== selectedVolumeId) {
      invalidateManualSafetyState();
    } else {
      closeManualContextMenu();
    }
    syncActiveVolumePreview(selectedVolumeId);
    if (selectedVolumeId !== null) {
      void loadLatestSummaryForVolume(selectedVolumeId);
      void loadSnapshotsForVolume(selectedVolumeId);
      void loadRunwayForVolume(selectedVolumeId);
    }
  }, [
    selectedVolumeId,
    syncActiveVolumePreview,
    invalidateManualSafetyState,
    closeManualContextMenu,
    loadLatestSummaryForVolume,
    loadSnapshotsForVolume,
    loadRunwayForVolume,
  ]);

  // Defer Quarantine slot disk enumeration until the Cleanup page is opened,
  // and revoke any pending Cleanup confirmation authorization when navigating away.
  useEffect(() => {
    if (resolvedPage === "cleanup") {
      if (selectedVolumeId !== null) {
        void loadCleanupOverview(selectedVolumeId);
      }
    } else {
      cancelCleanupConfirmation(selectedVolumeId);
    }
  }, [
    resolvedPage,
    selectedVolumeId,
    loadCleanupOverview,
    cancelCleanupConfirmation,
  ]);

  const usableScanSummary =
    selectedVolumeId !== null
      ? (usableSummariesByVolume[selectedVolumeId] ?? null)
      : null;
  const lastScanAttempt =
    selectedVolumeId !== null
      ? (lastAttemptByVolume[selectedVolumeId] ?? null)
      : null;
  const isLoadingScanSummary =
    selectedVolumeId !== null
      ? (loadingSummaryByVolume[selectedVolumeId] ?? false)
      : false;
  const scanError =
    selectedVolumeId !== null ? (errorByVolume[selectedVolumeId] ?? null) : null;
  const detectiveView =
    selectedVolumeId !== null
      ? detectiveViewsByVolume[selectedVolumeId]
      : undefined;
  const activeRunway =
    selectedVolumeId !== null
      ? (runwayByVolume[selectedVolumeId] ?? cleanupOverview?.runway ?? null)
      : null;
  const activeSummaryView =
    selectedVolumeId !== null
      ? summaryViewsByVolume[selectedVolumeId]
      : undefined;
  const cleanupPreviewForVolume =
    selectedVolumeId !== null
      ? (cleanupPreviewByVolume[selectedVolumeId] ??
        (cleanupPreview?.targetVolumeId === selectedVolumeId
          ? cleanupPreview
          : null))
      : null;
  const snapshotCountForSummary = detectiveView?.snapshots.length ?? 0;
  const activeFromSnapId = detectiveView?.fromSnapshotId ?? null;
  const activeToSnapId = detectiveView?.toSnapshotId ?? null;

  // Refresh the deterministic offline summary locally whenever drive, snapshot set, or unit system changes
  useEffect(() => {
    if (selectedVolumeId !== null) {
      void loadSummaryForVolume({
        volumeId: selectedVolumeId,
        ...(activeFromSnapId ? { fromSnapshotId: activeFromSnapId } : {}),
        ...(activeToSnapId ? { toSnapshotId: activeToSnapId } : {}),
      });
    }
  }, [
    selectedVolumeId,
    snapshotCountForSummary,
    activeFromSnapId,
    activeToSnapId,
    settings.unitSystem,
    settings.aiSummaryMode,
    loadSummaryForVolume,
  ]);

  // Whenever a live usable scan completes during this session on the selected volume,
  // refresh snapshots and volume_observations so auto-captured snapshots appear immediately.
  const latestScanId = usableScanSummary?.scanId ?? null;
  const didLiveScanFinish =
    latestScanId !== null && Boolean(finishedScanIds[latestScanId]);
  useEffect(() => {
    if (selectedVolumeId !== null && didLiveScanFinish) {
      void loadSnapshotsForVolume(selectedVolumeId);
      void setHistoryRange(useDriveStore.getState().historyRange);
      if (platformProfile.supportsWindowsAppUninstall) {
        void loadInstalledApps();
      }
    }
  }, [
    selectedVolumeId,
    latestScanId,
    didLiveScanFinish,
    platformProfile.supportsWindowsAppUninstall,
    loadInstalledApps,
    loadSnapshotsForVolume,
    setHistoryRange,
  ]);

  // Complete tracked uninstall measurement ONLY when the exact bound scan ID for the tracked
  // volume finishes (never forwarding an earlier completed scan while scanId is still pending).
  const trackedRescanVolumeId = uninstallRescanWait?.volumeId ?? null;
  const trackedRescanScanId = uninstallRescanWait?.scanId ?? null;
  const trackedRescanAttempt =
    trackedRescanVolumeId !== null && trackedRescanScanId !== null
      ? (finishedSummariesById[trackedRescanScanId] ??
        (lastAttemptByVolume[trackedRescanVolumeId]?.scanId ===
        trackedRescanScanId
          ? lastAttemptByVolume[trackedRescanVolumeId]
          : null))
      : null;
  const trackedRescanFinished =
    trackedRescanAttempt !== null &&
    trackedRescanAttempt.volumeId === trackedRescanVolumeId &&
    trackedRescanAttempt.scanId === trackedRescanScanId &&
    Boolean(finishedScanIds[trackedRescanAttempt.scanId]);
  useEffect(() => {
    if (
      uninstallRescanWait !== null &&
      uninstallRescanWait.scanId !== null &&
      trackedRescanAttempt !== null &&
      trackedRescanFinished
    ) {
      void handleObservedUninstallScan(trackedRescanAttempt, async () => {
        await refreshActiveVolume();
        void loadInstalledApps();
        void setHistoryRange(useDriveStore.getState().historyRange);
      });
    }
  }, [
    uninstallRescanWait,
    trackedRescanAttempt,
    trackedRescanFinished,
    handleObservedUninstallScan,
    refreshActiveVolume,
    loadInstalledApps,
    setHistoryRange,
  ]);

  // Complete post-manual-removal fresh rescan ONLY when the exact bound scan ID finishes
  // (reusing the exact same anti-stale-scan guard as uninstall rescanning).
  const removalRescanVolId =
    manualRemovalRescan?.status === "rescanning"
      ? manualRemovalRescan.volumeId
      : null;
  const removalRescanScanId =
    manualRemovalRescan?.status === "rescanning"
      ? manualRemovalRescan.scanId
      : null;
  const removalRescanAttempt =
    removalRescanVolId !== null && removalRescanScanId !== null
      ? (finishedSummariesById[removalRescanScanId] ??
        (lastAttemptByVolume[removalRescanVolId]?.scanId === removalRescanScanId
          ? lastAttemptByVolume[removalRescanVolId]
          : null))
      : null;
  const removalRescanFinished =
    removalRescanAttempt !== null &&
    removalRescanAttempt.volumeId === removalRescanVolId &&
    removalRescanAttempt.scanId === removalRescanScanId &&
    Boolean(finishedScanIds[removalRescanAttempt.scanId]);
  useEffect(() => {
    if (
      manualRemovalRescan !== null &&
      manualRemovalRescan.status === "rescanning" &&
      manualRemovalRescan.scanId !== null &&
      removalRescanAttempt !== null &&
      removalRescanFinished
    ) {
      void handleObservedRemovalScan(removalRescanAttempt, async (volId) => {
        await refreshActiveVolume();
        void setHistoryRange(useDriveStore.getState().historyRange);
        return (
          useDriveStore
            .getState()
            .volumes.find((v) => v.volumeId === volId) ?? null
        );
      });
    }
  }, [
    manualRemovalRescan,
    removalRescanAttempt,
    removalRescanFinished,
    handleObservedRemovalScan,
    refreshActiveVolume,
    setHistoryRange,
  ]);

  const snapshots = detectiveView?.snapshots ?? [];
  const hasVolumeBaseline = snapshots.some((s) => s.isBaseline);
  const isCurrentScanSaved =
    usableScanSummary !== null &&
    snapshots.some((s) => s.scanId === usableScanSummary.scanId);

  const handleQuickSaveCurrentScan = () => {
    if (
      selectedVolumeId !== null &&
      usableScanSummary !== null &&
      usableScanSummary.hasNestedTree
    ) {
      void saveSnapshotForVolume(selectedVolumeId, usableScanSummary.scanId, {
        setAsBaseline: !hasVolumeBaseline,
      });
    }
  };

  const handleAnalyzeAlertVolume = (volumeId: string, alertId: string) => {
    void selectVolume(volumeId);
    setActivePage("overview");
    invalidateManualSafetyState(volumeId);
    invalidateCleanupPreviewForScan(volumeId);
    void startScan(volumeId);
    void acknowledgeAlert({ alertId });
  };

  const handleOpenRootFolder = (folderName: string) => {
    if (selectedVolumeId !== null) {
      setBrowseMode(selectedVolumeId, "folders");
      if (usableScanSummary !== null) {
        queueOpenRootFolder(
          selectedVolumeId,
          usableScanSummary.scanId,
          folderName,
        );
      }
    }
    setActivePage("explorer");
  };

  const trayAvailable = monitoringStatus?.trayAvailable ?? true;
  const willHideToTray =
    Boolean(monitoringStatus?.anyEnabled) &&
    trayAvailable &&
    settings.closeToTrayWhenMonitoring;
  const willMinimizeFallback =
    Boolean(monitoringStatus?.anyEnabled) &&
    !trayAvailable &&
    settings.closeToTrayWhenMonitoring;

  const isScanBusy =
    isStartingScan ||
    (activeScan !== null &&
      (activeScan.status === "running" || activeScan.status === "cancelling"));
  const isCleanupScanBusy = isScanningCleanupDrive || isPreviewingCleanup;

  const handleEscapeCancelActiveWork = (): boolean => {
    if (
      activeScan !== null &&
      activeScan.status === "running" &&
      !isCancellingScan
    ) {
      void cancelActiveScan();
      return true;
    }
    if (isCleanupScanBusy) {
      void cancelCleanupOp();
      return true;
    }
    return false;
  };

  const hasAlertBanner =
    Boolean(monitoringStatus && monitoringStatus.unacknowledgedAlertCount > 0);
  const hasManualDeleteBanner = Boolean(
    manualDeleteReport || manualDeleteError,
  );
  const hasUninstallTrackingBanner = Boolean(
    platformProfile.supportsWindowsAppUninstall &&
      activeUninstallSession &&
      activeUninstallSession.status !== "cancelled",
  );

  const handleDoneUninstallRescan = () => {
    void beginDoneUninstallRescan({
      activeScan,
      isCleanupScanBusy,
      startScan: async (trackedVolumeId) => {
        invalidateManualSafetyState(trackedVolumeId);
        invalidateCleanupPreviewForScan(trackedVolumeId);
        return startScan(trackedVolumeId);
      },
      getScanSnapshot: () => {
        const s = useScanStore.getState();
        return {
          activeScan: s.activeScan,
          lastAttemptByVolume: s.lastAttemptByVolume,
          finishedSummariesById: s.finishedSummariesById,
          errorByVolume: s.errorByVolume,
        };
      },
      onAfterMeasure: async () => {
        await refreshActiveVolume();
        void loadInstalledApps();
        void setHistoryRange(useDriveStore.getState().historyRange);
      },
    });
  };

  const handleConfirmManualDelete = async () => {
    const activeScanIdForTarget =
      manualActiveInspection !== null
        ? (usableSummariesByVolume[manualActiveInspection.volumeId]?.scanId ??
          null)
        : null;

    await executeConfirmedManualDelete({
      activeScanId: activeScanIdForTarget,
      onAfterDelete: async (report, deletedPathKeys) => {
        if (deletedPathKeys.length > 0) {
          const deletedSet = new Set(deletedPathKeys);
          useCleanupStore.setState((prev) => {
            const prunePreview = (
              p: typeof prev.preview,
            ): typeof prev.preview => {
              if (!p) {
                return p;
              }
              const remaining = p.candidates.filter(
                (c) => !deletedSet.has(normalizeWinPathKey(c.path)),
              );
              if (remaining.length === p.candidates.length) {
                return p;
              }
              return {
                ...p,
                candidates: remaining,
                totalAllocatedBytes: remaining.reduce(
                  (acc, c) => acc + c.allocatedBytes,
                  0,
                ),
                totalLogicalBytes: remaining.reduce(
                  (acc, c) => acc + c.logicalBytes,
                  0,
                ),
              };
            };

            const nextPreview = prunePreview(prev.preview);
            const targetPreviewForReport =
              prev.previewByVolume[report.volumeId];
            const prunedForVolume = prunePreview(
              targetPreviewForReport ?? null,
            );
            const nextPreviewByVolume =
              prunedForVolume && prunedForVolume !== targetPreviewForReport
                ? {
                    ...prev.previewByVolume,
                    [report.volumeId]: prunedForVolume,
                  }
                : prev.previewByVolume;

            if (
              nextPreview === prev.preview &&
              nextPreviewByVolume === prev.previewByVolume
            ) {
              return prev;
            }

            const nextSelected: Record<string, boolean> = {};
            if (nextPreview) {
              for (const c of nextPreview.candidates) {
                if (prev.selectedCandidateIds[c.candidateId]) {
                  nextSelected[c.candidateId] = true;
                }
              }
            }
            return {
              ...prev,
              selectedCandidateIds: nextSelected,
              preview: nextPreview,
              previewByVolume: nextPreviewByVolume,
            };
          });
        }
        await refreshActiveVolume();
        void loadRunwayForVolume(report.volumeId);
        void setHistoryRange(useDriveStore.getState().historyRange);
        if (report.deletedFilesCount > 0) {
          void beginPostRemovalRescan({
            report,
            activeScan: useScanStore.getState().activeScan,
            isCleanupScanBusy,
            startScan: async (trackedVolumeId) => {
              invalidateManualSafetyState(trackedVolumeId);
              invalidateCleanupPreviewForScan(trackedVolumeId);
              return startScan(trackedVolumeId);
            },
            getScanSnapshot: () => {
              const s = useScanStore.getState();
              return {
                activeScan: s.activeScan,
                lastAttemptByVolume: s.lastAttemptByVolume,
                finishedSummariesById: s.finishedSummariesById,
                errorByVolume: s.errorByVolume,
              };
            },
            readFreshVolume: async (volId) => {
              await refreshActiveVolume();
              void setHistoryRange(useDriveStore.getState().historyRange);
              return (
                useDriveStore
                  .getState()
                  .volumes.find((v) => v.volumeId === volId) ?? null
              );
            },
          });
        }
      },
    });
  };

  return (
    <AppShell
      activePage={resolvedPage}
      settings={settings}
      selectedVolume={selectedVolume}
      willHideToTray={willHideToTray}
      willMinimizeFallback={willMinimizeFallback}
      onEscapeCancelActiveWork={handleEscapeCancelActiveWork}
      alertBanner={
        hasAlertBanner ||
        willMinimizeFallback ||
        hasManualDeleteBanner ||
        hasUninstallTrackingBanner ? (
          <div className="space-y-2.5">
            {hasUninstallTrackingBanner ? (
              <UninstallTrackingBanner
                session={activeUninstallSession}
                isRetryingHandoff={isRetryingUninstallHandoff}
                isCompletingMeasurement={isCompletingUninstallMeasurement}
                sessionError={uninstallSessionError}
                currentSelectedVolumeId={selectedVolumeId}
                unitSystem={settings.unitSystem}
                onDoneRescan={handleDoneUninstallRescan}
                onRetryHandoff={() => {
                  void retryUninstallHandoff();
                }}
                onCancelTracking={() => {
                  void cancelUninstallTracking();
                }}
                onDismissMeasured={() => {
                  void dismissMeasuredUninstallSession();
                }}
              />
            ) : null}
            {willMinimizeFallback ? (
              <div
                role="status"
                aria-label="System tray fallback status"
                className="flex flex-wrap items-center justify-between gap-3 rounded-[var(--radius-md)] border border-[var(--color-warning)]/40 bg-[var(--color-warning-muted)] px-4 py-2.5 text-xs text-[var(--color-text-secondary)]"
              >
                <div className="flex items-center gap-2">
                  <TriangleAlert
                    className="h-4 w-4 shrink-0 text-[var(--color-warning)]"
                    aria-hidden="true"
                  />
                  <span>
                    <strong className="text-[var(--color-text-primary)]">
                      System tray icon unavailable:
                    </strong>{" "}
                    GRAVITY keeps this window accessible on the{" "}
                    {platformProfile.osFamily === "macos"
                      ? "Dock"
                      : platformProfile.osFamily === "linux"
                        ? "desktop taskbar"
                        : "Windows taskbar"}{" "}
                    instead of hiding when closed.
                  </span>
                </div>
                <Button
                  variant="secondary"
                  size="sm"
                  onClick={() => {
                    void quitApplication();
                  }}
                  icon={<Power className="h-3.5 w-3.5" aria-hidden="true" />}
                >
                  Quit GRAVITY
                </Button>
              </div>
            ) : null}
            {monitoringStatus &&
            monitoringStatus.unacknowledgedAlertCount > 0 ? (
              <StorageDropAlertBanner
                alerts={monitoringStatus.recentAlerts}
                unitSystem={settings.unitSystem}
                isScanRunning={isScanBusy}
                onAnalyzeVolume={handleAnalyzeAlertVolume}
                onDismissAlert={(alertId) => {
                  void acknowledgeAlert({ alertId });
                }}
                onDismissAll={() => {
                  void acknowledgeAlert();
                }}
              />
            ) : null}
            {hasManualDeleteBanner ? (
              <ManualDeleteReportBanner
                report={manualDeleteReport}
                removalRescan={manualRemovalRescan}
                error={manualDeleteError}
                unitSystem={settings.unitSystem}
                onReviewPermanentDelete={(volId, paths) => {
                  void openManualConfirmForPaths(
                    volId,
                    paths,
                    "permanent_delete",
                  );
                }}
                onDismissReport={dismissManualDeleteReport}
                onDismissError={dismissManualDeleteError}
              />
            ) : null}
          </div>
        ) : null
      }
      onSelectPage={setActivePage}
    >
      {resolvedPage === "overview" ? (
        <OverviewPage
          volumes={volumes}
          selectedVolume={selectedVolume}
          selectedVolumeId={selectedVolumeId}
          historyRange={historyRange}
          observations={observations}
          isInitialLoading={isInitialLoading}
          isRefreshing={isRefreshing}
          isSwitchingVolume={isSwitchingVolume}
          isLoadingHistory={isLoadingHistory}
          error={driveError}
          volumeDetailError={volumeDetailError}
          activeScan={activeScan}
          usableScanSummary={usableScanSummary}
          lastScanAttempt={lastScanAttempt}
          isLoadingScanSummary={isLoadingScanSummary}
          isStartingScan={isStartingScan}
          isCancellingScan={isCancellingScan}
          scanError={scanError}
          cleanupPreviewForVolume={cleanupPreviewForVolume}
          isCleanupScanRunning={isCleanupScanBusy}
          detectiveView={detectiveView}
          monitoringStatus={monitoringStatus}
          isMutatingMonitoring={isMutatingMonitoring}
          runwayForecast={activeRunway}
          summaryView={activeSummaryView}
          settings={settings}
          onSelectVolume={(id) => {
            void selectVolume(id);
          }}
          onRefresh={() => {
            void refreshActiveVolume();
          }}
          onRangeChange={(range) => {
            void setHistoryRange(range);
          }}
          onStartScan={(id) => {
            invalidateManualSafetyState(id);
            invalidateCleanupPreviewForScan(id);
            void startScan(id);
          }}
          onCancelScan={() => {
            void cancelActiveScan();
          }}
          onOpenExplorer={() => {
            if (selectedVolumeId !== null) {
              setBrowseMode(selectedVolumeId, "folders");
            }
            setActivePage("explorer");
          }}
          onOpenLargestFilesAll={() => {
            if (selectedVolumeId !== null) {
              setBrowseMode(selectedVolumeId, "largest_files");
            }
            setActivePage("explorer");
          }}
          onOpenLargestFileItem={(item) => {
            if (selectedVolumeId !== null && usableScanSummary !== null) {
              // Opening a large file never selects it automatically; clear any prior selection first.
              clearManualVolumeSelection(selectedVolumeId);
              setReadOnlyProtectedView(selectedVolumeId, false);
              setBrowseMode(selectedVolumeId, "folders");
              void openDirectoryAndReveal(
                selectedVolumeId,
                usableScanSummary.scanId,
                item.parentDirId,
                item.key,
              );
              focusFileForInspection(selectedVolumeId, {
                path: item.path,
                name: item.name,
                allocatedBytes: item.allocatedBytes,
                logicalBytes: item.logicalBytes,
                category: item.category,
                safetyHint: item.safetyHint ?? null,
              });
            }
            setActivePage("explorer");
          }}
          onOpenRootFolder={handleOpenRootFolder}
          onOpenDetective={() => {
            setActivePage("detective");
          }}
          onOpenHistory={() => {
            setActivePage("history");
          }}
          onOpenChanges={() => {
            setActivePage("changes");
          }}
          onOpenCleanup={() => {
            setActivePage("cleanup");
          }}
          onFindTemporaryFiles={() => {
            setActivePage("cleanup");
            if (
              selectedVolumeId !== null &&
              !isScanBusy &&
              !isCleanupScanBusy
            ) {
              void runDriveCleanupScan(selectedVolumeId);
            }
          }}
          onToggleVolumeMonitoring={(volId, enabled) => {
            void setVolumeMonitoring(volId, enabled).then(() =>
              refreshActiveVolume(),
            );
          }}
          onSaveCurrentScanAsSnapshot={handleQuickSaveCurrentScan}
          onAskSummaryQuestion={(req) => {
            void loadSummaryForVolume(req);
          }}
        />
      ) : null}

      {resolvedPage === "explorer" ? (
        <StorageExplorerPage
          volumes={volumes}
          selectedVolume={selectedVolume}
          activeScan={activeScan}
          usableScanSummary={usableScanSummary}
          lastScanAttempt={lastScanAttempt}
          isLoadingScanSummary={isLoadingScanSummary}
          isStartingScan={isStartingScan}
          isCancellingScan={isCancellingScan}
          isCleanupScanRunning={isCleanupScanBusy}
          scanError={scanError}
          settings={settings}
          onSelectVolume={(id) => {
            void selectVolume(id);
          }}
          onStartScan={(id) => {
            invalidateManualSafetyState(id);
            invalidateCleanupPreviewForScan(id);
            void startScan(id);
          }}
          onCancelScan={() => {
            void cancelActiveScan();
          }}
          isScanSavedAsSnapshot={isCurrentScanSaved}
          hasVolumeBaseline={hasVolumeBaseline}
          isSavingSnapshot={detectiveView?.isSavingSnapshot ?? false}
          skippedSnapshotNotice={detectiveView?.skippedSnapshotNotice ?? null}
          onSaveSnapshot={handleQuickSaveCurrentScan}
        />
      ) : null}

      {resolvedPage === "changes" ? (
        <ChangesPage
          volumes={volumes}
          selectedVolume={selectedVolume}
          observations={observations}
          range={historyRange}
          isLoadingHistory={isLoadingHistory}
          activeScan={activeScan}
          usableScanSummary={usableScanSummary}
          isStartingScan={isStartingScan}
          isCancellingScan={isCancellingScan}
          isCleanupScanRunning={isCleanupScanBusy}
          scanError={scanError}
          detectiveView={detectiveView}
          summaryView={activeSummaryView}
          monitoringStatus={monitoringStatus}
          isMutatingMonitoring={isMutatingMonitoring}
          isSamplingNow={isSamplingNow}
          monitoringError={monitoringError}
          monitoringBanner={monitoringBanner}
          runwayForecast={activeRunway}
          settings={settings}
          activeSubView={changesSubView}
          onSelectSubView={setChangesSubView}
          onSelectVolume={(id) => {
            void selectVolume(id);
          }}
          onRangeChange={(range) => {
            void setHistoryRange(range);
          }}
          onStartScan={(id) => {
            invalidateManualSafetyState(id);
            invalidateCleanupPreviewForScan(id);
            void startScan(id);
          }}
          onCancelScan={() => {
            void cancelActiveScan();
          }}
          onOpenRootFolder={handleOpenRootFolder}
          onSaveSnapshot={(volId, scanId, opts) => {
            void saveSnapshotForVolume(volId, scanId, opts);
          }}
          onSetBaseline={(volId, snapId) => {
            void setBaselineForVolume(volId, snapId);
          }}
          onDeleteSnapshot={(volId, snapId) => {
            void deleteSnapshotForVolume(volId, snapId);
          }}
          onSelectComparisonPair={(volId, fromId, toId) => {
            void selectComparisonPair(volId, fromId, toId);
          }}
          onResetComparisonPair={(volId) => {
            void resetComparisonToBaselineAndLatest(volId);
          }}
          onInspectFolder={(volId, relPath) => {
            void inspectDiffFolder(volId, relPath);
          }}
          onSortChange={(volId, field) => {
            void setInspectorSort(volId, field);
          }}
          onLoadMoreRows={(volId) => {
            void loadMoreDiffRows(volId);
          }}
          onAskSummaryQuestion={(req) => {
            void loadSummaryForVolume(req);
          }}
          onRequestAiPreview={(req) => {
            void openAiPayloadPreview(req);
          }}
          onCancelAiPreview={() => {
            if (selectedVolumeId !== null) {
              closeAiPayloadPreview(selectedVolumeId);
            }
          }}
          onApproveAiSend={() => {
            if (selectedVolumeId !== null) {
              void approveAndSendAiSummary(selectedVolumeId);
            }
          }}
          onDismissAiError={() => {
            if (selectedVolumeId !== null) {
              dismissAiError(selectedVolumeId);
            }
          }}
          onOpenSettings={() => {
            setActivePage("settings");
          }}
          onToggleVolumeMonitoring={(volId, enabled) => {
            void setVolumeMonitoring(volId, enabled).then(() =>
              refreshActiveVolume(),
            );
          }}
          onSetMonitoringPaused={(paused) => {
            void setMonitoringPaused(paused).then(() => {
              void initializeSettings();
              void refreshActiveVolume();
            });
          }}
          onSampleNow={() => {
            void sampleNow().then(() => refreshActiveVolume());
          }}
          onAnalyzeAlertVolume={handleAnalyzeAlertVolume}
          onAcknowledgeAlert={(alertId) => {
            void acknowledgeAlert(alertId ? { alertId } : undefined);
          }}
          onQuitApp={() => {
            void quitApplication();
          }}
        />
      ) : null}

      {resolvedPage === "cleanup" ? (
        <CleanupPage
          volumes={volumes}
          selectedVolume={selectedVolume}
          settings={settings}
          overview={cleanupOverview}
          runway={activeRunway}
          preview={cleanupPreview}
          selectedCandidateIds={selectedCandidateIds}
          lastBatchReport={lastBatchReport}
          lastDeleteReport={lastDeleteReport}
          pendingRestoreConflict={pendingRestoreConflict}
          isLoadingOverview={isLoadingCleanupOverview}
          isMutatingScope={isMutatingCleanupScope}
          isPreviewing={isPreviewingCleanup}
          isScanningDrive={isScanningCleanupDrive}
          isGeneralScanRunning={isScanBusy}
          isMoving={isMovingCleanup}
          isDeleting={isDeletingCleanup}
          restoringItemId={restoringItemId}
          error={cleanupError}
          statusBanner={cleanupBanner}
          onSelectVolume={(id) => {
            void selectVolume(id);
          }}
          onBrowseFolder={(title) => browseCleanupFolder(title)}
          onAddScope={(rootPath) => addCleanupScope(rootPath, selectedVolumeId)}
          onToggleScopeEnabled={(scopeId, enabled) => {
            void toggleCleanupScopeEnabled(scopeId, enabled, selectedVolumeId);
          }}
          onRemoveScope={(scopeId) => {
            void removeCleanupScope(scopeId, selectedVolumeId);
          }}
          onSetQuarantineLocation={(customPath) => {
            void setCleanupQuarantineLocation(customPath, selectedVolumeId).then(
              () => initializeSettings(),
            );
          }}
          onSetStaleBuildDays={(days) => {
            void setCleanupStaleBuildDays(days, selectedVolumeId).then(() =>
              initializeSettings(),
            );
          }}
          onRunPreview={() => {
            void runCleanupPreview(selectedVolumeId);
          }}
          onRunDriveScan={() => {
            if (selectedVolumeId !== null) {
              void runDriveCleanupScan(selectedVolumeId);
            }
          }}
          onCancelOp={() => {
            void cancelCleanupOp();
          }}
          onToggleCandidate={toggleCandidateSelection}
          onSelectSafeTemp={selectSafeTempCandidates}
          onClearSelection={clearCandidateSelection}
          onConfirmMoveSelected={async () => {
            await executeApprovedCleanupMove(selectedVolumeId);
            await refreshActiveVolume();
          }}
          onConfirmDeleteSelected={async () => {
            await executeApprovedCleanupDelete(selectedVolumeId);
            await refreshActiveVolume();
          }}
          onRestoreItem={(item, resolution) => {
            void restoreQuarantineItem(
              item,
              resolution,
              selectedVolumeId,
            ).then(() => refreshActiveVolume());
          }}
          onClearRestoreConflict={clearRestoreConflict}
          onOpenHistory={() => {
            setActivePage("history");
          }}
        />
      ) : null}

      {resolvedPage === "settings" ? (
        <SettingsPage
          settings={settings}
          appInfo={appInfo}
          isSaving={isSavingSettings}
          error={settingsError}
          statusBanner={statusBanner}
          aiProviderStatus={aiProviderStatus}
          isUpdatingAiKey={isUpdatingAiKey}
          aiKeyStatusMessage={aiKeyStatusMessage}
          aiKeyError={aiKeyError}
          onUpdatePatch={(patch) => {
            void updateSettingsPatch(patch).then(() => {
              void loadMonitoringStatus();
              void loadAiProviderStatus();
            });
          }}
          onRestoreDefaults={() => {
            void restoreDefaults().then(() => {
              void loadMonitoringStatus();
              void loadAiProviderStatus();
            });
          }}
          onSaveAiApiKey={(rawKey) => saveProviderApiKey(rawKey)}
          onClearAiApiKey={() => {
            void clearProviderApiKey();
          }}
        />
      ) : null}

      <FileContextMenu
        menu={manualContextMenu}
        unitSystem={settings.unitSystem}
        matchedInstalledApp={
          platformProfile.supportsWindowsAppUninstall &&
          manualContextMenu !== null &&
          manualContextMenu.targetFiles.length === 1
            ? findMatchingInstalledAppForPath(
                installedAppEntries,
                manualContextMenu.targetFiles[0]?.path,
              )
            : null
        }
        onMoveToRecycleBin={() => openManualConfirmFromMenu("recycle_bin")}
        onDeletePermanently={() =>
          openManualConfirmFromMenu("permanent_delete")
        }
        onUninstallApp={(entry) => openUninstallReview(entry)}
        onClose={closeManualContextMenu}
      />

      <ManualDeleteModal
        open={manualConfirmOpen}
        inspection={manualActiveInspection}
        mixedSelectionNotice={manualMixedNotice}
        unitSystem={settings.unitSystem}
        isDeleting={isManualDeleting}
        onCancel={cancelManualConfirmation}
        onConfirmDelete={() => {
          void handleConfirmManualDelete();
        }}
      />

      {platformProfile.supportsWindowsAppUninstall ? (
        <UninstallReviewModal
          entry={uninstallReviewEntry}
          isStarting={isStartingUninstallHandoff}
          error={uninstallSessionError}
          unitSystem={settings.unitSystem}
          onCancel={closeUninstallReview}
          onConfirmHandoff={() => {
            void confirmAndStartUninstallHandoff().then((sess) => {
              if (
                sess &&
                sess.status === "awaiting_return" &&
                sess.uninstallerExited &&
                sess.verificationState === "no_longer_detected" &&
                sess.baseline?.isStableVolumeId
              ) {
                handleDoneUninstallRescan();
              }
            });
          }}
        />
      ) : null}
    </AppShell>
  );
}
