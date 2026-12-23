import { invokeCommand } from "./client";
import type {
  CompleteUninstallMeasurementRequest,
  InstalledAppsDiscoveryResponse,
  UninstallTrackingSession,
} from "../../types/installedApps";

export interface InstalledAppsService {
  listInstalledApps(): Promise<InstalledAppsDiscoveryResponse>;
  getActiveUninstallSession(): Promise<UninstallTrackingSession | null>;
  startUninstallHandoff(appId: string): Promise<UninstallTrackingSession>;
  retryUninstallHandoff(sessionId: string): Promise<UninstallTrackingSession>;
  bindUninstallRescan(
    sessionId: string,
    scanId: string,
  ): Promise<UninstallTrackingSession>;
  completeUninstallMeasurement(
    request: CompleteUninstallMeasurementRequest,
  ): Promise<UninstallTrackingSession>;
  cancelUninstallSession(sessionId: string): Promise<UninstallTrackingSession>;
}

export const tauriInstalledAppsApi: InstalledAppsService = {
  listInstalledApps: () =>
    invokeCommand<InstalledAppsDiscoveryResponse>("list_installed_apps"),
  getActiveUninstallSession: () =>
    invokeCommand<UninstallTrackingSession | null>(
      "get_active_uninstall_session",
    ),
  startUninstallHandoff: (appId) =>
    invokeCommand<UninstallTrackingSession>("start_uninstall_handoff", {
      request: { appId },
    }),
  retryUninstallHandoff: (sessionId) =>
    invokeCommand<UninstallTrackingSession>("retry_uninstall_handoff", {
      request: { sessionId },
    }),
  bindUninstallRescan: (sessionId, scanId) =>
    invokeCommand<UninstallTrackingSession>("bind_uninstall_rescan", {
      request: { sessionId, scanId },
    }),
  completeUninstallMeasurement: (request) =>
    invokeCommand<UninstallTrackingSession>("complete_uninstall_measurement", {
      request: {
        sessionId: request.sessionId,
        rescanScanId: request.rescanScanId ?? null,
        scanOutcome: request.scanOutcome ?? null,
        scanErrorMessage: request.scanErrorMessage ?? null,
      },
    }),
  cancelUninstallSession: (sessionId) =>
    invokeCommand<UninstallTrackingSession>("cancel_uninstall_session", {
      request: { sessionId },
    }),
};
