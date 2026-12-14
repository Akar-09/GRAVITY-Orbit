import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type MonitoringService,
  tauriMonitoringApi,
} from "../../services/ipc/monitoringApi";
import type { GravityIpcError } from "../../types/ipc";
import type {
  MonitoringStatusSnapshot,
  OpenVolumeEventPayload,
} from "../../types/monitoring";

export interface MonitoringStoreState {
  status: MonitoringStatusSnapshot | null;
  isLoading: boolean;
  isMutating: boolean;
  isSamplingNow: boolean;
  error: GravityIpcError | null;
  statusBanner: string | null;
  reqSeq: number;

  loadMonitoringStatus: () => Promise<void>;
  setVolumeMonitoring: (volumeId: string, enabled: boolean) => Promise<void>;
  setMonitoringPaused: (paused: boolean) => Promise<void>;
  sampleNow: () => Promise<void>;
  acknowledgeAlert: (options?: {
    alertId?: string | null | undefined;
    volumeId?: string | null | undefined;
  }) => Promise<void>;
  quitApplication: () => Promise<void>;
  initMonitoringEvents: (callbacks?: {
    onSampleCompleted?: (() => void) | undefined;
    onOpenVolumeRequested?:
      | ((payload: OpenVolumeEventPayload) => void)
      | undefined;
  }) => Promise<() => void>;
}

export const INITIAL_MONITORING_STATUS: MonitoringStatusSnapshot = {
  anyEnabled: false,
  enabledCount: 0,
  monitoringPaused: false,
  trayAvailable: true,
  intervalSecs: 900,
  dropWindowSecs: 3600,
  suddenDropThresholdBytes: 5 * 1024 * 1024 * 1024,
  alertCooldownSecs: 3600,
  desktopNotificationsEnabled: true,
  closeToTrayWhenMonitoring: true,
  nextCheckAt: null,
  monitoredVolumes: [],
  recentAlerts: [],
  unacknowledgedAlertCount: 0,
};

export function createMonitoringStore(
  api: MonitoringService = tauriMonitoringApi,
): UseBoundStore<StoreApi<MonitoringStoreState>> {
  return create<MonitoringStoreState>((set, get) => ({
    status: null,
    isLoading: false,
    isMutating: false,
    isSamplingNow: false,
    error: null,
    statusBanner: null,
    reqSeq: 0,

    loadMonitoringStatus: async () => {
      const nextSeq = get().reqSeq + 1;
      set((prev) => ({
        reqSeq: nextSeq,
        isLoading: prev.status === null,
        error: null,
      }));
      try {
        const snapshot = await api.getMonitoringStatus();
        if (get().reqSeq === nextSeq) {
          set({
            status: snapshot,
            isLoading: false,
            error: null,
          });
        }
      } catch (err: unknown) {
        if (get().reqSeq === nextSeq) {
          set({
            isLoading: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    setVolumeMonitoring: async (volumeId, enabled) => {
      const nextSeq = get().reqSeq + 1;
      set({
        reqSeq: nextSeq,
        isMutating: true,
        error: null,
        statusBanner: null,
      });
      try {
        const snapshot = await api.setVolumeMonitoring(volumeId, enabled);
        if (get().reqSeq === nextSeq) {
          const target = snapshot.monitoredVolumes.find(
            (v) => v.volumeId === volumeId,
          );
          const label = target?.displayName ?? volumeId;
          set({
            status: snapshot,
            isMutating: false,
            error: null,
            statusBanner: enabled
              ? `Background capacity monitoring enabled for ${label}.`
              : `Background monitoring turned off for ${label}.`,
          });
        }
      } catch (err: unknown) {
        if (get().reqSeq === nextSeq) {
          set({
            isMutating: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    setMonitoringPaused: async (paused) => {
      const nextSeq = get().reqSeq + 1;
      set({
        reqSeq: nextSeq,
        isMutating: true,
        error: null,
        statusBanner: null,
      });
      try {
        const snapshot = await api.setMonitoringPaused(paused);
        if (get().reqSeq === nextSeq) {
          set({
            status: snapshot,
            isMutating: false,
            error: null,
            statusBanner: paused
              ? "Background monitoring paused."
              : "Background monitoring resumed.",
          });
        }
      } catch (err: unknown) {
        if (get().reqSeq === nextSeq) {
          set({
            isMutating: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    sampleNow: async () => {
      const nextSeq = get().reqSeq + 1;
      set({
        reqSeq: nextSeq,
        isSamplingNow: true,
        error: null,
        statusBanner: null,
      });
      try {
        const snapshot = await api.runMonitoringSampleNow();
        if (get().reqSeq === nextSeq) {
          set({
            status: snapshot,
            isSamplingNow: false,
            error: null,
            statusBanner:
              snapshot.enabledCount > 0
                ? "Recorded fresh capacity check for monitored drives."
                : null,
          });
        }
      } catch (err: unknown) {
        if (get().reqSeq === nextSeq) {
          set({
            isSamplingNow: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    acknowledgeAlert: async (options) => {
      const nextSeq = get().reqSeq + 1;
      set({
        reqSeq: nextSeq,
        isMutating: true,
        error: null,
      });
      try {
        const snapshot = await api.acknowledgeStorageAlert(options);
        if (get().reqSeq === nextSeq) {
          set({
            status: snapshot,
            isMutating: false,
            error: null,
          });
        }
      } catch (err: unknown) {
        if (get().reqSeq === nextSeq) {
          set({
            isMutating: false,
            error: normalizeIpcError(err),
          });
        }
      }
    },

    quitApplication: async () => {
      await api.quitApplication();
    },

    initMonitoringEvents: async (callbacks) => {
      return api.subscribeMonitoringEvents({
        onStatusUpdated: (snapshot) => {
          const prevCheckedKey = (get().status?.monitoredVolumes ?? [])
            .map((v) => `${v.volumeId}:${v.lastCheckedAt ?? ""}`)
            .join("|");
          const nextCheckedKey = snapshot.monitoredVolumes
            .map((v) => `${v.volumeId}:${v.lastCheckedAt ?? ""}`)
            .join("|");

          set({
            status: snapshot,
            isLoading: false,
          });
          if (nextCheckedKey !== prevCheckedKey) {
            callbacks?.onSampleCompleted?.();
          }
        },
        onOpenVolumeRequested: callbacks?.onOpenVolumeRequested,
      });
    },
  }));
}

export const useMonitoringStore = createMonitoringStore();
