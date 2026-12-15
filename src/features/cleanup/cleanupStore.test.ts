import { describe, expect, it } from "vitest";
import type { CleanupService } from "../../services/ipc/cleanupApi";
import type {
  CleanupBatchReport,
  CleanupConfirmationSummary,
  CleanupOverviewSnapshot,
  CleanupPreviewSummary,
  QuarantineItemRecord,
  RestoreItemResponse,
} from "../../types/cleanup";
import type { RunwayForecast } from "../../types/runway";
import { createCleanupStore } from "./cleanupStore";

const SAMPLE_RUNWAY: RunwayForecast = {
  volumeId: "vol:{c-clean}",
  displayName: "Local Disk (C:)",
  status: "depleting",
  currentFreeBytes: 32_212_254_720,
  currentTotalBytes: 250_000_000_000,
  lowSpaceWarningThresholdBytes: 25_000_000_000,
  alreadyBelowLowSpaceWarning: false,
  netDailyFreeChangeBytes: -2_147_483_648,
  daysToLowSpaceWarning: 3.4,
  estimatedLowSpaceAt: "2026-12-09T06:00:00.000Z",
  daysToFullDepletion: 15.0,
  estimatedDepletionAt: "2026-12-20T21:00:00.000Z",
  confidence: "high",
  observationsInEpochCount: 96,
  populatedBucketsCount: 28,
  requiredBucketsCount: 3,
  historySpanSecs: 7 * 86_400,
  minRequiredSpanSecs: 86_400,
  maxGapSecs: 900,
  hasLargeGap: false,
  latestObservationAgeSecs: 60,
  isLatestObservationStale: false,
  capacityChangedAt: null,
  previousTotalBytes: null,
  evaluatedAt: "2026-12-05T21:00:00.000Z",
  headline: "Estimated ~15 days until full at current pace",
  explanation:
    "Trend estimated via 6-hour bucketed Theil–Sen regression over 7.0 days (28 buckets) of measured Windows free space. Independent of pending cleanup actions.",
};

