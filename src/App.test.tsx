import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";
import { App } from "./App";
import {
  setInstalledAppsServiceForTests,
  useInstalledAppsStore,
} from "./features/apps/installedAppsStore";
import {
  setCleanupServiceForTests,
  useCleanupStore,
} from "./features/cleanup/cleanupStore";
import { useManualDeleteStore } from "./features/cleanup/manualDeleteStore";
import { useDetectiveStore } from "./features/detective/detectiveStore";
import { useDriveStore } from "./features/drives/driveStore";
import { useExplorerStore } from "./features/explorer/explorerStore";
import {
  INITIAL_MONITORING_STATUS,
  useMonitoringStore,
} from "./features/monitoring/monitoringStore";
import { useNavigationStore } from "./features/navigation/navigationStore";
import { useScanStore } from "./features/scanner/scanStore";
import { useSettingsStore } from "./features/settings/settingsStore";
import { useSummaryStore } from "./features/summary/summaryStore";
import { GravityIpcError } from "./types/ipc";
import type {
  DetectiveFolderInspectorResponse,
  SnapshotComparisonOverview,
  SnapshotSummary,
} from "./types/detective";
import type { FileSafetyInspectionItem } from "./types/cleanup";
import type { VolumeInfo } from "./types/drive";
import type { ExplorerListingResponse } from "./types/explorer";
import type { UninstallTrackingSession } from "./types/installedApps";
import { compareEstimateWithWindowsUsed, type ScanSummary } from "./types/scan";
import { DEFAULT_USER_SETTINGS } from "./types/settings";

const INITIAL_EXPLORER_STATE = useExplorerStore.getState();
const INITIAL_DETECTIVE_STATE = useDetectiveStore.getState();
const INITIAL_MONITORING_STORE_STATE = useMonitoringStore.getState();
const INITIAL_CLEANUP_STORE_STATE = useCleanupStore.getState();
const INITIAL_MANUAL_DELETE_STORE_STATE = useManualDeleteStore.getState();
const INITIAL_INSTALLED_APPS_STORE_STATE = useInstalledAppsStore.getState();
const INITIAL_SUMMARY_STORE_STATE = useSummaryStore.getState();

const READY_DRIVE_C: VolumeInfo = {
  volumeId: "vol:{c0000000-0000-0000-0000-000000000001}",
  stableIdKind: "volume_guid",
  isStableId: true,
  driveLetter: "C",
  mountPoint: "C:\\",
  label: "System",
  displayName: "System (C:)",
  fileSystem: "NTFS",
  driveType: "fixed",
  isRemovable: false,
  status: "ready",
  capacity: {
    totalBytes: 255_250_657_280,
    usedBytes: 198_230_261_760,
    freeBytes: 57_020_395_520,
    availableFreeBytes: 57_020_395_520,
    percentUsed: 77.66,
    hasQuotaRestriction: false,
  },
  callerAvailableFreeBytes: 57_020_395_520,
  unavailableReason: null,
  statusMessage: null,
  observedAt: "2026-12-04T00:35:00Z",
};

const UNAVAILABLE_USB_F: VolumeInfo = {
  volumeId: "vol:{f0000000-0000-0000-0000-000000000002}",
  stableIdKind: "volume_guid",
  isStableId: true,
  driveLetter: "F",
  mountPoint: "F:\\",
  label: null,
  displayName: "Removable Disk (F:)",
  fileSystem: null,
  driveType: "removable",
  isRemovable: true,
  status: "unavailable",
  capacity: null,
  callerAvailableFreeBytes: null,
  unavailableReason: "media_not_present",
  statusMessage: "No media is currently inserted in this removable drive.",
  observedAt: "2026-12-04T00:35:00Z",
};

const QUOTA_UNRELIABLE_TOTAL_Q: VolumeInfo = {
  volumeId: "vol:{q0000000-0000-0000-0000-000000000003}",
  stableIdKind: "volume_guid",
  isStableId: true,
  driveLetter: "Q",
  mountPoint: "Q:\\",
  label: "QuotaVol",
  displayName: "QuotaVol (Q:)",
  fileSystem: "NTFS",
  driveType: "fixed",
  isRemovable: false,
  status: "unavailable",
  capacity: null,
  callerAvailableFreeBytes: 85_899_345_920,
  unavailableReason: "unreliable_volume_total",
  statusMessage:
    "Windows could not provide a reliable volume-wide total capacity under standard user privileges (caller total is quota-limited or unverified).",
  observedAt: "2026-12-04T00:35:00Z",
};

const SAMPLE_SCAN_SUMMARY_C: ScanSummary = {
  scanId: "scan-c-1",
  volumeId: READY_DRIVE_C.volumeId,
  mountPointAtScan: "C:\\",
  startedAt: "2026-12-04T11:50:00.000Z",
  finishedAt: "2026-12-04T11:50:06.200Z",
  durationMs: 6200,
  outcome: "partial",
  failureReason: null,
  hasNestedTree: true,
  filesCount: 145_320,
  foldersCount: 24_110,
  scannedLogicalBytes: 171_798_691_840, // 160.00 GiB
  scannedAllocatedBytes: 173_946_175_488, // 162.00 GiB
  volumeTotalBytesAtScan: 255_250_657_280,
  volumeUsedBytesAtScan: 198_230_261_760, // 184.62 GiB
  windowsComparison: compareEstimateWithWindowsUsed(
    173_946_175_488,
    198_230_261_760,
  ),
  skippedAccessDeniedCount: 3,
  skippedReparseCount: 12,
  skippedIoErrorCount: 0,
  vanishedDuringScanCount: 2,
  topEntries: [
    {
      name: "Users",
      relativePath: "Users",
      kind: "directory",
      allocatedBytes: 96_636_764_160, // 90.00 GiB
      logicalBytes: 95_563_022_336,
      filesCount: 84_000,
      foldersCount: 14_200,
      skippedCount: 1,
    },
    {
      name: "Windows",
      relativePath: "Windows",
      kind: "directory",
      allocatedBytes: 42_949_672_960, // 40.00 GiB
      logicalBytes: 45_097_156_608,
      filesCount: 48_000,
      foldersCount: 8_100,
      skippedCount: 2,
    },
  ],
  skippedSamples: [
    {
      path: "C:\\System Volume Information",
      reason: "access_denied",
      detail: "Win32 error 5",
    },
    {
      path: "C:\\Documents and Settings",
      reason: "junction_or_mount_point",
      detail: null,
    },
  ],
};

