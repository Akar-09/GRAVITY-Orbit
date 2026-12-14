import type { ScanProgressEvent, ScanSummary } from "../../types/scan";
import { invokeCommand, isTauriRuntime } from "./client";

export const SCAN_PROGRESS_EVENT = "scan://progress";

export type UnsubscribeFn = () => void;

export interface ScansService {
  startVolumeScan(volumeId: string): Promise<ScanProgressEvent>;
  cancelVolumeScan(scanId: string): Promise<ScanProgressEvent>;
  getActiveScan(): Promise<ScanProgressEvent | null>;
  getLatestScanSummary(volumeId: string): Promise<ScanSummary | null>;
  subscribeScanProgress(
    handler: (event: ScanProgressEvent) => void,
  ): Promise<UnsubscribeFn>;
}

export const tauriScansApi: ScansService = {
  startVolumeScan(volumeId: string): Promise<ScanProgressEvent> {
    return invokeCommand<ScanProgressEvent>("start_volume_scan", { volumeId });
  },

  cancelVolumeScan(scanId: string): Promise<ScanProgressEvent> {
    return invokeCommand<ScanProgressEvent>("cancel_volume_scan", { scanId });
  },

  getActiveScan(): Promise<ScanProgressEvent | null> {
    return invokeCommand<ScanProgressEvent | null>("get_active_scan");
  },

  getLatestScanSummary(volumeId: string): Promise<ScanSummary | null> {
    return invokeCommand<ScanSummary | null>("get_latest_scan_summary", {
      volumeId,
    });
  },

  async subscribeScanProgress(
    handler: (event: ScanProgressEvent) => void,
  ): Promise<UnsubscribeFn> {
    if (!isTauriRuntime()) {
      return () => {};
    }
    const { listen } = await import("@tauri-apps/api/event");
    const unlisten = await listen<ScanProgressEvent>(
      SCAN_PROGRESS_EVENT,
      (evt) => {
        handler(evt.payload);
      },
    );
    return unlisten;
  },
};
