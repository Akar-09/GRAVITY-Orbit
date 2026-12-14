import { describe, expect, it } from "vitest";
import { downsampleObservationsForChart } from "../../components/charts/FreeSpaceHistoryChart";
import type { MonitoringService } from "../../services/ipc/monitoringApi";
import type { VolumeObservation } from "../../types/drive";
import type { MonitoringStatusSnapshot } from "../../types/monitoring";
import {
  createMonitoringStore,
  INITIAL_MONITORING_STATUS,
} from "./monitoringStore";

describe("monitoringStore & 30-day chart downsampling", () => {
  it("toggles per-drive monitoring, pauses/resumes, samples now, and acknowledges alerts", async () => {
    const volC = "vol:{c-mon-1}";
    let currentSnapshot: MonitoringStatusSnapshot = {
      ...INITIAL_MONITORING_STATUS,
      monitoredVolumes: [
        {
          volumeId: volC,
          enabled: false,
          displayName: "Local Disk (C:)",
          mountPoint: "C:\\",
          driveLetter: "C",
          isRemovable: false,
          isStableId: true,
          status: "disabled",
          lastCheckedAt: null,
          lastFreeBytes: 60_000_000_000,
          lastTotalBytes: 250_000_000_000,
          lastError: null,
          lastAlertAt: null,
          cooldownUntil: null,
        },
      ],
    };

    const mockApi: MonitoringService = {
      getMonitoringStatus: async () => currentSnapshot,
      setVolumeMonitoring: async (volumeId, enabled) => {
        currentSnapshot = {
          ...currentSnapshot,
          anyEnabled: enabled,
          enabledCount: enabled ? 1 : 0,
          monitoredVolumes: currentSnapshot.monitoredVolumes.map((v) =>
            v.volumeId === volumeId
              ? {
                  ...v,
                  enabled,
                  status: enabled ? "active" : "disabled",
                  lastCheckedAt: enabled ? "2026-12-05T19:00:00.000Z" : null,
                }
              : v,
          ),
        };
        return currentSnapshot;
      },
      setMonitoringPaused: async (paused) => {
        currentSnapshot = {
          ...currentSnapshot,
          monitoringPaused: paused,
          monitoredVolumes: currentSnapshot.monitoredVolumes.map((v) =>
            v.enabled ? { ...v, status: paused ? "paused" : "active" } : v,
          ),
        };
        return currentSnapshot;
      },
      runMonitoringSampleNow: async () => {
        currentSnapshot = {
          ...currentSnapshot,
          recentAlerts: [
            {
              alertId: "alert-1",
              volumeId: volC,
              driveDisplayName: "Local Disk (C:)",
              mountPointAtAlert: "C:\\",
              detectedAt: "2026-12-05T19:15:00.000Z",
              windowStartedAt: "2026-12-05T19:00:00.000Z",
              windowDurationSecs: 900,
              previousFreeBytes: 60_000_000_000,
              currentFreeBytes: 50_000_000_000,
              droppedBytes: 10_000_000_000,
              totalBytesAtAlert: 250_000_000_000,
              thresholdBytes: 5_368_709_120,
              acknowledged: false,
            },
          ],
          unacknowledgedAlertCount: 1,
        };
        return currentSnapshot;
      },
      acknowledgeStorageAlert: async () => {
        currentSnapshot = {
          ...currentSnapshot,
          recentAlerts: currentSnapshot.recentAlerts.map((a) => ({
            ...a,
            acknowledged: true,
          })),
          unacknowledgedAlertCount: 0,
        };
        return currentSnapshot;
      },
      quitApplication: async () => {},
      subscribeMonitoringEvents: async () => () => {},
    };

    const store = createMonitoringStore(mockApi);
    await store.getState().loadMonitoringStatus();
    expect(store.getState().status?.anyEnabled).toBe(false);

    await store.getState().setVolumeMonitoring(volC, true);
    expect(store.getState().status?.anyEnabled).toBe(true);
    expect(store.getState().status?.monitoredVolumes[0]?.status).toBe("active");

    await store.getState().setMonitoringPaused(true);
    expect(store.getState().status?.monitoringPaused).toBe(true);
    expect(store.getState().status?.monitoredVolumes[0]?.status).toBe("paused");

    await store.getState().setMonitoringPaused(false);
    await store.getState().sampleNow();
    expect(store.getState().status?.unacknowledgedAlertCount).toBe(1);

    await store.getState().acknowledgeAlert({ alertId: "alert-1" });
    expect(store.getState().status?.unacknowledgedAlertCount).toBe(0);
  });

  it("downsamples 2,880 30-day observations while preserving endpoints and sudden-drop minima", () => {
    const startMs = Date.parse("2026-11-05T00:00:00.000Z");
    const raw: VolumeObservation[] = Array.from({ length: 2880 }, (_, idx) => {
      // Inject a sharp sudden drop at index 1440 (20 GiB free)
      const freeBytes = idx === 1440 ? 20_000_000_000 : 80_000_000_000 - idx * 1024;
      return {
        id: idx + 1,
        volumeId: "vol:{c-30d}",
        observedAt: new Date(startMs + idx * 900_000).toISOString(),
        totalBytes: 250_000_000_000,
        usedBytes: 250_000_000_000 - freeBytes,
        freeBytes,
        availableFreeBytes: freeBytes,
        source: "scheduled_monitor",
      };
    });

    const sampled = downsampleObservationsForChart(raw, 360);
    expect(sampled.length).toBeLessThanOrEqual(360);
    expect(sampled[0]?.id).toBe(1);
    expect(sampled[sampled.length - 1]?.id).toBe(2880);
    expect(sampled.some((o) => o.freeBytes === 20_000_000_000)).toBe(true);
  });
});