describe("GRAVITY desktop shell, Phase 02 scanner UI, and pages", () => {
  beforeEach(() => {
    useNavigationStore.setState({
      activePage: "overview",
      changesSubView: "overview",
    });
    useSettingsStore.setState({
      settings: { ...DEFAULT_USER_SETTINGS },
      appInfo: {
        appName: "GRAVITY — Intelligent Storage Detective",
        tagline: "Every gigabyte has a story.",
        version: "0.1.0",
        phase: "Phase 02",
        databasePath: "C:\\Users\\Test\\AppData\\Local\\gravity.db",
        logDirectory: "C:\\Users\\Test\\AppData\\Local\\logs",
        schemaVersion: 2,
        osPlatform: "windows",
        telemetryEnabled: false,
        capabilities: undefined,
      },
      isLoaded: true,
      isSaving: false,
      error: null,
      statusBanner: null,
      initializeSettings: async () => {},
      updateSettingsPatch: async (patch) => {
        useSettingsStore.setState((prev) => ({
          settings: { ...prev.settings, ...patch, telemetryEnabled: false },
          statusBanner: "Preferences saved locally.",
        }));
      },
      toggleSidebarCollapsed: async () => {
        useSettingsStore.setState((prev) => ({
          settings: {
            ...prev.settings,
            sidebarCollapsed: !prev.settings.sidebarCollapsed,
          },
        }));
      },
      restoreDefaults: async () => {
        useSettingsStore.setState({
          settings: { ...DEFAULT_USER_SETTINGS },
          statusBanner: "Default preferences restored.",
        });
      },
    });

    useDriveStore.setState({
      volumes: [READY_DRIVE_C, UNAVAILABLE_USB_F, QUOTA_UNRELIABLE_TOTAL_Q],
      selectedVolumeId: READY_DRIVE_C.volumeId,
      selectedVolume: READY_DRIVE_C,
      historyRange: "7d",
      observations: [],
      isInitialLoading: false,
      isRefreshing: false,
      isSwitchingVolume: false,
      isLoadingHistory: false,
      error: null,
      volumeDetailError: null,
      loadVolumes: async () => {},
      selectVolume: async (id: string) => {
        const found =
          [READY_DRIVE_C, UNAVAILABLE_USB_F, QUOTA_UNRELIABLE_TOTAL_Q].find(
            (v) => v.volumeId === id,
          ) ?? null;
        useDriveStore.setState({
          selectedVolumeId: id,
          selectedVolume: found,
        });
      },
      setHistoryRange: async (range) => {
        useDriveStore.setState({ historyRange: range });
      },
      refreshActiveVolume: async () => {},
    });

    useScanStore.setState({
      activeScan: null,
      finishedScanIds: {},
      finishedSummariesById: {},
      usableSummariesByVolume: {},
      lastAttemptByVolume: {},
      loadingSummaryByVolume: {},
      loadSeqByVolume: {},
      errorByVolume: {},
      isStarting: false,
      isCancelling: false,
      initScanEvents: async () => () => {},
      loadLatestSummaryForVolume: async () => {},
      startScan: async (volumeId: string) => {
        useScanStore.setState({
          activeScan: {
            scanId: "scan-live-1",
            volumeId,
            mountPoint: "C:\\",
            status: "running",
            startedAt: "2026-12-04T11:58:00.000Z",
            elapsedMs: 1200,
            filesCount: 8420,
            foldersCount: 910,
            scannedLogicalBytes: 12_884_901_888,
            scannedAllocatedBytes: 13_000_000_000,
            skippedTotalCount: 2,
            currentPathSample: "C:\\Users\\Test\\Documents",
            finishedSummary: null,
          },
        });
      },
      cancelActiveScan: async () => {
        useScanStore.setState({
          activeScan: null,
          lastAttemptByVolume: {
            [READY_DRIVE_C.volumeId]: {
              ...SAMPLE_SCAN_SUMMARY_C,
              outcome: "cancelled",
            },
          },
        });
      },
    });

    useExplorerStore.setState(
      {
        ...INITIAL_EXPLORER_STATE,
        viewsByVolume: {},
        largestFilesByVolume: {},
        browseModeByVolume: {},
        reqSeqByVolume: {},
        largestSeqByVolume: {},
        revealSeq: 0,
      },
      true,
    );

    useDetectiveStore.setState(
      {
        ...INITIAL_DETECTIVE_STATE,
        viewsByVolume: {},
        listSeqByVolume: {},
        compareSeqByVolume: {},
        inspectSeqByVolume: {},
        loadSnapshotsForVolume: async () => {},
      },
      true,
    );

    useMonitoringStore.setState(
      {
        ...INITIAL_MONITORING_STORE_STATE,
        status: {
          ...INITIAL_MONITORING_STATUS,
          monitoredVolumes: [
            {
              volumeId: READY_DRIVE_C.volumeId,
              enabled: false,
              displayName: READY_DRIVE_C.displayName,
              mountPoint: READY_DRIVE_C.mountPoint,
              driveLetter: READY_DRIVE_C.driveLetter,
              isRemovable: false,
              isStableId: true,
              status: "disabled",
              lastCheckedAt: null,
              lastFreeBytes: READY_DRIVE_C.capacity?.freeBytes ?? null,
              lastTotalBytes: READY_DRIVE_C.capacity?.totalBytes ?? null,
              lastError: null,
              lastAlertAt: null,
              cooldownUntil: null,
            },
          ],
        },
        isLoading: false,
        isMutating: false,
        isSamplingNow: false,
        error: null,
        statusBanner: null,
        loadMonitoringStatus: async () => {},
        initMonitoringEvents: async () => () => {},
      },
      true,
    );

    setCleanupServiceForTests({
      getCleanupOverview: async () => {
        throw new Error("Unexpected real getCleanupOverview in App.test");
      },
      getVolumeRunway: async () => {
        throw new Error("Unexpected real getVolumeRunway in App.test");
      },
      pickCleanupFolder: async () => null,
      addCleanupScope: async () => {
        throw new Error("Unexpected real addCleanupScope in App.test");
      },
      setCleanupScopeEnabled: async () => {
        throw new Error("Unexpected real setCleanupScopeEnabled in App.test");
      },
      removeCleanupScope: async () => {
        throw new Error("Unexpected real removeCleanupScope in App.test");
      },
      setCleanupQuarantineLocation: async () => {
        throw new Error(
          "Unexpected real setCleanupQuarantineLocation in App.test",
        );
      },
      setCleanupStaleBuildDays: async () => {
        throw new Error("Unexpected real setCleanupStaleBuildDays in App.test");
      },
      previewCleanupCandidates: async () => {
        throw new Error("Unexpected real previewCleanupCandidates in App.test");
      },
      scanDriveCleanupCandidates: async () => {
        throw new Error(
          "Unexpected real scanDriveCleanupCandidates in App.test",
        );
      },
      cancelCleanupOperation: async () => true,
      prepareCleanupConfirmation: async (
        previewId,
        operation,
        candidateIds,
      ) => ({
        confirmationId: `cconf-default-${operation}-${previewId}`,
        previewId,
        volumeId: READY_DRIVE_C.volumeId,
        operation,
        approvedCandidateIds: [...candidateIds],
        totalAllocatedBytes: 0,
        expiresInSecs: 300,
      }),
      revokeCleanupConfirmations: async () => 0,
      revokeCleanupPreviewSession: async () => true,
      executeCleanupMove: async () => {
        throw new Error("Unexpected real executeCleanupMove in App.test");
      },
      executeCleanupDelete: async () => {
        throw new Error("Unexpected real executeCleanupDelete in App.test");
      },
      restoreQuarantineItem: async () => {
        throw new Error("Unexpected real restoreQuarantineItem in App.test");
      },
      inspectManualDeleteTargets: async () => {
        throw new Error(
          "Unexpected real inspectManualDeleteTargets in App.test",
        );
      },
      executeManualDelete: async () => {
        throw new Error("Unexpected real executeManualDelete in App.test");
      },
    });

    useCleanupStore.setState(
      {
        ...INITIAL_CLEANUP_STORE_STATE,
        overview: null,
        runwayByVolume: {},
        preview: null,
        previewByVolume: {},
        selectedCandidateIds: {},
        activeModalKind: null,
        activeConfirmation: null,
        isPreparingConfirmation: false,
        confirmSeq: 0,
        lastBatchReport: null,
        lastDeleteReport: null,
        pendingRestoreConflict: null,
        isLoadingOverview: false,
        isMutatingScope: false,
        isPreviewing: false,
        isScanningDrive: false,
        scanningVolumeId: null,
        activeVolumeId: null,
        isMoving: false,
        isDeleting: false,
        restoringItemId: null,
        error: null,
        statusBanner: null,
        loadOverview: async () => {},
        loadRunwayForVolume: async () => {},
      },
      true,
    );

    useManualDeleteStore.setState(
      {
        ...INITIAL_MANUAL_DELETE_STORE_STATE,
        selectedByVolume: {},
        anchorPathKeyByVolume: {},
        deletedByVolumeScan: {},
        safetyByVolume: {},
        safetyScanIdByVolume: {},
        checkingPathsByVolume: {},
        focusedFileByVolume: {},
        mixedSelectionNotice: null,
        contextMenu: null,
        confirmModalOpen: false,
        isOpeningConfirm: false,
        activeInspection: null,
        isDeleting: false,
        lastReport: null,
        error: null,
        inspectSeq: 0,
        safetySeq: 0,
        inspectVisibleFilesSafety: async () => {},
      },
      true,
    );

    useSummaryStore.setState(
      {
        ...INITIAL_SUMMARY_STORE_STATE,
        viewsByVolume: {},
        providerStatus: {
          mode: "off",
          providerFormat: "openai_compatible",
          endpointUrl: "",
          modelName: "",
          hasSavedApiKey: false,
          maskedKeyHint: null,
          totalRecordedRequests: 0,
          recentAuditEntries: [],
        },
        isUpdatingKey: false,
        keyStatusMessage: null,
        keyError: null,
        loadSummaryForVolume: async () => {},
        loadProviderStatus: async () => {},
      },
      true,
    );

    setInstalledAppsServiceForTests({
      listInstalledApps: async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00.000Z",
        entries: [],
        protectedOrFilteredCount: 0,
        warnings: [],
      }),
      getActiveUninstallSession: async () => null,
      startUninstallHandoff: async () => {
        throw new Error("Unexpected startUninstallHandoff in App.test");
      },
      retryUninstallHandoff: async () => {
        throw new Error("Unexpected retryUninstallHandoff in App.test");
      },
      bindUninstallRescan: async () => {
        throw new Error("Unexpected bindUninstallRescan in App.test");
      },
      completeUninstallMeasurement: async () => {
        throw new Error("Unexpected completeUninstallMeasurement in App.test");
      },
      cancelUninstallSession: async () => {
        throw new Error("Unexpected cancelUninstallSession in App.test");
      },
    });

    useInstalledAppsStore.setState(
      {
        ...INITIAL_INSTALLED_APPS_STORE_STATE,
        supported: true,
        unsupportedReason: null,
        entries: [],
        protectedOrFilteredCount: 0,
        warnings: [],
        generatedAt: null,
        isLoading: false,
        hasLoaded: true,
        error: null,
        listSeq: 0,
        reviewingEntry: null,
        activeSession: null,
        isStartingHandoff: false,
        isRetryingHandoff: false,
        isCompletingMeasurement: false,
        rescanWait: null,
        sessionSeq: 0,
        sessionError: null,
      },
      true,
    );
  });

  it("renders live and saved Estimated on-disk size, Windows used space at scan time, and neutral higher/lower/unavailable comparisons", async () => {
    const user = userEvent.setup();
    render(<App />);

    expect(screen.getByText("GRAVITY")).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /^My drive$/i }),
    ).toHaveAttribute("aria-current", "page");

    const scanBtn = screen.getByRole("button", { name: /^Scan drive$/i });
    expect(scanBtn).toBeEnabled();

    // Start scan -> shows live read-only progress and Cancel button
    await user.click(scanBtn);
    expect(screen.getByText(/8,420 files/i)).toBeInTheDocument();

    // Cancel scan -> shows cancelled timestamp notice
    await user.click(screen.getByRole("button", { name: /^Cancel$/i }));
    expect(screen.getByText("Scan cancelled")).toBeInTheDocument();

    // Case 1: Saved/completed summary where Estimate is BELOW Windows used space at scan time
    act(() => {
      useScanStore.setState({
        lastAttemptByVolume: { [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C },
        usableSummariesByVolume: { [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C },
      });
    });

    expect(
      await screen.findByText(/Details · Scan coverage and Windows space comparison/i),
    ).toBeInTheDocument();
    expect(screen.getByText("Estimated on-disk size (scanned)")).toBeInTheDocument();
    expect(screen.getByText("Windows used space at scan time")).toBeInTheDocument();
    expect(screen.getByText("162.00 GB")).toBeInTheDocument();
    expect(screen.getByText("184.62 GB")).toBeInTheDocument();
    expect(
      screen.getByText(/Estimate is 22\.62 GB below Windows’ figure/i),
    ).toBeInTheDocument();
    expect(screen.getByText("15 skipped")).toBeInTheDocument();
    expect(screen.queryByText(/Unscanned System/i)).not.toBeInTheDocument();
    expect(screen.queryByText(/Scan accounts for/i)).not.toBeInTheDocument();

    // Case 2: Estimate is ABOVE Windows used space at scan time (e.g., hard-linked files)
    const higherEstimateBytes = 225_485_783_040; // 210.00 GB
    const windowsUsedBytes = 209_379_655_680; // 195.00 GB (15.00 GB higher)
    const higherSummary: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-c-higher",
      scannedAllocatedBytes: higherEstimateBytes,
      volumeUsedBytesAtScan: windowsUsedBytes,
      windowsComparison: compareEstimateWithWindowsUsed(
        higherEstimateBytes,
        windowsUsedBytes,
      ),
    };
    act(() => {
      useScanStore.setState({
        usableSummariesByVolume: { [READY_DRIVE_C.volumeId]: higherSummary },
      });
    });
    expect(await screen.findByText("210.00 GB")).toBeInTheDocument();
    expect(screen.getByText("195.00 GB")).toBeInTheDocument();
    expect(
      screen.getByText(/Estimate is 15\.00 GB above Windows’ figure/i),
    ).toBeInTheDocument();

    // Case 3: Windows used space at scan time is UNAVAILABLE
    const unavailableWindowsSummary: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-c-unavail",
      volumeTotalBytesAtScan: null,
      volumeUsedBytesAtScan: null,
      windowsComparison: compareEstimateWithWindowsUsed(
        SAMPLE_SCAN_SUMMARY_C.scannedAllocatedBytes,
        null,
      ),
    };
    act(() => {
      useScanStore.setState({
        usableSummariesByVolume: {
          [READY_DRIVE_C.volumeId]: unavailableWindowsSummary,
        },
      });
    });
    expect(await screen.findByText("Unavailable")).toBeInTheDocument();
    expect(
      screen.getByText("Folder estimates are never forced to match Windows"),
    ).toBeInTheDocument();
  });

  it("handles unavailable & quota-unreliable drives and navigates across all Orbit sections", async () => {
    const user = userEvent.setup();
    render(<App />);

    // Selecting unavailable removable drive from OrbitDrivePicker disables Scan drive cleanly
    await user.click(
      screen.getByRole("button", { name: /Select drive, current drive/i }),
    );
    await user.click(
      screen.getByRole("option", { name: /Removable Disk \(F:\)/i }),
    );
    expect(screen.getByText("No media in drive")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Scan drive$/i })).toBeDisabled();

    // Selecting quota-unreliable volume preserves caller-available free space distinctly
    await user.click(
      screen.getByRole("button", { name: /Select drive, current drive/i }),
    );
    await user.click(screen.getByRole("option", { name: /QuotaVol \(Q:\)/i }));
    expect(
      screen.getByText("Windows capacity unavailable"),
    ).toBeInTheDocument();
    expect(screen.getByText(/80\.00 GB/)).toBeInTheDocument();

    // Navigate across Files and Settings (Alt+5)
    await user.click(screen.getByRole("button", { name: /^Files$/i }));
    expect(screen.getByRole("heading", { name: "Files" })).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "5", altKey: true });
    expect(screen.getByRole("heading", { name: "Settings" })).toBeInTheDocument();

    const windowsRadio = screen.getByRole("radio", { name: /Windows Binary/i });
    windowsRadio.focus();
    fireEvent.keyDown(windowsRadio, { key: "ArrowDown" });
    expect(useSettingsStore.getState().settings.unitSystem).toBe("iec_binary");

    await user.click(screen.getByRole("button", { name: /Restore Defaults/i }));
    expect(useSettingsStore.getState().settings).toEqual(DEFAULT_USER_SETTINGS);
  });

  it("handles legacy summary-only scans truthfully and supports multi-depth Phase 03 drill-down, breadcrumbs, sorting, and file-type filters", async () => {
    const user = userEvent.setup();

    // 1. Seed an older Phase 02 saved scan summary (`hasNestedTree: false`)
    const legacySummary: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-legacy-p02",
      hasNestedTree: false,
    };
    useScanStore.setState({
      usableSummariesByVolume: { [READY_DRIVE_C.volumeId]: legacySummary },
      lastAttemptByVolume: { [READY_DRIVE_C.volumeId]: legacySummary },
    });

    // Mock explorer store actions backed by a multi-level tree (0: C:\ -> 1: Users -> 2: Alice)
    const listingsByDir: Record<number, ExplorerListingResponse> = {
      0: {
        scanId: "scan-c-1",
        volumeId: READY_DRIVE_C.volumeId,
        currentDirId: 0,
        parentDirId: null,
        currentPath: "C:\\",
        breadcrumbs: [{ dirId: 0, name: "C:\\" }],
        dirTotalAllocatedBytes: 173_946_175_488,
        dirTotalLogicalBytes: 171_798_691_840,
        dirTotalFilesCount: 145_320,
        dirTotalFoldersCount: 24_110,
        dirTotalSkippedCount: 1,
        filteredAllocatedBytes: 173_946_175_488,
        filteredLogicalBytes: 171_798_691_840,
        filteredFilesCount: 145_320,
        categoryBreakdown: [
          {
            category: "videos",
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 14,
          },
        ],
        treemapTiles: [
          {
            key: "dir:1",
            name: "Users",
            kind: "directory",
            isMapOnlyAggregate: false,
            dirId: 1,
            category: null,
            allocatedBytes: 96_636_764_160,
            logicalBytes: 95_563_022_336,
            filesCount: 84_000,
            foldersCount: 14_200,
            skippedCount: 0,
          },
        ],
        items: [
          {
            key: "dir:1",
            name: "Users",
            kind: "directory",
            dirId: 1,
            category: null,
            extension: null,
            skipReason: null,
            allocatedBytes: 96_636_764_160,
            logicalBytes: 95_563_022_336,
            filesCount: 84_000,
            foldersCount: 14_200,
            skippedCount: 0,
          },
          {
            key: "skip-dir:99",
            name: "System Volume Information",
            kind: "skipped_entry",
            dirId: null,
            category: null,
            extension: null,
            skipReason: "access_denied",
            allocatedBytes: null,
            logicalBytes: null,
            filesCount: 0,
            foldersCount: 0,
            skippedCount: 1,
          },
        ],
        totalMeasuredItems: 1,
        totalSkippedItems: 1,
        offset: 0,
        limit: 200,
        revealedIndex: null,
      },
      1: {
        scanId: "scan-c-1",
        volumeId: READY_DRIVE_C.volumeId,
        currentDirId: 1,
        parentDirId: 0,
        currentPath: "C:\\Users",
        breadcrumbs: [
          { dirId: 0, name: "C:\\" },
          { dirId: 1, name: "Users" },
        ],
        dirTotalAllocatedBytes: 96_636_764_160,
        dirTotalLogicalBytes: 95_563_022_336,
        dirTotalFilesCount: 84_000,
        dirTotalFoldersCount: 14_200,
        dirTotalSkippedCount: 0,
        filteredAllocatedBytes: 96_636_764_160,
        filteredLogicalBytes: 95_563_022_336,
        filteredFilesCount: 84_000,
        categoryBreakdown: [
          {
            category: "videos",
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 14,
          },
          {
            category: "documents",
            allocatedBytes: 1_073_741_824,
            logicalBytes: 1_070_000_000,
            filesCount: 120,
          },
        ],
        treemapTiles: [
          {
            key: "dir:2",
            name: "Alice",
            kind: "directory",
            isMapOnlyAggregate: false,
            dirId: 2,
            category: null,
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 134,
            foldersCount: 8,
            skippedCount: 0,
          },
        ],
        items: [
          {
            key: "dir:2",
            name: "Alice",
            kind: "directory",
            dirId: 2,
            category: null,
            extension: null,
            skipReason: null,
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 134,
            foldersCount: 8,
            skippedCount: 0,
          },
          {
            key: "file:1:0",
            name: "notes.pdf",
            kind: "file",
            dirId: null,
            category: "documents",
            extension: "pdf",
            skipReason: null,
            allocatedBytes: 1_073_741_824,
            logicalBytes: 1_070_000_000,
            filesCount: 1,
            foldersCount: 0,
            skippedCount: 0,
          },
        ],
        totalMeasuredItems: 2,
        totalSkippedItems: 0,
        offset: 0,
        limit: 200,
        revealedIndex: null,
      },
      2: {
        scanId: "scan-c-1",
        volumeId: READY_DRIVE_C.volumeId,
        currentDirId: 2,
        parentDirId: 1,
        currentPath: "C:\\Users\\Alice",
        breadcrumbs: [
          { dirId: 0, name: "C:\\" },
          { dirId: 1, name: "Users" },
          { dirId: 2, name: "Alice" },
        ],
        dirTotalAllocatedBytes: 32_212_254_720,
        dirTotalLogicalBytes: 32_210_000_000,
        dirTotalFilesCount: 14,
        dirTotalFoldersCount: 0,
        dirTotalSkippedCount: 0,
        filteredAllocatedBytes: 32_212_254_720,
        filteredLogicalBytes: 32_210_000_000,
        filteredFilesCount: 14,
        categoryBreakdown: [
          {
            category: "videos",
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 14,
          },
        ],
        treemapTiles: [
          {
            key: "file:2:0",
            name: "gameplay_4k.mp4",
            kind: "file",
            isMapOnlyAggregate: false,
            dirId: null,
            category: "videos",
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 1,
            foldersCount: 0,
            skippedCount: 0,
          },
        ],
        items: [
          {
            key: "file:2:0",
            name: "gameplay_4k.mp4",
            kind: "file",
            dirId: null,
            category: "videos",
            extension: "mp4",
            skipReason: null,
            allocatedBytes: 32_212_254_720,
            logicalBytes: 32_210_000_000,
            filesCount: 1,
            foldersCount: 0,
            skippedCount: 0,
          },
        ],
        totalMeasuredItems: 1,
        totalSkippedItems: 0,
        offset: 0,
        limit: 200,
        revealedIndex: null,
      },
    };

    useExplorerStore.setState({
      syncVolumeScan: async (volumeId, scanId, hasTree) => {
        if (!hasTree) {
          return;
        }
        const pending =
          useExplorerStore.getState().viewsByVolume[volumeId]
            ?.pendingRootEntryName ?? null;
        const targetId = pending === "Users" ? 1 : 0;
        const listing = listingsByDir[targetId]!;
        useExplorerStore.setState((s) => ({
          viewsByVolume: {
            ...s.viewsByVolume,
            [volumeId]: {
              scanId,
              currentDirId: targetId,
              pendingRootEntryName: null,
              categoryFilter: null,
              sortField: "estimated_bytes",
              sortDirection: "desc",
              windowOffset: 0,
              highlightedKey: null,
              revealRequest: null,
              mapNotice: null,
              listing,
              items: listing.items,
              isLoading: false,
              isLoadingMore: false,
              isLoadingEarlier: false,
              error: null,
            },
          },
        }));
      },
      navigateToDir: async (volumeId, scanId, dirId) => {
        const listing = listingsByDir[dirId]!;
        useExplorerStore.setState((s) => ({
          viewsByVolume: {
            ...s.viewsByVolume,
            [volumeId]: {
              scanId,
              currentDirId: dirId,
              pendingRootEntryName: null,
              categoryFilter:
                s.viewsByVolume[volumeId]?.categoryFilter ?? null,
              sortField:
                s.viewsByVolume[volumeId]?.sortField ?? "estimated_bytes",
              sortDirection:
                s.viewsByVolume[volumeId]?.sortDirection ?? "desc",
              windowOffset: 0,
              highlightedKey: null,
              revealRequest: null,
              mapNotice: null,
              listing,
              items: listing.items,
              isLoading: false,
              isLoadingMore: false,
              isLoadingEarlier: false,
              error: null,
            },
          },
        }));
      },
      setCategoryFilter: async (volumeId, scanId, category) => {
        const cur = useExplorerStore.getState().viewsByVolume[volumeId]!;
        const base = listingsByDir[cur.currentDirId]!;
        const filteredItems =
          category === null
            ? base.items
            : base.items.filter(
                (i) => i.kind === "directory" || i.category === category,
              );
        useExplorerStore.setState((s) => ({
          viewsByVolume: {
            ...s.viewsByVolume,
            [volumeId]: {
              ...cur,
              scanId,
              categoryFilter: category,
              listing: {
                ...base,
                filteredAllocatedBytes:
                  category === "videos"
                    ? 32_212_254_720
                    : base.dirTotalAllocatedBytes,
                filteredFilesCount:
                  category === "videos" ? 14 : base.dirTotalFilesCount,
              },
              items: filteredItems,
            },
          },
        }));
      },
    });

    render(<App />);

    // Navigate to Files on legacy Phase 02 scan -> verifies honest summary-only notice
    await user.click(screen.getByRole("button", { name: /^Files$/i }));
    expect(
      screen.getByText("Saved scan includes top-level summary only"),
    ).toBeInTheDocument();
    expect(
      screen.getAllByText("Re-scan required to open subfolders").length,
    ).toBeGreaterThanOrEqual(1);

    // Upgrade to Phase 03 scan with nested tree -> renders root explorer + "Not scanned" on skipped dir
    act(() => {
      useScanStore.setState({
        usableSummariesByVolume: {
          [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
        },
      });
    });

    expect(
      await screen.findByRole("table", { name: "Folder contents" }),
    ).toBeInTheDocument();
    expect(screen.getByText("Not scanned")).toBeInTheDocument();

    // Drill down C:\ -> Users -> Alice, filter by Videos, and ascend via Breadcrumbs
    await user.click(screen.getByRole("button", { name: /^Users$/i }));
    expect((await screen.findAllByText("notes.pdf")).length).toBeGreaterThanOrEqual(1);

    // Filter by Videos -> hides notes.pdf while keeping Alice (which contains videos)
    await user.click(screen.getByRole("button", { name: /Videos/i }));
    expect(screen.queryByText("notes.pdf")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /^Alice$/i })).toBeInTheDocument();

    // Drill deeper into Alice via Enter key
    const aliceBtn = screen.getByRole("button", { name: /^Alice$/i });
    aliceBtn.focus();
    await act(async () => {
      fireEvent.keyDown(aliceBtn, { key: "Enter" });
    });
    expect(
      (await screen.findAllByText("gameplay_4k.mp4")).length,
    ).toBeGreaterThanOrEqual(1);

    // Jump back up to C:\ via Breadcrumb button
    await user.click(screen.getByRole("button", { name: "C:\\" }));
    expect(await screen.findByText("Not scanned")).toBeInTheDocument();
  });

  it(
    "regression: reveals and highlights an off-page file row when its treemap tile is clicked under Name sorting (>200 visible rows)",
    { timeout: 15_000 },
    async () => {
      // Build 260 visible rows: 259 folders ("dir_001" .. "dir_259", 1 MiB each) + 1 large file ("zz_giant_recording.mp4", 50 GiB)
    const giantBytes = 53_687_091_200; // 50.00 GiB
    const allItems = Array.from({ length: 260 }, (_, idx) => {
      if (idx === 259) {
        return {
          key: "file:0:giant",
          name: "zz_giant_recording.mp4",
          kind: "file" as const,
          dirId: null,
          category: "videos" as const,
          extension: "mp4",
          skipReason: null,
          allocatedBytes: giantBytes,
          logicalBytes: giantBytes,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
        };
      }
      const label = `dir_${String(idx + 1).padStart(3, "0")}`;
      return {
        key: `dir:${idx + 1}`,
        name: label,
        kind: "directory" as const,
        dirId: idx + 1,
        category: null,
        extension: null,
        skipReason: null,
        allocatedBytes: 1_048_576,
        logicalBytes: 1_048_576,
        filesCount: 1,
        foldersCount: 0,
        skippedCount: 0,
      };
    });

    const treemapTiles: ExplorerListingResponse["treemapTiles"] = [
      {
        key: "file:0:giant",
        name: "zz_giant_recording.mp4",
        kind: "file",
        isMapOnlyAggregate: false,
        dirId: null,
        category: "videos",
        allocatedBytes: giantBytes,
        logicalBytes: giantBytes,
        filesCount: 1,
        foldersCount: 0,
        skippedCount: 0,
      },
      {
        key: "other-tail:0",
        name: "Other 220 smaller items",
        kind: "remaining_files_aggregate",
        isMapOnlyAggregate: true,
        dirId: null,
        category: null,
        allocatedBytes: 220 * 1_048_576,
        logicalBytes: 220 * 1_048_576,
        filesCount: 220,
        foldersCount: 220,
        skippedCount: 0,
      },
    ];

    const buildWindowedResponse = (params: {
      sortField: "estimated_bytes" | "logical_bytes" | "files_count" | "name";
      sortDirection: "asc" | "desc";
      categoryFilter: ExplorerListingResponse["categoryBreakdown"][number]["category"] | null;
      offset: number;
      limit: number;
      revealKey: string | null;
    }): ExplorerListingResponse => {
      const filtered =
        params.categoryFilter === null
          ? [...allItems]
          : allItems.filter((i) => i.category === params.categoryFilter);

      filtered.sort((a, b) => {
        const cmp =
          params.sortField === "name"
            ? a.name.localeCompare(b.name)
            : (a.allocatedBytes ?? 0) - (b.allocatedBytes ?? 0);
        return params.sortDirection === "asc" ? cmp : -cmp;
      });

      let startOffset = params.offset;
      let revealedIndex: number | null = null;
      if (params.revealKey) {
        const idx = filtered.findIndex((i) => i.key === params.revealKey);
        if (idx >= 0) {
          revealedIndex = idx;
          startOffset = Math.min(
            Math.max(0, idx - Math.floor(params.limit / 2)),
            Math.max(0, filtered.length - params.limit),
          );
        }
      }

      return {
        scanId: SAMPLE_SCAN_SUMMARY_C.scanId,
        volumeId: READY_DRIVE_C.volumeId,
        currentDirId: 0,
        parentDirId: null,
        currentPath: "C:\\",
        breadcrumbs: [{ dirId: 0, name: "C:\\" }],
        dirTotalAllocatedBytes: giantBytes + 259 * 1_048_576,
        dirTotalLogicalBytes: giantBytes + 259 * 1_048_576,
        dirTotalFilesCount: 260,
        dirTotalFoldersCount: 259,
        dirTotalSkippedCount: 0,
        filteredAllocatedBytes: giantBytes + 259 * 1_048_576,
        filteredLogicalBytes: giantBytes + 259 * 1_048_576,
        filteredFilesCount: filtered.length,
        categoryBreakdown: [
          {
            category: "videos",
            allocatedBytes: giantBytes,
            logicalBytes: giantBytes,
            filesCount: 1,
          },
        ],
        treemapTiles,
        items: filtered.slice(startOffset, startOffset + params.limit),
        totalMeasuredItems: filtered.length,
        totalSkippedItems: 0,
        offset: startOffset,
        limit: params.limit,
        revealedIndex,
      };
    };

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
      lastAttemptByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
    });

    // Wire mock IPC into a real ExplorerStore implementation semantics
    useExplorerStore.setState({
      syncVolumeScan: async (volumeId, scanId, hasTree) => {
        if (!hasTree) return;
        const res = buildWindowedResponse({
          sortField: "estimated_bytes",
          sortDirection: "desc",
          categoryFilter: null,
          offset: 0,
          limit: 200,
          revealKey: null,
        });
        useExplorerStore.setState((s) => ({
          viewsByVolume: {
            ...s.viewsByVolume,
            [volumeId]: {
              scanId,
              currentDirId: 0,
              pendingRootEntryName: null,
              categoryFilter: null,
              sortField: "estimated_bytes",
              sortDirection: "desc",
              windowOffset: res.offset,
              highlightedKey: null,
              revealRequest: null,
              mapNotice: null,
              listing: res,
              items: res.items,
              isLoading: false,
              isLoadingMore: false,
              isLoadingEarlier: false,
              error: null,
            },
          },
        }));
      },
      setSort: async (volumeId, scanId, field) => {
        const cur = useExplorerStore.getState().viewsByVolume[volumeId]!;
        const nextDir =
          cur.sortField === field
            ? cur.sortDirection === "desc"
              ? "asc"
              : "desc"
            : field === "name"
              ? "asc"
              : "desc";
        const res = buildWindowedResponse({
          sortField: field,
          sortDirection: nextDir,
          categoryFilter: cur.categoryFilter,
          offset: 0,
          limit: 200,
          revealKey: null,
        });
        useExplorerStore.setState((s) => ({
          viewsByVolume: {
            ...s.viewsByVolume,
            [volumeId]: {
              ...cur,
              scanId,
              sortField: field,
              sortDirection: nextDir,
              windowOffset: res.offset,
              highlightedKey: null,
              revealRequest: null,
              mapNotice: null,
              listing: res,
              items: res.items,
            },
          },
        }));
      },
      revealItemInTable: async (volumeId, scanId, itemKey) => {
        const cur = useExplorerStore.getState().viewsByVolume[volumeId]!;
        const res = buildWindowedResponse({
          sortField: cur.sortField,
          sortDirection: cur.sortDirection,
          categoryFilter: cur.categoryFilter,
          offset: 0,
          limit: 200,
          revealKey: itemKey,
        });
        useExplorerStore.setState((s) => {
          const nextSeq = s.revealSeq + 1;
          return {
            revealSeq: nextSeq,
            viewsByVolume: {
              ...s.viewsByVolume,
              [volumeId]: {
                ...cur,
                scanId,
                windowOffset: res.offset,
                highlightedKey: itemKey,
                revealRequest: { key: itemKey, seq: nextSeq },
                mapNotice: null,
                listing: res,
                items: res.items,
              },
            },
          };
        });
      },
    });

      render(<App />);
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: /^Files$/i }));
      });
      expect(
        await screen.findByRole("table", { name: "Folder contents" }),
      ).toBeInTheDocument();

      // Open the folder-level Size map inside Files
      await act(async () => {
        fireEvent.click(screen.getByRole("button", { name: /^Size map$/i }));
      });

      const explorerTable = screen.getByRole("table", {
        name: "Folder contents",
      });
      const mapTilesGroup = screen.getByRole("group", {
        name: "Storage map tiles",
      });

      // Sort table by Name ascending -> page 1 shows rows 1–200 ("dir_001".."dir_200"),
      // so "zz_giant_recording.mp4" (row 260) is on the treemap but outside the loaded table page!
      await act(async () => {
        fireEvent.click(within(explorerTable).getByRole("button", { name: /^Name$/i }));
      });
      expect(
        within(explorerTable).getByRole("columnheader", { name: /^Name$/i }),
      ).toHaveAttribute("aria-sort", "ascending");
      expect(
        screen.getByText(/Showing 1–200 of 260 items/i),
      ).toBeInTheDocument();
      expect(
        within(explorerTable).queryByText("zz_giant_recording.mp4"),
      ).not.toBeInTheDocument();

      // Clicking map-only aggregate ("Other 220 smaller items") is purely informational
      await act(async () => {
        fireEvent.click(
          within(mapTilesGroup).getByRole("button", {
            name: /Map tile: Other 220 smaller items/i,
          }),
        );
      });
      expect(
        screen.getByText(/informational map summary of smaller entries/i),
      ).toBeInTheDocument();
      expect(
        screen.getByText(/Showing 1–200 of 260 items/i),
      ).toBeInTheDocument();

      // Clicking the off-page file tile ("zz_giant_recording.mp4") loads bounded window 61–260,
      // preserves Name ascending sort, and reveals + highlights the matching table row!
      await act(async () => {
        fireEvent.click(
          within(mapTilesGroup).getByRole("button", {
            name: /Map tile: zz_giant_recording\.mp4/i,
          }),
        );
      });

      const revealedCell = await within(explorerTable).findByText(
        "zz_giant_recording.mp4",
      );
      expect(revealedCell).toBeInTheDocument();
      expect(
        screen.getByText(/Showing 61–260 of 260 items/i),
      ).toBeInTheDocument();
      expect(
        screen.getByRole("button", { name: /Show earlier \(60 above\)/i }),
      ).toBeInTheDocument();
      expect(
        within(explorerTable).getByRole("columnheader", { name: /^Name$/i }),
      ).toHaveAttribute("aria-sort", "ascending");

      const revealedRow = revealedCell.closest("tr");
      expect(revealedRow).toHaveAttribute("data-highlighted", "true");
      // Bounded row check: table tbody contains exactly 200 rows
      expect(explorerTable.querySelectorAll("tbody tr")).toHaveLength(200);
    },
  );

  it("supports saving a baseline, single-baseline History drift, and two-snapshot Storage Detective comparisons with uncertainty badges", async () => {
    const user = userEvent.setup();

    const baselineSnap: SnapshotSummary = {
      snapshotId: "snap-c-base",
      scanId: "scan-c-1",
      volumeId: READY_DRIVE_C.volumeId,
      capturedAt: "2026-12-04T11:50:06.200Z",
      savedAt: "2026-12-04T11:51:00.000Z",
      label: "Before Build",
      isBaseline: true,
      captureMode: "manual_baseline",
      mountPointAtScan: "C:\\",
      outcome: "partial",
      filesCount: 145_320,
      foldersCount: 24_110,
      scannedAllocatedBytes: 173_946_175_488, // 162.00 GB
      scannedLogicalBytes: 171_798_691_840,
      volumeTotalBytesAtScan: 255_250_657_280,
      volumeUsedBytesAtScan: 193_935_294_464,
      volumeFreeBytesAtScan: 61_315_362_816, // 4.00 GB more free than live 57_020_395_520!
      callerAvailableFreeBytesAtScan: 61_315_362_816,
      skippedTotalCount: 15,
      skippedAccessDeniedCount: 3,
      skippedReparseCount: 12,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      blobBytes: 2_621_440,
      uncompressedBytes: 14_680_064,
    };

    const newerSnap: SnapshotSummary = {
      ...baselineSnap,
      snapshotId: "snap-c-later",
      scanId: "scan-c-2",
      capturedAt: "2026-12-05T14:20:00.000Z",
      savedAt: "2026-12-05T14:20:01.000Z",
      label: null,
      isBaseline: false,
      captureMode: "auto_after_baseline",
      scannedAllocatedBytes: 177_167_400_960, // 165.00 GB (+3.00 GB scanned)
      volumeUsedBytesAtScan: 198_230_261_760, // +4.00 GB Windows used
      volumeFreeBytesAtScan: 57_020_395_520, // -4.00 GB Windows free
      skippedTotalCount: 16,
    };

    const sampleComparison: SnapshotComparisonOverview = {
      volumeId: READY_DRIVE_C.volumeId,
      fromSnapshot: baselineSnap,
      toSnapshot: newerSnap,
      mountPointChanged: false,
      partitionTotalChanged: false,
      windowsFreeDeltaBytes: -4_294_967_296, // -4.00 GB
      windowsUsedDeltaBytes: 4_294_967_296, // +4.00 GB
      windowsTotalDeltaBytes: 0,
      scannedAllocatedDeltaBytes: 3_221_225_472, // +3.00 GB
      scannedLogicalDeltaBytes: 3_221_225_472,
      filesCountDelta: 120,
      foldersCountDelta: 4,
      measurementGapBytes: 1_073_741_824, // 1.00 GB difference between measurements
      measurementGapRelation: "windows_higher_than_scanned",
      hasCoverageUncertainty: true,
      coverageSummary: {
        fromSkippedTotal: 15,
        toSkippedTotal: 16,
        coverageFlippedFoldersCount: 1,
        newlyUnreadableFoldersCount: 0,
        newlyUnreadableBaselineBytes: 0,
        newlyReadableFoldersCount: 1,
        newlyReadableTargetBytes: 268_435_456,
        partialCoverageFoldersCount: 2,
        groupedRemainderFoldersCount: 1,
        renamePolicyNote:
          "Snapshots store handle-free path and byte-size trees without NTFS File IDs or content hashes; GRAVITY never guesses file renames from matching byte sizes.",
      },
      categoryDeltas: [
        {
          category: "archives",
          fromAllocatedBytes: 10_737_418_240,
          toAllocatedBytes: 13_958_643_712,
          allocatedDeltaBytes: 3_221_225_472,
          fromFilesCount: 40,
          toFilesCount: 45,
          filesCountDelta: 5,
        },
      ],
      topGrowthFolders: [
        {
          relativePath: "Users\\Test\\AppData\\Local\\Temp",
          displayPath: "C:\\Users\\Test\\AppData\\Local\\Temp",
          name: "Temp",
          collapsedFromPath: "Users\\Test\\AppData",
          changeKind: "grew",
          confidence: "verified",
          confidenceNote: null,
          fromAllocatedBytes: 1_073_741_824,
          toAllocatedBytes: 4_294_967_296,
          allocatedDeltaBytes: 3_221_225_472,
          logicalDeltaBytes: 3_221_225_472,
          filesCountDelta: 12,
          fromSkippedCount: 0,
          toSkippedCount: 0,
        },
      ],
      topShrinkageFolders: [
        {
          relativePath: "Users\\Test\\Downloads",
          displayPath: "C:\\Users\\Test\\Downloads",
          name: "Downloads",
          collapsedFromPath: null,
          changeKind: "shrank",
          confidence: "verified",
          confidenceNote: null,
          fromAllocatedBytes: 2_147_483_648,
          toAllocatedBytes: 1_610_612_736,
          allocatedDeltaBytes: -536_870_912,
          logicalDeltaBytes: -536_870_912,
          filesCountDelta: -2,
          fromSkippedCount: 0,
          toSkippedCount: 0,
        },
      ],
      coverageChangedFolders: [
        {
          relativePath: "RestrictedCache",
          displayPath: "C:\\RestrictedCache",
          name: "RestrictedCache",
          collapsedFromPath: null,
          changeKind: "coverage_changed",
          confidence: "uncertain_coverage_changed",
          confidenceNote:
            "Directory was unreadable or skipped in the baseline snapshot and readable in the newer snapshot.",
          fromAllocatedBytes: null,
          toAllocatedBytes: 268_435_456,
          allocatedDeltaBytes: 268_435_456,
          logicalDeltaBytes: 268_435_456,
          filesCountDelta: 8,
          fromSkippedCount: 1,
          toSkippedCount: 0,
        },
      ],
    };

    const tempInspect: DetectiveFolderInspectorResponse = {
      volumeId: READY_DRIVE_C.volumeId,
      fromSnapshotId: baselineSnap.snapshotId,
      toSnapshotId: newerSnap.snapshotId,
      currentRelativePath: "Users\\Test\\AppData\\Local\\Temp",
      parentRelativePath: "Users\\Test\\AppData\\Local",
      displayPath: "C:\\Users\\Test\\AppData\\Local\\Temp",
      breadcrumbs: [
        { relativePath: "", label: "C:\\" },
        { relativePath: "Users\\Test\\AppData\\Local\\Temp", label: "Temp" },
      ],
      folderConfidence: "uncertain_grouped_files",
      folderConfidenceNote:
        "Folder totals are exact, but individual smaller files beyond the top 200 were grouped.",
      fromAllocatedBytes: 1_073_741_824,
      toAllocatedBytes: 4_294_967_296,
      allocatedDeltaBytes: 3_221_225_472,
      fromOmittedFilesCount: 45,
      toOmittedFilesCount: 52,
      items: [
        {
          key: "file:crash_bundle.zip",
          name: "crash_bundle.zip",
          relativePath: null,
          kind: "file",
          category: "archives",
          changeKind: "grew",
          confidence: "verified",
          evidenceNote: "Observed directly at this path in both snapshots.",
          fromAllocatedBytes: 1_073_741_824,
          toAllocatedBytes: 4_294_967_296,
          allocatedDeltaBytes: 3_221_225_472,
          logicalDeltaBytes: 3_221_225_472,
          fromFilesCount: 1,
          toFilesCount: 1,
          fromSkippedCount: 0,
          toSkippedCount: 0,
        },
        {
          key: "file:promoted_small.tmp",
          name: "promoted_small.tmp",
          relativePath: null,
          kind: "file",
          category: "other",
          changeKind: "uncertain_grouped_membership",
          confidence: "uncertain_grouped_files",
          evidenceNote:
            "Baseline folder grouped 45 smaller files; this file may have existed in that grouped remainder rather than being newly added.",
          fromAllocatedBytes: null,
          toAllocatedBytes: 4_194_304,
          allocatedDeltaBytes: 4_194_304,
          logicalDeltaBytes: 4_194_304,
          fromFilesCount: null,
          toFilesCount: 1,
          fromSkippedCount: 0,
          toSkippedCount: 0,
        },
      ],
      totalChangedItems: 2,
      unchangedItemsHidden: 18,
      offset: 0,
      limit: 200,
    };

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
    });
    useDriveStore.setState({
      observations: [
        {
          id: 1,
          volumeId: READY_DRIVE_C.volumeId,
          observedAt: baselineSnap.capturedAt,
          totalBytes: 255_250_657_280,
          usedBytes: 193_935_294_464,
          freeBytes: 61_315_362_816,
          availableFreeBytes: 61_315_362_816,
          source: "manual_scan",
        },
      ],
    });
    useDetectiveStore.setState({
      saveSnapshotForVolume: async (volId) => {
        useDetectiveStore.setState((prev) => ({
          viewsByVolume: {
            ...prev.viewsByVolume,
            [volId]: {
              snapshots: [baselineSnap],
              storageStats: {
                volumeSnapshotCount: 1,
                maxSnapshotsPerVolume: 8,
                volumeBlobBytes: 2_621_440,
                maxBytesPerVolume: 67_108_864,
                totalBlobBytes: 2_621_440,
                maxTotalBytes: 201_326_592,
                databaseFileBytes: 4_194_304,
              },
              latestUnsavedScanId: null,
              skippedSnapshotNotice: null,
              fromSnapshotId: null,
              toSnapshotId: null,
              comparison: null,
              inspector: null,
              inspectorItems: [],
              inspectorWindowOffset: 0,
              inspectorPath: "",
              inspectorSortField: "abs_delta_desc",
              isLoadingSnapshots: false,
              isSavingSnapshot: false,
              isMutatingSnapshot: false,
              isComparing: false,
              isInspectingFolder: false,
              isLoadingMoreDiffRows: false,
              error: null,
              statusMessage: "Saved baseline snapshot.",
            },
          },
        }));
        return true;
      },
      inspectDiffFolder: async (volId) => {
        useDetectiveStore.setState((prev) => ({
          viewsByVolume: {
            ...prev.viewsByVolume,
            [volId]: {
              ...prev.viewsByVolume[volId]!,
              inspector: tempInspect,
              inspectorItems: tempInspect.items,
              inspectorPath: tempInspect.currentRelativePath,
            },
          },
        }));
      },
    });

    render(<App />);

    // 1. Save Baseline from existing Phase 03 scan on Files
    await user.click(screen.getByRole("button", { name: /^Files$/i }));
    await user.click(
      screen.getByRole("button", { name: /Save as Baseline/i }),
    );

    // 2. Open Changes -> Saved scans, monitoring & forecast -> useful with 1 saved baseline, shows -4.00 GB live drift & keeps Compare disabled
    await user.click(screen.getByRole("button", { name: /^Changes$/i }));
    await user.click(
      screen.getByRole("tab", { name: /Saved scans, monitoring & forecast/i }),
    );
    expect(
      screen.getByRole("heading", { name: "Volume History" }),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/1 baseline observation recorded/i),
    ).toBeInTheDocument();
    expect(screen.getAllByText("Before Build").length).toBeGreaterThanOrEqual(
      1,
    );
    expect(screen.getAllByText("-4.00 GB").length).toBeGreaterThanOrEqual(1);
    expect(
      screen.getByRole("button", { name: /Compare \(Needs 2 Snapshots\)/i }),
    ).toBeDisabled();

    // 3. Simulate second snapshot arriving -> open Storage Detective and verify reconciliation + uncertainty
    act(() => {
      useDetectiveStore.setState((prev) => ({
        viewsByVolume: {
          ...prev.viewsByVolume,
          [READY_DRIVE_C.volumeId]: {
            ...prev.viewsByVolume[READY_DRIVE_C.volumeId]!,
            snapshots: [newerSnap, baselineSnap],
            fromSnapshotId: baselineSnap.snapshotId,
            toSnapshotId: newerSnap.snapshotId,
            comparison: sampleComparison,
            inspector: {
              ...tempInspect,
              currentRelativePath: "",
              parentRelativePath: null,
              displayPath: "C:\\",
              breadcrumbs: [{ relativePath: "", label: "C:\\" }],
            },
            inspectorItems: [],
          },
        },
      }));
    });

    await user.click(
      screen.getByRole("button", { name: /^Compare Snapshots$/i }),
    );
    expect(
      screen.getByRole("heading", { name: "Storage Detective" }),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Measured Windows free-space change"),
    ).toBeInTheDocument();
    expect(screen.getByText("-4.00 GB")).toBeInTheDocument();
    expect(
      screen.getByText("Difference between measurements"),
    ).toBeInTheDocument();
    expect(screen.getByText("1.00 GB difference")).toBeInTheDocument();
    expect(
      screen.queryByText(/outside scanned paths/i),
    ).not.toBeInTheDocument();
    expect(screen.queryByText(/Unexplained change/i)).not.toBeInTheDocument();
    expect(
      screen.getAllByText("C:\\Users\\Test\\AppData\\Local\\Temp").length,
    ).toBeGreaterThanOrEqual(1);

    // Click the Temp hotspot folder -> inspects file evidence including Uncertain · Grouped Files
    const tempBtns = screen.getAllByRole("button", {
      name: /C:\\Users\\Test\\AppData\\Local\\Temp/i,
    });
    await user.click(tempBtns[tempBtns.length - 1]!);
    expect(screen.getByText("crash_bundle.zip")).toBeInTheDocument();
    expect(screen.getByText("promoted_small.tmp")).toBeInTheDocument();
    expect(
      screen.getByText("Uncertain · Grouped Files"),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/GRAVITY never guesses file renames/i),
    ).toBeInTheDocument();
  });

  it("regression: keeps Windows 0 B change visible with neutral measurement-difference uncertainty for a newly unreadable folder, and keeps over-budget scans browsable in Storage Explorer", async () => {
    const user = userEvent.setup();

    const snap1: SnapshotSummary = {
      snapshotId: "snap-unreadable-1",
      scanId: "scan-unreadable-1",
      volumeId: READY_DRIVE_C.volumeId,
      capturedAt: "2026-12-05T10:00:00.000Z",
      savedAt: "2026-12-05T10:00:01.000Z",
      label: "Baseline",
      isBaseline: true,
      captureMode: "manual_baseline",
      mountPointAtScan: "C:\\",
      outcome: "completed",
      filesCount: 2,
      foldersCount: 2,
      scannedAllocatedBytes: 122_880,
      scannedLogicalBytes: 122_880,
      volumeTotalBytesAtScan: 255_250_657_280,
      volumeUsedBytesAtScan: 198_230_261_760,
      volumeFreeBytesAtScan: 57_020_395_520,
      callerAvailableFreeBytesAtScan: 57_020_395_520,
      skippedTotalCount: 0,
      skippedAccessDeniedCount: 0,
      skippedReparseCount: 0,
      skippedIoErrorCount: 0,
      vanishedDuringScanCount: 0,
      blobBytes: 16_384,
      uncompressedBytes: 65_536,
    };

    const snap2: SnapshotSummary = {
      ...snap1,
      snapshotId: "snap-unreadable-2",
      scanId: "scan-unreadable-2",
      capturedAt: "2026-12-05T12:00:00.000Z",
      savedAt: "2026-12-05T12:00:01.000Z",
      label: null,
      isBaseline: false,
      captureMode: "auto_after_baseline",
      outcome: "partial",
      filesCount: 1,
      scannedAllocatedBytes: 81_920,
      scannedLogicalBytes: 81_920,
      skippedTotalCount: 1,
      skippedAccessDeniedCount: 1,
    };

    const unchangedWinUnreadableComp: SnapshotComparisonOverview = {
      volumeId: READY_DRIVE_C.volumeId,
      fromSnapshot: snap1,
      toSnapshot: snap2,
      mountPointChanged: false,
      partitionTotalChanged: false,
      windowsFreeDeltaBytes: 0,
      windowsUsedDeltaBytes: 0,
      windowsTotalDeltaBytes: 0,
      scannedAllocatedDeltaBytes: -40_960,
      scannedLogicalDeltaBytes: -40_960,
      filesCountDelta: -1,
      foldersCountDelta: 0,
      measurementGapBytes: 40_960,
      measurementGapRelation: "windows_higher_than_scanned",
      hasCoverageUncertainty: true,
      coverageSummary: {
        fromSkippedTotal: 0,
        toSkippedTotal: 1,
        coverageFlippedFoldersCount: 1,
        newlyUnreadableFoldersCount: 1,
        newlyUnreadableBaselineBytes: 40_960,
        newlyReadableFoldersCount: 0,
        newlyReadableTargetBytes: 0,
        partialCoverageFoldersCount: 0,
        groupedRemainderFoldersCount: 0,
        renamePolicyNote: "Path-based snapshots never guess renames.",
      },
      categoryDeltas: [],
      topGrowthFolders: [],
      topShrinkageFolders: [],
      coverageChangedFolders: [
        {
          relativePath: "vault",
          displayPath: "C:\\vault",
          name: "vault",
          collapsedFromPath: null,
          changeKind: "coverage_changed",
          confidence: "uncertain_coverage_changed",
          confidenceNote:
            "Directory was readable in the baseline snapshot (40.00 KB) but unreadable or skipped in the newer snapshot; this coverage loss creates uncertainty rather than verified deletion or usage outside the scan.",
          fromAllocatedBytes: 40_960,
          toAllocatedBytes: null,
          allocatedDeltaBytes: -40_960,
          logicalDeltaBytes: -40_960,
          filesCountDelta: -1,
          fromSkippedCount: 0,
          toSkippedCount: 1,
        },
      ],
    };

    const skippedReason =
      "Historical snapshot was skipped because adding 12.00 MiB would exceed the 64 MiB per-drive snapshot budget while preserving pinned baselines. The completed scan remains available in Storage Explorer.";

    const overBudgetScanSummary: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-c-over-budget",
      hasNestedTree: true,
      snapshotSkippedReason: skippedReason,
    };

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: overBudgetScanSummary,
      },
      lastAttemptByVolume: {
        [READY_DRIVE_C.volumeId]: overBudgetScanSummary,
      },
    });

    useExplorerStore.setState({
      syncVolumeScan: async (volumeId, scanId, hasTree) => {
        if (!hasTree) return;
        const listing: ExplorerListingResponse = {
          scanId,
          volumeId,
          currentDirId: 0,
          parentDirId: null,
          currentPath: "C:\\",
          breadcrumbs: [{ dirId: 0, name: "C:\\" }],
          dirTotalAllocatedBytes: 1_048_576,
          dirTotalLogicalBytes: 1_048_576,
          dirTotalFilesCount: 1,
          dirTotalFoldersCount: 0,
          dirTotalSkippedCount: 0,
          filteredAllocatedBytes: 1_048_576,
          filteredLogicalBytes: 1_048_576,
          filteredFilesCount: 1,
          categoryBreakdown: [],
          treemapTiles: [],
          items: [
            {
              key: "file:0:probe",
              name: "explorer_probe_64mib.dat",
              kind: "file",
              dirId: null,
              category: "other",
              extension: "dat",
              skipReason: null,
              allocatedBytes: 1_048_576,
              logicalBytes: 1_048_576,
              filesCount: 1,
              foldersCount: 0,
              skippedCount: 0,
            },
          ],
          totalMeasuredItems: 1,
          totalSkippedItems: 0,
          offset: 0,
          limit: 200,
          revealedIndex: null,
        };
        useExplorerStore.setState((s) => ({
          viewsByVolume: {
            ...s.viewsByVolume,
            [volumeId]: {
              scanId,
              currentDirId: 0,
              pendingRootEntryName: null,
              categoryFilter: null,
              sortField: "estimated_bytes",
              sortDirection: "desc",
              windowOffset: 0,
              highlightedKey: null,
              revealRequest: null,
              mapNotice: null,
              listing,
              items: listing.items,
              isLoading: false,
              isLoadingMore: false,
              isLoadingEarlier: false,
              error: null,
            },
          },
        }));
      },
    });

    useDetectiveStore.setState({
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          snapshots: [snap2, snap1],
          storageStats: {
            volumeSnapshotCount: 2,
            maxSnapshotsPerVolume: 8,
            volumeBlobBytes: 61_865_984,
            maxBytesPerVolume: 67_108_864,
            totalBlobBytes: 61_865_984,
            maxTotalBytes: 201_326_592,
            databaseFileBytes: 65_000_000,
          },
          latestUnsavedScanId: "scan-c-over-budget",
          skippedSnapshotNotice: skippedReason,
          fromSnapshotId: snap1.snapshotId,
          toSnapshotId: snap2.snapshotId,
          comparison: unchangedWinUnreadableComp,
          inspector: null,
          inspectorItems: [],
          inspectorWindowOffset: 0,
          inspectorPath: "",
          inspectorSortField: "abs_delta_desc",
          isLoadingSnapshots: false,
          isSavingSnapshot: false,
          isMutatingSnapshot: false,
          isComparing: false,
          isInspectingFolder: false,
          isLoadingMoreDiffRows: false,
          error: null,
          statusMessage: null,
        },
      },
    });

    render(<App />);

    // 1. Changes -> Compare saved scans & AI explanation keeps 0 B Windows change visible, labels the 40.00 KB gap as Difference between measurements,
    //    surfaces coverage uncertainty for the newly unreadable folder, and NEVER claims outside-scan growth!
    await user.click(screen.getByRole("button", { name: /^Changes$/i }));
    await user.click(
      screen.getByRole("tab", { name: /Compare saved scans & AI explanation/i }),
    );
    expect(
      screen.getByText("Measured Windows free-space change"),
    ).toBeInTheDocument();
    expect(screen.getByText("Windows used: 0 B")).toBeInTheDocument();
    expect(
      screen.getByText("Difference between measurements"),
    ).toBeInTheDocument();
    expect(screen.getByText("40.00 KB difference")).toBeInTheDocument();
    expect(
      screen.getByText("Scan coverage changed (uncertain comparison):"),
    ).toBeInTheDocument();
    expect(
      screen.getByText(
        /1 previously readable folder\(s\) \(40\.00 KB in baseline\) became unreadable in the newer scan/i,
      ),
    ).toBeInTheDocument();
    expect(
      screen.queryByText(/outside scanned paths/i),
    ).not.toBeInTheDocument();
    expect(screen.queryByText(/Unexplained change/i)).not.toBeInTheDocument();

    // 2. Files keeps the over-budget completed scan available AND informs the user its snapshot was skipped
    await user.click(screen.getByRole("button", { name: /^Files$/i }));
    expect(
      (await screen.findAllByText("explorer_probe_64mib.dat")).length,
    ).toBeGreaterThanOrEqual(1);
    expect(
      screen.getByText(/exceed the 64 MiB per-drive snapshot budget/i),
    ).toBeInTheDocument();
  });

  it("supports opting in to C: background monitoring, pausing/tray controls, and manual scan launch from a sudden-drop alert", async () => {
    const user = userEvent.setup();

    let manualScanStartedFor: string | null = null;
    useScanStore.setState({
      startScan: async (volumeId: string) => {
        manualScanStartedFor = volumeId;
      },
    });

    useMonitoringStore.setState({
      setVolumeMonitoring: async (volumeId: string, enabled: boolean) => {
        useMonitoringStore.setState((prev) => ({
          statusBanner: enabled
            ? "Background capacity monitoring enabled for System (C:)."
            : "Background monitoring turned off for System (C:).",
          status: {
            ...(prev.status ?? INITIAL_MONITORING_STATUS),
            anyEnabled: enabled,
            enabledCount: enabled ? 1 : 0,
            monitoredVolumes: (prev.status?.monitoredVolumes ?? []).map((v) =>
              v.volumeId === volumeId
                ? {
                    ...v,
                    enabled,
                    status: enabled ? "active" : "disabled",
                    lastCheckedAt: enabled ? "2026-12-05T19:00:00.000Z" : null,
                  }
                : v,
            ),
          },
        }));
      },
      setMonitoringPaused: async (paused: boolean) => {
        useMonitoringStore.setState((prev) => ({
          status: prev.status
            ? {
                ...prev.status,
                monitoringPaused: paused,
                monitoredVolumes: prev.status.monitoredVolumes.map((v) =>
                  v.enabled ? { ...v, status: paused ? "paused" : "active" } : v,
                ),
              }
            : null,
        }));
      },
      acknowledgeAlert: async () => {
        useMonitoringStore.setState((prev) => ({
          status: prev.status
            ? {
                ...prev.status,
                unacknowledgedAlertCount: 0,
                recentAlerts: prev.status.recentAlerts.map((a) => ({
                  ...a,
                  acknowledged: true,
                })),
              }
            : null,
        }));
      },
    });

    render(<App />);

    // Open Changes -> Saved scans, monitoring & forecast and opt in to System (C:)
    await user.click(screen.getByRole("button", { name: /^Changes$/i }));
    await user.click(
      screen.getByRole("tab", { name: /Saved scans, monitoring & forecast/i }),
    );
    expect(
      screen.getByText("Background Free-Space Monitoring & Alerts"),
    ).toBeInTheDocument();

    await user.click(
      screen.getByRole("button", { name: /^Monitor System \(C:\)$/i }),
    );
    expect(screen.getByText("Monitoring Active")).toBeInTheDocument();
    expect(
      screen.getByText(/Closing the window \(×\) keeps lightweight monitoring active in the Windows system tray/i),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: /Pause Monitoring/i }),
    ).toBeInTheDocument();

    // Pause monitoring and verify Paused state
    await user.click(screen.getByRole("button", { name: /Pause Monitoring/i }));
    expect(
      screen.getByRole("button", { name: /Resume Monitoring/i }),
    ).toBeInTheDocument();

    // Simulate a sudden free-space drop alert arriving -> must NOT auto-scan until user clicks Analyze Storage Now!
    const eightGib = 8 * 1024 * 1024 * 1024;
    act(() => {
      useMonitoringStore.setState((prev) => ({
        status: {
          ...(prev.status ?? INITIAL_MONITORING_STATUS),
          unacknowledgedAlertCount: 1,
          recentAlerts: [
            {
              alertId: "alert-c-drop-1",
              volumeId: READY_DRIVE_C.volumeId,
              driveDisplayName: READY_DRIVE_C.displayName,
              mountPointAtAlert: "C:\\",
              detectedAt: "2026-12-05T19:15:00.000Z",
              windowStartedAt: "2026-12-05T19:00:00.000Z",
              windowDurationSecs: 900,
              previousFreeBytes: 65_610_330_112,
              currentFreeBytes: 57_020_395_520,
              droppedBytes: eightGib,
              totalBytesAtAlert: 255_250_657_280,
              thresholdBytes: 5 * 1024 * 1024 * 1024,
              acknowledged: false,
            },
          ],
        },
      }));
    });

    expect(
      await screen.findByText("Sudden Free-Space Drop on System (C:)"),
    ).toBeInTheDocument();
    expect(screen.getByText("Lost 8.00 GB over 15m")).toBeInTheDocument();
    expect(manualScanStartedFor).toBeNull();

    await user.click(
      screen.getByRole("button", { name: /Analyze Storage Now/i }),
    );
    expect(manualScanStartedFor).toBe(READY_DRIVE_C.volumeId);
  });

  it("keeps the window accessible with a taskbar fallback notice and Quit GRAVITY action when tray registration fails", async () => {
    const user = userEvent.setup();
    let quitRequested = false;

    useMonitoringStore.setState({
      status: {
        ...INITIAL_MONITORING_STATUS,
        anyEnabled: true,
        enabledCount: 1,
        trayAvailable: false,
        closeToTrayWhenMonitoring: true,
        monitoredVolumes: [
          {
            volumeId: READY_DRIVE_C.volumeId,
            enabled: true,
            displayName: READY_DRIVE_C.displayName,
            mountPoint: "C:\\",
            driveLetter: "C",
            isRemovable: false,
            isStableId: true,
            status: "active",
            lastCheckedAt: "2026-12-05T19:00:00.000Z",
            lastFreeBytes: 57_020_395_520,
            lastTotalBytes: 255_250_657_280,
            lastError: null,
            lastAlertAt: null,
            cooldownUntil: null,
          },
        ],
      },
      loadMonitoringStatus: async () => {},
      quitApplication: async () => {
        quitRequested = true;
      },
    });

    render(<App />);

    const fallbackRegion = screen.getByRole("status", {
      name: "System tray fallback status",
    });
    expect(fallbackRegion).toHaveTextContent(/System tray icon unavailable/i);
    expect(screen.getByRole("button", { name: "Close window" })).toHaveAttribute(
      "title",
      "Minimize to taskbar (system tray unavailable)",
    );

    await user.click(
      within(fallbackRegion).getByRole("button", { name: /^Quit GRAVITY$/i }),
    );
    expect(quitRequested).toBe(true);

    await user.click(screen.getByRole("button", { name: /^Changes$/i }));
    await user.click(
      screen.getByRole("tab", { name: /Saved scans, monitoring & forecast/i }),
    );
    expect(
      screen.getByText(/Windows system tray icon could not be registered/i),
    ).toBeInTheDocument();
  });

  it("supports Phase 06 Cleanup read-only preview, explicit approval modal, bytes-moved vs Windows free-space reconciliation, conflict-safe restore, and independent Runway forecast", async () => {
    const user = userEvent.setup();
    let approvedMoveCalledWith: string[] = [];
    let restoreCalledWithStrategy: string | null = null;

    useCleanupStore.setState({
      overview: {
        selectedVolumeId: READY_DRIVE_C.volumeId,
        suggestedUserTempPath: "C:\\Users\\Test\\AppData\\Local\\Temp",
        staleBuildDays: 14,
        quarantineVault: {
          rootPath:
            "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
          isCustom: false,
          volumeId: READY_DRIVE_C.volumeId,
          mountPoint: "C:\\",
          freeBytes: 57_020_395_520,
          activeItemsCount: 0,
          activeQuarantinedBytes: 0,
        },
        scopes: [
          {
            scopeId: "scope-work",
            volumeId: READY_DRIVE_C.volumeId,
            rootPath: "C:\\Projects\\rust-demo",
            label: "rust-demo",
            enabled: true,
            isAvailable: true,
            addedAt: "2026-12-05T19:00:00.000Z",
            lastPreviewedAt: null,
          },
        ],
        quarantineItems: [],
        latestBatch: null,
        latestDeleteReport: null,
        startupRecoveryNotice: null,
        runway: {
          volumeId: READY_DRIVE_C.volumeId,
          displayName: READY_DRIVE_C.displayName,
          status: "depleting",
          currentFreeBytes: 57_020_395_520,
          currentTotalBytes: 255_250_657_280,
          lowSpaceWarningThresholdBytes: 25_525_065_728,
          alreadyBelowLowSpaceWarning: false,
          netDailyFreeChangeBytes: -3_221_225_472, // -3.00 GB/day
          daysToLowSpaceWarning: 9.8,
          estimatedLowSpaceAt: "2026-12-15T12:00:00.000Z",
          daysToFullDepletion: 17.7,
          estimatedDepletionAt: "2026-12-23T06:00:00.000Z",
          confidence: "high",
          observationsInEpochCount: 64,
          populatedBucketsCount: 20,
          requiredBucketsCount: 3,
          historySpanSecs: 5 * 86_400,
          minRequiredSpanSecs: 86_400,
          maxGapSecs: 900,
          hasLargeGap: false,
          latestObservationAgeSecs: 60,
          isLatestObservationStale: false,
          capacityChangedAt: null,
          previousTotalBytes: null,
          evaluatedAt: "2026-12-05T20:00:00.000Z",
          headline: "Estimated ~18 days until full at current pace",
          explanation:
            "Trend estimated via 6-hour bucketed Theil–Sen regression over 5.0 days (20 buckets) of measured Windows free space. Independent of pending cleanup actions.",
        },
      },
      loadOverview: async () => {},
      loadRunwayForVolume: async () => {},
      runPreview: async () => {
        useCleanupStore.setState({
          preview: {
            previewId: "prev-ui-1",
            generatedAt: "2026-12-05T20:05:00.000Z",
            mode: "folder_scopes",
            outcome: "completed",
            targetVolumeId: READY_DRIVE_C.volumeId,
            targetMountPoint: "C:\\",
            volumeFreeBytesAtScan: 57_020_395_520,
            coverageExplanation:
              "Checked 1 configured folder location(s) using specific, documented rules for disposable temporary files (last modified >=1 day ago). Left out unrecognized, recent, open, locked, backup, and crash-dump files.",
            staleBuildDays: 14,
            tempStaleHours: 24,
            scannedScopesCount: 1,
            candidates: [
              {
                candidateId: "cand-ui-target",
                volumeId: READY_DRIVE_C.volumeId,
                scopeId: "scope-work",
                scopeLabel: "rust-demo",
                path: "C:\\Projects\\rust-demo\\Temp\\tmp8a12.tmp",
                name: "tmp8a12.tmp",
                entryKind: "file",
                category: "temporary_file",
                safetyLevel: "safe_temp",
                ruleId: "win32_temp_file_name",
                reason:
                  "Win32 GetTempFileName file (tmp*.tmp) in rust-demo Temp · last modified 25 days ago",
                logicalBytes: 2_147_483_648,
                allocatedBytes: 2_147_483_648,
                filesCount: 1,
                lastModifiedAt: "2026-11-10T10:00:00.000Z",
                ageSecs: 25 * 86_400,
                hasSharedHardlinks: false,
                canPermanentDelete: true,
              },
            ],
            totalAllocatedBytes: 2_147_483_648,
            totalLogicalBytes: 2_147_483_648,
            skippedReparseCount: 1,
            skippedAccessDeniedCount: 0,
            skippedInUseOrCloudCount: 0,
            skippedHardlinkCount: 0,
            skippedProtectedCount: 0,
            skippedSamples: [],
            wasCancelled: false,
          },
          selectedCandidateIds: {},
        });
      },
      executeApprovedMove: async () => {
        const selected = Object.keys(
          useCleanupStore.getState().selectedCandidateIds,
        );
        approvedMoveCalledWith = selected;
        const qRecord = {
          itemId: "qitem-ui-1",
          batchId: "batch-ui-1",
          sourceVolumeId: READY_DRIVE_C.volumeId,
          originalPath: "C:\\Projects\\rust-demo\\target",
          mountPointAtMove: "C:\\",
          entryKind: "directory" as const,
          category: "stale_build_artifact" as const,
          ruleId: "rust_cargo_target" as const,
          reason: "Rust Cargo `target/` build output",
          logicalBytes: 2_147_483_648,
          allocatedBytes: 2_147_483_648,
          quarantineVolumeId: READY_DRIVE_C.volumeId,
          quarantineSlotPath:
            "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine\\batch-ui-1\\qitem-ui-1",
          quarantinePayloadPath:
            "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine\\batch-ui-1\\qitem-ui-1\\payload",
          state: "quarantined" as const,
          payloadPresentOnDisk: true,
          movedAt: "2026-12-05T20:06:00.000Z",
          restoredAt: null,
          restoredToPath: null,
          lastError: null,
        };
        const report = {
          batchId: "batch-ui-1",
          sourceVolumeId: READY_DRIVE_C.volumeId,
          quarantineVolumeId: READY_DRIVE_C.volumeId,
          quarantineRootPath:
            "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
          sameVolumeMove: true,
          startedAt: "2026-12-05T20:06:00.000Z",
          finishedAt: "2026-12-05T20:06:01.000Z",
          status: "completed" as const,
          requestedItemsCount: 1,
          movedItemsCount: 1,
          skippedItemsCount: 0,
          movedLogicalBytes: 2_147_483_648,
          movedAllocatedBytes: 2_147_483_648,
          sourceFreeBytesBefore: 57_020_395_520,
          sourceFreeBytesAfter: 57_020_395_520,
          sourceFreeDeltaBytes: 0,
          quarantineFreeBytesBefore: 57_020_395_520,
          quarantineFreeBytesAfter: 57_020_395_520,
          freeSpaceExplanation:
            "Moved 2.00 GB into the Quarantine Vault on the same drive. Because quarantined items stay on this volume so you can restore them in one click, Windows volume free space stays essentially unchanged unless Quarantine is placed on another drive.",
          itemOutcomes: [],
        };
        useCleanupStore.setState((prev) => ({
          preview: prev.preview
            ? { ...prev.preview, candidates: [], totalAllocatedBytes: 0 }
            : null,
          selectedCandidateIds: {},
          lastBatchReport: report,
          overview: prev.overview
            ? {
                ...prev.overview,
                quarantineItems: [qRecord],
                latestBatch: report,
              }
            : null,
        }));
        return report;
      },
      restoreItem: async (item, resolution) => {
        restoreCalledWithStrategy = resolution.strategy;
        if (resolution.strategy === "original_path") {
          const conflictRes = {
            restored: false,
            itemId: item.itemId,
            restoredToPath: null,
            conflict: "destination_already_exists" as const,
            conflictTargetPath: item.originalPath,
            suggestedSuffixPath:
              "C:\\Projects\\rust-demo\\target.gravity-restored-20261205",
            message:
              "A file or folder already exists at 'C:\\Projects\\rust-demo\\target'. GRAVITY never overwrites existing items.",
            updatedItem: item,
          };
          useCleanupStore.setState({
            pendingRestoreConflict: { item, response: conflictRes },
          });
          return conflictRes;
        }
        useCleanupStore.setState((prev) => ({
          pendingRestoreConflict: null,
          overview: prev.overview
            ? {
                ...prev.overview,
                quarantineItems: prev.overview.quarantineItems.map((q) =>
                  q.itemId === item.itemId
                    ? {
                        ...q,
                        state: "restored",
                        restoredToPath:
                          "C:\\Projects\\rust-demo\\target.gravity-restored-20261205",
                      }
                    : q,
                ),
              }
            : null,
        }));
        return null;
      },
    });

    render(<App />);

    // Navigate to Cleanup
    await user.click(screen.getByRole("button", { name: /^Cleanup$/i }));
    expect(
      screen.getByRole("heading", {
        name: /^Cleanup$/i,
      }),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Estimated ~18 days until full at current pace"),
    ).toBeInTheDocument();

    // Run read-only preview -> documented-rule temp candidate appears with `"last modified X days ago"` label, unchecked by default
    await user.click(
      screen.getByRole("button", { name: /Run Read-Only Preview/i }),
    );
    expect(
      screen.getByText(/Windows app · last modified 25 days ago/i),
    ).toBeInTheDocument();

    const checkbox = screen.getByRole("checkbox", {
      name: /Select tmp8a12\.tmp \(C:\\Projects\\rust-demo\\Temp\\tmp8a12\.tmp\)/i,
    });
    expect(checkbox).not.toBeChecked();

    // Explicitly select item and confirm through the approval modal
    await user.click(checkbox);
    await user.click(
      screen.getByRole("button", {
        name: /Move Selected to Quarantine/i,
      }),
    );

    const approvalDialog = screen.getByRole("dialog", {
      name: /Confirm Reversible Quarantine Move/i,
    });
    expect(approvalDialog).toBeInTheDocument();
    await user.click(
      within(approvalDialog).getByRole("button", {
        name: /Confirm Move \(1\)/i,
      }),
    );
    expect(approvedMoveCalledWith).toEqual(["cand-ui-target"]);

    // Verify reconciliation distinguishes Bytes Moved (2.00 GB) from Windows Free-Space Change (0 B)
    expect(
      screen.getByText("Latest Quarantine Move Report"),
    ).toBeInTheDocument();
    expect(screen.getByText("Bytes Moved to Quarantine")).toBeInTheDocument();
    expect(screen.getAllByText("2.00 GB").length).toBeGreaterThanOrEqual(1);
    expect(screen.getAllByText("0 B").length).toBeGreaterThanOrEqual(1);

    // Trigger Restore -> encounters DestinationAlreadyExists conflict -> resolve via RenameWithSuffix
    await user.click(screen.getByRole("button", { name: /^Restore$/i }));
    expect(restoreCalledWithStrategy).toBe("original_path");

    const conflictDialog = screen.getByRole("dialog", {
      name: /Restore Conflict — Existing Files Protected/i,
    });
    await user.click(
      within(conflictDialog).getByRole("button", {
        name: /Restore Alongside with Suffix/i,
      }),
    );
    expect(restoreCalledWithStrategy).toBe("rename_with_suffix");
  });

  it("regression: disables cross-drive quarantine moves and original restores in the UI while keeping Needs Recovery and preserved vault payloads visible", async () => {
    const user = userEvent.setup();

    useCleanupStore.setState({
      overview: {
        selectedVolumeId: READY_DRIVE_C.volumeId,
        suggestedUserTempPath: null,
        staleBuildDays: 14,
        quarantineVault: {
          rootPath: "D:\\GravityQuarantine",
          isCustom: true,
          volumeId: "vol:{drive-d-guid}",
          mountPoint: "D:\\",
          freeBytes: 100_000_000_000,
          activeItemsCount: 2,
          activeQuarantinedBytes: 1_048_576,
        },
        scopes: [
          {
            scopeId: "scope-c-1",
            volumeId: READY_DRIVE_C.volumeId,
            rootPath: "C:\\Projects\\app",
            label: "app",
            enabled: true,
            isAvailable: true,
            addedAt: "2026-12-05T19:00:00.000Z",
            lastPreviewedAt: null,
          },
        ],
        quarantineItems: [
          {
            itemId: "qitem-needs-rec",
            batchId: "batch-prev",
            sourceVolumeId: READY_DRIVE_C.volumeId,
            originalPath: "C:\\Projects\\app\\build_cache",
            mountPointAtMove: "C:\\",
            entryKind: "directory",
            category: "stale_build_artifact",
            ruleId: "standard_cachedir_tag",
            reason: "Cache directory",
            logicalBytes: 524_288,
            allocatedBytes: 524_288,
            quarantineVolumeId: READY_DRIVE_C.volumeId,
            quarantineSlotPath:
              "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine\\batch-prev\\qitem-needs-rec",
            quarantinePayloadPath:
              "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine\\batch-prev\\qitem-needs-rec\\payload",
            state: "needs_recovery",
            payloadPresentOnDisk: true,
            movedAt: "2026-12-05T18:00:00.000Z",
            restoredAt: null,
            restoredToPath: null,
            lastError:
              "Previous operation may have partially removed source files before interruption.",
          },
          {
            itemId: "qitem-legacy-cross",
            batchId: "batch-cross",
            sourceVolumeId: READY_DRIVE_C.volumeId,
            originalPath: "C:\\Projects\\app\\legacy.tmp",
            mountPointAtMove: "C:\\",
            entryKind: "file",
            category: "temporary_file",
            ruleId: "explicit_temp_extension",
            reason: "Temporary `.tmp` file",
            logicalBytes: 524_288,
            allocatedBytes: 524_288,
            quarantineVolumeId: "vol:{drive-d-guid}",
            quarantineSlotPath: "D:\\GravityQuarantine\\batch-cross\\qitem-legacy-cross",
            quarantinePayloadPath:
              "D:\\GravityQuarantine\\batch-cross\\qitem-legacy-cross\\payload",
            state: "quarantined",
            payloadPresentOnDisk: true,
            movedAt: "2026-12-05T17:00:00.000Z",
            restoredAt: null,
            restoredToPath: null,
            lastError: null,
          },
        ],
        latestBatch: null,
        latestDeleteReport: null,
        startupRecoveryNotice: null,
        runway: null,
      },
      preview: {
        previewId: "prev-cross-ui",
        generatedAt: "2026-12-05T20:10:00.000Z",
        mode: "folder_scopes",
        outcome: "completed",
        targetVolumeId: READY_DRIVE_C.volumeId,
        targetMountPoint: "C:\\",
        volumeFreeBytesAtScan: 57_020_395_520,
        coverageExplanation: "Previewed 1 enabled location.",
        staleBuildDays: 14,
        tempStaleHours: 24,
        scannedScopesCount: 1,
        candidates: [
          {
            candidateId: "cand-c-tmp",
            volumeId: READY_DRIVE_C.volumeId,
            scopeId: "scope-c-1",
            scopeLabel: "app",
            path: "C:\\Projects\\app\\stale.tmp",
            name: "stale.tmp",
            entryKind: "file",
            category: "temporary_file",
            safetyLevel: "safe_temp",
            ruleId: "explicit_temp_extension",
            reason: "Temporary `.tmp` file, unmodified for 5 days.",
            logicalBytes: 65_536,
            allocatedBytes: 65_536,
            filesCount: 1,
            lastModifiedAt: "2026-11-30T10:00:00.000Z",
            ageSecs: 5 * 86_400,
            hasSharedHardlinks: false,
            canPermanentDelete: true,
          },
        ],
        totalAllocatedBytes: 65_536,
        totalLogicalBytes: 65_536,
        skippedReparseCount: 0,
        skippedAccessDeniedCount: 0,
        skippedInUseOrCloudCount: 0,
        skippedHardlinkCount: 0,
        skippedProtectedCount: 0,
        skippedSamples: [],
        wasCancelled: false,
      },
      selectedCandidateIds: { "cand-c-tmp": true },
      loadOverview: async () => {},
      loadRunwayForVolume: async () => {},
    });

    render(<App />);
    await user.click(screen.getByRole("button", { name: /^Cleanup$/i }));

    // 1. Shows cross-drive disabled warning + disables Quarantine move button
    expect(
      screen.getByText(
        /Same-drive Quarantine Vault required for reversible moves\./i,
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Cross-drive Quarantine moves disabled:/i),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", {
        name: /Move Selected to Quarantine/i,
      }),
    ).toBeDisabled();

    // 2. Shows Needs Recovery warning banner, badge, and Preserved Vault Copy paths
    expect(
      screen.getByText(/1 item\(s\) need recovery review:/i),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Needs Recovery · Copies Preserved"),
    ).toBeInTheDocument();
    expect(
      screen.getByText("Cross-Drive Original Disabled"),
    ).toBeInTheDocument();
    expect(
      screen.getByText(
        /D:\\GravityQuarantine\\batch-cross\\qitem-legacy-cross\\payload/i,
      ),
    ).toBeInTheDocument();

    // Same-drive `needs_recovery` item has 1-click `Restore`, while cross-drive legacy item omits cross-drive `Restore`
    expect(screen.getAllByRole("button", { name: /^Restore$/i })).toHaveLength(
      1,
    );
    expect(
      screen.getAllByRole("button", { name: /Restore to Folder/i }),
    ).toHaveLength(2);
  });

  it("renders Phase 07 Built-In Offline Summary with dates, uncertainties, exact outbound JSON approval modal, and provider-failure resilience", async () => {
    const user = userEvent.setup();

    const sampleBuiltIn = {
      volumeId: READY_DRIVE_C.volumeId,
      driveDisplayName: "System (C:)",
      mountPoint: "C:\\",
      resolvedIntent: "since_baseline" as const,
      interpretedQuestion: "What changed on System (C:) since my baseline?",
      generatedAt: "2026-12-05T23:45:00.000Z",
      fromTimestamp: "2026-12-01T10:00:00.000Z",
      fromLabel: "Pinned Baseline",
      toTimestamp: "2026-12-05T14:20:00.000Z",
      toLabel: "Saved Snapshot",
      liveMeasuredAt: "2026-12-05T23:45:00.000Z",
      headline:
        "System (C:): Windows used space +4.00 GB · Scanned folders +3.00 GB (2026-12-01 10:00 UTC → 2026-12-05 14:20 UTC)",
      answerParagraphs: [
        "Between 2026-12-01 10:00 UTC (Pinned Baseline) and 2026-12-05 14:20 UTC (Saved Snapshot) on System (C:) (C:\\), Windows volume-wide used space changed by +4.00 GB while user-readable scanned folders changed by +3.00 GB, leaving a +1.00 GB difference between measurements.",
        "Largest recorded folder growth: C:\\Users\\Dev\\BuildCache (+3.00 GB).",
      ],
      evidenceFacts: [
        {
          label: "Difference Between Measurements",
          value: "+1.00 GB",
          sourceNote:
            "+1.00 GB difference between measurements (scan coverage changed across snapshots, reported neutrally without outside-scan attribution).",
        },
        {
          label: "Storage Runway Forecast",
          value:
            "Insufficient history (1 of 3 six-hour buckets over 0.5h; requires >= 24h)",
          sourceNote: "2 observation(s) across 1 six-hour bucket(s)",
        },
      ],
      localHotspots: [
        {
          displayPath: "C:\\Users\\Dev\\BuildCache",
          relativePath: "Users\\Dev\\BuildCache",
          allocatedDeltaBytes: 3 * 1024 * 1024 * 1024,
          filesCountDelta: 24,
          confidence: "verified" as const,
        },
      ],
      uncertainties: [
        {
          kind: "coverage_changed" as const,
          title: "Uncertain · 1 Newly Unreadable Folder",
          detail:
            "1 folder (40.00 MB in the earlier snapshot) could not be read in the newer scan. GRAVITY treats lost scan coverage as measurement uncertainty rather than verified deletion or extra usage outside the scan.",
        },
        {
          kind: "sparse_history" as const,
          title: "Insufficient Free-Space History for Runway Projection",
          detail:
            "Runway forecasting requires >= 24h of measured Windows free-space history across >= 3 distinct 6-hour buckets (currently 1 of 3 buckets spanning 0.5h).",
        },
      ],
      suggestedNextSteps: [],
    };

    const exactSanitizedJson = JSON.stringify(
      {
        schemaVersion: "gravity.summary.v1",
        questionIntent: "since_baseline",
        canonicalQuestion: "What changed on Drive C: since my baseline?",
        drive: {
          driveDesignator: "Drive C:",
          currentTotalBytes: 255250657280,
          currentFreeBytes: 57020395520,
        },
        uncertainties: [
          {
            kind: "coverage_changed",
            summary:
              "1 folder(s) (40.00 MB in earlier snapshot) became unreadable in the newer scan.",
          },
        ],
      },
      null,
      2,
    );

    useSummaryStore.setState({
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          lastRequest: { volumeId: READY_DRIVE_C.volumeId },
          report: {
            builtInSummary: sampleBuiltIn,
            aiMode: "off",
            aiAvailableForApproval: false,
          },
          isLoadingSummary: false,
          summaryError: null,
          pendingPreview: null,
          isBuildingPreview: false,
          isSendingAi: false,
          aiExplanation: null,
          aiError: null,
        },
      },
      openAiPayloadPreview: async () => {
        const cur =
          useSummaryStore.getState().viewsByVolume[READY_DRIVE_C.volumeId]!;
        useSummaryStore.setState({
          viewsByVolume: {
            [READY_DRIVE_C.volumeId]: {
              ...cur,
              pendingPreview: {
                approvalToken: "apr-ui-test-token-1",
                mode: "local_loopback",
                providerFormat: "ollama_chat",
                endpointUrl: "http://127.0.0.1:11434/api/chat",
                endpointOrigin: "http://127.0.0.1:11434",
                modelName: "llama3.2",
                hasSavedApiKey: false,
                systemPrompt:
                  "You are GRAVITY's read-only storage measurement explainer.",
                exactPayloadJson: exactSanitizedJson,
                payloadBytes: exactSanitizedJson.length,
                exclusionGuarantees: [
                  "Zero file contents or document text",
                  "Zero full or relative folder/file paths",
                  "Zero directory trees (ScanTreeIndex stays 100% local)",
                  "One-time approval only; automatic HTTP redirects disabled",
                ],
              },
            },
          },
        });
      },
      approveAndSendAiSummary: async () => {
        const cur =
          useSummaryStore.getState().viewsByVolume[READY_DRIVE_C.volumeId]!;
        useSummaryStore.setState({
          viewsByVolume: {
            [READY_DRIVE_C.volumeId]: {
              ...cur,
              pendingPreview: null,
              isSendingAi: false,
              aiError: new GravityIpcError({
                code: "AI_PROVIDER_FAILED",
                message:
                  "The AI provider returned HTTP 503 (Service Unavailable). GRAVITY's built-in offline summary remains available.",
                recoverable: true,
                details: null,
              }),
            },
          },
        });
      },
    });

    render(<App />);

    // 1. Default AI mode is Off in Settings with 0 outbound requests recorded
    await user.click(screen.getByRole("button", { name: /^Settings$/i }));
    expect(screen.getByText(/AI Mode Off · 100% Offline/i)).toBeInTheDocument();
    expect(
      screen.getByText(/Zero external AI requests have been sent\./i),
    ).toBeInTheDocument();

    // Switch to Local Loopback mode
    await user.click(
      screen.getByRole("button", { name: /Local Loopback Only/i }),
    );

    // 2. Navigate to Changes -> Compare saved scans & AI explanation and verify Built-In Offline Summary, dates, evidence, and uncertainties
    await user.click(screen.getByRole("button", { name: /^Changes$/i }));
    await user.click(
      screen.getByRole("tab", { name: /Compare saved scans & AI explanation/i }),
    );
    expect(screen.getByText("Built-In Offline Summary")).toBeInTheDocument();
    expect(
      screen.getByText(/Uncertain · 1 Newly Unreadable Folder/i),
    ).toBeInTheDocument();
    expect(
      screen.getByText(
        /Insufficient Free-Space History for Runway Projection/i,
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/C:\\Users\\Dev\\BuildCache \(\+3\.00 GB\)/i),
    ).toBeInTheDocument();

    // 3. Open Optional AI Payload Approval Modal and verify exact JSON excludes local paths
    await user.click(
      screen.getByRole("button", {
        name: /Generate Optional AI Explanation/i,
      }),
    );
    const dialog = screen.getByRole("dialog", {
      name: /Inspect & Approve Outbound AI Measurement Packet/i,
    });
    expect(dialog).toBeInTheDocument();
    const jsonPre = within(dialog).getByTestId("ai-exact-payload-json");
    expect(jsonPre.textContent).toContain('"Drive C:"');
    expect(jsonPre.textContent).not.toContain("BuildCache");
    expect(jsonPre.textContent).not.toContain("Users");

    // 4. Approve once -> provider returns 503 failure -> Built-In Offline Summary stays visible with fallback error!
    await user.click(
      within(dialog).getByRole("button", { name: /Approve & Send Once/i }),
    );
    expect(
      screen.getByText(
        /Optional AI explanation unavailable — Built-In Offline Summary preserved/i,
      ),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/The AI provider returned HTTP 503/i),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/C:\\Users\\Dev\\BuildCache \(\+3\.00 GB\)/i),
    ).toBeInTheDocument();
  });

  it("supports Scan drive for cleanup, largest-first unchecked candidates, live selection totals, irreversible permanent deletion warning, and separate estimated vs measured free-space recovery report", async () => {
    const user = userEvent.setup();
    let scannedVolumeId: string | null = null;
    let deletedIdsSubmitted: string[] = [];
    let activeVolumeRefreshedCount = 0;

    useDriveStore.setState({
      refreshActiveVolume: async () => {
        activeVolumeRefreshedCount += 1;
        useDriveStore.setState({
          selectedVolume: {
            ...READY_DRIVE_C,
            capacity: {
              ...READY_DRIVE_C.capacity!,
              freeBytes: 57_349_648_384, // 53.41 GB (+314.00 MB Windows binary)
              availableFreeBytes: 57_349_648_384,
            },
          },
        });
      },
    });

    useCleanupStore.setState({
      overview: {
        selectedVolumeId: READY_DRIVE_C.volumeId,
        suggestedUserTempPath: "C:\\Users\\Test\\AppData\\Local\\Temp",
        staleBuildDays: 14,
        quarantineVault: {
          rootPath:
            "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
          isCustom: false,
          volumeId: READY_DRIVE_C.volumeId,
          mountPoint: "C:\\",
          freeBytes: 57_020_395_520,
          activeItemsCount: 0,
          activeQuarantinedBytes: 0,
        },
        scopes: [],
        quarantineItems: [],
        latestBatch: null,
        latestDeleteReport: null,
        startupRecoveryNotice: null,
        runway: null,
      },
      loadOverview: async () => {},
      loadRunwayForVolume: async () => {},
      runDriveScan: async (volId) => {
        scannedVolumeId = volId;
        useCleanupStore.setState({
          selectedCandidateIds: {},
          preview: {
            previewId: "dscan-ui-1",
            generatedAt: "2026-12-06T22:00:00.000Z",
            mode: "drive_scan",
            outcome: "partial",
            targetVolumeId: READY_DRIVE_C.volumeId,
            targetMountPoint: "C:\\",
            volumeFreeBytesAtScan: 57_020_395_520,
            coverageExplanation:
              "Checked known temp locations C:\\Users\\Test\\AppData\\Local\\Temp, C:\\Users\\Test\\AppData\\Local\\Contoso\\Temp on C:\\. Suggested files only where both filename and location matched a specific, documented disposable temporary-file rule (last modified >=1 day ago, unlocked, single hard link). Left out unrecognized, recent, open, locked, backup, and crash-dump files, Windows/system folders, GRAVITY data & Quarantine Vault, and other users' profiles.",
            staleBuildDays: 14,
            tempStaleHours: 24,
            scannedScopesCount: 2,
            candidates: [
              {
                candidateId: "dcand-small",
                volumeId: READY_DRIVE_C.volumeId,
                scopeId: "drive-scan:c",
                scopeLabel: "Windows User Temp",
                path: "C:\\Users\\Test\\AppData\\Local\\Temp\\~DF4b10.tmp",
                name: "~DF4b10.tmp",
                entryKind: "file",
                category: "temporary_file",
                safetyLevel: "safe_temp",
                ruleId: "windows_ole_scratch_temp",
                reason:
                  "Windows OLE scratch file (~DF*.tmp) in Windows User Temp · last modified 5 days ago",
                logicalBytes: 50 * 1024 * 1024,
                allocatedBytes: 50 * 1024 * 1024,
                filesCount: 1,
                lastModifiedAt: "2026-12-01T10:00:00.000Z",
                ageSecs: 5 * 86_400,
                hasSharedHardlinks: false,
                canPermanentDelete: true,
              },
              {
                candidateId: "dcand-large",
                volumeId: READY_DRIVE_C.volumeId,
                scopeId: "drive-scan:c",
                scopeLabel: "Windows User Temp",
                path: "C:\\Users\\Test\\AppData\\Local\\Temp\\MSI7c2e.tmp",
                name: "MSI7c2e.tmp",
                entryKind: "file",
                category: "temporary_file",
                safetyLevel: "safe_temp",
                ruleId: "windows_installer_temp",
                reason:
                  "Windows Installer temp file (MSI*.tmp) in Windows User Temp · last modified 14 days ago",
                logicalBytes: 300 * 1024 * 1024,
                allocatedBytes: 300 * 1024 * 1024,
                filesCount: 1,
                lastModifiedAt: "2026-11-22T10:00:00.000Z",
                ageSecs: 14 * 86_400,
                hasSharedHardlinks: false,
                canPermanentDelete: true,
              },
              {
                candidateId: "dcand-unselected",
                volumeId: READY_DRIVE_C.volumeId,
                scopeId: "drive-scan:c",
                scopeLabel: "Contoso Temp",
                path: "C:\\Users\\Test\\AppData\\Local\\Contoso\\Temp\\tmp9a1c.tmp",
                name: "tmp9a1c.tmp",
                entryKind: "file",
                category: "temporary_file",
                safetyLevel: "safe_temp",
                ruleId: "win32_temp_file_name",
                reason:
                  "Win32 GetTempFileName file (tmp*.tmp) in Contoso Temp · last modified 3 days ago",
                logicalBytes: 10 * 1024 * 1024,
                allocatedBytes: 10 * 1024 * 1024,
                filesCount: 1,
                lastModifiedAt: "2026-12-03T10:00:00.000Z",
                ageSecs: 3 * 86_400,
                hasSharedHardlinks: false,
                canPermanentDelete: true,
              },
            ],
            totalAllocatedBytes: 360 * 1024 * 1024,
            totalLogicalBytes: 360 * 1024 * 1024,
            skippedReparseCount: 2,
            skippedAccessDeniedCount: 1,
            skippedInUseOrCloudCount: 1,
            skippedHardlinkCount: 1,
            skippedProtectedCount: 5,
            skippedSamples: [
              {
                path: "C:\\Users\\OtherPerson",
                reason: "other_user_profile",
                detail: "Excluded another user's or shared Windows profile.",
              },
              {
                path: "C:\\Users\\Test\\AppData\\Local\\CrashDumps",
                reason: "backup_or_crash_dump",
                detail: "Excluded crash dump directory.",
              },
            ],
            wasCancelled: false,
          },
        });
      },
      executeApprovedDelete: async () => {
        const curIds = Object.keys(
          useCleanupStore.getState().selectedCandidateIds,
        ).filter((k) => useCleanupStore.getState().selectedCandidateIds[k]);
        deletedIdsSubmitted = curIds;
        const rep = {
          deletionId: "del-ui-1",
          volumeId: READY_DRIVE_C.volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          startedAt: "2026-12-06T22:01:00.000Z",
          finishedAt: "2026-12-06T22:01:01.000Z",
          status: "partial" as const,
          requestedFilesCount: 2,
          deletedFilesCount: 1,
          skippedFilesCount: 1,
          deletedLogicalBytes: 300 * 1024 * 1024,
          deletedAllocatedBytes: 300 * 1024 * 1024,
          volumeFreeBytesBefore: 57_020_395_520,
          volumeFreeBytesAfter: 57_349_648_384,
          volumeFreeDeltaBytes: 314 * 1024 * 1024,
          freeSpaceExplanation:
            "Permanently deleted 1 verified regular file(s) with an estimated on-disk size of 300.00 MB. Windows reported a +314.00 MB change in volume free space immediately afterward.",
          itemOutcomes: [
            {
              candidateId: "dcand-large",
              name: "MSI7c2e.tmp",
              path: "C:\\Users\\Test\\AppData\\Local\\Temp\\MSI7c2e.tmp",
              deleted: true,
              logicalBytes: 300 * 1024 * 1024,
              allocatedBytes: 300 * 1024 * 1024,
              skipReason: null,
              message:
                "Permanently deleted via verified exclusive file handle.",
            },
            {
              candidateId: "dcand-small",
              name: "~DF4b10.tmp",
              path: "C:\\Users\\Test\\AppData\\Local\\Temp\\~DF4b10.tmp",
              deleted: false,
              logicalBytes: 0,
              allocatedBytes: 0,
              skipReason: "changed_since_preview" as const,
              message:
                "File identity, size, or timestamps changed after the cleanup scan.",
            },
          ],
        };
        useCleanupStore.setState((prev) => ({
          lastDeleteReport: rep,
          selectedCandidateIds: {},
          preview: prev.preview
            ? {
                ...prev.preview,
                candidates: prev.preview.candidates.filter(
                  (c) => c.candidateId !== "dcand-large",
                ),
              }
            : null,
        }));
        return rep;
      },
    });

    render(<App />);
    await user.click(screen.getByRole("button", { name: /^Cleanup$/i }));

    // 1. Shows pre-scan Windows free space and "Scan drive for cleanup" button
    const summaryAside = screen.getByLabelText(
      "Temporary file selection summary",
    );
    expect(summaryAside).toHaveTextContent("53.10 GB");

    await user.click(
      screen.getByRole("button", { name: /Scan drive for cleanup/i }),
    );
    expect(scannedVolumeId).toBe(READY_DRIVE_C.volumeId);

    // 2. Shows scan coverage and skipped locations disclosure (including CrashDumps excluded)
    expect(
      screen.getByText(/Details · Scan coverage and 10 protected\/skipped items/i),
    ).toBeInTheDocument();
    expect(screen.getByText("C:\\Users\\OtherPerson")).toBeInTheDocument();
    expect(
      screen.getByText("Backup / Crash Dump Excluded"),
    ).toBeInTheDocument();

    // 3. Candidates appear largest first with short reasons and ALL checkboxes start cleared!
    const selectAllCb = screen.getByRole("checkbox", {
      name: /Select all eligible temporary files/i,
    });
    expect(selectAllCb).not.toBeChecked();

    const itemCheckboxes = [
      screen.getByRole("checkbox", { name: /Select MSI7c2e\.tmp/i }),
      screen.getByRole("checkbox", { name: /Select ~DF4b10\.tmp/i }),
      screen.getByRole("checkbox", { name: /Select tmp9a1c\.tmp/i }),
    ];
    for (const cb of itemCheckboxes) {
      expect(cb).not.toBeChecked();
    }
    // Verify largest-first DOM ordering (MSI7c2e.tmp 300 MB -> ~DF4b10.tmp 50 MB -> tmp9a1c.tmp 10 MB)
    expect(
      itemCheckboxes[0]!.compareDocumentPosition(itemCheckboxes[1]!) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      itemCheckboxes[1]!.compareDocumentPosition(itemCheckboxes[2]!) &
        Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    expect(
      screen.getByText(/Windows Installer · last modified 14 days ago/i),
    ).toBeInTheDocument();
    expect(screen.queryByText(/\bunused\b/i)).not.toBeInTheDocument();

    // 4. Live selection count & total updates in the sticky summary pane as checkboxes are toggled
    await user.click(itemCheckboxes[0]!);
    expect(summaryAside).toHaveTextContent("300 MB");
    await user.click(itemCheckboxes[1]!);
    expect(summaryAside).toHaveTextContent("2 files selected");
    expect(summaryAside).toHaveTextContent("350 MB");

    // 5. Click "Permanently delete selected files" -> keeps deletion behind confirmation modal, focuses Cancel initially, & displays `"last modified X days ago"`
    await user.click(
      screen.getByRole("button", {
        name: /Permanently delete selected files/i,
      }),
    );
    expect(deletedIdsSubmitted).toEqual([]); // Not deleted until confirmed!
    const deleteDialog = screen.getByRole("dialog", {
      name: /Permanently delete 2 files\?/i,
    });
    expect(
      within(deleteDialog).getByRole("button", { name: /^Cancel$/i }),
    ).toHaveFocus();
    expect(deleteDialog).toHaveTextContent(
      /Permanent deletion cannot be undone/i,
    );
    expect(deleteDialog).toHaveTextContent("MSI7c2e.tmp");
    expect(deleteDialog).toHaveTextContent("~DF4b10.tmp");
    expect(deleteDialog).toHaveTextContent("(last modified 14 days ago)");
    expect(deleteDialog).not.toHaveTextContent(/\bunused\b/i);

    await user.click(
      within(deleteDialog).getByRole("button", {
        name: /Confirm Permanent Delete \(2\)/i,
      }),
    );
    expect(deletedIdsSubmitted).toEqual(["dcand-large", "dcand-small"]);
    expect(activeVolumeRefreshedCount).toBe(1);

    // 6. Post-deletion report shows deleted vs skipped with reason, refreshed free space, and separate estimated size vs measured Windows free-space delta
    const deleteReportCard = screen.getByLabelText(
      "Latest permanent deletion report",
    );
    expect(deleteReportCard).toHaveTextContent("1 deleted · 1 skipped");
    expect(deleteReportCard).toHaveTextContent("Estimated Size of Deleted Files");
    expect(deleteReportCard).toHaveTextContent("300.00 MB");
    expect(deleteReportCard).toHaveTextContent(
      "Measured Change in Windows Free Space",
    );
    expect(deleteReportCard).toHaveTextContent("+314.00 MB");
    expect(deleteReportCard).toHaveTextContent("Changed After Scan");
    expect(summaryAside).toHaveTextContent("53.41 GB");

    // 7. When a scan finds zero qualifying disposable temporary files, explicitly says nothing qualifies
    act(() => {
      useCleanupStore.setState((prev) => ({
        statusBanner:
          "No qualifying disposable temporary files found — nothing needs cleanup right now. Recent, open, locked, uncertain, backup, and crash-dump files were left out.",
        preview: prev.preview
          ? {
              ...prev.preview,
              candidates: [],
              totalAllocatedBytes: 0,
              totalLogicalBytes: 0,
            }
          : null,
      }));
    });
    expect(
      screen.getByText("No qualifying disposable temporary files found"),
    ).toBeInTheDocument();
    expect(
      screen.getAllByText(/Nothing needs cleanup right now\./i).length,
    ).toBeGreaterThanOrEqual(1);
  });

  it("supports right-click Delete permanently… on verified ordinary user files in Storage Explorer, omits checkboxes and delete actions when protected, keeps files untouched on Cancel, reports skipped files, and refreshes drive free space", async () => {
    const user = userEvent.setup();
    let executeManualDeleteCalls = 0;
    let refreshedVolumeCount = 0;

    useDriveStore.setState({
      refreshActiveVolume: async () => {
        refreshedVolumeCount += 1;
        useDriveStore.setState({
          selectedVolume: {
            ...READY_DRIVE_C,
            capacity: {
              ...READY_DRIVE_C.capacity!,
              freeBytes: 60_241_620_992,
              availableFreeBytes: 60_241_620_992,
              usedBytes:
                READY_DRIVE_C.capacity!.totalBytes - 60_241_620_992,
            },
          },
        });
      },
    });

    const explorerListing: ExplorerListingResponse = {
      scanId: "scan-c-1",
      volumeId: READY_DRIVE_C.volumeId,
      currentDirId: 10,
      parentDirId: 0,
      currentPath: "C:\\Users\\Alice\\Videos",
      breadcrumbs: [
        { dirId: 0, name: "C:\\" },
        { dirId: 10, name: "Videos" },
      ],
      dirTotalAllocatedBytes: 4 * 1024 * 1024 * 1024,
      dirTotalLogicalBytes: 4 * 1024 * 1024 * 1024,
      dirTotalFilesCount: 3,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 4 * 1024 * 1024 * 1024,
      filteredLogicalBytes: 4 * 1024 * 1024 * 1024,
      filteredFilesCount: 3,
      categoryBreakdown: [
        {
          category: "videos",
          allocatedBytes: 3 * 1024 * 1024 * 1024,
          logicalBytes: 3 * 1024 * 1024 * 1024,
          filesCount: 1,
        },
        {
          category: "archives",
          allocatedBytes: 1024 * 1024 * 1024,
          logicalBytes: 1024 * 1024 * 1024,
          filesCount: 2,
        },
      ],
      treemapTiles: [],
      items: [
        {
          key: "file:10:0",
          name: "intro_cutscene.mp4",
          kind: "file",
          dirId: null,
          category: "videos",
          extension: "mp4",
          skipReason: null,
          allocatedBytes: 3 * 1024 * 1024 * 1024,
          logicalBytes: 3 * 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
        },
        {
          key: "file:10:1",
          name: "archive_bundle.zip",
          kind: "file",
          dirId: null,
          category: "archives",
          extension: "zip",
          skipReason: null,
          allocatedBytes: 1024 * 1024 * 1024,
          logicalBytes: 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
        },
        {
          key: "file:10:2",
          name: "protected_readonly.cfg",
          kind: "file",
          dirId: null,
          category: "code_and_data",
          extension: "cfg",
          skipReason: null,
          allocatedBytes: 4096,
          logicalBytes: 512,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          safetyHint: {
            safetyClass: "protected",
            reasonCode: "read_only_attribute",
            badgeLabel: "Protected • Read-only",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason: "File carries the Windows read-only attribute.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
            isStructurallyProtected: true,
          },
        },
      ],
      totalMeasuredItems: 3,
      totalSkippedItems: 0,
      offset: 0,
      limit: 200,
      revealedIndex: null,
    };

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
      lastAttemptByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
    });

    useExplorerStore.setState({
      syncVolumeScan: async () => {},
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          scanId: "scan-c-1",
          currentDirId: 10,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          listing: explorerListing,
          items: explorerListing.items,
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
    });

    // Wire manualDeleteStore actions to deterministic live safety inspection & execution mocks
    useManualDeleteStore.setState({
      inspectVisibleFilesSafety: async (volumeId, scanId, rawPaths) => {
        const nextMap: Record<string, FileSafetyInspectionItem> = {
          ...(useManualDeleteStore.getState().safetyByVolume[volumeId] ?? {}),
        };
        for (const p of rawPaths) {
          const key = p.toLowerCase();
          const isDenied = key.endsWith("protected_readonly.cfg");
          nextMap[key] = {
            requestedPath: p,
            normalizedPathKey: key,
            canonicalPath: p,
            safetyClass: isDenied ? "protected" : "ordinary_eligible_user_file",
            reasonCode: isDenied
              ? "read_only_attribute"
              : "approved_user_location",
            canManualDelete: !isDenied,
            canAutoCleanup: false,
            canQuarantine: !isDenied,
            badgeLabel: isDenied ? "Protected • Read-only" : "User file",
            detailHeadline: isDenied
              ? "This file can't be deleted in GRAVITY."
              : "Eligible for manual deletion after confirmation.",
            detailReason: isDenied
              ? "Current Windows user does not have permission to delete this file."
              : "Verified regular file in an approved personal folder.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
            allocatedBytes: isDenied ? 4096 : 1024 * 1024 * 1024,
            logicalBytes: isDenied ? 512 : 1024 * 1024 * 1024,
            hardlinkCount: 1,
            isInUse: false,
            isReadonly: isDenied,
          };
        }
        useManualDeleteStore.setState((prev) => ({
          safetyScanIdByVolume: {
            ...prev.safetyScanIdByVolume,
            [volumeId]: scanId,
          },
          safetyByVolume: {
            ...prev.safetyByVolume,
            [volumeId]: nextMap,
          },
        }));
      },
      openContextMenuForFile: async ({ x, y, volumeId, clickedFile }) => {
        const curMap =
          useManualDeleteStore.getState().selectedByVolume[volumeId] ?? {};
        const key = clickedFile.path.toLowerCase();
        const targetFiles = curMap[key]
          ? Object.values(curMap)
          : [clickedFile];

        const targets = targetFiles.map((f, idx) => {
          const isDenied = f.name === "protected_readonly.cfg";
          return {
            targetId: `mtarget-${idx + 1}`,
            name: f.name,
            path: f.path,
            logicalBytes: isDenied ? 0 : f.estimatedBytes,
            allocatedBytes: isDenied ? 0 : f.estimatedBytes,
            canRemove: !isDenied,
            safetyClass: isDenied
              ? ("protected" as const)
              : ("ordinary_eligible_user_file" as const),
            reasonCode: isDenied
              ? ("read_only_attribute" as const)
              : ("approved_user_location" as const),
            badgeLabel: isDenied ? "Protected • Read-only" : "User file",
            uninstallGuidance: null,
            isCurrentlyInUse: false,
            hasMultipleHardlinks: false,
            blockReason: isDenied ? ("permission_denied" as const) : null,
            blockMessage: isDenied
              ? "Current Windows user does not have permission to delete this file."
              : null,
            installedGame: null,
          };
        });
        const eligibleTargets = targets.filter((t) => t.canRemove);
        const excludedTargets = targets.filter((t) => !t.canRemove);
        const inspection = {
          sessionId: eligibleTargets.length > 0 ? "mdel-ui-sess-1" : "",
          volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          targets,
          eligibleTargets,
          excludedTargets,
          removableCount: eligibleTargets.length,
          blockedCount: excludedTargets.length,
          totalEstimatedBytes: eligibleTargets.reduce(
            (sum, t) => sum + t.allocatedBytes,
            0,
          ),
          hasInstalledGameFiles: false,
          affectedGames: [],
        };

        useManualDeleteStore.setState({
          contextMenu: {
            x,
            y,
            volumeId,
            targetFiles,
            isInspecting: false,
            inspection,
            error: null,
          },
        });
      },
      executeConfirmedDelete: async (options) => {
        executeManualDeleteCalls += 1;
        const rep = {
          deletionId: "mdel-rep-1",
          volumeId: READY_DRIVE_C.volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          startedAt: "2026-12-08T01:10:00.000Z",
          finishedAt: "2026-12-08T01:10:01.000Z",
          status: "partial" as const,
          requestedFilesCount: 2,
          deletedFilesCount: 1,
          skippedFilesCount: 1,
          deletedLogicalBytes: 3 * 1024 * 1024 * 1024,
          deletedAllocatedBytes: 3 * 1024 * 1024 * 1024,
          volumeFreeBytesBefore: 57_020_395_520,
          volumeFreeBytesAfter: 60_241_620_992,
          volumeFreeDeltaBytes: 3 * 1024 * 1024 * 1024,
          freeSpaceExplanation:
            "Permanently deleted 1 verified regular file(s) with an estimated on-disk size of 3.00 GB. Windows reported a +3.00 GB change in volume free space immediately afterward.",
          itemOutcomes: [
            {
              candidateId: "mtarget-1",
              name: "intro_cutscene.mp4",
              path: "C:\\Users\\Alice\\Videos\\intro_cutscene.mp4",
              deleted: true,
              logicalBytes: 3 * 1024 * 1024 * 1024,
              allocatedBytes: 3 * 1024 * 1024 * 1024,
              skipReason: null,
              message:
                "Permanently deleted via verified exclusive file handle.",
            },
            {
              candidateId: "mtarget-2",
              name: "archive_bundle.zip",
              path: "C:\\Users\\Alice\\Videos\\archive_bundle.zip",
              deleted: false,
              logicalBytes: 0,
              allocatedBytes: 0,
              skipReason: "in_use_by_another_process" as const,
              message: "Item is currently open in another process.",
            },
          ],
        };
        const deletedKey = "c:\\users\\alice\\videos\\intro_cutscene.mp4";
        useManualDeleteStore.setState({
          confirmModalOpen: false,
          activeInspection: null,
          lastReport: rep,
          selectedByVolume: { [READY_DRIVE_C.volumeId]: {} },
          deletedByVolumeScan: {
            [`${READY_DRIVE_C.volumeId}::scan-c-1`]: { [deletedKey]: true },
          },
        });
        if (options?.onAfterDelete) {
          await options.onAfterDelete(rep, [deletedKey]);
        }
        return rep;
      },
    });

    render(<App />);
    await user.click(screen.getByRole("button", { name: /^Files$/i }));

    // 1. Protected row renders NO checkbox and right-click opens WITHOUT `Delete permanently…`
    expect(
      screen.queryByRole("checkbox", {
        name: /Select protected_readonly\.cfg/i,
      }),
    ).not.toBeInTheDocument();
    const deniedRow = screen
      .getByText("protected_readonly.cfg")
      .closest("tr")!;
    fireEvent.contextMenu(deniedRow, { clientX: 200, clientY: 220 });
    const deniedMenu = await screen.findByRole("menu", {
      name: /File actions/i,
    });
    expect(
      within(deniedMenu).queryByRole("menuitem", {
        name: /Delete permanently/i,
      }),
    ).not.toBeInTheDocument();
    expect(deniedMenu).toHaveTextContent(
      /Current Windows user does not have permission to delete this file|Protected/i,
    );
    fireEvent.keyDown(window, { key: "Escape" });

    // 2. Select 2 verified ordinary user files via checkboxes, then right-click one of them -> `Delete permanently…` appears
    const cb1 = await screen.findByRole("checkbox", {
      name: /Select intro_cutscene\.mp4/i,
    });
    const cb2 = await screen.findByRole("checkbox", {
      name: /Select archive_bundle\.zip/i,
    });
    await user.click(cb1);
    await user.click(cb2);

    const zipRow = screen.getByText("archive_bundle.zip").closest("tr")!;
    fireEvent.contextMenu(zipRow, { clientX: 240, clientY: 260 });
    const allowedMenu = await screen.findByRole("menu", {
      name: /File actions/i,
    });
    const deleteMenuItem = within(allowedMenu).getByRole("menuitem", {
      name: /Delete permanently…/i,
    });
    await user.click(deleteMenuItem);

    // 3. Single confirmation modal displays exact filenames, full paths, estimated space (4.00 GB),
    //    focuses Cancel initially, and warns that permanent deletion cannot be undone
    const confirmDialog = screen.getByRole("dialog", {
      name: /Permanently delete 2 files\?/i,
    });
    expect(
      within(confirmDialog).getByRole("button", { name: /^Cancel$/i }),
    ).toHaveFocus();
    expect(confirmDialog).toHaveTextContent(
      /Permanent deletion cannot be undone/i,
    );
    expect(confirmDialog).toHaveTextContent("intro_cutscene.mp4");
    expect(confirmDialog).toHaveTextContent(
      "C:\\Users\\Alice\\Videos\\intro_cutscene.mp4",
    );
    expect(confirmDialog).toHaveTextContent("archive_bundle.zip");
    expect(confirmDialog).toHaveTextContent(
      "C:\\Users\\Alice\\Videos\\archive_bundle.zip",
    );
    expect(confirmDialog).toHaveTextContent("4.00 GB");

    // 4. Cancel leaves files untouched (0 calls to executeManualDelete)
    await user.click(
      within(confirmDialog).getByRole("button", { name: /^Cancel$/i }),
    );
    expect(
      screen.queryByRole("dialog", { name: /Permanently delete 2 files\?/i }),
    ).not.toBeInTheDocument();
    expect(executeManualDeleteCalls).toBe(0);
    expect(screen.getByText("intro_cutscene.mp4")).toBeInTheDocument();

    // 5. Re-open via right-click -> Confirm -> deletes allowed file, reports skipped locked file, and refreshes drive free space
    fireEvent.contextMenu(zipRow, { clientX: 240, clientY: 260 });
    const menuAgain = await screen.findByRole("menu", {
      name: /File actions/i,
    });
    await user.click(
      within(menuAgain).getByRole("menuitem", {
        name: /Delete permanently…/i,
      }),
    );
    const dialogAgain = screen.getByRole("dialog", {
      name: /Permanently delete 2 files\?/i,
    });
    await user.click(
      within(dialogAgain).getByRole("button", {
        name: /Delete permanently \(2\)/i,
      }),
    );

    expect(executeManualDeleteCalls).toBe(1);
    expect(refreshedVolumeCount).toBe(1);

    // Deleted row removed from Explorer table; skipped row remains and is reported in the banner
    const reportBanner = screen.getByLabelText(
      "Manual permanent deletion report",
    );
    expect(reportBanner).toHaveTextContent("1 deleted · 1 skipped");
    expect(reportBanner).toHaveTextContent("Locked / In Use");
    expect(reportBanner).toHaveTextContent("archive_bundle.zip");
    expect(
      within(screen.getByRole("table", { name: /Folder contents/i })).queryByText(
        "intro_cutscene.mp4",
      ),
    ).not.toBeInTheDocument();
  });

  it("supports Orbit planet association by volumeId, 3 keyboard-accessible folder shortcuts, instant Orbit/Size map switching without rescanning, Largest files shelf, and Dark/Light themes", async () => {
    const user = userEvent.setup();
    let startScanCount = 0;

    const DATA_DRIVE_D: VolumeInfo = {
      ...READY_DRIVE_C,
      volumeId: "vol:{d0000000-0000-0000-0000-000000000099}",
      driveLetter: "D",
      mountPoint: "D:\\",
      label: "Games",
      displayName: "Games (D:)",
      capacity: {
        totalBytes: 1_000_000_000_000,
        usedBytes: 640_000_000_000,
        freeBytes: 360_000_000_000,
        availableFreeBytes: 360_000_000_000,
        percentUsed: 64,
        hasQuotaRestriction: false,
      },
      callerAvailableFreeBytes: 360_000_000_000,
    };

    const DATA_SCAN_D: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-d-orbit",
      volumeId: DATA_DRIVE_D.volumeId,
      mountPointAtScan: "D:\\",
      topEntries: [
        {
          name: "XboxGames",
          relativePath: "XboxGames",
          kind: "directory",
          allocatedBytes: 193_273_528_320, // 180 GB
          logicalBytes: 193_273_528_320,
          filesCount: 240,
          foldersCount: 12,
          skippedCount: 0,
        },
        {
          name: "SteamLibrary",
          relativePath: "SteamLibrary",
          kind: "directory",
          allocatedBytes: 150_323_855_360, // 140 GB
          logicalBytes: 150_323_855_360,
          filesCount: 1420,
          foldersCount: 84,
          skippedCount: 0,
        },
        {
          name: "VeryLongCreativeCapturesAnd4KProjectRendersArchive2026",
          relativePath: "VeryLongCreativeCapturesAnd4KProjectRendersArchive2026",
          kind: "directory",
          allocatedBytes: 96_636_764_160, // 90 GB
          logicalBytes: 96_636_764_160,
          filesCount: 38,
          foldersCount: 4,
          skippedCount: 0,
        },
      ],
    };

    useDriveStore.setState({
      volumes: [READY_DRIVE_C, DATA_DRIVE_D],
      selectedVolumeId: READY_DRIVE_C.volumeId,
      selectedVolume: READY_DRIVE_C,
      selectVolume: async (id: string) => {
        const found = [READY_DRIVE_C, DATA_DRIVE_D].find((v) => v.volumeId === id) ?? null;
        useDriveStore.setState({ selectedVolumeId: id, selectedVolume: found });
      },
    });
    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
        [DATA_DRIVE_D.volumeId]: DATA_SCAN_D,
      },
      startScan: async () => {
        startScanCount += 1;
      },
    });
    useExplorerStore.setState({
      loadLargestFiles: async (
        volumeId,
        scanId,
        categoryFilter = null,
        _limit = 50,
        scope = "user_files",
      ) => {
        const userItem = {
          key: "file:9:0",
          name: "raw_master_4k.mov",
          path: "D:\\VeryLongCreativeCapturesAnd4KProjectRendersArchive2026\\raw_master_4k.mov",
          parentPath:
            "D:\\VeryLongCreativeCapturesAnd4KProjectRendersArchive2026",
          parentDirId: 9,
          category: "videos" as const,
          extension: "mov",
          allocatedBytes: 26_843_545_600,
          logicalBytes: 26_843_545_600,
          safetyHint: {
            safetyClass: "ordinary_eligible_user_file" as const,
            reasonCode: "approved_user_location" as const,
            badgeLabel: "User file",
            detailHeadline: "Eligible for manual deletion after confirmation.",
            detailReason: "Regular user file on data drive.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
            isStructurallyProtected: false,
          },
        };
        const protectedGameItem = {
          key: "file:7:0",
          name: "base_content.xpak",
          path: "D:\\XboxGames\\Call of Duty\\base_content.xpak",
          parentPath: "D:\\XboxGames\\Call of Duty",
          parentDirId: 7,
          category: "archives" as const,
          extension: "xpak",
          allocatedBytes: 42_949_672_960,
          logicalBytes: 42_949_672_960,
          safetyHint: {
            safetyClass: "protected" as const,
            reasonCode: "managed_game_installation" as const,
            badgeLabel: "Protected • Uninstall through Xbox",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason: "Installed Xbox game package.",
            uninstallGuidance: "Uninstall Call of Duty through the Xbox app.",
            installedGame: "Call of Duty",
            launcherLabel: "Xbox",
            isStructurallyProtected: true,
          },
        };
        const items =
          scope === "user_files"
            ? [userItem]
            : scope === "system_and_protected"
              ? [protectedGameItem]
              : [protectedGameItem, userItem];
        useExplorerStore.setState((prev) => ({
          largestFilesByVolume: {
            ...prev.largestFilesByVolume,
            [volumeId]: {
              scanId,
              categoryFilter,
              scope,
              totalFilesScanned: 1698,
              userFilesMatched: 1,
              protectedFilesMatched: 1,
              isLoading: false,
              error: null,
              items,
            },
          },
        }));
      },
    });

    const { container } = render(<App />);

    // 1. Windows volume C: renders orbit-glacier.webp
    const cPlanetImg = container.querySelector("img.orbit-planet-feathered");
    expect(cPlanetImg?.getAttribute("src")).toContain("orbit-glacier");

    // 2. Switch to first data drive D: -> renders orbit-violet.webp and 3 keyboard-accessible folder shortcuts
    await user.click(
      screen.getByRole("button", { name: /Select drive, current drive/i }),
    );
    await user.click(screen.getByRole("option", { name: /Games \(D:\)/i }));

    const dPlanetImg = container.querySelector("img.orbit-planet-feathered");
    expect(dPlanetImg?.getAttribute("src")).toContain("orbit-violet");

    const xboxShortcut = screen.getByRole("button", {
      name: /Open folder XboxGames, 180 GB estimated/i,
    });
    const steamShortcut = screen.getByRole("button", {
      name: /Open folder SteamLibrary, 140 GB estimated/i,
    });
    const longShortcut = screen.getByRole("button", {
      name: /Open folder VeryLongCreativeCapturesAnd4KProjectRendersArchive2026, 90 GB estimated/i,
    });
    expect(xboxShortcut).toBeInTheDocument();
    expect(steamShortcut).toBeInTheDocument();
    expect(longShortcut).toBeInTheDocument();

    // 3. Instant Orbit <-> Size map switch triggers zero rescans
    await user.click(screen.getByRole("button", { name: /^Size map$/i }));
    expect(startScanCount).toBe(0);
    await user.click(screen.getByRole("button", { name: /^Orbit$/i }));
    expect(startScanCount).toBe(0);

    // 4. Switch shelf to Large user files -> defaults to user files only; switching to All files shows protected game with lock badge
    await user.click(screen.getByRole("tab", { name: /^Large user files$/i }));
    expect(
      await screen.findByText("raw_master_4k.mov"),
    ).toBeInTheDocument();
    expect(screen.queryByText("base_content.xpak")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: /^All files$/i }));
    expect(await screen.findByText("base_content.xpak")).toBeInTheDocument();
    expect(
      screen.getByText(/Protected • Uninstall through Xbox/i),
    ).toBeInTheDocument();

    // 5. Switch theme to Light in Settings -> updates data-theme="light" on root & <html>
    await user.click(screen.getByRole("button", { name: /^Settings$/i }));
    await user.click(screen.getByRole("radio", { name: /^Light\b/i }));
    expect(document.documentElement.dataset.theme).toBe("light");
    expect(container.querySelector('[data-theme="light"]')).not.toBeNull();
  });

  it("shows Xbox game launcher guidance, sticky selection free-space preview, Escape scan cancellation preserving valid results, and mutual scanner coordination", async () => {
    const user = userEvent.setup();
    let cancelScanCalled = 0;

    const callOfDutyListing: ExplorerListingResponse = {
      scanId: "scan-c-1",
      volumeId: READY_DRIVE_C.volumeId,
      currentDirId: 12,
      parentDirId: 0,
      currentPath: "C:\\XboxGames\\Call of Duty",
      breadcrumbs: [
        { dirId: 0, name: "C:\\" },
        { dirId: 12, name: "Call of Duty" },
      ],
      dirTotalAllocatedBytes: 85_899_345_920,
      dirTotalLogicalBytes: 85_899_345_920,
      dirTotalFilesCount: 1,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 85_899_345_920,
      filteredLogicalBytes: 85_899_345_920,
      filteredFilesCount: 1,
      categoryBreakdown: [
        {
          category: "archives",
          allocatedBytes: 85_899_345_920,
          logicalBytes: 85_899_345_920,
          filesCount: 1,
        },
      ],
      treemapTiles: [],
      items: [
        {
          key: "file:12:0",
          name: "base_content.xpak",
          kind: "file",
          dirId: null,
          category: "archives",
          extension: "xpak",
          skipReason: null,
          allocatedBytes: 42_949_672_960, // 40 GB
          logicalBytes: 42_949_672_960,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          safetyHint: {
            safetyClass: "protected",
            reasonCode: "managed_game_installation",
            badgeLabel: "Protected • Uninstall through Xbox",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason: "Installed Xbox game package (Call of Duty).",
            uninstallGuidance: "Uninstall Call of Duty through the Xbox app.",
            installedGame: "Call of Duty",
            launcherLabel: "Xbox",
            isStructurallyProtected: true,
          },
        },
      ],
      totalMeasuredItems: 1,
      totalSkippedItems: 0,
      offset: 0,
      limit: 200,
      revealedIndex: null,
    };

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
      cancelActiveScan: async () => {
        cancelScanCalled += 1;
        useScanStore.setState({ activeScan: null });
      },
    });
    useExplorerStore.setState({
      syncVolumeScan: async () => {},
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          scanId: "scan-c-1",
          currentDirId: 12,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          listing: callOfDutyListing,
          items: callOfDutyListing.items,
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
    });

    render(<App />);

    // 1. In Files inside XboxGames\Call of Duty -> renders Xbox launcher banner, "Game file" subtitle, NO checkbox, and read-only detail pane
    await user.click(screen.getByRole("button", { name: /^Files$/i }));
    expect(
      screen.getByText("To uninstall Call of Duty, use the Xbox app."),
    ).toBeInTheDocument();
    expect(
      screen.getByText(/Game file · Protected • Uninstall through Xbox/i),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: /Select base_content\.xpak/i }),
    ).not.toBeInTheDocument();

    await user.click(
      within(screen.getByRole("table", { name: /Folder contents/i })).getByText(
        "base_content.xpak",
      ),
    );
    const detailAside = screen.getByLabelText("Folder and selection details");
    expect(detailAside).toHaveTextContent(
      /This file can['’]t be deleted in GRAVITY\./i,
    );
    expect(detailAside).toHaveTextContent(
      /Uninstall Call of Duty through the Xbox app\./i,
    );
    expect(detailAside).not.toHaveTextContent("After deletion (estimated)");

    // 2. While a general scan is running, Cleanup's Scan drive for cleanup is disabled (scanner coordination)
    act(() => {
      useScanStore.setState({
        activeScan: {
          scanId: "scan-live-coord",
          volumeId: READY_DRIVE_C.volumeId,
          mountPoint: "C:\\",
          status: "running",
          startedAt: "2026-12-14T10:00:00.000Z",
          elapsedMs: 900,
          filesCount: 1500,
          foldersCount: 210,
          scannedLogicalBytes: 1_000_000_000,
          scannedAllocatedBytes: 1_000_000_000,
          skippedTotalCount: 0,
          currentPathSample: "C:\\Users",
          finishedSummary: null,
        },
      });
    });

    await user.click(screen.getByRole("button", { name: /^Cleanup$/i }));
    expect(
      screen.getByRole("button", { name: /Scan drive for cleanup/i }),
    ).toBeDisabled();

    // 3. Pressing Escape cancels the running scan while preserving the last valid result on My drive!
    fireEvent.keyDown(window, { key: "Escape" });
    expect(cancelScanCalled).toBe(1);
    expect(
      screen.getByRole("button", { name: /Scan drive for cleanup/i }),
    ).toBeEnabled();

    await user.click(screen.getByRole("button", { name: /^My drive$/i }));
    expect(
      screen.getByRole("button", { name: /Open folder Users/i }),
    ).toBeInTheDocument();
  });

  it("v1.2.1 safety matrix: keeps synthetic pagefile.sys and System32 binaries visible in read-only accounting with zero deletion affordances across My drive, Files, context menus, and keyboard shortcuts", async () => {
    const user = userEvent.setup();
    let destructiveDeleteInvocations = 0;

    const rootWithPagefileListing: ExplorerListingResponse = {
      scanId: "scan-c-1",
      volumeId: READY_DRIVE_C.volumeId,
      currentDirId: 0,
      parentDirId: null,
      currentPath: "C:\\",
      breadcrumbs: [{ dirId: 0, name: "C:\\" }],
      dirTotalAllocatedBytes: 25_769_803_776, // 24 GB
      dirTotalLogicalBytes: 25_769_803_776,
      dirTotalFilesCount: 2,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 25_769_803_776,
      filteredLogicalBytes: 25_769_803_776,
      filteredFilesCount: 2,
      categoryBreakdown: [
        {
          category: "system_and_logs",
          allocatedBytes: 17_179_869_184,
          logicalBytes: 17_179_869_184,
          filesCount: 2,
        },
      ],
      treemapTiles: [],
      items: [
        {
          key: "file:0:0",
          name: "pagefile.sys",
          kind: "file",
          dirId: null,
          category: "system_and_logs",
          extension: "sys",
          skipReason: null,
          allocatedBytes: 17_179_869_184, // 16.00 GB
          logicalBytes: 17_179_869_184,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          safetyHint: {
            safetyClass: "protected",
            reasonCode: "paging_or_hibernation_file",
            badgeLabel: "Protected • Windows needs this",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason:
              "Active Windows virtual-memory paging file required by the operating system.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
            isStructurallyProtected: true,
          },
        },
        {
          key: "file:0:1",
          name: "ntoskrnl.exe",
          kind: "file",
          dirId: null,
          category: "apps_and_libraries",
          extension: "exe",
          skipReason: null,
          allocatedBytes: 12_582_912,
          logicalBytes: 12_582_912,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          safetyHint: {
            safetyClass: "protected",
            reasonCode: "windows_os_or_boot",
            badgeLabel: "Protected • Windows needs this",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason: "Protected Windows kernel and System32 binary.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
            isStructurallyProtected: true,
          },
        },
      ],
      totalMeasuredItems: 2,
      totalSkippedItems: 0,
      offset: 0,
      limit: 200,
      revealedIndex: null,
    };

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
    });
    useExplorerStore.setState({
      syncVolumeScan: async () => {},
      openDirectoryAndReveal: async () => {},
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          scanId: "scan-c-1",
          currentDirId: 0,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: "file:0:0",
          revealRequest: null,
          mapNotice: null,
          listing: rootWithPagefileListing,
          items: rootWithPagefileListing.items,
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
      loadLargestFiles: async (
        volumeId,
        scanId,
        categoryFilter = null,
        _limit = 50,
        scope = "user_files",
      ) => {
        const protectedItems = [
          {
            key: "file:0:0",
            name: "pagefile.sys",
            path: "C:\\pagefile.sys",
            parentPath: "C:\\",
            parentDirId: 0,
            category: "system_and_logs" as const,
            extension: "sys",
            allocatedBytes: 17_179_869_184,
            logicalBytes: 17_179_869_184,
            safetyHint: rootWithPagefileListing.items[0]!.safetyHint!,
          },
          {
            key: "file:4:0",
            name: "ntoskrnl.exe",
            path: "C:\\Windows\\System32\\ntoskrnl.exe",
            parentPath: "C:\\Windows\\System32",
            parentDirId: 4,
            category: "apps_and_libraries" as const,
            extension: "exe",
            allocatedBytes: 12_582_912,
            logicalBytes: 12_582_912,
            safetyHint: rootWithPagefileListing.items[1]!.safetyHint!,
          },
        ];
        useExplorerStore.setState((prev) => ({
          largestFilesByVolume: {
            ...prev.largestFilesByVolume,
            [volumeId]: {
              scanId,
              categoryFilter,
              scope,
              totalFilesScanned: 2,
              userFilesMatched: 0,
              protectedFilesMatched: 2,
              isLoading: false,
              error: null,
              items: scope === "user_files" ? [] : protectedItems,
            },
          },
        }));
      },
    });
    useManualDeleteStore.setState({
      executeConfirmedDelete: async () => {
        destructiveDeleteInvocations += 1;
        return null;
      },
      openContextMenuForFile: async ({ x, y, volumeId, clickedFile }) => {
        useManualDeleteStore.setState({
          contextMenu: {
            x,
            y,
            volumeId,
            targetFiles: [clickedFile],
            isInspecting: false,
            inspection: {
              sessionId: "",
              volumeId,
              driveDisplayName: "System (C:)",
              mountPoint: "C:\\",
              targets: [
                {
                  targetId: "mtarget-prot-1",
                  name: clickedFile.name,
                  path: clickedFile.path,
                  logicalBytes: 0,
                  allocatedBytes: 0,
                  canRemove: false,
                  safetyClass: "protected",
                  reasonCode: "paging_or_hibernation_file",
                  badgeLabel: "Protected • Windows needs this",
                  uninstallGuidance: null,
                  isCurrentlyInUse: true,
                  hasMultipleHardlinks: false,
                  blockReason: "system_critical",
                  blockMessage: "Protected • Windows needs this",
                  installedGame: null,
                },
              ],
              eligibleTargets: [],
              excludedTargets: [],
              removableCount: 0,
              blockedCount: 1,
              totalEstimatedBytes: 0,
              hasInstalledGameFiles: false,
              affectedGames: [],
            },
            error: null,
          },
        });
      },
    });

    render(<App />);

    // 1. My drive -> Large user files defaults to empty when only system/protected files exist
    await user.click(screen.getByRole("tab", { name: /^Large user files$/i }));
    expect(screen.queryByText("pagefile.sys")).not.toBeInTheDocument();

    // 2. Switching to System & protected shows accurate 16 GB size and "Protected • Windows needs this"
    await user.click(
      screen.getByRole("button", { name: /^System & protected$/i }),
    );
    expect(await screen.findByText("pagefile.sys")).toBeInTheDocument();
    expect(
      screen.getAllByText(/Protected • Windows needs this/i).length,
    ).toBeGreaterThan(0);

    // 3. Clicking pagefile.sys navigates to Files in read-only detail mode (NEVER pre-selecting it!)
    await user.click(screen.getByText("pagefile.sys"));
    const detailAside = await screen.findByLabelText(
      "Folder and selection details",
    );
    expect(detailAside).toHaveTextContent(
      /This file can['’]t be deleted in GRAVITY\./i,
    );
    expect(detailAside).not.toHaveTextContent("After deletion (estimated)");
    expect(
      within(detailAside).queryByRole("button", {
        name: /Delete permanently/i,
      }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: /Select pagefile\.sys/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: /Select ntoskrnl\.exe/i }),
    ).not.toBeInTheDocument();

    // 4. Right-click & Delete keyboard shortcut cannot initiate deletion
    const pageRow = screen
      .getAllByText("pagefile.sys")
      .map((el) => el.closest("tr"))
      .find(Boolean)!;
    fireEvent.contextMenu(pageRow, { clientX: 160, clientY: 180 });
    const ctxMenu = await screen.findByRole("menu", { name: /File actions/i });
    expect(
      within(ctxMenu).queryByRole("menuitem", { name: /Delete permanently/i }),
    ).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });

    fireEvent.keyDown(window, { key: "Delete" });
    expect(
      screen.queryByRole("dialog", { name: /Permanently delete/i }),
    ).not.toBeInTheDocument();
    expect(destructiveDeleteInvocations).toBe(0);
  });

  it("v1.2.1 safety matrix: enforces pre-inspection Checking state, renders mixed-selection pruning banner in confirmation modal, and invalidates selection on drive switch", async () => {
    const user = userEvent.setup();
    const inspectHolder: { resolve: (() => void) | null } = { resolve: null };

    const DATA_DRIVE_D: VolumeInfo = {
      ...READY_DRIVE_C,
      volumeId: "vol:{d0000000-0000-0000-0000-000000000088}",
      driveLetter: "D",
      mountPoint: "D:\\",
      label: "Archive",
      displayName: "Archive (D:)",
    };

    const mixedListing: ExplorerListingResponse = {
      scanId: "scan-c-1",
      volumeId: READY_DRIVE_C.volumeId,
      currentDirId: 21,
      parentDirId: 0,
      currentPath: "C:\\Users\\Alice\\Downloads",
      breadcrumbs: [
        { dirId: 0, name: "C:\\" },
        { dirId: 21, name: "Downloads" },
      ],
      dirTotalAllocatedBytes: 2 * 1024 * 1024 * 1024,
      dirTotalLogicalBytes: 2 * 1024 * 1024 * 1024,
      dirTotalFilesCount: 2,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 2 * 1024 * 1024 * 1024,
      filteredLogicalBytes: 2 * 1024 * 1024 * 1024,
      filteredFilesCount: 2,
      categoryBreakdown: [],
      treemapTiles: [],
      items: [
        {
          key: "file:21:0",
          name: "family_archive.zip",
          kind: "file",
          dirId: null,
          category: "archives",
          extension: "zip",
          skipReason: null,
          allocatedBytes: 1024 * 1024 * 1024,
          logicalBytes: 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
        },
        {
          key: "file:21:1",
          name: "recently_locked.iso",
          kind: "file",
          dirId: null,
          category: "archives",
          extension: "iso",
          skipReason: null,
          allocatedBytes: 1024 * 1024 * 1024,
          logicalBytes: 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
        },
      ],
      totalMeasuredItems: 2,
      totalSkippedItems: 0,
      offset: 0,
      limit: 200,
      revealedIndex: null,
    };

    useDriveStore.setState({
      volumes: [READY_DRIVE_C, DATA_DRIVE_D],
      selectedVolumeId: READY_DRIVE_C.volumeId,
      selectedVolume: READY_DRIVE_C,
      selectVolume: async (id: string) => {
        const found =
          [READY_DRIVE_C, DATA_DRIVE_D].find((v) => v.volumeId === id) ?? null;
        useDriveStore.setState({ selectedVolumeId: id, selectedVolume: found });
      },
    });
    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
      },
    });
    useExplorerStore.setState({
      syncVolumeScan: async () => {},
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          scanId: "scan-c-1",
          currentDirId: 21,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          listing: mixedListing,
          items: mixedListing.items,
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
    });

    useManualDeleteStore.setState({
      inspectVisibleFilesSafety: async (volumeId, scanId, rawPaths) => {
        useManualDeleteStore.setState((prev) => ({
          checkingPathsByVolume: {
            ...prev.checkingPathsByVolume,
            [volumeId]: Object.fromEntries(
              rawPaths.map((p) => [p.toLowerCase(), true]),
            ),
          },
        }));
        await new Promise<void>((resolve) => {
          inspectHolder.resolve = resolve;
        });
        const nextMap: Record<string, FileSafetyInspectionItem> = {};
        for (const p of rawPaths) {
          const k = p.toLowerCase();
          nextMap[k] = {
            requestedPath: p,
            normalizedPathKey: k,
            canonicalPath: p,
            safetyClass: "ordinary_eligible_user_file",
            reasonCode: "approved_user_location",
            canManualDelete: true,
            canAutoCleanup: false,
            canQuarantine: true,
            badgeLabel: "User file",
            detailHeadline: "Eligible for manual deletion after confirmation.",
            detailReason: "Verified regular file.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
            allocatedBytes: 1024 * 1024 * 1024,
            logicalBytes: 1024 * 1024 * 1024,
            hardlinkCount: 1,
            isInUse: false,
            isReadonly: false,
          };
        }
        useManualDeleteStore.setState((prev) => ({
          checkingPathsByVolume: {
            ...prev.checkingPathsByVolume,
            [volumeId]: {},
          },
          safetyScanIdByVolume: {
            ...prev.safetyScanIdByVolume,
            [volumeId]: scanId,
          },
          safetyByVolume: {
            ...prev.safetyByVolume,
            [volumeId]: nextMap,
          },
        }));
      },
      openConfirmationForSelectedFiles: async (volumeId) => {
        const excludedItem = {
          targetId: "mtarget-ex-1",
          name: "recently_locked.iso",
          path: "C:\\Users\\Alice\\Downloads\\recently_locked.iso",
          logicalBytes: 0,
          allocatedBytes: 0,
          canRemove: false,
          safetyClass: "protected" as const,
          reasonCode: "locked_or_in_use" as const,
          badgeLabel: "Protected • In use",
          uninstallGuidance: null,
          isCurrentlyInUse: true,
          hasMultipleHardlinks: false,
          blockReason: "locked_or_in_use" as const,
          blockMessage: "File is open in another process.",
          installedGame: null,
        };
        const eligibleItem = {
          targetId: "mtarget-ok-1",
          name: "family_archive.zip",
          path: "C:\\Users\\Alice\\Downloads\\family_archive.zip",
          logicalBytes: 1024 * 1024 * 1024,
          allocatedBytes: 1024 * 1024 * 1024,
          canRemove: true,
          safetyClass: "ordinary_eligible_user_file" as const,
          reasonCode: "approved_user_location" as const,
          badgeLabel: "User file",
          uninstallGuidance: null,
          isCurrentlyInUse: false,
          hasMultipleHardlinks: false,
          blockReason: null,
          blockMessage: null,
          installedGame: null,
        };
        useManualDeleteStore.setState((prev) => ({
          selectedByVolume: {
            ...prev.selectedByVolume,
            [volumeId]: {
              "c:\\users\\alice\\downloads\\family_archive.zip": {
                path: eligibleItem.path,
                name: eligibleItem.name,
                estimatedBytes: eligibleItem.allocatedBytes,
              },
            },
          },
          mixedSelectionNotice:
            "Removed 1 non-eligible item from selection: recently_locked.iso (Protected • In use). Confirm the remaining eligible file(s) below.",
          confirmModalOpen: true,
          activeInspection: {
            sessionId: "sess-mixed-1",
            volumeId,
            driveDisplayName: "System (C:)",
            mountPoint: "C:\\",
            targets: [eligibleItem, excludedItem],
            eligibleTargets: [eligibleItem],
            excludedTargets: [excludedItem],
            removableCount: 1,
            blockedCount: 1,
            totalEstimatedBytes: 1024 * 1024 * 1024, // 1.00 GB only!
            hasInstalledGameFiles: false,
            affectedGames: [],
          },
        }));
      },
    });

    render(<App />);
    await user.click(screen.getByRole("button", { name: /^Files$/i }));

    // 1. Before live inspection resolves, NO checkboxes exist!
    expect(
      screen.queryByRole("checkbox", { name: /Select family_archive\.zip/i }),
    ).not.toBeInTheDocument();

    // 2. Resolve live inspection -> checkboxes become available
    await act(async () => {
      inspectHolder.resolve?.();
    });
    const cb1 = await screen.findByRole("checkbox", {
      name: /Select family_archive\.zip/i,
    });
    const cb2 = await screen.findByRole("checkbox", {
      name: /Select recently_locked\.iso/i,
    });
    await user.click(cb1);
    await user.click(cb2);

    // 3. Click Delete permanently… -> blocked item is pruned, banner explains why, Cancel is focused, only 1.00 GB counted
    const detailAside = screen.getByLabelText("Folder and selection details");
    await user.click(
      within(detailAside).getByRole("button", {
        name: /Delete permanently…/i,
      }),
    );

    const dialog = screen.getByRole("dialog", {
      name: /Permanently delete 1 file\?/i,
    });
    expect(
      within(dialog).getByRole("button", { name: /^Cancel$/i }),
    ).toHaveFocus();
    const prunedBanner = within(dialog).getByTestId(
      "mixed-selection-pruned-banner",
    );
    expect(prunedBanner).toHaveTextContent("recently_locked.iso");
    expect(prunedBanner).toHaveTextContent("Protected • In use");
    expect(dialog).toHaveTextContent("1.00 GB");
    await user.click(within(dialog).getByRole("button", { name: /^Cancel$/i }));

    // 4. Switching drives invalidates selection and safety cache for the volume
    await user.click(
      screen.getByRole("button", { name: /Select drive, current drive/i }),
    );
    await user.click(screen.getByRole("option", { name: /Archive \(D:\)/i }));
    expect(
      Object.keys(
        useManualDeleteStore.getState().selectedByVolume[
          READY_DRIVE_C.volumeId
        ] ?? {},
      ),
    ).toEqual([]);
  });

  it("v1.2.1 follow-up: System & protected clears prior selection, drops late inspection responses, hides temporary candidates, and shows zero destructive controls", async () => {
    const user = userEvent.setup();
    const lateHolder: { resolve: (() => void) | null } = { resolve: null };
    let destructiveDeleteCalls = 0;

    const userFileItem = {
      key: "file:10:0",
      name: "approved_capture.mp4",
      path: "C:\\Users\\Alice\\Videos\\approved_capture.mp4",
      parentPath: "C:\\Users\\Alice\\Videos",
      parentDirId: 10,
      category: "videos" as const,
      extension: "mp4",
      allocatedBytes: 2 * 1024 * 1024 * 1024,
      logicalBytes: 2 * 1024 * 1024 * 1024,
      safetyHint: {
        group: "personal_candidate" as const,
        safetyClass: "unknown_or_unverified" as const,
        reasonCode: "approved_user_location" as const,
        isStructurallyProtected: false,
        badgeLabel: "Check required",
        detailHeadline: "Checking live file safety…",
        detailReason: "Live verification required.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
      },
    };

    const unverifiedFileItem = {
      key: "file:11:0",
      name: "unverified_scratch.bin",
      path: "C:\\UnverifiedScratch\\unverified_scratch.bin",
      parentPath: "C:\\UnverifiedScratch",
      parentDirId: 11,
      category: "other" as const,
      extension: "bin",
      allocatedBytes: 1024 * 1024 * 1024,
      logicalBytes: 1024 * 1024 * 1024,
      safetyHint: {
        group: "check_required" as const,
        safetyClass: "unknown_or_unverified" as const,
        reasonCode: "unverified_personal_location" as const,
        isStructurallyProtected: false,
        badgeLabel: "Check required • Unverified folder",
        detailHeadline: "This file can't be deleted in GRAVITY.",
        detailReason: "Folder has not been verified as a personal location.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
      },
    };

    const tempCandidateItem = {
      key: "file:12:0",
      name: "MSI8F42.tmp",
      path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\MSI8F42.tmp",
      parentPath: "C:\\Users\\Alice\\AppData\\Local\\Temp",
      parentDirId: 12,
      category: "other" as const,
      extension: "tmp",
      allocatedBytes: 256 * 1024 * 1024,
      logicalBytes: 256 * 1024 * 1024,
      safetyHint: {
        group: "temporary_candidate" as const,
        safetyClass: "unknown_or_unverified" as const,
        reasonCode: "documented_temp_rule" as const,
        isStructurallyProtected: false,
        badgeLabel: "Temporary file • Review in Cleanup",
        detailHeadline: "Review temporary files after live check.",
        detailReason: "Documented temporary candidate.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
      },
    };

    const protectedPagefile = {
      key: "file:0:0",
      name: "pagefile.sys",
      path: "C:\\pagefile.sys",
      parentPath: "C:\\",
      parentDirId: 0,
      category: "system_and_logs" as const,
      extension: "sys",
      allocatedBytes: 16 * 1024 * 1024 * 1024,
      logicalBytes: 16 * 1024 * 1024 * 1024,
      safetyHint: {
        group: "protected" as const,
        safetyClass: "protected" as const,
        reasonCode: "paging_or_hibernation_file" as const,
        isStructurallyProtected: true,
        badgeLabel: "Protected • Windows needs this",
        detailHeadline: "This file can't be deleted in GRAVITY.",
        detailReason: "Windows paging file.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
      },
    };

    const emptyRootListing: ExplorerListingResponse = {
      scanId: SAMPLE_SCAN_SUMMARY_C.scanId,
      volumeId: READY_DRIVE_C.volumeId,
      currentDirId: 0,
      parentDirId: null,
      currentPath: "C:\\",
      breadcrumbs: [{ dirId: 0, name: "C:\\" }],
      dirTotalAllocatedBytes: 18 * 1024 * 1024 * 1024,
      dirTotalLogicalBytes: 18 * 1024 * 1024 * 1024,
      dirTotalFilesCount: 4,
      dirTotalFoldersCount: 3,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 18 * 1024 * 1024 * 1024,
      filteredLogicalBytes: 18 * 1024 * 1024 * 1024,
      filteredFilesCount: 4,
      categoryBreakdown: [],
      treemapTiles: [],
      items: [],
      totalMeasuredItems: 0,
      totalSkippedItems: 0,
      offset: 0,
      limit: 200,
      revealedIndex: null,
    };

    useDriveStore.setState({
      volumes: [READY_DRIVE_C],
      selectedVolumeId: READY_DRIVE_C.volumeId,
      selectedVolume: READY_DRIVE_C,
      isInitialLoading: false,
    });
    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: {
          ...SAMPLE_SCAN_SUMMARY_C,
          hasNestedTree: true,
        },
      },
    });
    useExplorerStore.setState({
      syncVolumeScan: async () => {},
      browseModeByVolume: { [READY_DRIVE_C.volumeId]: "largest_files" },
      viewsByVolume: {
        [READY_DRIVE_C.volumeId]: {
          scanId: SAMPLE_SCAN_SUMMARY_C.scanId,
          currentDirId: 0,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          listing: emptyRootListing,
          items: [],
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
      largestFilesByVolume: {
        [READY_DRIVE_C.volumeId]: {
          scanId: SAMPLE_SCAN_SUMMARY_C.scanId,
          scope: "user_files",
          categoryFilter: null,
          items: [userFileItem],
          totalFilesScanned: 4,
          userFilesMatched: 1,
          protectedFilesMatched: 1,
          tempFilesMatched: 1,
          unverifiedFilesMatched: 1,
          isLoading: false,
          error: null,
        },
      },
      loadLargestFiles: async (
        volumeId,
        scanId,
        categoryFilter = null,
        _limit = 200,
        scope = "user_files",
      ) => {
        const itemsForScope =
          scope === "user_files"
            ? [userFileItem]
            : scope === "system_and_protected"
              ? [protectedPagefile]
              : [
                  protectedPagefile,
                  userFileItem,
                  unverifiedFileItem,
                  tempCandidateItem,
                ];
        useExplorerStore.setState((prev) => ({
          largestFilesByVolume: {
            ...prev.largestFilesByVolume,
            [volumeId]: {
              scanId,
              scope,
              categoryFilter,
              items: itemsForScope,
              totalFilesScanned: 4,
              userFilesMatched: 1,
              protectedFilesMatched: 1,
              tempFilesMatched: 1,
              unverifiedFilesMatched: 1,
              isLoading: false,
              error: null,
            },
          },
        }));
      },
    });

    useManualDeleteStore.setState({
      executeConfirmedDelete: async () => {
        destructiveDeleteCalls += 1;
        return null;
      },
      inspectVisibleFilesSafety: async (volumeId, scanId, rawPaths) => {
        const expectedSafetySeq = useManualDeleteStore.getState().safetySeq;
        const k = userFileItem.path.toLowerCase();
        useManualDeleteStore.setState((st) => ({
          safetyScanIdByVolume: {
            ...st.safetyScanIdByVolume,
            [volumeId]: scanId,
          },
          checkingPathsByVolume: {
            ...st.checkingPathsByVolume,
            [volumeId]: { [k]: true },
          },
        }));
        await new Promise<void>((resolve) => {
          lateHolder.resolve = resolve;
        });
        if (
          useManualDeleteStore.getState().safetySeq !== expectedSafetySeq ||
          useManualDeleteStore.getState().readOnlyProtectedByVolume[volumeId]
        ) {
          return;
        }
        if (rawPaths.includes(userFileItem.path)) {
          useManualDeleteStore.setState((st) => ({
            checkingPathsByVolume: {
              ...st.checkingPathsByVolume,
              [volumeId]: {},
            },
            safetyByVolume: {
              ...st.safetyByVolume,
              [volumeId]: {
                ...(st.safetyByVolume[volumeId] ?? {}),
                [k]: {
                  requestedPath: userFileItem.path,
                  normalizedPathKey: k,
                  canonicalPath: userFileItem.path,
                  safetyClass: "ordinary_eligible_user_file",
                  reasonCode: "approved_user_location",
                  canManualDelete: true,
                  canAutoCleanup: false,
                  canQuarantine: false,
                  badgeLabel: "User file",
                  detailHeadline: "Ordinary user file — manual selection only.",
                  detailReason: "Verified personal folder.",
                  uninstallGuidance: null,
                  installedGame: null,
                  launcherLabel: null,
                  allocatedBytes: userFileItem.allocatedBytes,
                  logicalBytes: userFileItem.logicalBytes,
                  hardlinkCount: 1,
                  isInUse: false,
                  isReadonly: false,
                },
              },
            },
          }));
        }
      },
    });

    render(<App />);
    await user.click(screen.getByRole("button", { name: /^Files$/i }));

    // 1. Before live inspection resolves, row shows "Checking…" (NEVER "User file") and 0 checkboxes
    expect(await screen.findByText("approved_capture.mp4")).toBeInTheDocument();
    expect(screen.getAllByText(/Checking…/i).length).toBeGreaterThan(0);
    expect(screen.queryByText(/^User file$/i)).not.toBeInTheDocument();
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);

    // Resolve live approval -> now "User file" badge and checkbox appear, and user selects it
    lateHolder.resolve?.();
    const userCheckbox = await screen.findByRole("checkbox", {
      name: /Select approved_capture\.mp4/i,
    });
    expect(screen.getAllByText(/^User file$/i).length).toBeGreaterThan(0);
    await user.click(userCheckbox);
    expect(
      Object.keys(
        useManualDeleteStore.getState().selectedByVolume[
          READY_DRIVE_C.volumeId
        ] ?? {},
      ).length,
    ).toBe(1);

    // 2. Switch to `All files` (starts another live inspection) and immediately switch to `System & protected`
    //    with an existing selection and an outstanding request!
    await user.click(screen.getByRole("button", { name: /^All files$/i }));
    await user.click(
      screen.getByRole("button", { name: /^System & protected$/i }),
    );
    // Resolve the outstanding request AFTER entering `System & protected`
    lateHolder.resolve?.();

    expect(await screen.findByText("pagefile.sys")).toBeInTheDocument();
    // Temporary candidates MUST NOT appear in `System & protected`
    expect(screen.queryByText("MSI8F42.tmp")).not.toBeInTheDocument();
    // Prior selection MUST be cleared and read-only lock active
    expect(
      Object.keys(
        useManualDeleteStore.getState().selectedByVolume[
          READY_DRIVE_C.volumeId
        ] ?? {},
      ),
    ).toEqual([]);
    expect(
      useManualDeleteStore.getState().readOnlyProtectedByVolume[
        READY_DRIVE_C.volumeId
      ],
    ).toBe(true);

    // Zero checkboxes, zero "Select eligible user files", zero "Delete permanently" buttons!
    expect(screen.queryAllByRole("checkbox")).toHaveLength(0);
    expect(
      screen.queryByRole("button", { name: /Select eligible user files/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Delete permanently/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.getByTestId("readonly-protected-view-summary"),
    ).toBeInTheDocument();

    // Right-click, Space, and Delete key in `System & protected` open NO menus or confirmation dialogs!
    const protectedRow = screen.getByText("pagefile.sys");
    fireEvent.contextMenu(protectedRow, { clientX: 120, clientY: 140 });
    expect(
      screen.queryByRole("menu", { name: /File actions/i }),
    ).not.toBeInTheDocument();

    await user.click(protectedRow);
    const detailAside = screen.getByLabelText("Folder and selection details");
    expect(detailAside).toHaveTextContent(
      /This file can['’]t be deleted in GRAVITY\./i,
    );
    expect(
      within(detailAside).queryByRole("button", {
        name: /Select file for removal/i,
      }),
    ).not.toBeInTheDocument();

    fireEvent.keyDown(protectedRow, { key: " " });
    fireEvent.keyDown(protectedRow, { key: "Delete" });
    fireEvent.keyDown(window, { key: "Delete" });
    expect(
      screen.queryByRole("dialog", { name: /Permanently delete/i }),
    ).not.toBeInTheDocument();
    expect(destructiveDeleteCalls).toBe(0);
  });

  it("v1.2.1-rc3: connects both Cleanup modals, Escape, selection edits, scope changes, and drive switches to real backend confirmation revocation while preserving cached previews and allowing fresh confirmation", async () => {
    const user = userEvent.setup();
    const READY_DRIVE_D: VolumeInfo = {
      ...READY_DRIVE_C,
      volumeId: "vol:{d0000000-0000-0000-0000-000000000099}",
      driveLetter: "D",
      mountPoint: "D:\\",
      label: "Data",
      displayName: "Data (D:)",
    };

    useDriveStore.setState({
      volumes: [READY_DRIVE_C, READY_DRIVE_D],
      selectedVolumeId: READY_DRIVE_C.volumeId,
      selectedVolume: READY_DRIVE_C,
      selectVolume: async (id: string) => {
        const found =
          [READY_DRIVE_C, READY_DRIVE_D].find((v) => v.volumeId === id) ?? null;
        useDriveStore.setState({
          selectedVolumeId: id,
          selectedVolume: found,
        });
      },
      refreshActiveVolume: async () => {},
    });

    // Restore REAL store actions (not test stubs) so actual `<App />` + `CleanupPage` + `useCleanupStore`
    // wiring drives `prepareCleanupConfirmation`, `revokeCleanupConfirmations`, and `revokeCleanupPreviewSession`.
    useCleanupStore.setState(INITIAL_CLEANUP_STORE_STATE, true);

    let confCounter = 1;
    let previewCounter = 1;
    let moveCalls = 0;
    let deleteCalls = 0;
    let scopeEnabled = true;
    let holdNextPrepare = false;
    let resolveHeldPrepare:
      | ((res: {
          confirmationId: string;
          previewId: string;
          volumeId: string;
          operation: "quarantine_move" | "permanent_delete";
          approvedCandidateIds: readonly string[];
          totalAllocatedBytes: number;
          expiresInSecs: number;
        }) => void)
      | null = null;

    const backendConfirmations = new Map<
      string,
      {
        previewId: string;
        volumeId: string;
        operation: "quarantine_move" | "permanent_delete";
        candidateIds: readonly string[];
      }
    >();
    const revokeCalls: Array<{
      confirmationId?: string | null;
      previewId?: string | null;
      volumeId?: string | null;
    }> = [];
    const revokePreviewCalls: Array<{
      previewId?: string | null;
      volumeId?: string | null;
    }> = [];

    const buildOverview = (volumeId?: string | null) => ({
      selectedVolumeId: volumeId ?? READY_DRIVE_C.volumeId,
      suggestedUserTempPath: "C:\\Users\\Test\\AppData\\Local\\Temp",
      staleBuildDays: 14,
      quarantineVault: {
        rootPath:
          "C:\\Users\\Test\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
        isCustom: false,
        volumeId: READY_DRIVE_C.volumeId,
        mountPoint: "C:\\",
        freeBytes: 57_020_395_520,
        activeItemsCount: 0,
        activeQuarantinedBytes: 0,
      },
      scopes: [
        {
          scopeId: "scope-rc3-1",
          volumeId: READY_DRIVE_C.volumeId,
          rootPath: "C:\\Projects\\rc3-demo",
          label: "rc3-demo",
          enabled: scopeEnabled,
          isAvailable: true,
          addedAt: "2026-12-15T10:00:00.000Z",
          lastPreviewedAt: null,
        },
      ],
      quarantineItems: [],
      latestBatch: null,
      latestDeleteReport: null,
      startupRecoveryNotice: null,
      runway: null,
    });

    setCleanupServiceForTests({
      getCleanupOverview: async (vid) => buildOverview(vid),
      getVolumeRunway: async () => {
        throw new Error("no runway");
      },
      pickCleanupFolder: async () => null,
      addCleanupScope: async (_p, vid) => buildOverview(vid),
      setCleanupScopeEnabled: async (_sid, enabled, vid) => {
        scopeEnabled = enabled;
        return buildOverview(vid);
      },
      removeCleanupScope: async (_sid, vid) => buildOverview(vid),
      setCleanupQuarantineLocation: async (_p, vid) => buildOverview(vid),
      setCleanupStaleBuildDays: async (_d, vid) => buildOverview(vid),
      previewCleanupCandidates: async () => {
        throw new Error("unused");
      },
      scanDriveCleanupCandidates: async (volumeId) => {
        const pid = `rc3-dscan-${previewCounter++}`;
        return {
          previewId: pid,
          generatedAt: "2026-12-15T12:00:00.000Z",
          mode: "drive_scan",
          outcome: "completed",
          targetVolumeId: volumeId,
          targetMountPoint: volumeId === READY_DRIVE_C.volumeId ? "C:\\" : "D:\\",
          volumeFreeBytesAtScan: 57_020_395_520,
          coverageExplanation: "Checked known temp locations.",
          staleBuildDays: 14,
          tempStaleHours: 24,
          scannedScopesCount: 1,
          candidates: [
            {
              candidateId: "rc3-ui-cand-1",
              volumeId,
              scopeId: "drive-scan:c",
              scopeLabel: "Windows User Temp",
              path: "C:\\Users\\Test\\AppData\\Local\\Temp\\MSI9f1a.tmp",
              name: "MSI9f1a.tmp",
              entryKind: "file",
              category: "temporary_file",
              safetyLevel: "safe_temp",
              ruleId: "windows_installer_temp",
              reason:
                "Windows Installer temp file (MSI*.tmp) in Windows User Temp · last modified 7 days ago",
              logicalBytes: 24 * 1024 * 1024,
              allocatedBytes: 24 * 1024 * 1024,
              filesCount: 1,
              lastModifiedAt: "2026-12-08T12:00:00.000Z",
              ageSecs: 7 * 86_400,
              hasSharedHardlinks: false,
              canPermanentDelete: true,
            },
          ],
          totalAllocatedBytes: 24 * 1024 * 1024,
          totalLogicalBytes: 24 * 1024 * 1024,
          skippedReparseCount: 0,
          skippedAccessDeniedCount: 0,
          skippedInUseOrCloudCount: 0,
          skippedHardlinkCount: 0,
          skippedProtectedCount: 0,
          skippedSamples: [],
          wasCancelled: false,
        };
      },
      cancelCleanupOperation: async () => true,
      prepareCleanupConfirmation: (previewId, operation, candidateIds) => {
        if (holdNextPrepare) {
          holdNextPrepare = false;
          return new Promise((resolve) => {
            resolveHeldPrepare = (summary) => {
              if (summary.confirmationId) {
                backendConfirmations.set(summary.confirmationId, {
                  previewId: summary.previewId,
                  volumeId: summary.volumeId,
                  operation: summary.operation,
                  candidateIds: summary.approvedCandidateIds,
                });
              }
              resolve(summary);
            };
          });
        }
        const cid = `cconf-ui-${confCounter++}`;
        backendConfirmations.set(cid, {
          previewId,
          volumeId: READY_DRIVE_C.volumeId,
          operation,
          candidateIds: [...candidateIds],
        });
        return Promise.resolve({
          confirmationId: cid,
          previewId,
          volumeId: READY_DRIVE_C.volumeId,
          operation,
          approvedCandidateIds: [...candidateIds],
          totalAllocatedBytes: 24 * 1024 * 1024,
          expiresInSecs: 300,
        });
      },
      revokeCleanupConfirmations: async (params) => {
        revokeCalls.push(params ?? {});
        if (params?.confirmationId) {
          return backendConfirmations.delete(params.confirmationId) ? 1 : 0;
        }
        let removed = 0;
        for (const [k, v] of [...backendConfirmations.entries()]) {
          if (params?.previewId && v.previewId === params.previewId) {
            backendConfirmations.delete(k);
            removed += 1;
          } else if (
            !params?.previewId &&
            (!params?.volumeId || v.volumeId === params.volumeId)
          ) {
            backendConfirmations.delete(k);
            removed += 1;
          }
        }
        return removed;
      },
      revokeCleanupPreviewSession: async (params) => {
        revokePreviewCalls.push(params ?? {});
        backendConfirmations.clear();
        return true;
      },
      executeCleanupMove: async (confirmationId) => {
        const entry = backendConfirmations.get(confirmationId);
        if (!entry || entry.operation !== "quarantine_move") {
          throw new Error("Stale or revoked Quarantine confirmation!");
        }
        backendConfirmations.delete(confirmationId);
        moveCalls += 1;
        throw new Error("Unexpected move execution in cancel flow");
      },
      executeCleanupDelete: async (confirmationId, _previewId, candidateIds) => {
        const entry = backendConfirmations.get(confirmationId);
        if (!entry || entry.operation !== "permanent_delete") {
          throw new Error("Stale or revoked PermanentDelete confirmation!");
        }
        backendConfirmations.delete(confirmationId);
        deleteCalls += 1;
        return {
          deletionId: "del-rc3-1",
          volumeId: READY_DRIVE_C.volumeId,
          driveDisplayName: "System (C:)",
          mountPoint: "C:\\",
          startedAt: "2026-12-15T12:05:00.000Z",
          finishedAt: "2026-12-15T12:05:01.000Z",
          status: "completed",
          requestedFilesCount: candidateIds.length,
          deletedFilesCount: candidateIds.length,
          skippedFilesCount: 0,
          deletedLogicalBytes: 24 * 1024 * 1024,
          deletedAllocatedBytes: 24 * 1024 * 1024,
          volumeFreeBytesBefore: 57_020_395_520,
          volumeFreeBytesAfter: 57_045_561_344,
          volumeFreeDeltaBytes: 24 * 1024 * 1024,
          freeSpaceExplanation:
            "Permanently deleted 1 verified regular file(s) with an estimated on-disk size of 24.00 MB.",
          itemOutcomes: [
            {
              candidateId: "rc3-ui-cand-1",
              name: "MSI9f1a.tmp",
              path: "C:\\Users\\Test\\AppData\\Local\\Temp\\MSI9f1a.tmp",
              deleted: true,
              logicalBytes: 24 * 1024 * 1024,
              allocatedBytes: 24 * 1024 * 1024,
              skipReason: null,
              message:
                "Permanently deleted via verified exclusive file handle.",
            },
          ],
        };
      },
      restoreQuarantineItem: async () => {
        throw new Error("unused");
      },
      inspectManualDeleteTargets: async () => {
        throw new Error("unused");
      },
      executeManualDelete: async () => {
        throw new Error("unused");
      },
    });

    render(<App />);
    await user.click(screen.getByRole("button", { name: /^Cleanup$/i }));
    await user.click(
      await screen.findByRole("button", { name: /Find temporary files/i }),
    );

    const candCheckbox = await screen.findByRole("checkbox", {
      name: /Select MSI9f1a\.tmp/i,
    });
    expect(candCheckbox).not.toBeChecked();
    await user.click(candCheckbox);

    // 1. Quarantine modal (`CleanupApprovalModal`): Cancel button AND Escape both revoke backend authorization!
    await user.click(
      screen.getByRole("button", { name: /Move Selected to Quarantine/i }),
    );
    const quarDialog1 = await screen.findByRole("dialog", {
      name: /Confirm Reversible Quarantine Move/i,
    });
    expect(backendConfirmations.has("cconf-ui-1")).toBe(true);
    await user.click(
      within(quarDialog1).getByRole("button", { name: /^Cancel$/i }),
    );
    expect(
      screen.queryByRole("dialog", {
        name: /Confirm Reversible Quarantine Move/i,
      }),
    ).not.toBeInTheDocument();
    expect(backendConfirmations.size).toBe(0);

    await user.click(
      screen.getByRole("button", { name: /Move Selected to Quarantine/i }),
    );
    await screen.findByRole("dialog", {
      name: /Confirm Reversible Quarantine Move/i,
    });
    expect(backendConfirmations.has("cconf-ui-2")).toBe(true);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(
      screen.queryByRole("dialog", {
        name: /Confirm Reversible Quarantine Move/i,
      }),
    ).not.toBeInTheDocument();
    expect(backendConfirmations.size).toBe(0);
    expect(moveCalls).toBe(0);

    // 2. Permanent Delete modal (`PermanentDeleteModal`): Cancel button AND Escape both revoke backend authorization!
    await user.click(
      screen.getByRole("button", {
        name: /Permanently delete selected files/i,
      }),
    );
    const delDialog1 = await screen.findByRole("dialog", {
      name: /Permanently delete 1 file\?/i,
    });
    expect(backendConfirmations.has("cconf-ui-3")).toBe(true);
    await user.click(
      within(delDialog1).getByRole("button", { name: /^Cancel$/i }),
    );
    expect(backendConfirmations.size).toBe(0);

    await user.click(
      screen.getByRole("button", {
        name: /Permanently delete selected files/i,
      }),
    );
    await screen.findByRole("dialog", {
      name: /Permanently delete 1 file\?/i,
    });
    expect(backendConfirmations.has("cconf-ui-4")).toBe(true);
    fireEvent.keyDown(window, { key: "Escape" });
    expect(
      screen.queryByRole("dialog", {
        name: /Permanently delete 1 file\?/i,
      }),
    ).not.toBeInTheDocument();
    expect(backendConfirmations.size).toBe(0);
    expect(deleteCalls).toBe(0);

    // 3. Late `prepareCleanupConfirmation` response arriving AFTER Escape cancellation is revoked immediately!
    holdNextPrepare = true;
    await user.click(
      screen.getByRole("button", {
        name: /Permanently delete selected files/i,
      }),
    );
    expect(
      await screen.findByRole("dialog", {
        name: /Permanently delete 1 file\?/i,
      }),
    ).toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });
    await act(async () => {
      resolveHeldPrepare?.({
        confirmationId: "cconf-ui-late",
        previewId: "rc3-dscan-1",
        volumeId: READY_DRIVE_C.volumeId,
        operation: "permanent_delete",
        approvedCandidateIds: ["rc3-ui-cand-1"],
        totalAllocatedBytes: 24 * 1024 * 1024,
        expiresInSecs: 300,
      });
    });
    expect(backendConfirmations.has("cconf-ui-late")).toBe(false);
    expect(
      revokeCalls.some((c) => c.confirmationId === "cconf-ui-late"),
    ).toBe(true);

    // 4. Drive switch revokes C: confirmations while keeping C:'s cached read-only preview browsable on return!
    const revokeBeforeSwitch = revokeCalls.length;
    await user.click(screen.getByRole("button", { name: /Select drive/i }));
    await user.click(
      within(screen.getByRole("listbox", { name: /Available drives/i })).getByRole(
        "option",
        { name: /Data.*D:/i },
      ),
    );
    expect(revokeCalls.length).toBeGreaterThan(revokeBeforeSwitch);
    await user.click(screen.getByRole("button", { name: /Select drive/i }));
    await user.click(
      within(screen.getByRole("listbox", { name: /Available drives/i })).getByRole(
        "option",
        { name: /System.*C:/i },
      ),
    );
    // Cached preview candidate is still visible without rescanning, and starts unchecked
    const cachedCheckbox = await screen.findByRole("checkbox", {
      name: /Select MSI9f1a\.tmp/i,
    });
    expect(cachedCheckbox).not.toBeChecked();

    // 5. Genuine fresh confirmation on the cached preview authorizes and executes once!
    await user.click(cachedCheckbox);
    await user.click(
      screen.getByRole("button", {
        name: /Permanently delete selected files/i,
      }),
    );
    const freshDelDialog = await screen.findByRole("dialog", {
      name: /Permanently delete 1 file\?/i,
    });
    const confirmBtn = await within(freshDelDialog).findByRole("button", {
      name: /Confirm Permanent Delete \(1\)/i,
    });
    expect(confirmBtn).not.toBeDisabled();
    await user.click(confirmBtn);

    expect(deleteCalls).toBe(1);
    expect(moveCalls).toBe(0);
    expect(backendConfirmations.size).toBe(0);

    // 6. Toggling an Advanced folder scope calls `revokeCleanupPreviewSession`
    const scopeCheckbox = screen
      .getAllByRole("checkbox")
      .find((el) =>
        el.parentElement?.textContent?.includes("C:\\Projects\\rc3-demo"),
      );
    expect(scopeCheckbox).toBeDefined();
    await user.click(scopeCheckbox!);
    expect(revokePreviewCalls.length).toBeGreaterThanOrEqual(1);
  });

  it("renders Linux volumes, preserves case-sensitive POSIX paths, shows File Manager actions, and enforces fail-closed read-only mode", async () => {
    const user = userEvent.setup();
    const revealedCalls: Array<{
      volumeId: string;
      path: string;
      isFile: boolean;
    }> = [];

    const linuxRootVol: VolumeInfo = {
      volumeId: "linux-uuid:root-ext4",
      stableIdKind: "volume_guid",
      isStableId: true,
      driveLetter: null,
      mountPoint: "/",
      label: "UbuntuRoot",
      displayName: "UbuntuRoot (/)",
      fileSystem: "ext4",
      driveType: "fixed",
      isRemovable: false,
      status: "ready",
      capacity: {
        totalBytes: 512 * 1024 * 1024 * 1024,
        usedBytes: 312 * 1024 * 1024 * 1024,
        freeBytes: 200 * 1024 * 1024 * 1024,
        availableFreeBytes: 188 * 1024 * 1024 * 1024,
        percentUsed: 60.94,
        hasQuotaRestriction: false,
      },
      callerAvailableFreeBytes: 188 * 1024 * 1024 * 1024,
      unavailableReason: null,
      statusMessage: null,
      observedAt: "2026-12-15T15:00:00Z",
    };

    const linuxDataVol: VolumeInfo = {
      ...linuxRootVol,
      volumeId: "linux-uuid:nvme-work",
      mountPoint: "/mnt/work",
      label: "Work",
      displayName: "Work (/mnt/work)",
      fileSystem: "btrfs",
      containerId: "btrfs-pool:/dev/nvme0n1p3",
      capacityNote:
        "Shared Btrfs pool (/dev/nvme0n1p3): free space is shared across mounted subvolumes.",
    };

    const linuxScan: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-linux-1",
      volumeId: linuxRootVol.volumeId,
      mountPointAtScan: "/",
      topEntries: [
        {
          name: "home",
          relativePath: "home",
          kind: "directory",
          logicalBytes: 120 * 1024 * 1024 * 1024,
          allocatedBytes: 120 * 1024 * 1024 * 1024,
          filesCount: 42_000,
          foldersCount: 3_100,
          skippedCount: 0,
        },
      ],
    };

    const linuxVideosListing: ExplorerListingResponse = {
      scanId: linuxScan.scanId,
      volumeId: linuxRootVol.volumeId,
      currentDirId: 12,
      parentDirId: 0,
      currentPath: "/home/tester/Videos",
      breadcrumbs: [
        { dirId: 0, name: "/" },
        { dirId: 12, name: "Videos" },
      ],
      dirTotalAllocatedBytes: 6 * 1024 * 1024 * 1024,
      dirTotalLogicalBytes: 6 * 1024 * 1024 * 1024,
      dirTotalFilesCount: 2,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 6 * 1024 * 1024 * 1024,
      filteredLogicalBytes: 6 * 1024 * 1024 * 1024,
      filteredFilesCount: 2,
      categoryBreakdown: [
        {
          category: "archives",
          allocatedBytes: 6 * 1024 * 1024 * 1024,
          logicalBytes: 6 * 1024 * 1024 * 1024,
          filesCount: 2,
        },
      ],
      treemapTiles: [],
      totalMeasuredItems: 2,
      totalSkippedItems: 0,
      offset: 0,
      limit: 120,
      revealedIndex: null,
      items: [
        {
          key: "file:Archive.tar",
          kind: "file",
          dirId: null,
          name: "Archive.tar",
          extension: "tar",
          allocatedBytes: 4 * 1024 * 1024 * 1024,
          logicalBytes: 4 * 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          category: "archives",
          skipReason: null,
          safetyHint: {
            safetyClass: "unknown_or_unverified",
            reasonCode: "approved_user_location",
            isStructurallyProtected: false,
            badgeLabel: "User file • Read-only",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason:
              "Verified user file on Linux; destructive in-app deletion is held fail-closed read-only.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
          },
        },
        {
          key: "file:archive.tar",
          kind: "file",
          dirId: null,
          name: "archive.tar",
          extension: "tar",
          allocatedBytes: 2 * 1024 * 1024 * 1024,
          logicalBytes: 2 * 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          category: "archives",
          skipReason: null,
          safetyHint: {
            safetyClass: "unknown_or_unverified",
            reasonCode: "approved_user_location",
            isStructurallyProtected: false,
            badgeLabel: "User file • Read-only",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason:
              "Verified user file on Linux; destructive in-app deletion is held fail-closed read-only.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
          },
        },
      ],
    };

    useSettingsStore.setState({
      settings: { ...DEFAULT_USER_SETTINGS, aiSummaryMode: "external_https" },
      appInfo: {
        appName: "GRAVITY — Intelligent Storage Detective",
        tagline: "Every gigabyte has a story.",
        version: "1.3.0",
        phase: "v1.3.0 — GRAVITY Orbit (Cross-Platform)",
        databasePath:
          "/home/tester/.local/share/com.gravity.storagedetective/gravity.db",
        logDirectory:
          "/home/tester/.local/share/com.gravity.storagedetective/logs",
        schemaVersion: 10,
        telemetryEnabled: false,
        osPlatform: "linux",
        capabilities: {
          osFamily: "linux",
          arch: "x86_64",
          pathSeparator: "/",
          defaultCaseSensitivePaths: true,
          supportsVerifiedManualDelete: false,
          supportsVerifiedCleanupDelete: false,
          supportsVerifiedQuarantine: false,
          supportsReadOnlyCleanupInspection: true,
          supportsSystemTray: true,
          supportsSecureAiKeyStore: false,
          osDisplayName: "Linux",
          fileManagerName: "File Manager",
          revealActionLabel: "Show in File Manager",
          trashName: "Trash",
          destructiveReadOnlyReason:
            "In-app file deletion and Quarantine moves are held in fail-closed read-only mode on Linux. Use Show in File Manager to inspect items safely.",
        },
      },
      isLoaded: true,
    });

    useDriveStore.setState({
      volumes: [linuxRootVol, linuxDataVol],
      selectedVolumeId: linuxRootVol.volumeId,
      selectedVolume: linuxRootVol,
    });

    useScanStore.setState({
      usableSummariesByVolume: { [linuxRootVol.volumeId]: linuxScan },
      lastAttemptByVolume: { [linuxRootVol.volumeId]: linuxScan },
    });

    useExplorerStore.setState({
      viewsByVolume: {
        [linuxRootVol.volumeId]: {
          scanId: linuxScan.scanId,
          currentDirId: 12,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          listing: linuxVideosListing,
          items: linuxVideosListing.items,
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          pendingRootEntryName: null,
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
      syncVolumeScan: async () => {},
      showInExplorer: async (volumeId, path, isFile) => {
        revealedCalls.push({
          volumeId: volumeId ?? "",
          path,
          isFile: Boolean(isFile),
        });
      },
    });

    useCleanupStore.setState({
      previewByVolume: {
        [linuxRootVol.volumeId]: {
          previewId: "linux-prev-1",
          generatedAt: "2026-12-15T15:05:00Z",
          mode: "drive_scan",
          outcome: "completed",
          targetVolumeId: linuxRootVol.volumeId,
          targetMountPoint: "/",
          volumeFreeBytesAtScan: 200 * 1024 * 1024 * 1024,
          coverageExplanation: "Checked /tmp and /var/tmp in read-only mode.",
          staleBuildDays: 14,
          tempStaleHours: 24,
          scannedScopesCount: 2,
          candidates: [
            {
              candidateId: "linux-tmp-1",
              volumeId: linuxRootVol.volumeId,
              scopeId: "tmp",
              scopeLabel: "System Temp (/tmp)",
              path: "/tmp/tmp.A9b8C7d6E5",
              name: "tmp.A9b8C7d6E5",
              entryKind: "file",
              category: "temporary_file",
              safetyLevel: "safe_temp",
              ruleId: "posix_mktemp_file",
              reason:
                "POSIX mktemp scratch file (tmp.*) in System Temp (/tmp) · last modified 5 days ago",
              logicalBytes: 64 * 1024 * 1024,
              allocatedBytes: 64 * 1024 * 1024,
              filesCount: 1,
              lastModifiedAt: "2026-12-10T15:00:00Z",
              ageSecs: 5 * 86_400,
              hasSharedHardlinks: false,
              canPermanentDelete: false,
            },
          ],
          totalAllocatedBytes: 64 * 1024 * 1024,
          totalLogicalBytes: 64 * 1024 * 1024,
          skippedReparseCount: 0,
          skippedAccessDeniedCount: 0,
          skippedInUseOrCloudCount: 0,
          skippedHardlinkCount: 0,
          skippedProtectedCount: 0,
          skippedSamples: [],
          wasCancelled: false,
        },
      },
      preview: null,
      syncActiveVolumePreview: (volId) => {
        const pv = volId ? useCleanupStore.getState().previewByVolume[volId] ?? null : null;
        useCleanupStore.setState({ preview: pv, activeVolumeId: volId });
      },
    });

    render(<App />);

    // Open Files -> verify fail-closed read-only banner, distinct case-sensitive rows, zero checkboxes, and Show in File Manager
    await user.click(screen.getByRole("button", { name: /^Files$/i }));
    expect(
      screen.getByTestId("platform-readonly-files-banner"),
    ).toHaveTextContent(/fail-closed read-only mode on Linux/i);
    expect(screen.getAllByText("Archive.tar").length).toBeGreaterThanOrEqual(1);
    expect(screen.getByText("archive.tar")).toBeInTheDocument();
    expect(screen.queryByRole("checkbox")).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Delete permanently/i }),
    ).not.toBeInTheDocument();

    await user.click(screen.getAllByText("Archive.tar")[0]!);
    expect(
      screen.getByText("/home/tester/Videos/Archive.tar"),
    ).toBeInTheDocument();
    const revealBtns = screen.getAllByRole("button", {
      name: /^Show in File Manager$/i,
    });
    await user.click(revealBtns[0]!);
    expect(revealedCalls).toContainEqual({
      volumeId: linuxRootVol.volumeId,
      path: "/home/tester/Videos/Archive.tar",
      isFile: true,
    });

    // Open Cleanup -> verify POSIX mktemp rule, zero checkboxes/destructive buttons, Linux Free Space label, and Show in File Manager action
    await user.click(screen.getByRole("button", { name: /^Cleanup$/i }));
    expect(
      screen.getByTestId("platform-readonly-cleanup-banner"),
    ).toBeInTheDocument();
    expect(screen.getByText("tmp.A9b8C7d6E5")).toBeInTheDocument();
    expect(screen.getByText(/POSIX mktemp scratch/i)).toBeInTheDocument();
    expect(screen.getByText("Linux Free Space (Current)")).toBeInTheDocument();
    expect(
      screen.queryByRole("checkbox", { name: /Select tmp\.A9b8C7d6E5/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Permanently delete/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /^Quarantine…$/i }),
    ).not.toBeInTheDocument();

    // Open Settings -> verify Linux Secret Service copy and disabled key input when keyring is unavailable
    await user.click(screen.getByRole("button", { name: /Settings/i }));
    expect(
      screen.getByText("Linux Secret Service API Key"),
    ).toBeInTheDocument();
    expect(screen.getByText("Keyring Unavailable")).toBeInTheDocument();
    expect(
      screen.getByLabelText("Optional AI provider API key"),
    ).toBeDisabled();
  });

  it("renders macOS APFS shared-container notes, traffic-light window chrome, Command shortcuts, Reveal in Finder, and Keychain settings", async () => {
    const navigatedDirs: number[] = [];

    const macRootVol: VolumeInfo = {
      volumeId: "macos-uuid:apfs-data-0001",
      stableIdKind: "volume_guid",
      isStableId: true,
      driveLetter: null,
      mountPoint: "/",
      label: "Macintosh HD",
      displayName: "Macintosh HD (/)",
      fileSystem: "APFS",
      driveType: "fixed",
      isRemovable: false,
      status: "ready",
      capacity: {
        totalBytes: 1000 * 1024 * 1024 * 1024,
        usedBytes: 640 * 1024 * 1024 * 1024,
        freeBytes: 360 * 1024 * 1024 * 1024,
        availableFreeBytes: 360 * 1024 * 1024 * 1024,
        percentUsed: 64.0,
        hasQuotaRestriction: false,
      },
      callerAvailableFreeBytes: 360 * 1024 * 1024 * 1024,
      unavailableReason: null,
      statusMessage: null,
      observedAt: "2026-12-15T16:00:00Z",
      containerId: "apfs-container:disk3",
      capacityNote:
        "APFS shared container (disk3): free space is shared across container volumes and excludes macOS purgeable space until reclaimed.",
    };

    const macScan: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-mac-1",
      volumeId: macRootVol.volumeId,
      mountPointAtScan: "/",
    };

    const macMoviesListing: ExplorerListingResponse = {
      scanId: macScan.scanId,
      volumeId: macRootVol.volumeId,
      currentDirId: 42,
      parentDirId: 7,
      currentPath: "/Users/creator/Movies",
      breadcrumbs: [
        { dirId: 0, name: "/" },
        { dirId: 7, name: "creator" },
        { dirId: 42, name: "Movies" },
      ],
      dirTotalAllocatedBytes: 12 * 1024 * 1024 * 1024,
      dirTotalLogicalBytes: 12 * 1024 * 1024 * 1024,
      dirTotalFilesCount: 1,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 12 * 1024 * 1024 * 1024,
      filteredLogicalBytes: 12 * 1024 * 1024 * 1024,
      filteredFilesCount: 1,
      categoryBreakdown: [],
      treemapTiles: [],
      totalMeasuredItems: 1,
      totalSkippedItems: 0,
      offset: 0,
      limit: 120,
      revealedIndex: null,
      items: [
        {
          key: "file:FinalCut.mov",
          kind: "file",
          dirId: null,
          name: "FinalCut.mov",
          extension: "mov",
          allocatedBytes: 12 * 1024 * 1024 * 1024,
          logicalBytes: 12 * 1024 * 1024 * 1024,
          filesCount: 1,
          foldersCount: 0,
          skippedCount: 0,
          category: "videos",
          skipReason: null,
          safetyHint: {
            safetyClass: "unknown_or_unverified",
            reasonCode: "approved_user_location",
            isStructurallyProtected: false,
            badgeLabel: "User file • Read-only",
            detailHeadline: "This file can't be deleted in GRAVITY.",
            detailReason:
              "Verified user file on macOS; use Reveal in Finder to move items to Trash.",
            uninstallGuidance: null,
            installedGame: null,
            launcherLabel: null,
          },
        },
      ],
    };

    useSettingsStore.setState({
      settings: { ...DEFAULT_USER_SETTINGS, aiSummaryMode: "external_https" },
      appInfo: {
        appName: "GRAVITY — Intelligent Storage Detective",
        tagline: "Every gigabyte has a story.",
        version: "1.3.0",
        phase: "v1.3.0 — GRAVITY Orbit (Cross-Platform)",
        databasePath:
          "/Users/creator/Library/Application Support/com.gravity.storagedetective/gravity.db",
        logDirectory:
          "/Users/creator/Library/Application Support/com.gravity.storagedetective/logs",
        schemaVersion: 10,
        telemetryEnabled: false,
        osPlatform: "macos",
        capabilities: {
          osFamily: "macos",
          arch: "aarch64",
          pathSeparator: "/",
          defaultCaseSensitivePaths: false,
          supportsVerifiedManualDelete: false,
          supportsVerifiedCleanupDelete: false,
          supportsVerifiedQuarantine: false,
          supportsReadOnlyCleanupInspection: true,
          supportsSystemTray: true,
          supportsSecureAiKeyStore: true,
          osDisplayName: "macOS",
          fileManagerName: "Finder",
          revealActionLabel: "Reveal in Finder",
          trashName: "Trash",
          destructiveReadOnlyReason:
            "In-app file deletion and Quarantine moves are held in fail-closed read-only mode on macOS. Use Reveal in Finder to inspect items or move files to Trash safely.",
        },
      },
      isLoaded: true,
    });

    useDriveStore.setState({
      volumes: [macRootVol],
      selectedVolumeId: macRootVol.volumeId,
      selectedVolume: macRootVol,
    });

    useScanStore.setState({
      usableSummariesByVolume: { [macRootVol.volumeId]: macScan },
      lastAttemptByVolume: { [macRootVol.volumeId]: macScan },
    });

    useExplorerStore.setState({
      viewsByVolume: {
        [macRootVol.volumeId]: {
          scanId: macScan.scanId,
          currentDirId: 42,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          listing: macMoviesListing,
          items: macMoviesListing.items,
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          pendingRootEntryName: null,
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
      syncVolumeScan: async () => {},
      navigateToDir: async (_volId, _scanId, dirId) => {
        navigatedDirs.push(dirId);
      },
    });

    render(<App />);

    // APFS capacity note is rendered on My drive, and Windows custom min/max/close buttons are hidden for macOS traffic lights
    expect(screen.getByTestId("volume-capacity-note")).toHaveTextContent(
      /APFS shared container \(disk3\)/i,
    );
    expect(
      screen.queryByRole("button", { name: "Minimize window" }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: "Close window" }),
    ).not.toBeInTheDocument();

    // Command+2 switches to Files; Command+ArrowUp ascends to parent folder (dirId 7)
    fireEvent.keyDown(window, { key: "2", metaKey: true });
    expect(
      await screen.findByRole("button", { name: /^Reveal in Finder$/i }),
    ).toBeInTheDocument();

    fireEvent.keyDown(window, { key: "ArrowUp", metaKey: true });
    expect(navigatedDirs).toContain(7);

    // Right-click file opens read-only context menu with Reveal in Finder and no Delete permanently…
    fireEvent.contextMenu(screen.getAllByText("FinalCut.mov")[0]!);
    const ctxMenu = await screen.findByRole("menu");
    expect(
      within(ctxMenu).getByRole("menuitem", { name: /Reveal in Finder/i }),
    ).toBeInTheDocument();
    expect(
      within(ctxMenu).queryByRole("menuitem", { name: /Delete permanently/i }),
    ).not.toBeInTheDocument();
    fireEvent.keyDown(window, { key: "Escape" });

    // Command+5 opens Settings -> macOS Keychain API Key is active
    fireEvent.keyDown(window, { key: "5", metaKey: true });
    expect(
      await screen.findByText("macOS Keychain API Key"),
    ).toBeInTheDocument();
    expect(
      screen.getByLabelText("Optional AI provider API key"),
    ).not.toBeDisabled();
  });

  it("supports Apps & games discovery, Xbox handoff on D: with launcher on C:, upgraded folder button vs lookalike folder, and reclaimed space measurement", async () => {
    const user = userEvent.setup();
    const GIB = 1024 ** 3;
    const driveD: VolumeInfo = {
      volumeId: "vol:{d0000000-0000-0000-0000-000000000004}",
      stableIdKind: "volume_guid",
      isStableId: true,
      driveLetter: "D",
      mountPoint: "D:\\",
      label: "Games",
      displayName: "Games (D:)",
      fileSystem: "NTFS",
      driveType: "fixed",
      isRemovable: false,
      status: "ready",
      capacity: {
        totalBytes: 1000 * GIB,
        usedBytes: 960 * GIB,
        freeBytes: 40 * GIB,
        availableFreeBytes: 40 * GIB,
        percentUsed: 96,
        hasQuotaRestriction: false,
      },
      callerAvailableFreeBytes: 40 * GIB,
      unavailableReason: null,
      statusMessage: null,
      observedAt: "2026-12-16T10:00:00Z",
    };

    const scanD: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-d-initial",
      volumeId: driveD.volumeId,
      mountPointAtScan: "D:\\",
    };

    const codEntry = {
      appId: "game:steam:1938090",
      displayName: "Call of Duty",
      publisher: "Activision",
      displayVersion: "1.42",
      kind: "managed_game" as const,
      launcher: "steam" as const,
      launcherDisplayName: "Steam",
      actionLabel: "Uninstall through Steam",
      routeKind: "steam_uninstall" as const,
      routeSummary: "Steam uninstall dialog",
      canUninstall: true,
      uninstallUnavailableReason: null,
      launcherAvailable: true,
      handoffInstructions:
        'GRAVITY will open Steam\'s official uninstall confirmation dialog directly for "Call of Duty" on Games (D:), then rescan Games (D:).',
      installLocation: "D:\\SteamLibrary\\steamapps\\common\\Call of Duty",
      volumeId: driveD.volumeId,
      driveLabel: "Games (D:)",
      launcherDriveLabel: "System (C:)",
      estimatedOnDiskBytes: 18 * GIB,
      sizeScanId: scanD.scanId,
      stableExternalId: "1938090",
      locationNote: null,
    };

    const xboxStoreEntry = {
      appId: "game:xbox:38985ca0.corebase",
      displayName: "Halo Infinite (Xbox)",
      publisher: "Xbox Game Studios",
      displayVersion: "1.0",
      kind: "managed_game" as const,
      launcher: "xbox" as const,
      launcherDisplayName: "Xbox",
      actionLabel: "Uninstall unavailable",
      routeKind: "unsupported_route" as const,
      routeSummary: "Uninstall unavailable",
      canUninstall: false,
      uninstallUnavailableReason:
        "Direct uninstall is disabled for Xbox and Microsoft Store games to protect local game saves and personal data: Windows Package Manager (RemovePackageAsync) deletes local package AppData and restricts PreserveApplicationData to development-mode packages.",
      launcherAvailable: false,
      handoffInstructions:
        "Uninstall inside the Xbox app to protect local saves; GRAVITY keeps its folder protected from raw deletion.",
      installLocation: "D:\\XboxGames\\Halo Infinite",
      volumeId: driveD.volumeId,
      driveLabel: "Games (D:)",
      launcherDriveLabel: "System (C:)",
      estimatedOnDiskBytes: 60 * GIB,
      sizeScanId: scanD.scanId,
      stableExternalId: "38985CA0.Halo",
      locationNote: null,
    };

    const sevenZipEntry = {
      appId: "winapp:hklm64:7-zip",
      displayName: "7-Zip 24.08",
      publisher: "Igor Pavlov",
      displayVersion: "24.08",
      kind: "windows_app" as const,
      launcher: "windows_app" as const,
      launcherDisplayName: "Windows App",
      actionLabel: "Uninstall",
      routeKind: "verified_vendor_uninstaller" as const,
      routeSummary: "Official app uninstaller",
      canUninstall: true,
      uninstallUnavailableReason: null,
      launcherAvailable: true,
      handoffInstructions:
        'GRAVITY will start the official uninstaller for "7-Zip 24.08" directly. Follow its confirmation dialog, then GRAVITY will rescan System (C:).',
      installLocation: "C:\\Program Files\\7-Zip",
      volumeId: READY_DRIVE_C.volumeId,
      driveLabel: "System (C:)",
      launcherDriveLabel: null,
      estimatedOnDiskBytes: 12 * 1024 * 1024,
      sizeScanId: SAMPLE_SCAN_SUMMARY_C.scanId,
      stableExternalId: "7-Zip",
      locationNote: null,
    };

    const unknownLocEntry = {
      appId: "winapp:hkcu:notepadpp",
      displayName: "Notepad++",
      publisher: "Don Ho",
      displayVersion: "8.7",
      kind: "windows_app" as const,
      launcher: "windows_app" as const,
      launcherDisplayName: "Windows App",
      actionLabel: "Uninstall",
      routeKind: "unsupported_route" as const,
      routeSummary: "Uninstall unavailable",
      canUninstall: false,
      uninstallUnavailableReason:
        "No verified non-shell uninstaller executable was registered for Notepad++.",
      launcherAvailable: false,
      handoffInstructions:
        "GRAVITY cannot invoke an unverified or missing uninstaller command.",
      installLocation: null,
      volumeId: null,
      driveLabel: null,
      launcherDriveLabel: null,
      estimatedOnDiskBytes: null,
      sizeScanId: null,
      stableExternalId: "Notepad++",
      locationNote: "Location unknown — Windows did not register an install folder.",
    };

    const startedHandoffAppIds: string[] = [];
    const boundScanIds: string[] = [];
    const rescannedVolumeIds: string[] = [];

    setInstalledAppsServiceForTests({
      listInstalledApps: async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00Z",
        entries: [codEntry, xboxStoreEntry, sevenZipEntry, unknownLocEntry],
        protectedOrFilteredCount: 14,
        warnings: [],
      }),
      getActiveUninstallSession: async () => null,
      startUninstallHandoff: async (appId) => {
        startedHandoffAppIds.push(appId);
        return {
          sessionId: "uninstall-cod-1",
          appId: codEntry.appId,
          displayName: codEntry.displayName,
          launcher: "steam",
          launcherDisplayName: "Steam",
          actionLabel: codEntry.actionLabel,
          routeKind: "steam_uninstall",
          handoffInstructions: codEntry.handoffInstructions,
          installLocation: codEntry.installLocation,
          status: "awaiting_return",
          handoffLaunched: true,
          handoffError: null,
          baseline: {
            volumeId: driveD.volumeId,
            isStableVolumeId: true,
            mountPointAtStart: "D:\\",
            driveLabel: "Games (D:)",
            capturedAt: "2026-12-16T10:00:00.000Z",
            freeBytesBefore: 40 * GIB,
            totalBytesBefore: 1000 * GIB,
            baselineUnavailableReason: null,
            appEstimatedOnDiskBytes: 18 * GIB,
          },
          measurement: null,
          issueKind: null,
          issueMessage: null,
          retryable: true,
          updatedAt: "2026-12-16T10:00:00.000Z",
        };
      },
      retryUninstallHandoff: async () => {
        throw new Error("not expected");
      },
      bindUninstallRescan: async (sessionId, scanId) => {
        boundScanIds.push(scanId);
        return {
          sessionId,
          appId: codEntry.appId,
          displayName: codEntry.displayName,
          launcher: "steam",
          launcherDisplayName: "Steam",
          actionLabel: codEntry.actionLabel,
          routeKind: "steam_uninstall",
          handoffInstructions: codEntry.handoffInstructions,
          installLocation: codEntry.installLocation,
          status: "rescanning",
          handoffLaunched: true,
          handoffError: null,
          baseline: {
            volumeId: driveD.volumeId,
            isStableVolumeId: true,
            mountPointAtStart: "D:\\",
            driveLabel: "Games (D:)",
            capturedAt: "2026-12-16T10:00:00.000Z",
            freeBytesBefore: 40 * GIB,
            totalBytesBefore: 1000 * GIB,
            baselineUnavailableReason: null,
            appEstimatedOnDiskBytes: 18 * GIB,
          },
          measurement: null,
          issueKind: null,
          issueMessage: null,
          retryable: true,
          updatedAt: "2026-12-16T10:04:00.000Z",
        };
      },
      completeUninstallMeasurement: async (req) => ({
        sessionId: req.sessionId,
        appId: codEntry.appId,
        displayName: codEntry.displayName,
        launcher: "steam",
        launcherDisplayName: "Steam",
        actionLabel: codEntry.actionLabel,
        routeKind: "steam_uninstall",
        handoffInstructions: codEntry.handoffInstructions,
        installLocation: codEntry.installLocation,
        status: "measured",
        handoffLaunched: true,
        handoffError: null,
        baseline: {
          volumeId: driveD.volumeId,
          isStableVolumeId: true,
          mountPointAtStart: "D:\\",
          driveLabel: "Games (D:)",
          capturedAt: "2026-12-16T10:00:00.000Z",
          freeBytesBefore: 40 * GIB,
          totalBytesBefore: 1000 * GIB,
          baselineUnavailableReason: null,
          appEstimatedOnDiskBytes: 18 * GIB,
        },
        measurement: {
          measuredAt: "2026-12-16T10:05:00.000Z",
          rescanScanId: req.rescanScanId ?? "scan-d-after",
          rescanWasPartial: false,
          rescanCoverageNote: null,
          volumeId: driveD.volumeId,
          mountPointAtFinish: "D:\\",
          freeBytesBefore: 40 * GIB,
          freeBytesAfter: 58 * GIB,
          freeSpaceDeltaBytes: 18 * GIB,
          totalBytesAfter: 1000 * GIB,
          completionVerification: "no_longer_detected",
          verificationLabel: "Uninstall status unverified",
          localPresenceNote:
            '"Call of Duty" is no longer listed in local Windows/launcher records; Xbox does not send a separate completion confirmation to GRAVITY.',
          otherActivityNote:
            "Other disk activity (Windows updates, browser caches, downloads, or shadow copies) can also affect this volume's free space.",
        },
        issueKind: null,
        issueMessage: null,
        retryable: true,
        updatedAt: "2026-12-16T10:05:00.000Z",
      }),
      cancelUninstallSession: async (sessionId) => ({
        sessionId,
        appId: codEntry.appId,
        displayName: codEntry.displayName,
        launcher: "steam",
        launcherDisplayName: "Steam",
        actionLabel: codEntry.actionLabel,
        routeKind: "steam_uninstall",
        handoffInstructions: codEntry.handoffInstructions,
        installLocation: codEntry.installLocation,
        status: "cancelled",
        handoffLaunched: true,
        handoffError: null,
        baseline: null,
        measurement: null,
        issueKind: null,
        issueMessage: null,
        retryable: false,
        updatedAt: "2026-12-16T10:06:00.000Z",
      }),
    });

    useInstalledAppsStore.setState({ hasLoaded: false, entries: [] });
    useDriveStore.setState({
      volumes: [READY_DRIVE_C, driveD],
      selectedVolumeId: driveD.volumeId,
      selectedVolume: driveD,
      selectVolume: async (volId) => {
        const next = [READY_DRIVE_C, driveD].find((v) => v.volumeId === volId) ?? driveD;
        useDriveStore.setState({ selectedVolumeId: next.volumeId, selectedVolume: next });
      },
      refreshActiveVolume: async () => {},
    });

    const makeFolderListing = (dirId: number, currentPath: string, name: string): ExplorerListingResponse => ({
      scanId: scanD.scanId,
      volumeId: driveD.volumeId,
      currentDirId: dirId,
      parentDirId: 0,
      currentPath,
      breadcrumbs: [
        { dirId: 0, name: "D:\\" },
        { dirId, name },
      ],
      dirTotalAllocatedBytes: 18 * GIB,
      dirTotalLogicalBytes: 18 * GIB,
      dirTotalFilesCount: 1,
      dirTotalFoldersCount: 0,
      dirTotalSkippedCount: 0,
      filteredAllocatedBytes: 18 * GIB,
      filteredLogicalBytes: 18 * GIB,
      filteredFilesCount: 1,
      categoryBreakdown: [],
      treemapTiles: [],
      offset: 0,
      limit: 200,
      totalMeasuredItems: 1,
      totalSkippedItems: 0,
      revealedIndex: null,
      items: [],
    });

    useScanStore.setState({
      usableSummariesByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
        [driveD.volumeId]: scanD,
      },
      lastAttemptByVolume: {
        [READY_DRIVE_C.volumeId]: SAMPLE_SCAN_SUMMARY_C,
        [driveD.volumeId]: scanD,
      },
      startScan: async (volId) => {
        rescannedVolumeIds.push(volId);
        const finished: ScanSummary = {
          ...scanD,
          scanId: "scan-d-after",
          volumeId: volId,
        };
        useScanStore.setState((prev) => ({
          activeScan: null,
          finishedScanIds: { ...prev.finishedScanIds, [finished.scanId]: true },
          lastAttemptByVolume: { ...prev.lastAttemptByVolume, [volId]: finished },
          usableSummariesByVolume: { ...prev.usableSummariesByVolume, [volId]: finished },
        }));
      },
    });

    // Start in Files viewing a lookalike folder first: NO executable uninstall button!
    useNavigationStore.setState({ activePage: "explorer" });
    useExplorerStore.setState({
      viewsByVolume: {
        [driveD.volumeId]: {
          scanId: scanD.scanId,
          currentDirId: 5,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          listing: makeFolderListing(5, "D:\\XboxGames\\LookalikeFolder", "LookalikeFolder"),
          items: [],
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
      syncVolumeScan: async () => {},
    });

    render(<App />);

    // Lookalike folder shows read-only guidance text only — ZERO Uninstall button!
    expect(
      await screen.findByText(/To uninstall LookalikeFolder, use the Xbox app/i),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /^Uninstall$/i }),
    ).not.toBeInTheDocument();

    // Switch to verified `D:\SteamLibrary\steamapps\common\Call of Duty` folder -> upgrades to actionable button!
    act(() => {
      useExplorerStore.setState({
        viewsByVolume: {
          [driveD.volumeId]: {
            ...useExplorerStore.getState().viewsByVolume[driveD.volumeId]!,
            currentDirId: 6,
            listing: makeFolderListing(
              6,
              "D:\\SteamLibrary\\steamapps\\common\\Call of Duty",
              "Call of Duty",
            ),
          },
        },
      });
    });
    expect(
      (await screen.findAllByRole("button", { name: /^Uninstall through Steam$/i })).length,
    ).toBeGreaterThan(0);

    // Open Apps & games tab -> shows D: filtered by default, with separate launcher drive note!
    await user.click(screen.getByRole("button", { name: /^Apps & games$/i }));
    const appsView = await screen.findByTestId("apps-games-view");
    expect(within(appsView).getByText("Call of Duty")).toBeInTheDocument();
    expect(within(appsView).getByText(/Steam on System \(C:\)/i)).toBeInTheDocument();
    expect(within(appsView).getByText("Halo Infinite (Xbox)")).toBeInTheDocument();
    const xboxRow = within(appsView).getByTestId(
      `installed-app-row-${xboxStoreEntry.appId}`,
    );
    expect(
      within(xboxRow).getByRole("button", { name: /Uninstall unavailable/i }),
    ).toBeDisabled();
    expect(
      within(xboxRow).getByTestId(
        `uninstall-unavailable-reason-${xboxStoreEntry.appId}`,
      ),
    ).toHaveTextContent(/protect local game saves/i);
    expect(within(appsView).getByText(/14 system components/i)).toBeInTheDocument();

    // Switch filter to All drives -> shows 7-Zip (direct official uninstaller, NO Windows Settings!) & Notepad++ (Location unknown / Uninstall unavailable)
    await user.selectOptions(
      within(appsView).getByLabelText("Filter apps by drive"),
      "all",
    );
    expect(within(appsView).getByText("7-Zip 24.08")).toBeInTheDocument();
    expect(
      within(appsView).queryByRole("button", {
        name: /Windows Settings/i,
      }),
    ).not.toBeInTheDocument();
    expect(
      within(appsView).getAllByRole("button", {
        name: /^Uninstall($| through Steam$)/i,
      }).length,
    ).toBe(2);
    expect(within(appsView).getByText("Notepad++")).toBeInTheDocument();
    expect(
      within(appsView).getAllByRole("button", { name: /Uninstall unavailable/i })
        .length,
    ).toBe(2);
    expect(
      within(appsView).getByTestId(
        `uninstall-unavailable-reason-${unknownLocEntry.appId}`,
      ),
    ).toHaveTextContent(/No verified non-shell uninstaller/i);
    expect(within(appsView).getByText("Location unknown")).toBeInTheDocument();
    expect(within(appsView).getByText("Size unavailable")).toBeInTheDocument();

    // Click Uninstall through Steam on Call of Duty -> review opens with Cancel focused; Cancel makes zero backend calls
    const codRow = within(appsView).getByTestId(`installed-app-row-${codEntry.appId}`);
    await user.click(
      within(codRow).getByRole("button", { name: /^Uninstall through Steam$/i }),
    );
    const modal = await screen.findByTestId("uninstall-review-modal");
    const cancelBtn = within(modal).getByRole("button", { name: /^Cancel$/i });
    expect(cancelBtn).toHaveFocus();
    await user.click(cancelBtn);
    expect(screen.queryByTestId("uninstall-review-modal")).not.toBeInTheDocument();
    expect(startedHandoffAppIds).toEqual([]);

    // Reopen review and confirm direct uninstall -> tracking banner appears with Done & Cancel tracking
    await user.click(
      within(codRow).getByRole("button", { name: /^Uninstall through Steam$/i }),
    );
    const modal2 = await screen.findByTestId("uninstall-review-modal");
    await user.click(
      within(modal2).getByRole("button", { name: /^Uninstall through Steam$/i }),
    );
    expect(startedHandoffAppIds).toEqual([codEntry.appId]);

    const banner = await screen.findByTestId("uninstall-tracking-banner");
    expect(within(banner).getByText(/Tracked: Games \(D:\)/i)).toBeInTheDocument();
    expect(within(banner).getByText(/40\.00 GB/)).toBeInTheDocument();

    // Switch drive picker to C: while tracking -> Done must STILL rescan D:'s original volumeId!
    act(() => {
      useDriveStore.setState({
        selectedVolumeId: READY_DRIVE_C.volumeId,
        selectedVolume: READY_DRIVE_C,
      });
    });
    expect(
      within(banner).getByText(/space tracking remains bound to/i),
    ).toBeInTheDocument();

    await user.click(
      within(banner).getByRole("button", {
        name: /Done .* Rescan and check space/i,
      }),
    );

    expect(rescannedVolumeIds).toEqual([driveD.volumeId]);
    expect(boundScanIds).toEqual(["scan-d-after"]);
    expect(await screen.findByTestId("uninstall-measured-panel")).toBeInTheDocument();
    expect(screen.getByTestId("uninstall-free-before")).toHaveTextContent("40.00 GB");
    expect(screen.getByTestId("uninstall-free-after")).toHaveTextContent("58.00 GB");
    expect(screen.getByTestId("uninstall-free-delta")).toHaveTextContent(
      "+18.00 GB (18.00 GB more free)",
    );
    expect(
      screen.getByTestId("uninstall-status-unverified-badge"),
    ).toHaveTextContent("Uninstall status unverified");
    expect(screen.getByText(/Other disk activity/i)).toBeInTheDocument();
  });

  it("renders missing launcher retry, negative free-space delta, volume mismatch, and Cancel tracking honestly", async () => {
    const user = userEvent.setup();
    const GIB = 1024 ** 3;
    const cancelledIds: string[] = [];

    setInstalledAppsServiceForTests({
      listInstalledApps: async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00Z",
        entries: [],
        protectedOrFilteredCount: 0,
        warnings: [],
      }),
      getActiveUninstallSession: async () => null,
      startUninstallHandoff: async () => {
        throw new Error("not expected");
      },
      retryUninstallHandoff: async (sessionId) => ({
        sessionId,
        appId: "game:steam:1938090",
        displayName: "Call of Duty",
        launcher: "steam",
        launcherDisplayName: "Steam",
        actionLabel: "Uninstall through Steam",
        routeKind: "steam_uninstall",
        handoffInstructions: "Open Manage → Uninstall in Steam.",
        installLocation: "D:\\SteamLibrary\\steamapps\\common\\Call of Duty HQ",
        status: "awaiting_return",
        handoffLaunched: true,
        handoffError: null,
        baseline: {
          volumeId: "vol-d",
          isStableVolumeId: true,
          mountPointAtStart: "D:\\",
          driveLabel: "Games (D:)",
          capturedAt: "2026-12-16T10:00:00.000Z",
          freeBytesBefore: 40 * GIB,
          totalBytesBefore: 1000 * GIB,
          baselineUnavailableReason: null,
          appEstimatedOnDiskBytes: null,
        },
        measurement: null,
        issueKind: null,
        issueMessage: null,
        retryable: true,
        updatedAt: "2026-12-16T10:01:00.000Z",
      }),
      bindUninstallRescan: async () => {
        throw new Error("not expected");
      },
      completeUninstallMeasurement: async () => {
        throw new Error("not expected");
      },
      cancelUninstallSession: async (sessionId) => {
        cancelledIds.push(sessionId);
        return {
          sessionId,
          appId: "game:steam:1938090",
          displayName: "Call of Duty",
          launcher: "steam",
          launcherDisplayName: "Steam",
          actionLabel: "Uninstall through Steam",
          routeKind: "steam_uninstall",
          handoffInstructions: "Open Manage → Uninstall in Steam.",
          installLocation: null,
          status: "cancelled",
          handoffLaunched: false,
          handoffError: null,
          baseline: null,
          measurement: null,
          issueKind: null,
          issueMessage: null,
          retryable: false,
          updatedAt: "2026-12-16T10:03:00.000Z",
        };
      },
    });

    // 1. Failed launcher handoff -> retryable button + preserved baseline
    useInstalledAppsStore.setState({
      activeSession: {
        sessionId: "uninstall-retry-1",
        appId: "game:steam:1938090",
        displayName: "Call of Duty",
        launcher: "steam",
        launcherDisplayName: "Steam",
        actionLabel: "Uninstall through Steam",
        routeKind: "steam_uninstall",
        handoffInstructions: "Open Manage → Uninstall in Steam.",
        installLocation: "D:\\SteamLibrary\\steamapps\\common\\Call of Duty HQ",
        status: "handoff_failed",
        handoffLaunched: false,
        handoffError: "Steam handler is missing. Open Steam manually or retry.",
        baseline: {
          volumeId: "vol-d",
          isStableVolumeId: true,
          mountPointAtStart: "D:\\",
          driveLabel: "Games (D:)",
          capturedAt: "2026-12-16T10:00:00.000Z",
          freeBytesBefore: 40 * GIB,
          totalBytesBefore: 1000 * GIB,
          baselineUnavailableReason: null,
          appEstimatedOnDiskBytes: null,
        },
        measurement: null,
        issueKind: null,
        issueMessage: null,
        retryable: true,
        updatedAt: "2026-12-16T10:00:00.000Z",
      },
    });

    render(<App />);
    const banner = await screen.findByTestId("uninstall-tracking-banner");
    expect(within(banner).getByText(/Steam handler is missing/i)).toBeInTheDocument();
    await user.click(
      within(banner).getByRole("button", { name: /Retry uninstall/i }),
    );
    expect(
      await within(banner).findByRole("button", {
        name: /Done .* Rescan and check space/i,
      }),
    ).toBeInTheDocument();

    // 2. Negative free-space delta (-2.00 GB) displayed honestly
    act(() => {
      useInstalledAppsStore.setState({
        activeSession: {
          ...useInstalledAppsStore.getState().activeSession!,
          status: "measured",
          measurement: {
            measuredAt: "2026-12-16T10:02:00.000Z",
            rescanScanId: "scan-neg",
            rescanWasPartial: true,
            rescanCoverageNote:
              "This rescan finished as a partial scan because some folders could not be read; the free-space figures come directly from Windows while the folder tree may be incomplete.",
            volumeId: "vol-d",
            mountPointAtFinish: "D:\\",
            freeBytesBefore: 40 * GIB,
            freeBytesAfter: 38 * GIB,
            freeSpaceDeltaBytes: -(2 * GIB),
            totalBytesAfter: 1000 * GIB,
            completionVerification: "still_detected",
            verificationLabel: "Uninstall status unverified",
            localPresenceNote: '"Call of Duty" still appears in local records.',
            otherActivityNote: "Other disk activity can affect free space.",
          },
        },
      });
    });
    expect(screen.getByTestId("uninstall-free-delta")).toHaveTextContent(
      "-2.00 GB (2.00 GB less free)",
    );
    expect(screen.getByTestId("uninstall-partial-scan-badge")).toHaveTextContent(
      "Partial scan",
    );
    expect(screen.getByTestId("uninstall-partial-scan-note")).toHaveTextContent(
      /partial scan/i,
    );

    // 3. Volume identity changed -> honest retryable error, zero fabricated measurement
    act(() => {
      useInstalledAppsStore.setState({
        activeSession: {
          ...useInstalledAppsStore.getState().activeSession!,
          status: "measurement_incomplete",
          measurement: null,
          issueKind: "volume_identity_changed",
          issueMessage:
            "D:\\ now points to a different volume than when uninstall tracking started.",
          retryable: true,
        },
      });
    });
    expect(
      screen.getByText(/now points to a different volume/i),
    ).toBeInTheDocument();
    expect(
      screen.queryByTestId("uninstall-measured-panel"),
    ).not.toBeInTheDocument();

    // 4. Cancel tracking revokes session and removes banner cleanly
    await user.click(
      within(banner).getByRole("button", { name: /Cancel tracking/i }),
    );
    expect(cancelledIds).toEqual(["uninstall-retry-1"]);
    expect(
      screen.queryByTestId("uninstall-tracking-banner"),
    ).not.toBeInTheDocument();
  });

  it("hides Windows Apps & games uninstall controls on Linux and macOS while keeping read-only inspection", async () => {
    const linuxVol: VolumeInfo = {
      volumeId: "linux:uuid:root-1",
      stableIdKind: "volume_guid",
      isStableId: true,
      driveLetter: null,
      mountPoint: "/",
      label: "Linux Root",
      displayName: "Linux Root (/)",
      fileSystem: "ext4",
      driveType: "fixed",
      isRemovable: false,
      status: "ready",
      capacity: {
        totalBytes: 256 * 1024 ** 3,
        usedBytes: 120 * 1024 ** 3,
        freeBytes: 136 * 1024 ** 3,
        availableFreeBytes: 128 * 1024 ** 3,
        percentUsed: 46.8,
        hasQuotaRestriction: false,
      },
      callerAvailableFreeBytes: 128 * 1024 ** 3,
      unavailableReason: null,
      statusMessage: null,
      observedAt: "2026-12-16T10:00:00Z",
    };

    useSettingsStore.setState({
      appInfo: {
        appName: "GRAVITY — Intelligent Storage Detective",
        tagline: "Every gigabyte has a story.",
        version: "1.3.0",
        phase: "v1.3.0",
        databasePath: "/home/user/.local/share/com.gravity.storagedetective/gravity.db",
        logDirectory: "/home/user/.local/share/com.gravity.storagedetective/logs",
        schemaVersion: 10,
        telemetryEnabled: false,
        osPlatform: "linux",
        capabilities: {
          osFamily: "linux",
          arch: "x86_64",
          pathSeparator: "/",
          defaultCaseSensitivePaths: true,
          supportsVerifiedManualDelete: false,
          supportsVerifiedCleanupDelete: false,
          supportsVerifiedQuarantine: false,
          supportsWindowsAppUninstall: false,
          supportsReadOnlyCleanupInspection: true,
          supportsSystemTray: true,
          supportsSecureAiKeyStore: true,
          osDisplayName: "Linux",
          fileManagerName: "File Manager",
          revealActionLabel: "Show in File Manager",
          trashName: "Trash",
          destructiveReadOnlyReason: "Read-only on Linux.",
        },
      },
      isLoaded: true,
    });
    useDriveStore.setState({
      volumes: [linuxVol],
      selectedVolumeId: linuxVol.volumeId,
      selectedVolume: linuxVol,
    });
    useNavigationStore.setState({ activePage: "explorer" });

    render(<App />);
    expect(
      await screen.findByTestId("platform-readonly-files-banner"),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Apps & games/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Uninstall in Windows Settings/i }),
    ).not.toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: /Delete permanently/i }),
    ).not.toBeInTheDocument();
  });

  it("ignores an existing finished scan on Done rescan, exits spinner with Retry rescan on bind failure, and measures once on retry", async () => {
    const user = userEvent.setup();
    const GIB = 1024 ** 3;
    const driveD: VolumeInfo = {
      ...READY_DRIVE_C,
      volumeId: "vol-d-race",
      driveLetter: "D",
      mountPoint: "D:\\",
      label: "Games",
      displayName: "Games (D:)",
    };
    const oldScanD: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-d-existing-old",
      volumeId: driveD.volumeId,
      mountPointAtScan: "D:\\",
      outcome: "completed",
    };

    const boundScanIds: string[] = [];
    let bindAttempts = 0;
    const baseSession: UninstallTrackingSession = {
      sessionId: "uninstall-race-1",
      appId: "game:xbox:activision.callofduty",
      displayName: "Call of Duty",
      launcher: "steam",
      launcherDisplayName: "Steam",
      actionLabel: "Uninstall through Steam",
      routeKind: "steam_uninstall",
      handoffInstructions: 'Open Steam and uninstall "Call of Duty".',
      installLocation: "D:\\SteamLibrary\\steamapps\\common\\Call of Duty",
      status: "awaiting_return",
      handoffLaunched: true,
      handoffError: null,
      baseline: {
        volumeId: driveD.volumeId,
        isStableVolumeId: true,
        mountPointAtStart: "D:\\",
        driveLabel: "Games (D:)",
        capturedAt: "2026-12-16T10:00:00.000Z",
        freeBytesBefore: 40 * GIB,
        totalBytesBefore: 1000 * GIB,
        baselineUnavailableReason: null,
        appEstimatedOnDiskBytes: 18 * GIB,
      },
      measurement: null,
      issueKind: null,
      issueMessage: null,
      retryable: true,
      updatedAt: "2026-12-16T10:00:00.000Z",
    };

    setInstalledAppsServiceForTests({
      listInstalledApps: async () => ({
        supported: true,
        unsupportedReason: null,
        generatedAt: "2026-12-16T10:00:00Z",
        entries: [],
        protectedOrFilteredCount: 0,
        warnings: [],
      }),
      getActiveUninstallSession: async () => null,
      startUninstallHandoff: async () => baseSession,
      retryUninstallHandoff: async () => baseSession,
      bindUninstallRescan: async (_sessionId, scanId) => {
        boundScanIds.push(scanId);
        bindAttempts += 1;
        if (bindAttempts === 1) {
          throw new Error("Could not bind rescan on first try.");
        }
        return { ...baseSession, status: "rescanning" };
      },
      completeUninstallMeasurement: async (req) => ({
        ...baseSession,
        status: "measured",
        measurement: {
          measuredAt: "2026-12-16T10:05:00.000Z",
          rescanScanId: req.rescanScanId ?? null,
          rescanWasPartial: false,
          rescanCoverageNote: null,
          volumeId: driveD.volumeId,
          mountPointAtFinish: "D:\\",
          freeBytesBefore: 40 * GIB,
          freeBytesAfter: 58 * GIB,
          freeSpaceDeltaBytes: 18 * GIB,
          totalBytesAfter: 1000 * GIB,
          completionVerification: "no_longer_detected",
          verificationLabel: "Uninstall status unverified",
          localPresenceNote: '"Call of Duty" is no longer listed locally.',
          otherActivityNote: "Other disk activity can affect free space.",
        },
      }),
      cancelUninstallSession: async () => ({
        ...baseSession,
        status: "cancelled",
      }),
    });

    let startCall = 0;
    let releaseFirstStart!: () => void;
    const firstStartGate = new Promise<void>((resolve) => {
      releaseFirstStart = resolve;
    });

    useDriveStore.setState({
      volumes: [READY_DRIVE_C, driveD],
      selectedVolumeId: driveD.volumeId,
      selectedVolume: driveD,
      refreshActiveVolume: async () => {},
    });
    useScanStore.setState({
      activeScan: null,
      finishedScanIds: { [oldScanD.scanId]: true },
      finishedSummariesById: { [oldScanD.scanId]: oldScanD },
      usableSummariesByVolume: { [driveD.volumeId]: oldScanD },
      lastAttemptByVolume: { [driveD.volumeId]: oldScanD },
      startScan: async (volId: string) => {
        startCall += 1;
        if (startCall === 1) {
          await firstStartGate;
          useScanStore.setState({
            activeScan: {
              scanId: "scan-d-attempt-1",
              volumeId: volId,
              mountPoint: "D:\\",
              status: "running",
              startedAt: "2026-12-16T10:02:00.000Z",
              elapsedMs: 100,
              filesCount: 0,
              foldersCount: 0,
              scannedLogicalBytes: 0,
              scannedAllocatedBytes: 0,
              skippedTotalCount: 0,
              currentPathSample: "D:\\",
              finishedSummary: null,
            },
          });
          return "scan-d-attempt-1";
        }
        const retryFinished: ScanSummary = {
          ...oldScanD,
          scanId: "scan-d-attempt-2",
          finishedAt: "2026-12-16T10:04:00.000Z",
        };
        useScanStore.setState((prev) => ({
          activeScan: null,
          finishedScanIds: {
            ...prev.finishedScanIds,
            [retryFinished.scanId]: true,
          },
          finishedSummariesById: {
            ...prev.finishedSummariesById,
            [retryFinished.scanId]: retryFinished,
          },
          lastAttemptByVolume: {
            ...prev.lastAttemptByVolume,
            [volId]: retryFinished,
          },
          usableSummariesByVolume: {
            ...prev.usableSummariesByVolume,
            [volId]: retryFinished,
          },
        }));
        return retryFinished.scanId;
      },
    });
    useInstalledAppsStore.setState({ activeSession: baseSession });

    render(<App />);
    const banner = await screen.findByTestId("uninstall-tracking-banner");

    // Click Done while an older finished scan (`scan-d-existing-old`) exists in scanStore.
    await user.click(
      within(banner).getByRole("button", {
        name: /Done .* Rescan and check space/i,
      }),
    );

    // While startScan is awaiting IPC, App's effect MUST NOT bind `scan-d-existing-old`!
    expect(boundScanIds).toEqual([]);
    expect(within(banner).getByText(/Rescanning Games \(D:\)/i)).toBeInTheDocument();

    // Release first start -> bind fails -> banner exits spinner, shows Retry rescan, keeps 40.00 GB Free before!
    releaseFirstStart();
    const retryBtn = await within(banner).findByRole("button", {
      name: /Retry rescan/i,
    });
    expect(boundScanIds).toEqual(["scan-d-attempt-1"]);
    expect(within(banner).getByText(/40\.00 GB/)).toBeInTheDocument();
    expect(
      within(banner).getByText(/Could not bind rescan on first try/i),
    ).toBeInTheDocument();

    // Clear activeScan from failed first attempt, then click Retry rescan -> measures once with preserved baseline!
    act(() => {
      useScanStore.setState({ activeScan: null });
    });
    await user.click(retryBtn);

    expect(
      await screen.findByTestId("uninstall-measured-panel"),
    ).toBeInTheDocument();
    expect(boundScanIds).toEqual(["scan-d-attempt-1", "scan-d-attempt-2"]);
    expect(screen.getByTestId("uninstall-free-before")).toHaveTextContent(
      "40.00 GB",
    );
    expect(screen.getByTestId("uninstall-free-after")).toHaveTextContent(
      "58.00 GB",
    );
    expect(screen.getByTestId("uninstall-free-delta")).toHaveTextContent(
      "+18.00 GB (18.00 GB more free)",
    );
  });

  it("supports Storage Explorer Recycle Bin default for personal files & standalone app folders, Recycle Bin unavailable fallback, fresh post-removal rescan, and direct app uninstall auto-rescan", async () => {
    const user = userEvent.setup();
    const GIB = 1024 ** 3;
    const driveD: VolumeInfo = {
      ...READY_DRIVE_C,
      volumeId: "vol-d-direct-mgmt",
      driveLetter: "D",
      mountPoint: "D:\\",
      label: "Data",
      displayName: "Data (D:)",
      capacity: {
        totalBytes: 500 * GIB,
        usedBytes: 400 * GIB,
        freeBytes: 100 * GIB,
        availableFreeBytes: 100 * GIB,
        percentUsed: 80,
        hasQuotaRestriction: false,
      },
      callerAvailableFreeBytes: 100 * GIB,
    };

    const oldScan: ScanSummary = {
      ...SAMPLE_SCAN_SUMMARY_C,
      scanId: "scan-d-before-direct",
      volumeId: driveD.volumeId,
      mountPointAtScan: "D:\\",
      outcome: "completed",
    };

    const personalFilePath = "D:\\Users\\Alice\\Downloads\\clip.mp4";
    const portableDirPath = "D:\\PortableTools\\FastViewer";
    const protectedDirPath = "D:\\Windows";

    const liveSafety: Record<string, FileSafetyInspectionItem> = {
      [personalFilePath.toLowerCase()]: {
        requestedPath: personalFilePath,
        normalizedPathKey: personalFilePath.toLowerCase(),
        canonicalPath: personalFilePath,
        entryKind: "file",
        safetyClass: "ordinary_eligible_user_file",
        reasonCode: "approved_user_location",
        canRecycle: true,
        canManualDelete: true,
        canAutoCleanup: false,
        canQuarantine: true,
        badgeLabel: "User file",
        detailHeadline: "Eligible for removal after confirmation.",
        detailReason: "Verified regular user file.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
        allocatedBytes: 2 * GIB,
        logicalBytes: 2 * GIB,
        hardlinkCount: 1,
        isInUse: false,
        isReadonly: false,
      },
      [portableDirPath.toLowerCase()]: {
        requestedPath: portableDirPath,
        normalizedPathKey: portableDirPath.toLowerCase(),
        canonicalPath: portableDirPath,
        entryKind: "directory",
        safetyClass: "ordinary_eligible_user_file",
        reasonCode: "standalone_portable_app",
        canRecycle: true,
        canManualDelete: true,
        canAutoCleanup: false,
        canQuarantine: false,
        badgeLabel: "Standalone app folder",
        detailHeadline: "Eligible standalone app folder.",
        detailReason: "Verified standalone portable app folder.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
        allocatedBytes: 1 * GIB,
        logicalBytes: 1 * GIB,
        hardlinkCount: 1,
        isInUse: false,
        isReadonly: false,
      },
      [protectedDirPath.toLowerCase()]: {
        requestedPath: protectedDirPath,
        normalizedPathKey: protectedDirPath.toLowerCase(),
        canonicalPath: protectedDirPath,
        entryKind: "directory",
        safetyClass: "protected",
        reasonCode: "windows_os_or_boot",
        canRecycle: false,
        canManualDelete: false,
        canAutoCleanup: false,
        canQuarantine: false,
        badgeLabel: "Protected • Windows needs this",
        detailHeadline: "Protected Windows folder.",
        detailReason: "Windows OS directories cannot be removed.",
        uninstallGuidance: null,
        installedGame: null,
        launcherLabel: null,
        allocatedBytes: 30 * GIB,
        logicalBytes: 30 * GIB,
        hardlinkCount: 1,
        isInUse: false,
        isReadonly: false,
      },
    };

    const openedModes: string[] = [];
    let executeStage = 0;
    const scanStartCalls: string[] = [];

    useDriveStore.setState({
      volumes: [READY_DRIVE_C, driveD],
      selectedVolumeId: driveD.volumeId,
      selectedVolume: driveD,
      refreshActiveVolume: async () => {
        if (executeStage >= 2) {
          const updatedD: VolumeInfo = {
            ...driveD,
            capacity: {
              ...driveD.capacity!,
              freeBytes: 103 * GIB,
              availableFreeBytes: 103 * GIB,
              usedBytes: 397 * GIB,
            },
          };
          useDriveStore.setState({
            volumes: [READY_DRIVE_C, updatedD],
            selectedVolume: updatedD,
          });
        }
      },
    });

    useScanStore.setState({
      activeScan: null,
      finishedScanIds: { [oldScan.scanId]: true },
      finishedSummariesById: { [oldScan.scanId]: oldScan },
      usableSummariesByVolume: { [driveD.volumeId]: oldScan },
      lastAttemptByVolume: { [driveD.volumeId]: oldScan },
      startScan: async (volId: string) => {
        scanStartCalls.push(volId);
        const fresh: ScanSummary = {
          ...oldScan,
          scanId: `scan-d-fresh-${scanStartCalls.length}`,
          volumeId: volId,
          finishedAt: "2026-12-16T22:10:00.000Z",
        };
        useScanStore.setState((prev) => ({
          activeScan: null,
          finishedScanIds: { ...prev.finishedScanIds, [fresh.scanId]: true },
          finishedSummariesById: {
            ...prev.finishedSummariesById,
            [fresh.scanId]: fresh,
          },
          lastAttemptByVolume: { ...prev.lastAttemptByVolume, [volId]: fresh },
          usableSummariesByVolume: {
            ...prev.usableSummariesByVolume,
            [volId]: fresh,
          },
        }));
        return fresh.scanId;
      },
    });

    useExplorerStore.setState({
      viewsByVolume: {
        [driveD.volumeId]: {
          scanId: oldScan.scanId,
          currentDirId: 1,
          pendingRootEntryName: null,
          categoryFilter: null,
          sortField: "estimated_bytes",
          sortDirection: "desc",
          windowOffset: 0,
          highlightedKey: null,
          revealRequest: null,
          mapNotice: null,
          listing: {
            scanId: oldScan.scanId,
            volumeId: driveD.volumeId,
            currentDirId: 1,
            parentDirId: 0,
            currentPath: "D:\\",
            breadcrumbs: [{ dirId: 0, name: "D:\\" }],
            dirTotalAllocatedBytes: 33 * GIB,
            dirTotalLogicalBytes: 33 * GIB,
            dirTotalFilesCount: 2,
            dirTotalFoldersCount: 2,
            dirTotalSkippedCount: 0,
            filteredAllocatedBytes: 33 * GIB,
            filteredLogicalBytes: 33 * GIB,
            filteredFilesCount: 2,
            categoryBreakdown: [],
            treemapTiles: [],
            offset: 0,
            limit: 200,
            totalMeasuredItems: 3,
            totalSkippedItems: 0,
            revealedIndex: null,
            items: [
              {
                key: "dir:windows",
                name: "Windows",
                kind: "directory",
                dirId: 10,
                allocatedBytes: 30 * GIB,
                logicalBytes: 30 * GIB,
                filesCount: 500,
                foldersCount: 40,
                skippedCount: 0,
                category: null,
                extension: null,
                skipReason: null,
              },
              {
                key: "dir:fastviewer",
                name: "PortableTools\\FastViewer",
                kind: "directory",
                dirId: 11,
                allocatedBytes: 1 * GIB,
                logicalBytes: 1 * GIB,
                filesCount: 4,
                foldersCount: 1,
                skippedCount: 0,
                category: null,
                extension: null,
                skipReason: null,
              },
              {
                key: "file:clip",
                name: "Users\\Alice\\Downloads\\clip.mp4",
                kind: "file",
                dirId: null,
                allocatedBytes: 2 * GIB,
                logicalBytes: 2 * GIB,
                filesCount: 1,
                foldersCount: 0,
                skippedCount: 0,
                category: "videos",
                extension: "mp4",
                skipReason: null,
              },
            ],
          },
          items: [
            {
              key: "dir:windows",
              name: "Windows",
              kind: "directory",
              dirId: 10,
              allocatedBytes: 30 * GIB,
              logicalBytes: 30 * GIB,
              filesCount: 500,
              foldersCount: 40,
              skippedCount: 0,
              category: null,
              extension: null,
              skipReason: null,
            },
            {
              key: "dir:fastviewer",
              name: "PortableTools\\FastViewer",
              kind: "directory",
              dirId: 11,
              allocatedBytes: 1 * GIB,
              logicalBytes: 1 * GIB,
              filesCount: 4,
              foldersCount: 1,
              skippedCount: 0,
              category: null,
              extension: null,
              skipReason: null,
            },
            {
              key: "file:clip",
              name: "Users\\Alice\\Downloads\\clip.mp4",
              kind: "file",
              dirId: null,
              allocatedBytes: 2 * GIB,
              logicalBytes: 2 * GIB,
              filesCount: 1,
              foldersCount: 0,
              skippedCount: 0,
              category: "videos",
              extension: "mp4",
              skipReason: null,
            },
          ],
          isLoading: false,
          isLoadingMore: false,
          isLoadingEarlier: false,
          error: null,
        },
      },
      syncVolumeScan: async () => {},
    });

    useManualDeleteStore.setState({
      safetyByVolume: { [driveD.volumeId]: liveSafety },
      safetyScanIdByVolume: { [driveD.volumeId]: oldScan.scanId },
      inspectVisibleFilesSafety: async () => {},
      openConfirmationForPaths: async (volId, paths, mode = "recycle_bin") => {
        openedModes.push(mode);
        const targets = paths.map((p, idx) => ({
          targetId: `mt-${idx + 1}`,
          name: p.split("\\").pop() ?? p,
          path: p,
          entryKind: (p.endsWith("FastViewer") ? "directory" : "file") as
            | "directory"
            | "file",
          itemCount: p.endsWith("FastViewer") ? 5 : 1,
          logicalBytes: p.endsWith("FastViewer") ? 1 * GIB : 2 * GIB,
          allocatedBytes: p.endsWith("FastViewer") ? 1 * GIB : 2 * GIB,
          canRemove: true,
          safetyClass: "ordinary_eligible_user_file" as const,
          reasonCode: (p.endsWith("FastViewer")
            ? "standalone_portable_app"
            : "approved_user_location") as
            | "standalone_portable_app"
            | "approved_user_location",
          badgeLabel: p.endsWith("FastViewer")
            ? "Standalone app folder"
            : "User file",
          isCurrentlyInUse: false,
          hasMultipleHardlinks: false,
          blockReason: null,
          blockMessage: null,
          installedGame: null,
        }));
        useManualDeleteStore.setState({
          confirmModalOpen: true,
          activeInspection: {
            sessionId: `sess-${mode}`,
            volumeId: volId,
            driveDisplayName: "Data (D:)",
            mountPoint: "D:\\",
            removalMode: mode,
            targets,
            eligibleTargets: targets,
            excludedTargets: [],
            removableCount: targets.length,
            blockedCount: 0,
            totalEstimatedBytes: targets.reduce((s, t) => s + t.allocatedBytes, 0),
            hasInstalledGameFiles: false,
            affectedGames: [],
          },
        });
      },
      executeConfirmedDelete: async (options) => {
        executeStage += 1;
        if (executeStage === 1) {
          // Stage 1: Recycle Bin unavailable -> leaves items untouched & offers separate permanent delete review!
          const rep = {
            deletionId: "del-recycle-unavail",
            volumeId: driveD.volumeId,
            driveDisplayName: "Data (D:)",
            mountPoint: "D:\\",
            removalMode: "recycle_bin" as const,
            isStableVolumeId: true,
            recycleBinUnavailablePaths: [personalFilePath, portableDirPath],
            startedAt: "2026-12-16T22:02:00.000Z",
            finishedAt: "2026-12-16T22:02:01.000Z",
            status: "partial" as const,
            requestedFilesCount: 2,
            deletedFilesCount: 0,
            skippedFilesCount: 2,
            deletedLogicalBytes: 0,
            deletedAllocatedBytes: 0,
            volumeFreeBytesBefore: 100 * GIB,
            volumeFreeBytesAfter: 100 * GIB,
            volumeFreeDeltaBytes: 0,
            freeSpaceExplanation:
              "Recycle Bin is unavailable on this drive. Left 2 item(s) untouched.",
            itemOutcomes: [
              {
                candidateId: "mt-1",
                name: "clip.mp4",
                path: personalFilePath,
                entryKind: "file" as const,
                deleted: false,
                logicalBytes: 0,
                allocatedBytes: 0,
                skipReason: "recycle_bin_unavailable" as const,
                message: "Recycle Bin is disabled on this drive.",
              },
            ],
          };
          useManualDeleteStore.setState({
            confirmModalOpen: false,
            activeInspection: null,
            lastReport: rep,
          });
          if (options?.onAfterDelete) {
            await options.onAfterDelete(rep, []);
          }
          return rep;
        }
        // Stage 2: Explicit Permanent Delete succeeds -> triggers fresh rescan & +3.00 GB measured delta!
        const rep = {
          deletionId: "del-perm-ok",
          volumeId: driveD.volumeId,
          driveDisplayName: "Data (D:)",
          mountPoint: "D:\\",
          removalMode: "permanent_delete" as const,
          isStableVolumeId: true,
          recycleBinUnavailablePaths: [],
          startedAt: "2026-12-16T22:03:00.000Z",
          finishedAt: "2026-12-16T22:03:01.000Z",
          status: "completed" as const,
          requestedFilesCount: 2,
          deletedFilesCount: 2,
          skippedFilesCount: 0,
          deletedLogicalBytes: 3 * GIB,
          deletedAllocatedBytes: 3 * GIB,
          volumeFreeBytesBefore: 100 * GIB,
          volumeFreeBytesAfter: 103 * GIB,
          volumeFreeDeltaBytes: 3 * GIB,
          freeSpaceExplanation: "Permanently deleted 2 verified item(s).",
          itemOutcomes: [
            {
              candidateId: "mt-1",
              name: "clip.mp4",
              path: personalFilePath,
              entryKind: "file" as const,
              deleted: true,
              logicalBytes: 2 * GIB,
              allocatedBytes: 2 * GIB,
              skipReason: null,
              message: "Deleted.",
            },
            {
              candidateId: "mt-2",
              name: "FastViewer",
              path: portableDirPath,
              entryKind: "directory" as const,
              deleted: true,
              logicalBytes: 1 * GIB,
              allocatedBytes: 1 * GIB,
              skipReason: null,
              message: "Deleted folder.",
            },
          ],
        };
        useManualDeleteStore.setState({
          confirmModalOpen: false,
          activeInspection: null,
          lastReport: rep,
          selectedByVolume: { [driveD.volumeId]: {} },
        });
        if (options?.onAfterDelete) {
          await options.onAfterDelete(rep, [
            personalFilePath.toLowerCase(),
            portableDirPath.toLowerCase(),
          ]);
        }
        return rep;
      },
    });

    useNavigationStore.setState({ activePage: "explorer" });
    render(<App />);

    // Protected Windows folder MUST NOT have a checkbox!
    expect(
      screen.queryByRole("checkbox", { name: /Select folder Windows/i }),
    ).not.toBeInTheDocument();

    // Select both the verified standalone portable app folder AND the personal file
    const folderCb = await screen.findByRole("checkbox", {
      name: /Select folder PortableTools\\FastViewer/i,
    });
    const fileCb = await screen.findByRole("checkbox", {
      name: /Select Users\\Alice\\Downloads\\clip\.mp4/i,
    });
    await user.click(folderCb);
    await user.click(fileCb);

    // Move to Recycle Bin is the default primary action; Cancel leaves untouched!
    const recycleBtns = screen.getAllByRole("button", {
      name: /Move to Recycle Bin…/i,
    });
    await user.click(recycleBtns[0]!);
    expect(openedModes).toEqual(["recycle_bin"]);

    const recycleDialog = await screen.findByRole("dialog", {
      name: /Move 2 items to Recycle Bin\?/i,
    });
    expect(
      within(recycleDialog).getByRole("button", { name: /^Cancel$/i }),
    ).toHaveFocus();
    await user.click(
      within(recycleDialog).getByRole("button", { name: /^Cancel$/i }),
    );
    expect(executeStage).toBe(0);

    // Confirm Recycle Bin -> unavailable banner leaves untouched & offers separate Permanent Delete review!
    await user.click(recycleBtns[0]!);
    const recycleDialog2 = await screen.findByRole("dialog", {
      name: /Move 2 items to Recycle Bin\?/i,
    });
    await user.click(
      within(recycleDialog2).getByRole("button", {
        name: /Move to Recycle Bin \(2\)/i,
      }),
    );
    expect(executeStage).toBe(1);
    expect(scanStartCalls).toEqual([]);

    const fallbackBanner = await screen.findByTestId(
      "recycle-bin-unavailable-fallback-banner",
    );
    await user.click(
      within(fallbackBanner).getByRole("button", {
        name: /Review for permanent deletion…/i,
      }),
    );
    expect(openedModes).toEqual([
      "recycle_bin",
      "recycle_bin",
      "permanent_delete",
    ]);

    const permDialog = await screen.findByRole("dialog", {
      name: /Permanently delete 2 items\?/i,
    });
    await user.click(
      within(permDialog).getByRole("button", {
        name: /Delete permanently \(2\)/i,
      }),
    );

    // Fresh rescan runs once and updates Free before / Free after / Free space change!
    expect(scanStartCalls).toEqual([driveD.volumeId]);
    expect(await screen.findByTestId("manual-removal-free-before")).toHaveTextContent(
      "100.00 GB",
    );
    expect(await screen.findByTestId("manual-removal-free-after")).toHaveTextContent(
      "103.00 GB",
    );
    expect(await screen.findByTestId("manual-removal-free-delta")).toHaveTextContent(
      "+3.00 GB",
    );
  });
});
