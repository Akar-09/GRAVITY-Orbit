import { describe, expect, it } from "vitest";
import type { DrivesService } from "../../services/ipc/drivesApi";
import type { VolumeInfo, VolumeObservation } from "../../types/drive";
import { createDriveStore } from "./driveStore";

function makeReadyVolume(
  volumeId: string,
  letter: string,
  label: string,
  totalBytes: number,
  freeBytes: number,
): VolumeInfo {
  const usedBytes = totalBytes - freeBytes;
  return {
    volumeId,
    stableIdKind: "volume_guid",
    isStableId: true,
    driveLetter: letter,
    mountPoint: `${letter}:\\`,
    label,
    displayName: `${label} (${letter}:)`,
    fileSystem: "NTFS",
    driveType: "fixed",
    isRemovable: false,
    status: "ready",
    capacity: {
      totalBytes,
      usedBytes,
      freeBytes,
      availableFreeBytes: freeBytes,
      percentUsed: Number(((usedBytes / totalBytes) * 100).toFixed(2)),
      hasQuotaRestriction: false,
    },
    callerAvailableFreeBytes: freeBytes,
    unavailableReason: null,
    statusMessage: null,
    observedAt: "2026-12-04T00:00:00Z",
  };
}

function createDeferred<T>() {
  let resolve!: (val: T) => void;
  let reject!: (err: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

describe("driveStore", () => {
  it("keeps selected drive and metrics synchronized when responses arrive out of order", async () => {
    const volC = makeReadyVolume("vol:{c}", "C", "System", 250_000_000_000, 50_000_000_000);
    const volD = makeReadyVolume("vol:{d}", "D", "Data", 500_000_000_000, 300_000_000_000);
    const volE = makeReadyVolume("vol:{e}", "E", "Media", 1_000_000_000_000, 800_000_000_000);

    const deferredD = createDeferred<VolumeInfo>();
    const deferredE = createDeferred<VolumeInfo>();

    const mockApi: DrivesService = {
      listVolumes: async () => [volC, volD, volE],
      getVolumeDetail: (id: string) => {
        if (id === volD.volumeId) return deferredD.promise;
        if (id === volE.volumeId) return deferredE.promise;
        return Promise.resolve(volC);
      },
      getVolumeObservations: async () => [] as VolumeObservation[],
    };

    const store = createDriveStore(mockApi);
    await store.getState().loadVolumes();
    expect(store.getState().selectedVolumeId).toBe("vol:{c}");

    // User clicks D:, then rapidly switches to E: before D: finishes responding
    const pendingSelectD = store.getState().selectVolume(volD.volumeId);
    const pendingSelectE = store.getState().selectVolume(volE.volumeId);

    // E: resolves first
    const updatedE: VolumeInfo = {
      ...volE,
      capacity: {
        ...volE.capacity!,
        freeBytes: 790_000_000_000,
      },
    };
    deferredE.resolve(updatedE);
    await pendingSelectE;

    expect(store.getState().selectedVolumeId).toBe(volE.volumeId);
    expect(store.getState().selectedVolume?.capacity?.freeBytes).toBe(790_000_000_000);

    // Stale D: response arrives late — must NOT overwrite E:!
    deferredD.resolve(volD);
    await pendingSelectD;

    expect(store.getState().selectedVolumeId).toBe(volE.volumeId);
    expect(store.getState().selectedVolume?.driveLetter).toBe("E");
    expect(store.getState().selectedVolume?.capacity?.freeBytes).toBe(790_000_000_000);
  });

  it("clears isRefreshing when selectVolume interleaves with an in-flight refresh", async () => {
    const volC = makeReadyVolume("vol:{c}", "C", "System", 250_000_000_000, 50_000_000_000);
    const volD = makeReadyVolume("vol:{d}", "D", "Data", 500_000_000_000, 300_000_000_000);

    let isSecondRefresh = false;
    const deferredList = createDeferred<VolumeInfo[]>();

    const mockApi: DrivesService = {
      listVolumes: () => {
        if (!isSecondRefresh) {
          isSecondRefresh = true;
          return Promise.resolve([volC, volD]);
        }
        return deferredList.promise;
      },
      getVolumeDetail: async (id) => (id === volD.volumeId ? volD : volC),
      getVolumeObservations: async () => [],
    };

    const store = createDriveStore(mockApi);
    await store.getState().loadVolumes();

    // Start background refresh (sets isRefreshing = true)
    const refreshPromise = store.getState().refreshActiveVolume();
    expect(store.getState().isRefreshing).toBe(true);

    // User clicks D: before refresh finishes
    await store.getState().selectVolume(volD.volumeId);
    expect(store.getState().selectedVolumeId).toBe(volD.volumeId);

    // Refresh resolves afterward — must clear isRefreshing without clobbering D:
    deferredList.resolve([volC, volD]);
    await refreshPromise;

    expect(store.getState().isRefreshing).toBe(false);
    expect(store.getState().selectedVolumeId).toBe(volD.volumeId);
  });

  it("captures structured errors when volume enumeration fails", async () => {
    const failingApi: DrivesService = {
      listVolumes: async () => {
        throw {
          code: "DRIVE_QUERY_FAILED",
          message: "Simulated Win32 failure",
          recoverable: true,
          details: "Win32 error 21",
        };
      },
      getVolumeDetail: async () => {
        throw new Error("unreachable");
      },
      getVolumeObservations: async () => [],
    };

    const store = createDriveStore(failingApi);
    await store.getState().loadVolumes();

    expect(store.getState().error?.code).toBe("DRIVE_QUERY_FAILED");
    expect(store.getState().error?.message).toBe("Simulated Win32 failure");
    expect(store.getState().isInitialLoading).toBe(false);
  });
});
