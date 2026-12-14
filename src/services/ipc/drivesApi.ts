import type { HistoryRange, VolumeInfo, VolumeObservation } from "../../types/drive";
import { invokeCommand } from "./client";

export interface DrivesService {
  listVolumes(): Promise<VolumeInfo[]>;
  getVolumeDetail(volumeId: string): Promise<VolumeInfo>;
  getVolumeObservations(volumeId: string, range: HistoryRange): Promise<VolumeObservation[]>;
}

export const tauriDrivesApi: DrivesService = {
  listVolumes(): Promise<VolumeInfo[]> {
    return invokeCommand<VolumeInfo[]>("list_volumes");
  },

  getVolumeDetail(volumeId: string): Promise<VolumeInfo> {
    return invokeCommand<VolumeInfo>("get_volume_detail", { volumeId });
  },

  getVolumeObservations(
    volumeId: string,
    range: HistoryRange,
  ): Promise<VolumeObservation[]> {
    return invokeCommand<VolumeObservation[]>("get_volume_observations", {
      volumeId,
      range,
    });
  },
};
