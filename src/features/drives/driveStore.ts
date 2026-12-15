import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import { type DrivesService, tauriDrivesApi } from "../../services/ipc/drivesApi";
import { isPrimarySystemVolume } from "../../services/platform/platform";
import type {
  HistoryRange,
  VolumeInfo,
  VolumeObservation,
} from "../../types/drive";
import type { GravityIpcError } from "../../types/ipc";

export interface DriveStoreState {
  volumes: VolumeInfo[];
  selectedVolumeId: string | null;
  selectedVolume: VolumeInfo | null;
  historyRange: HistoryRange;
  observations: VolumeObservation[];
  isInitialLoading: boolean;
  isRefreshing: boolean;
  isSwitchingVolume: boolean;
  isLoadingHistory: boolean;
  error: GravityIpcError | null;
  volumeDetailError: GravityIpcError | null;
  requestSeq: number;
  refreshSeq: number;
  historySeq: number;

  loadVolumes: (options?: { silent?: boolean }) => Promise<void>;
  selectVolume: (volumeId: string) => Promise<void>;
  setHistoryRange: (range: HistoryRange) => Promise<void>;
  refreshActiveVolume: () => Promise<void>;
}

function pickInitialVolume(
  volumes: readonly VolumeInfo[],
  currentSelectedId: string | null,
): VolumeInfo | null {
  if (volumes.length === 0) {
    return null;
  }
  if (currentSelectedId !== null) {
    const existing = volumes.find((v) => v.volumeId === currentSelectedId);
    if (existing) {
      return existing;
    }
  }
  const primaryRoot = volumes.find(
    (v) => isPrimarySystemVolume(v) && v.status === "ready",
  );
  if (primaryRoot) {
    return primaryRoot;
  }
  const firstReady = volumes.find((v) => v.status === "ready");
  return firstReady ?? volumes[0] ?? null;
}

export function createDriveStore(
  api: DrivesService = tauriDrivesApi,
): UseBoundStore<StoreApi<DriveStoreState>> {
  return create<DriveStoreState>((set, get) => ({
    volumes: [],
    selectedVolumeId: null,
    selectedVolume: null,
    historyRange: "7d",
    observations: [],
    isInitialLoading: true,
    isRefreshing: false,
    isSwitchingVolume: false,
    isLoadingHistory: false,
    error: null,
    volumeDetailError: null,
    requestSeq: 0,
    refreshSeq: 0,
    historySeq: 0,

    loadVolumes: async (options) => {
      const silent = options?.silent ?? false;
      const nextSeq = get().requestSeq + 1;
      const nextRefreshSeq = get().refreshSeq + 1;
      const nextHistSeq = get().historySeq + 1;

      set((state) => ({
        requestSeq: nextSeq,
        refreshSeq: nextRefreshSeq,
        historySeq: nextHistSeq,
        isInitialLoading: !silent && state.volumes.length === 0,
        isRefreshing: silent || state.volumes.length > 0,
        error: null,
        volumeDetailError: null,
      }));

      try {
        const discovered = await api.listVolumes();

        // If user clicked a specific drive while listVolumes was in flight, update the
        // volume list and clear the refresh spinner without clobbering their selection.
        if (get().requestSeq !== nextSeq) {
          if (get().refreshSeq === nextRefreshSeq) {
            set({
              volumes: discovered,
              isInitialLoading: false,
              isRefreshing: false,
            });
          }
          return;
        }

        const chosen = pickInitialVolume(discovered, get().selectedVolumeId);
        const chosenId = chosen?.volumeId ?? null;

        set({
          volumes: discovered,
          selectedVolumeId: chosenId,
          selectedVolume: chosen,
          observations: [],
          isInitialLoading: false,
          isRefreshing: false,
          isSwitchingVolume: false,
          isLoadingHistory: chosenId !== null,
          error: null,
        });

        if (chosenId !== null) {
          const range = get().historyRange;
          try {
            const obs = await api.getVolumeObservations(chosenId, range);
            if (get().historySeq === nextHistSeq && get().selectedVolumeId === chosenId) {
              set({ observations: obs, isLoadingHistory: false });
            }
          } catch {
            if (get().historySeq === nextHistSeq) {
              set({ observations: [], isLoadingHistory: false });
            }
          }
        }
      } catch (err: unknown) {
        if (get().refreshSeq === nextRefreshSeq) {
          set({
            isInitialLoading: false,
            isRefreshing: false,
          });
        }
        if (get().requestSeq !== nextSeq) {
          return;
        }
        set({
          isSwitchingVolume: false,
          isLoadingHistory: false,
          error: normalizeIpcError(err, "DRIVE_QUERY_FAILED"),
        });
      }
    },

    selectVolume: async (volumeId: string) => {
      const state = get();
      const nextSeq = state.requestSeq + 1;
      const nextHistSeq = state.historySeq + 1;
      const cached = state.volumes.find((v) => v.volumeId === volumeId) ?? null;
      const activeRange = state.historyRange;

      set({
        selectedVolumeId: volumeId,
        selectedVolume: cached,
        observations: [],
        isSwitchingVolume: true,
        isLoadingHistory: true,
        volumeDetailError: null,
        requestSeq: nextSeq,
        historySeq: nextHistSeq,
      });

      const detailPromise = api.getVolumeDetail(volumeId);
      const historyPromise = api
        .getVolumeObservations(volumeId, activeRange)
        .catch(() => [] as VolumeObservation[]);

      try {
        const freshDetail = await detailPromise;
        // Out-of-order guard: discard response if user already switched to another drive
        if (get().requestSeq !== nextSeq || get().selectedVolumeId !== volumeId) {
          return;
        }

        set((current) => ({
          selectedVolume: freshDetail,
          volumes: current.volumes.some((v) => v.volumeId === freshDetail.volumeId)
            ? current.volumes.map((v) =>
                v.volumeId === freshDetail.volumeId ? freshDetail : v,
              )
            : [...current.volumes, freshDetail],
          isSwitchingVolume: false,
          volumeDetailError: null,
        }));
      } catch (err: unknown) {
        if (get().requestSeq !== nextSeq || get().selectedVolumeId !== volumeId) {
          return;
        }
        set({
          isSwitchingVolume: false,
          volumeDetailError: normalizeIpcError(err, "VOLUME_NOT_FOUND"),
        });
      }

      const obs = await historyPromise;
      if (get().historySeq === nextHistSeq && get().selectedVolumeId === volumeId) {
        set({
          observations: obs,
          isLoadingHistory: false,
        });
      }
    },

    setHistoryRange: async (range: HistoryRange) => {
      const volumeId = get().selectedVolumeId;
      const nextHistSeq = get().historySeq + 1;
      set({
        historyRange: range,
        historySeq: nextHistSeq,
        isLoadingHistory: volumeId !== null,
      });

      if (volumeId === null) {
        return;
      }

      try {
        const obs = await api.getVolumeObservations(volumeId, range);
        if (get().historySeq === nextHistSeq && get().selectedVolumeId === volumeId) {
          set({ observations: obs, isLoadingHistory: false });
        }
      } catch {
        if (get().historySeq === nextHistSeq) {
          set({ observations: [], isLoadingHistory: false });
        }
      }
    },

    refreshActiveVolume: async () => {
      await get().loadVolumes({ silent: true });
    },
  }));
}

export const useDriveStore = createDriveStore();
