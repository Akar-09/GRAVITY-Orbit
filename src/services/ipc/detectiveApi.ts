import type {
  DetectiveFolderInspectorRequest,
  DetectiveFolderInspectorResponse,
  SaveSnapshotRequest,
  SnapshotComparisonOverview,
  SnapshotListResponse,
} from "../../types/detective";
import { invokeCommand } from "./client";

export interface DetectiveService {
  listVolumeSnapshots(volumeId: string): Promise<SnapshotListResponse>;
  saveScanSnapshot(request: SaveSnapshotRequest): Promise<SnapshotListResponse>;
  setBaselineSnapshot(
    volumeId: string,
    snapshotId: string,
  ): Promise<SnapshotListResponse>;
  deleteScanSnapshot(
    volumeId: string,
    snapshotId: string,
  ): Promise<SnapshotListResponse>;
  compareVolumeSnapshots(
    volumeId: string,
    fromSnapshotId: string,
    toSnapshotId: string,
  ): Promise<SnapshotComparisonOverview>;
  inspectSnapshotDiffFolder(
    request: DetectiveFolderInspectorRequest,
  ): Promise<DetectiveFolderInspectorResponse>;
}

export const tauriDetectiveApi: DetectiveService = {
  listVolumeSnapshots(volumeId: string): Promise<SnapshotListResponse> {
    return invokeCommand<SnapshotListResponse>("list_volume_snapshots", {
      volumeId,
    });
  },
  saveScanSnapshot(request: SaveSnapshotRequest): Promise<SnapshotListResponse> {
    return invokeCommand<SnapshotListResponse>("save_scan_snapshot", {
      request,
    });
  },
  setBaselineSnapshot(
    volumeId: string,
    snapshotId: string,
  ): Promise<SnapshotListResponse> {
    return invokeCommand<SnapshotListResponse>("set_baseline_snapshot", {
      volumeId,
      snapshotId,
    });
  },
  deleteScanSnapshot(
    volumeId: string,
    snapshotId: string,
  ): Promise<SnapshotListResponse> {
    return invokeCommand<SnapshotListResponse>("delete_scan_snapshot", {
      volumeId,
      snapshotId,
    });
  },
  compareVolumeSnapshots(
    volumeId: string,
    fromSnapshotId: string,
    toSnapshotId: string,
  ): Promise<SnapshotComparisonOverview> {
    return invokeCommand<SnapshotComparisonOverview>(
      "compare_volume_snapshots",
      {
        volumeId,
        fromSnapshotId,
        toSnapshotId,
      },
    );
  },
  inspectSnapshotDiffFolder(
    request: DetectiveFolderInspectorRequest,
  ): Promise<DetectiveFolderInspectorResponse> {
    return invokeCommand<DetectiveFolderInspectorResponse>(
      "inspect_snapshot_diff_folder",
      {
        request,
      },
    );
  },
};
