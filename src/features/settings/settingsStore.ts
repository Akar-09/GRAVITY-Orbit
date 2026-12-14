import { create, type StoreApi, type UseBoundStore } from "zustand";
import { normalizeIpcError } from "../../services/ipc/client";
import {
  type SettingsService,
  tauriSettingsApi,
} from "../../services/ipc/settingsApi";
import type { GravityIpcError } from "../../types/ipc";
import {
  type AppInfo,
  DEFAULT_USER_SETTINGS,
  type UserSettings,
} from "../../types/settings";

export interface SettingsState {
  settings: UserSettings;
  appInfo: AppInfo | null;
  isLoaded: boolean;
  isSaving: boolean;
  saveSeq: number;
  error: GravityIpcError | null;
  statusBanner: string | null;
  initializeSettings: () => Promise<void>;
  updateSettingsPatch: (patch: Partial<UserSettings>) => Promise<void>;
  toggleSidebarCollapsed: () => Promise<void>;
  restoreDefaults: () => Promise<void>;
  clearStatusBanner: () => void;
}

export function createSettingsStore(
  api: SettingsService = tauriSettingsApi,
): UseBoundStore<StoreApi<SettingsState>> {
  return create<SettingsState>((set, get) => ({
    settings: DEFAULT_USER_SETTINGS,
    appInfo: null,
    isLoaded: false,
    isSaving: false,
    saveSeq: 0,
    error: null,
    statusBanner: null,

    initializeSettings: async () => {
      const startSeq = get().saveSeq;
      try {
        const [loadedSettings, loadedInfo] = await Promise.all([
          api.getSettings(),
          api.getAppInfo().catch(() => null),
        ]);
        if (get().saveSeq !== startSeq || get().isSaving) {
          if (loadedInfo !== null) {
            set({ appInfo: loadedInfo, isLoaded: true });
          }
          return;
        }
        set({
          settings: { ...loadedSettings, telemetryEnabled: false },
          appInfo: loadedInfo,
          isLoaded: true,
          error: null,
        });
      } catch (err: unknown) {
        if (get().saveSeq !== startSeq) {
          return;
        }
        set({
          isLoaded: true,
          error: normalizeIpcError(err, "DATABASE_ERROR"),
        });
      }
    },

    updateSettingsPatch: async (patch) => {
      const previous = get().settings;
      const nextSaveSeq = get().saveSeq + 1;
      const optimistic: UserSettings = {
        ...previous,
        ...patch,
        telemetryEnabled: false,
      };
      set({
        settings: optimistic,
        isSaving: true,
        saveSeq: nextSaveSeq,
        error: null,
        statusBanner: null,
      });

      try {
        const persisted = await api.updateSettings(optimistic);
        if (get().saveSeq !== nextSaveSeq) {
          return;
        }
        set({
          settings: { ...persisted, telemetryEnabled: false },
          isSaving: false,
          statusBanner: "Preferences saved locally.",
        });
      } catch (err: unknown) {
        if (get().saveSeq !== nextSaveSeq) {
          return;
        }
        set({
          settings: previous,
          isSaving: false,
          error: normalizeIpcError(err, "DATABASE_ERROR"),
        });
      }
    },

    toggleSidebarCollapsed: async () => {
      const next = !get().settings.sidebarCollapsed;
      await get().updateSettingsPatch({ sidebarCollapsed: next });
    },

    restoreDefaults: async () => {
      const nextSaveSeq = get().saveSeq + 1;
      set({
        isSaving: true,
        saveSeq: nextSaveSeq,
        error: null,
        statusBanner: null,
      });
      try {
        const defaults = await api.resetSettings();
        if (get().saveSeq !== nextSaveSeq) {
          return;
        }
        set({
          settings: { ...defaults, telemetryEnabled: false },
          isSaving: false,
          statusBanner: "Default preferences restored.",
        });
      } catch (err: unknown) {
        if (get().saveSeq !== nextSaveSeq) {
          return;
        }
        set({
          isSaving: false,
          error: normalizeIpcError(err, "DATABASE_ERROR"),
        });
      }
    },

    clearStatusBanner: () => set({ statusBanner: null }),
  }));
}

export const useSettingsStore = createSettingsStore();
