import type { AppInfo, UserSettings } from "../../types/settings";
import { invokeCommand } from "./client";

export interface SettingsService {
  getSettings(): Promise<UserSettings>;
  updateSettings(settings: UserSettings): Promise<UserSettings>;
  resetSettings(): Promise<UserSettings>;
  getAppInfo(): Promise<AppInfo>;
}

export const tauriSettingsApi: SettingsService = {
  getSettings(): Promise<UserSettings> {
    return invokeCommand<UserSettings>("get_settings");
  },

  updateSettings(settings: UserSettings): Promise<UserSettings> {
    return invokeCommand<UserSettings>("update_settings", { settings });
  },

  resetSettings(): Promise<UserSettings> {
    return invokeCommand<UserSettings>("reset_settings");
  },

  getAppInfo(): Promise<AppInfo> {
    return invokeCommand<AppInfo>("get_app_info");
  },
};
