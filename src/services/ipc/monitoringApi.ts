import { invokeCommand, isTauriRuntime } from "./client";
import type {
  MonitoringStatusSnapshot,
  OpenVolumeEventPayload,
  StorageDropAlert,
} from "../../types/monitoring";

export interface MonitoringEventHandlers {
  readonly onStatusUpdated: (snapshot: MonitoringStatusSnapshot) => void;
  readonly onAlertFired?: ((alert: StorageDropAlert) => void) | undefined;
  readonly onOpenVolumeRequested?:
    | ((payload: OpenVolumeEventPayload) => void)
    | undefined;
}

export interface MonitoringService {
  getMonitoringStatus(): Promise<MonitoringStatusSnapshot>;
  setVolumeMonitoring(
    volumeId: string,
    enabled: boolean,
  ): Promise<MonitoringStatusSnapshot>;
  setMonitoringPaused(paused: boolean): Promise<MonitoringStatusSnapshot>;
  runMonitoringSampleNow(): Promise<MonitoringStatusSnapshot>;
  acknowledgeStorageAlert(options?: {
    alertId?: string | null | undefined;
    volumeId?: string | null | undefined;
  }): Promise<MonitoringStatusSnapshot>;
  quitApplication(): Promise<void>;
  subscribeMonitoringEvents(
    handlers: MonitoringEventHandlers,
  ): Promise<() => void>;
}

export const tauriMonitoringApi: MonitoringService = {
  getMonitoringStatus: () =>
    invokeCommand<MonitoringStatusSnapshot>("get_monitoring_status"),

  setVolumeMonitoring: (volumeId: string, enabled: boolean) =>
    invokeCommand<MonitoringStatusSnapshot>("set_volume_monitoring", {
      volumeId,
      enabled,
    }),

  setMonitoringPaused: (paused: boolean) =>
    invokeCommand<MonitoringStatusSnapshot>("set_monitoring_paused", {
      paused,
    }),

  runMonitoringSampleNow: () =>
    invokeCommand<MonitoringStatusSnapshot>("run_monitoring_sample_now"),

  acknowledgeStorageAlert: (options) =>
    invokeCommand<MonitoringStatusSnapshot>("acknowledge_storage_alert", {
      alertId: options?.alertId ?? null,
      volumeId: options?.volumeId ?? null,
    }),

  quitApplication: () => invokeCommand<void>("quit_application"),

  subscribeMonitoringEvents: async (handlers) => {
    if (!isTauriRuntime()) {
      return () => {};
    }
    const { listen } = await import("@tauri-apps/api/event");
    const unlisteners: Array<() => void> = [];

    unlisteners.push(
      await listen<MonitoringStatusSnapshot>("monitor://updated", (ev) => {
        handlers.onStatusUpdated(ev.payload);
      }),
    );

    if (handlers.onAlertFired) {
      const cb = handlers.onAlertFired;
      unlisteners.push(
        await listen<StorageDropAlert>("monitor://alert", (ev) => {
          cb(ev.payload);
        }),
      );
    }

    if (handlers.onOpenVolumeRequested) {
      const cb = handlers.onOpenVolumeRequested;
      unlisteners.push(
        await listen<OpenVolumeEventPayload>("monitor://open-volume", (ev) => {
          cb(ev.payload);
        }),
      );
    }

    return () => {
      for (const unlisten of unlisteners) {
        unlisten();
      }
    };
  },
};
