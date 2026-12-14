import { describe, expect, it } from "vitest";
import type { SettingsService } from "../../services/ipc/settingsApi";
import { DEFAULT_USER_SETTINGS, type UserSettings } from "../../types/settings";
import { createSettingsStore } from "./settingsStore";

describe("settingsStore", () => {
  it("persists updates, enforces telemetry off, and restores defaults", async () => {
    let persisted: UserSettings = { ...DEFAULT_USER_SETTINGS };

    const mockApi: SettingsService = {
      getSettings: async () => persisted,
      updateSettings: async (next) => {
        persisted = { ...next, telemetryEnabled: false };
        return persisted;
      },
      resetSettings: async () => {
        persisted = { ...DEFAULT_USER_SETTINGS };
        return persisted;
      },
      getAppInfo: async () => ({
        appName: "GRAVITY — Intelligent Storage Detective",
        tagline: "Every gigabyte has a story.",
        version: "0.1.0",
        phase: "Phase 01",
        databasePath: "C:\\AppData\\gravity.db",
        logDirectory: "C:\\AppData\\logs",
        schemaVersion: 1,
        osPlatform: "windows",
        telemetryEnabled: false,
      }),
    };

    const store = createSettingsStore(mockApi);
    await store.getState().initializeSettings();
    expect(store.getState().isLoaded).toBe(true);
    expect(store.getState().settings.unitSystem).toBe("windows_binary");

    await store.getState().updateSettingsPatch({
      appearance: "light",
      unitSystem: "iec_binary",
      sidebarCollapsed: true,
    });
    expect(store.getState().settings.appearance).toBe("light");
    expect(store.getState().settings.unitSystem).toBe("iec_binary");
    expect(store.getState().settings.sidebarCollapsed).toBe(true);
    expect(store.getState().settings.telemetryEnabled).toBe(false);

    await store.getState().restoreDefaults();
    expect(store.getState().settings).toEqual(DEFAULT_USER_SETTINGS);
    expect(store.getState().settings.appearance).toBe("dark");
  });
});