describe("cleanupStore", () => {
  it("keeps candidates unchecked by default, moves approved items, reconciles free space, and handles restore conflicts without overwriting", async () => {
    const volId = "vol:{c-clean}";
    const qItems: QuarantineItemRecord[] = [];
    let latestBatch: CleanupBatchReport | null = null;

    const buildOverview = (): CleanupOverviewSnapshot => ({
      selectedVolumeId: volId,
      suggestedUserTempPath: "C:\\Users\\Alice\\AppData\\Local\\Temp",
      staleBuildDays: 14,
      quarantineVault: {
        rootPath:
          "C:\\Users\\Alice\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
        isCustom: false,
        volumeId: volId,
        mountPoint: "C:\\",
        freeBytes: 32_212_254_720,
        activeItemsCount: qItems.filter((q) => q.state === "quarantined").length,
        activeQuarantinedBytes: qItems
          .filter((q) => q.state === "quarantined")
          .reduce((acc, q) => acc + q.allocatedBytes, 0),
      },
      scopes: [
        {
          scopeId: "scope-1",
          volumeId: volId,
          rootPath: "C:\\Projects\\demo",
          label: "demo",
          enabled: true,
          isAvailable: true,
          addedAt: "2026-12-05T20:00:00.000Z",
          lastPreviewedAt: null,
        },
      ],
      quarantineItems: [...qItems],
      latestBatch,
      latestDeleteReport: null,
      startupRecoveryNotice: null,
      runway: SAMPLE_RUNWAY,
    });

    const mockApi: CleanupService = {
      getCleanupOverview: async () => buildOverview(),
      getVolumeRunway: async () => SAMPLE_RUNWAY,
      pickCleanupFolder: async () => "C:\\Projects\\demo",
      addCleanupScope: async () => buildOverview(),
      setCleanupScopeEnabled: async () => buildOverview(),
      removeCleanupScope: async () => buildOverview(),
      setCleanupQuarantineLocation: async () => buildOverview(),
      setCleanupStaleBuildDays: async () => buildOverview(),
      previewCleanupCandidates: async (): Promise<CleanupPreviewSummary> => ({
        previewId: "prev-1",
        generatedAt: "2026-12-05T21:00:00.000Z",
        mode: "folder_scopes",
        outcome: "completed",
        targetVolumeId: volId,
        targetMountPoint: "C:\\",
        volumeFreeBytesAtScan: 32_212_254_720,
        coverageExplanation: "Previewed 1 enabled folder location.",
        staleBuildDays: 14,
        tempStaleHours: 24,
        scannedScopesCount: 1,
        candidates: [
          {
            candidateId: "cand-temp",
            volumeId: volId,
            scopeId: "scope-1",
            scopeLabel: "demo",
            path: "C:\\Projects\\demo\\Temp\\tmp8a12.tmp",
            name: "tmp8a12.tmp",
            entryKind: "file",
            category: "temporary_file",
            safetyLevel: "safe_temp",
            ruleId: "win32_temp_file_name",
            reason:
              "Win32 GetTempFileName file (tmp*.tmp) in demo Temp · last modified 8 days ago",
            logicalBytes: 1024 * 1024,
            allocatedBytes: 1024 * 1024,
            filesCount: 1,
            lastModifiedAt: "2026-11-27T21:00:00.000Z",
            ageSecs: 8 * 86_400,
            hasSharedHardlinks: false,
            canPermanentDelete: true,
          },
        ],
        totalAllocatedBytes: 1024 * 1024,
        totalLogicalBytes: 1024 * 1024,
        skippedReparseCount: 1,
        skippedAccessDeniedCount: 0,
        skippedInUseOrCloudCount: 0,
        skippedHardlinkCount: 0,
        skippedProtectedCount: 0,
        skippedSamples: [],
        wasCancelled: false,
      }),
      scanDriveCleanupCandidates: async (): Promise<CleanupPreviewSummary> => ({
        previewId: "dscan-1",
        generatedAt: "2026-12-06T21:00:00.000Z",
        mode: "drive_scan",
        outcome: "completed",
        targetVolumeId: volId,
        targetMountPoint: "C:\\",
        volumeFreeBytesAtScan: 32_212_254_720,
        coverageExplanation:
          "Checked known temp locations C:\\Users\\Alice\\AppData\\Local\\Temp on C:\\.",
        staleBuildDays: 14,
        tempStaleHours: 24,
        scannedScopesCount: 1,
        candidates: [
          {
            candidateId: "dcand-1",
            volumeId: volId,
            scopeId: "drive-scan:c",
            scopeLabel: "Windows User Temp",
            path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\MSI9f1a.tmp",
            name: "MSI9f1a.tmp",
            entryKind: "file",
            category: "temporary_file",
            safetyLevel: "safe_temp",
            ruleId: "windows_installer_temp",
            reason:
              "Windows Installer temp file (MSI*.tmp) in Windows User Temp · last modified 10 days ago",
            logicalBytes: 16 * 1024 * 1024,
            allocatedBytes: 16 * 1024 * 1024,
            filesCount: 1,
            lastModifiedAt: "2026-11-26T21:00:00.000Z",
            ageSecs: 10 * 86_400,
            hasSharedHardlinks: false,
            canPermanentDelete: true,
          },
          {
            candidateId: "dcand-2",
            volumeId: volId,
            scopeId: "drive-scan:c",
            scopeLabel: "Windows User Temp",
            path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\~DF4b10.tmp",
            name: "~DF4b10.tmp",
            entryKind: "file",
            category: "temporary_file",
            safetyLevel: "safe_temp",
            ruleId: "windows_ole_scratch_temp",
            reason:
              "Windows OLE scratch file (~DF*.tmp) in Windows User Temp · last modified 3 days ago",
            logicalBytes: 4 * 1024 * 1024,
            allocatedBytes: 4 * 1024 * 1024,
            filesCount: 1,
            lastModifiedAt: "2026-12-03T21:00:00.000Z",
            ageSecs: 3 * 86_400,
            hasSharedHardlinks: false,
            canPermanentDelete: true,
          },
        ],
        totalAllocatedBytes: 20 * 1024 * 1024,
        totalLogicalBytes: 20 * 1024 * 1024,
        skippedReparseCount: 1,
        skippedAccessDeniedCount: 0,
        skippedInUseOrCloudCount: 1,
        skippedHardlinkCount: 1,
        skippedProtectedCount: 4,
        skippedSamples: [],
        wasCancelled: false,
      }),
      cancelCleanupOperation: async () => true,
      prepareCleanupConfirmation: async (
        previewId,
        operation,
        candidateIds,
      ): Promise<CleanupConfirmationSummary> => ({
        confirmationId: `cconf-${operation}-${previewId}`,
        previewId,
        volumeId: volId,
        operation,
        approvedCandidateIds: [...candidateIds],
        totalAllocatedBytes: 1024 * 1024,
        expiresInSecs: 300,
      }),
      revokeCleanupConfirmations: async () => 0,
      executeCleanupDelete: async (confirmationId, previewId, candidateIds) => {
        expect(confirmationId).toBe("cconf-permanent_delete-dscan-1");
        expect(previewId).toBe("dscan-1");
        expect(candidateIds).toEqual(["dcand-1", "dcand-2"]);
        return {
          deletionId: "del-1",
          volumeId: volId,
          driveDisplayName: "Local Disk (C:)",
          mountPoint: "C:\\",
          startedAt: "2026-12-06T21:01:00.000Z",
          finishedAt: "2026-12-06T21:01:01.000Z",
          status: "partial",
          requestedFilesCount: 2,
          deletedFilesCount: 1,
          skippedFilesCount: 1,
          deletedLogicalBytes: 16 * 1024 * 1024,
          deletedAllocatedBytes: 16 * 1024 * 1024,
          volumeFreeBytesBefore: 32_212_254_720,
          volumeFreeBytesAfter: 32_228_507_648,
          volumeFreeDeltaBytes: 16_252_928,
          freeSpaceExplanation:
            "Permanently deleted 1 verified regular file(s) with an estimated on-disk size of 16.00 MB. Windows reported a +15.50 MB change in volume free space immediately afterward.",
          itemOutcomes: [
            {
              candidateId: "dcand-1",
              name: "MSI9f1a.tmp",
              path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\MSI9f1a.tmp",
              deleted: true,
              logicalBytes: 16 * 1024 * 1024,
              allocatedBytes: 16 * 1024 * 1024,
              skipReason: null,
              message: "Permanently deleted via verified exclusive file handle.",
            },
            {
              candidateId: "dcand-2",
              name: "~DF4b10.tmp",
              path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\~DF4b10.tmp",
              deleted: false,
              logicalBytes: 0,
              allocatedBytes: 0,
              skipReason: "changed_since_preview",
              message: "File identity, size, or timestamps changed after the cleanup scan.",
            },
          ],
        };
      },
      executeCleanupMove: async (confirmationId, _previewId, candidateIds) => {
        expect(confirmationId).toBe("cconf-quarantine_move-prev-1");
        expect(candidateIds).toEqual(["cand-temp"]);
        const qRec: QuarantineItemRecord = {
          itemId: "qitem-1",
          batchId: "batch-1",
          sourceVolumeId: volId,
          originalPath: "C:\\Projects\\demo\\old.tmp",
          mountPointAtMove: "C:\\",
          entryKind: "file",
          category: "temporary_file",
          ruleId: "explicit_temp_extension",
          reason: "Temporary `.tmp` file, unmodified for 8 days.",
          logicalBytes: 1024 * 1024,
          allocatedBytes: 1024 * 1024,
          quarantineVolumeId: volId,
          quarantineSlotPath:
            "C:\\Users\\Alice\\AppData\\Local\\com.gravity.storagedetective\\quarantine\\batch-1\\qitem-1",
          quarantinePayloadPath:
            "C:\\Users\\Alice\\AppData\\Local\\com.gravity.storagedetective\\quarantine\\batch-1\\qitem-1\\payload",
          state: "quarantined",
          payloadPresentOnDisk: true,
          movedAt: "2026-12-05T21:01:00.000Z",
          restoredAt: null,
          restoredToPath: null,
          lastError: null,
        };
        qItems.push(qRec);
        latestBatch = {
          batchId: "batch-1",
          sourceVolumeId: volId,
          quarantineVolumeId: volId,
          quarantineRootPath:
            "C:\\Users\\Alice\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
          sameVolumeMove: true,
          startedAt: "2026-12-05T21:01:00.000Z",
          finishedAt: "2026-12-05T21:01:01.000Z",
          status: "completed",
          requestedItemsCount: 1,
          movedItemsCount: 1,
          skippedItemsCount: 0,
          movedLogicalBytes: 1024 * 1024,
          movedAllocatedBytes: 1024 * 1024,
          sourceFreeBytesBefore: 32_212_254_720,
          sourceFreeBytesAfter: 32_212_254_720,
          sourceFreeDeltaBytes: 0,
          quarantineFreeBytesBefore: 32_212_254_720,
          quarantineFreeBytesAfter: 32_212_254_720,
          freeSpaceExplanation:
            "Moved 1.00 MB into the Quarantine Vault on the same drive.",
          itemOutcomes: [
            {
              candidateId: "cand-temp",
              path: "C:\\Projects\\demo\\old.tmp",
              moved: true,
              quarantineItemId: "qitem-1",
              allocatedBytes: 1024 * 1024,
              skipReason: null,
              message: "Moved safely to Quarantine Vault.",
            },
          ],
        };
        return latestBatch;
      },
      restoreQuarantineItem: async (
        itemId,
        resolution,
      ): Promise<RestoreItemResponse> => {
        const idx = qItems.findIndex((q) => q.itemId === itemId);
        const existing = qItems[idx]!;
        if (resolution.strategy === "original_path") {
          return {
            restored: false,
            itemId,
            restoredToPath: null,
            conflict: "destination_already_exists",
            conflictTargetPath: existing.originalPath,
            suggestedSuffixPath:
              "C:\\Projects\\demo\\old.gravity-restored-20261205.tmp",
            message: "A file already exists at 'C:\\Projects\\demo\\old.tmp'.",
            updatedItem: existing,
          };
        }
        const updated: QuarantineItemRecord = {
          ...existing,
          state: "restored",
          payloadPresentOnDisk: false,
          restoredAt: "2026-12-05T21:02:00.000Z",
          restoredToPath:
            "C:\\Projects\\demo\\old.gravity-restored-20261205.tmp",
        };
        qItems[idx] = updated;
        return {
          restored: true,
          itemId,
          restoredToPath: updated.restoredToPath,
          conflict: null,
          conflictTargetPath: null,
          suggestedSuffixPath: null,
          message: `Restored safely to '${updated.restoredToPath}'.`,
          updatedItem: updated,
        };
      },
      inspectManualDeleteTargets: async (volumeId, paths) => ({
        sessionId: "mdel-mock-1",
        volumeId,
        driveDisplayName: "Local Disk (C:)",
        mountPoint: "C:\\",
        targets: paths.map((p, idx) => ({
          targetId: `mtarget-${idx + 1}`,
          name: p.split("\\").pop() ?? p,
          path: p,
          logicalBytes: 4096,
          allocatedBytes: 4096,
          canRemove: true,
          isCurrentlyInUse: false,
          hasMultipleHardlinks: false,
          blockReason: null,
          blockMessage: null,
          installedGame: null,
        })),
        removableCount: paths.length,
        blockedCount: 0,
        totalEstimatedBytes: paths.length * 4096,
        hasInstalledGameFiles: false,
        affectedGames: [],
      }),
      executeManualDelete: async () => {
        throw new Error("Unexpected executeManualDelete call in cleanupStore test");
      },
    };

    const store = createCleanupStore(mockApi);
    await store.getState().loadOverview(volId);
    expect(store.getState().overview?.runway?.daysToFullDepletion).toBe(15);

    await store.getState().runPreview(volId);
    // Candidates start unchecked by default!
    expect(Object.keys(store.getState().selectedCandidateIds)).toHaveLength(0);

    store.getState().selectSafeTempCandidates();
    expect(store.getState().selectedCandidateIds).toEqual({ "cand-temp": true });

    // Unconfirmed execution must be a safe no-op
    expect(await store.getState().executeApprovedMove(volId)).toBeNull();

    await store.getState().openCleanupConfirmation("quarantine_move", volId);
    const batch = await store.getState().executeApprovedMove(volId);
    expect(batch?.movedItemsCount).toBe(1);
    expect(batch?.sourceFreeDeltaBytes).toBe(0);
    // Runway stays identical after move!
    expect(store.getState().overview?.runway?.daysToFullDepletion).toBe(15);

    const qItem = store.getState().overview!.quarantineItems[0]!;
    const conflict = await store
      .getState()
      .restoreItem(qItem, { strategy: "original_path" }, volId);
    expect(conflict?.restored).toBe(false);
    expect(store.getState().pendingRestoreConflict?.response.conflict).toBe(
      "destination_already_exists",
    );

    const resolved = await store
      .getState()
      .restoreItem(qItem, { strategy: "rename_with_suffix" }, volId);
    expect(resolved?.restored).toBe(true);
    expect(store.getState().pendingRestoreConflict).toBeNull();
    expect(store.getState().overview?.quarantineItems[0]?.state).toBe(
      "restored",
    );

    // Run drive-wide cleanup scan -> resets selections to empty, then permanently delete selected files
    await store.getState().runDriveScan(volId);
    expect(store.getState().preview?.mode).toBe("drive_scan");
    expect(Object.keys(store.getState().selectedCandidateIds)).toHaveLength(0);

    store.getState().toggleCandidateSelection("dcand-1");
    store.getState().toggleCandidateSelection("dcand-2");
    expect(await store.getState().executeApprovedDelete(volId)).toBeNull();
    await store.getState().openCleanupConfirmation("permanent_delete", volId);
    const delReport = await store.getState().executeApprovedDelete(volId);
    expect(delReport?.deletedFilesCount).toBe(1);
    expect(delReport?.skippedFilesCount).toBe(1);
    expect(delReport?.deletedAllocatedBytes).toBe(16 * 1024 * 1024);
    expect(delReport?.volumeFreeDeltaBytes).toBe(16_252_928);
    // Deleted file removed from remaining candidates while skipped file remains visible
    expect(
      store.getState().preview?.candidates.map((c) => c.candidateId),
    ).toEqual(["dcand-2"]);
  });

  it("isolates cleanup previews per volume, prevents late responses from showing under another drive, and preserves the last valid result if cancelled", async () => {
    const volC = "vol:{c-orbit}";
    const volD = "vol:{d-orbit}";
    let callCount = 0;
    let resolveSlowC!: (res: CleanupPreviewSummary) => void;

    const makeSummary = (
      id: string,
      targetVolumeId: string,
      wasCancelled: boolean,
      hasCandidates: boolean,
    ): CleanupPreviewSummary => ({
      previewId: id,
      generatedAt: "2026-12-14T10:00:00.000Z",
      mode: "drive_scan",
      outcome: wasCancelled ? "cancelled" : "completed",
      targetVolumeId,
      targetMountPoint: targetVolumeId === volC ? "C:\\" : "D:\\",
      volumeFreeBytesAtScan: 40_000_000_000,
      coverageExplanation: "Checked known temp folders.",
      staleBuildDays: 14,
      tempStaleHours: 24,
      scannedScopesCount: 1,
      candidates: hasCandidates
        ? [
            {
              candidateId: `cand-${id}`,
              volumeId: targetVolumeId,
              scopeId: "drive-scan",
              scopeLabel: "Windows User Temp",
              path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\MSI1234.tmp",
              name: "MSI1234.tmp",
              entryKind: "file",
              category: "temporary_file",
              safetyLevel: "safe_temp",
              ruleId: "windows_installer_temp",
              reason:
                "Windows Installer temp file (MSI*.tmp) in Windows User Temp · last modified 4 days ago",
              logicalBytes: 8 * 1024 * 1024,
              allocatedBytes: 8 * 1024 * 1024,
              filesCount: 1,
              lastModifiedAt: "2026-12-10T10:00:00.000Z",
              ageSecs: 4 * 86_400,
              hasSharedHardlinks: false,
              canPermanentDelete: true,
            },
          ]
        : [],
      totalAllocatedBytes: hasCandidates ? 8 * 1024 * 1024 : 0,
      totalLogicalBytes: hasCandidates ? 8 * 1024 * 1024 : 0,
      skippedReparseCount: 0,
      skippedAccessDeniedCount: 0,
      skippedInUseOrCloudCount: 0,
      skippedHardlinkCount: 0,
      skippedProtectedCount: 0,
      skippedSamples: [],
      wasCancelled,
    });

    const mockApi: CleanupService = {
      getCleanupOverview: async () => {
        throw new Error("unused");
      },
      getVolumeRunway: async () => SAMPLE_RUNWAY,
      pickCleanupFolder: async () => null,
      addCleanupScope: async () => {
        throw new Error("unused");
      },
      setCleanupScopeEnabled: async () => {
        throw new Error("unused");
      },
      removeCleanupScope: async () => {
        throw new Error("unused");
      },
      setCleanupQuarantineLocation: async () => {
        throw new Error("unused");
      },
      setCleanupStaleBuildDays: async () => {
        throw new Error("unused");
      },
      previewCleanupCandidates: async () => {
        throw new Error("unused");
      },
      scanDriveCleanupCandidates: (targetVol) => {
        callCount += 1;
        if (callCount === 1) {
          return Promise.resolve(makeSummary("c-valid-1", targetVol, false, true));
        }
        if (callCount === 2) {
          // Cancelled scan with 0 results -> must preserve c-valid-1!
          return Promise.resolve(makeSummary("c-cancel-empty", targetVol, true, false));
        }
        // Slow scan on C: while user switches to D:
        return new Promise<CleanupPreviewSummary>((res) => {
          resolveSlowC = res;
        });
      },
      cancelCleanupOperation: async () => true,
      prepareCleanupConfirmation: async () => {
        throw new Error("unused");
      },
      executeCleanupDelete: async () => {
        throw new Error("unused");
      },
      executeCleanupMove: async () => {
        throw new Error("unused");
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
    };

    const store = createCleanupStore(mockApi);

    // 1. Initial valid scan on C:
    await store.getState().runDriveScan(volC);
    expect(store.getState().preview?.previewId).toBe("c-valid-1");
    expect(store.getState().previewByVolume[volC]?.previewId).toBe("c-valid-1");

    // 2. Cancelled empty scan on C: -> preserves c-valid-1!
    await store.getState().runDriveScan(volC);
    expect(store.getState().preview?.previewId).toBe("c-valid-1");
    expect(store.getState().previewByVolume[volC]?.previewId).toBe("c-valid-1");

    // 3. Start slow scan on C:, switch active volume to D: BEFORE C: finishes
    const pendingSlow = store.getState().runDriveScan(volC);
    store.getState().syncActiveVolumePreview(volD);
    expect(store.getState().preview).toBeNull();

    resolveSlowC(makeSummary("c-late-2", volC, false, true));
    await pendingSlow;

    // Late C: response must NOT overwrite active D: preview (which remains null),
    // while C:'s cached previewByVolume is updated cleanly when switching back to C:!
    expect(store.getState().preview).toBeNull();
    expect(store.getState().previewByVolume[volC]?.previewId).toBe("c-late-2");

    store.getState().syncActiveVolumePreview(volC);
    expect(store.getState().preview?.previewId).toBe("c-late-2");
  });

  it("revokes backend Cleanup confirmations on cancel, selection edits, drive switches, scope changes, scan invalidation, and late prepare responses while keeping cached previews browsable", async () => {
    const volC = "vol:{c-rc3}";
    const volD = "vol:{d-rc3}";
    let nextConfNum = 1;
    const activeConfs = new Set<string>();
    const revokedCalls: Array<{
      confirmationId?: string | null;
      previewId?: string | null;
      volumeId?: string | null;
    }> = [];
    const revokedPreviewCalls: Array<{
      previewId?: string | null;
      volumeId?: string | null;
    }> = [];
    let holdNextPrepare = false;
    let resolveHeldPrepare!: (res: CleanupConfirmationSummary) => void;

    const overviewC: CleanupOverviewSnapshot = {
      selectedVolumeId: volC,
      suggestedUserTempPath: "C:\\Users\\Alice\\AppData\\Local\\Temp",
      staleBuildDays: 14,
      quarantineVault: {
        rootPath:
          "C:\\Users\\Alice\\AppData\\Local\\com.gravity.storagedetective\\quarantine",
        isCustom: false,
        volumeId: volC,
        mountPoint: "C:\\",
        freeBytes: 40_000_000_000,
        activeItemsCount: 0,
        activeQuarantinedBytes: 0,
      },
      scopes: [
        {
          scopeId: "scope-c-1",
          volumeId: volC,
          rootPath: "C:\\Projects\\demo",
          label: "demo",
          enabled: true,
          isAvailable: true,
          addedAt: "2026-12-15T10:00:00.000Z",
          lastPreviewedAt: null,
        },
      ],
      quarantineItems: [],
      latestBatch: null,
      latestDeleteReport: null,
      startupRecoveryNotice: null,
      runway: SAMPLE_RUNWAY,
    };

    const mockApi: CleanupService = {
      getCleanupOverview: async () => overviewC,
      getVolumeRunway: async () => SAMPLE_RUNWAY,
      pickCleanupFolder: async () => null,
      addCleanupScope: async () => overviewC,
      setCleanupScopeEnabled: async () => overviewC,
      removeCleanupScope: async () => overviewC,
      setCleanupQuarantineLocation: async () => overviewC,
      setCleanupStaleBuildDays: async () => overviewC,
      previewCleanupCandidates: async () => {
        throw new Error("unused");
      },
      scanDriveCleanupCandidates: async (targetVol) => ({
        previewId: `dscan-${targetVol}`,
        generatedAt: "2026-12-15T12:00:00.000Z",
        mode: "drive_scan",
        outcome: "completed",
        targetVolumeId: targetVol,
        targetMountPoint: targetVol === volC ? "C:\\" : "D:\\",
        volumeFreeBytesAtScan: 40_000_000_000,
        coverageExplanation: "Checked known temp folders.",
        staleBuildDays: 14,
        tempStaleHours: 24,
        scannedScopesCount: 1,
        candidates: [
          {
            candidateId: "rc3-cand-1",
            volumeId: targetVol,
            scopeId: "drive-scan",
            scopeLabel: "Windows User Temp",
            path: "C:\\Users\\Alice\\AppData\\Local\\Temp\\MSI9001.tmp",
            name: "MSI9001.tmp",
            entryKind: "file",
            category: "temporary_file",
            safetyLevel: "safe_temp",
            ruleId: "windows_installer_temp",
            reason:
              "Windows Installer temp file (MSI*.tmp) · last modified 4 days ago",
            logicalBytes: 4 * 1024 * 1024,
            allocatedBytes: 4 * 1024 * 1024,
            filesCount: 1,
            lastModifiedAt: "2026-12-11T12:00:00.000Z",
            ageSecs: 4 * 86_400,
            hasSharedHardlinks: false,
            canPermanentDelete: true,
          },
        ],
        totalAllocatedBytes: 4 * 1024 * 1024,
        totalLogicalBytes: 4 * 1024 * 1024,
        skippedReparseCount: 0,
        skippedAccessDeniedCount: 0,
        skippedInUseOrCloudCount: 0,
        skippedHardlinkCount: 0,
        skippedProtectedCount: 0,
        skippedSamples: [],
        wasCancelled: false,
      }),
      cancelCleanupOperation: async () => true,
      prepareCleanupConfirmation: (previewId, operation, candidateIds) => {
        if (holdNextPrepare) {
          holdNextPrepare = false;
          return new Promise<CleanupConfirmationSummary>((resolve) => {
            resolveHeldPrepare = (summary) => {
              if (summary.confirmationId) {
                activeConfs.add(summary.confirmationId);
              }
              resolve(summary);
            };
          });
        }
        const cid = `cconf-rc3-${nextConfNum++}`;
        activeConfs.add(cid);
        return Promise.resolve({
          confirmationId: cid,
          previewId,
          volumeId: volC,
          operation,
          approvedCandidateIds: [...candidateIds],
          totalAllocatedBytes: 4 * 1024 * 1024,
          expiresInSecs: 300,
        });
      },
      revokeCleanupConfirmations: async (params) => {
        revokedCalls.push(params ?? {});
        if (params?.confirmationId) {
          activeConfs.delete(params.confirmationId);
          return 1;
        }
        const had = activeConfs.size;
        activeConfs.clear();
        return had;
      },
      revokeCleanupPreviewSession: async (params) => {
        revokedPreviewCalls.push(params ?? {});
        activeConfs.clear();
        return true;
      },
      executeCleanupDelete: async () => {
        throw new Error("must not execute after revocation");
      },
      executeCleanupMove: async () => {
        throw new Error("must not execute after revocation");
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
    };

    const store = createCleanupStore(mockApi);
    store.getState().syncActiveVolumePreview(volC);
    await store.getState().runDriveScan(volC);
    store.getState().toggleCandidateSelection("rc3-cand-1");

    // 1. Explicit cancel revokes backend confirmation
    await store.getState().openCleanupConfirmation("quarantine_move", volC);
    expect(store.getState().activeConfirmation?.confirmationId).toBe(
      "cconf-rc3-1",
    );
    expect(activeConfs.size).toBe(1);
    store.getState().cancelCleanupConfirmation(volC);
    expect(store.getState().activeConfirmation).toBeNull();
    expect(activeConfs.size).toBe(0);
    expect(await store.getState().executeApprovedMove(volC)).toBeNull();

    // 2. Selection change revokes backend confirmation
    await store.getState().openCleanupConfirmation("permanent_delete", volC);
    expect(activeConfs.size).toBe(1);
    store.getState().clearCandidateSelection();
    expect(activeConfs.size).toBe(0);
    expect(store.getState().activeConfirmation).toBeNull();

    // 3. Drive switch revokes confirmation while keeping C:'s cached read-only preview browsable
    store.getState().toggleCandidateSelection("rc3-cand-1");
    await store.getState().openCleanupConfirmation("permanent_delete", volC);
    expect(activeConfs.size).toBe(1);
    store.getState().syncActiveVolumePreview(volD);
    expect(activeConfs.size).toBe(0);
    expect(store.getState().activeModalKind).toBeNull();
    store.getState().syncActiveVolumePreview(volC);
    expect(store.getState().preview?.previewId).toBe(`dscan-${volC}`);
    expect(store.getState().selectedCandidateIds).toEqual({});

    // 4. Late prepare response arriving AFTER user cancels is immediately revoked and never reopens modal
    store.getState().toggleCandidateSelection("rc3-cand-1");
    holdNextPrepare = true;
    const pendingPrepare = store
      .getState()
      .openCleanupConfirmation("permanent_delete", volC);
    expect(store.getState().isPreparingConfirmation).toBe(true);
    store.getState().cancelCleanupConfirmation(volC);
    resolveHeldPrepare({
      confirmationId: "cconf-rc3-late",
      previewId: `dscan-${volC}`,
      volumeId: volC,
      operation: "permanent_delete",
      approvedCandidateIds: ["rc3-cand-1"],
      totalAllocatedBytes: 4 * 1024 * 1024,
      expiresInSecs: 300,
    });
    await pendingPrepare;
    expect(store.getState().activeConfirmation).toBeNull();
    expect(store.getState().activeModalKind).toBeNull();
    expect(activeConfs.has("cconf-rc3-late")).toBe(false);
    expect(revokedCalls.some((c) => c.confirmationId === "cconf-rc3-late")).toBe(
      true,
    );

    // 5. Scope toggle & general scan invalidation revoke preview sessions as well
    await store.getState().toggleScopeEnabled("scope-c-1", false, volC);
    expect(revokedPreviewCalls.length).toBeGreaterThanOrEqual(1);
    store.getState().invalidateCleanupPreviewForScan(volC);
    expect(store.getState().preview).toBeNull();
  });
});
