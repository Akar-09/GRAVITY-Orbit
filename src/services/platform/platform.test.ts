import { describe, expect, it } from "vitest";
import { normalizeWinPathKey } from "../../features/cleanup/manualDeleteStore";
import { useDriveStore } from "../../features/drives/driveStore";
import { useSettingsStore } from "../../features/settings/settingsStore";
import type { VolumeInfo } from "../../types/drive";
import type { AppInfo } from "../../types/settings";
import {
  extractFirstRelativeSegment,
  isPrimarySystemVolume,
  joinPlatformPath,
  normalizePlatformPathKey,
  parentPlatformFolderPath,
  resolvePlatformProfile,
} from "./platform";

function makeVolume(partial: Partial<VolumeInfo>): VolumeInfo {
  return {
    volumeId: partial.volumeId ?? "linux-uuid:root",
    stableIdKind: partial.stableIdKind ?? "volume_guid",
    isStableId: partial.isStableId ?? true,
    driveLetter: partial.driveLetter ?? null,
    mountPoint: partial.mountPoint ?? "/",
    label: partial.label ?? "Root",
    displayName: partial.displayName ?? "Root (/)",
    fileSystem: partial.fileSystem ?? "ext4",
    driveType: partial.driveType ?? "fixed",
    isRemovable: partial.isRemovable ?? false,
    status: partial.status ?? "ready",
    capacity: partial.capacity ?? null,
    callerAvailableFreeBytes: partial.callerAvailableFreeBytes ?? null,
    unavailableReason: partial.unavailableReason ?? null,
    statusMessage: partial.statusMessage ?? null,
    observedAt: partial.observedAt ?? "2026-12-15T12:00:00Z",
    containerId: partial.containerId ?? null,
    capacityNote: partial.capacityNote ?? null,
    isCaseSensitive: partial.isCaseSensitive ?? null,
  };
}

describe("cross-platform path and UI profile helpers", () => {
  it("joins POSIX and Windows paths using native separators without mangling root '/'", () => {
    expect(joinPlatformPath("/", "home/alice/Videos")).toBe(
      "/home/alice/Videos",
    );
    expect(joinPlatformPath("/", "")).toBe("/");
    expect(joinPlatformPath("/Volumes/Media/", "Clips/intro.mov")).toBe(
      "/Volumes/Media/Clips/intro.mov",
    );
    expect(joinPlatformPath("C:\\", "Users\\Alice\\video.mp4")).toBe(
      "C:\\Users\\Alice\\video.mp4",
    );
  });

  it("preserves exact case on Linux while case-folding macOS and Windows path keys", () => {
    expect(normalizePlatformPathKey("/", true)).toBe("/");
    expect(normalizePlatformPathKey("///", true)).toBe("/");
    expect(
      normalizePlatformPathKey("/home/alice/Videos/Archive.tar", true),
    ).not.toBe(
      normalizePlatformPathKey("/home/alice/Videos/archive.tar", true),
    );
    expect(
      normalizePlatformPathKey("/Users/Alice/Movies/Clip.mov", false),
    ).toBe("/users/alice/movies/clip.mov");
    expect(
      normalizePlatformPathKey("\\\\?\\C:\\Users\\Alice\\Video.mp4", false),
    ).toBe("c:\\users\\alice\\video.mp4");
  });

  it("computes parent folder paths and relative root segments across POSIX and Windows", () => {
    expect(parentPlatformFolderPath("/")).toBeNull();
    expect(parentPlatformFolderPath("/swapfile")).toBeNull();
    expect(parentPlatformFolderPath("/home/alice/Videos/demo.mkv")).toBe(
      "/home/alice/Videos",
    );
    expect(parentPlatformFolderPath("C:\\pagefile.sys")).toBeNull();
    expect(parentPlatformFolderPath("D:\\Media\\render.mp4")).toBe("D:\\Media");

    expect(extractFirstRelativeSegment("home/alice/Downloads")).toBe("home");
    expect(extractFirstRelativeSegment("/Users/alice/Movies")).toBe("Users");
    expect(extractFirstRelativeSegment("XboxGames\\Halo\\content")).toBe(
      "XboxGames",
    );
  });

  it("identifies '/' on Linux/macOS and 'C:\\' on Windows as the primary system volume", () => {
    expect(isPrimarySystemVolume(makeVolume({ mountPoint: "/" }))).toBe(true);
    expect(
      isPrimarySystemVolume(makeVolume({ mountPoint: "/Volumes/External" })),
    ).toBe(false);
    expect(
      isPrimarySystemVolume(
        makeVolume({ driveLetter: "C", mountPoint: "C:\\" }),
      ),
    ).toBe(true);
    expect(
      isPrimarySystemVolume(
        makeVolume({ driveLetter: "D", mountPoint: "D:\\" }),
      ),
    ).toBe(false);
  });

  it("resolves truthful fail-closed read-only profiles for Linux and macOS and verified mode for Windows", () => {
    const linuxInfo: AppInfo = {
      appName: "GRAVITY — Intelligent Storage Detective",
      tagline: "Every gigabyte has a story.",
      version: "1.3.0",
      phase: "v1.3.0 — GRAVITY Orbit (Cross-Platform)",
      databasePath: "/home/alice/.local/share/com.gravity.storagedetective/gravity.db",
      logDirectory: "/home/alice/.local/share/com.gravity.storagedetective/logs",
      schemaVersion: 10,
      telemetryEnabled: false,
      osPlatform: "linux",
    };
    const linuxProfile = resolvePlatformProfile(linuxInfo);
    expect(linuxProfile.osFamily).toBe("linux");
    expect(linuxProfile.revealActionLabel).toBe("Show in File Manager");
    expect(linuxProfile.defaultCaseSensitivePaths).toBe(true);
    expect(linuxProfile.supportsVerifiedManualDelete).toBe(false);
    expect(linuxProfile.supportsVerifiedCleanupDelete).toBe(false);
    expect(linuxProfile.supportsVerifiedQuarantine).toBe(false);

    const macInfo: AppInfo = {
      ...linuxInfo,
      osPlatform: "macos",
      databasePath:
        "/Users/alice/Library/Application Support/com.gravity.storagedetective/gravity.db",
    };
    const macProfile = resolvePlatformProfile(macInfo);
    expect(macProfile.osFamily).toBe("macos");
    expect(macProfile.revealActionLabel).toBe("Reveal in Finder");
    expect(macProfile.usesMacosWindowChrome).toBe(true);
    expect(macProfile.navShortcutPrefix).toBe("⌘");
    expect(macProfile.parentFolderShortcut).toBe("⌘↑");
    expect(macProfile.supportsVerifiedManualDelete).toBe(false);

    const winProfile = resolvePlatformProfile(null);
    expect(winProfile.osFamily).toBe("windows");
    expect(winProfile.revealActionLabel).toBe("Show in Explorer");
    expect(winProfile.supportsVerifiedManualDelete).toBe(true);
  });

  it("honors per-volume isCaseSensitive for case-sensitive macOS APFS volumes", () => {
    const prevAppInfo = useSettingsStore.getState().appInfo;
    const prevSelected = useDriveStore.getState().selectedVolume;
    try {
      useSettingsStore.setState({
        appInfo: {
          appName: "GRAVITY — Intelligent Storage Detective",
          tagline: "Every gigabyte has a story.",
          version: "1.3.0",
          phase: "v1.3.0 — GRAVITY Orbit (Cross-Platform)",
          databasePath: "/Users/alice/Library/Application Support/gravity.db",
          logDirectory: "/Users/alice/Library/Application Support/logs",
          schemaVersion: 10,
          telemetryEnabled: false,
          osPlatform: "macos",
        },
      });
      useDriveStore.setState({
        selectedVolume: makeVolume({
          volumeId: "macos-uuid:case-apfs",
          mountPoint: "/Volumes/CaseAPFS",
          fileSystem: "APFS",
          isCaseSensitive: true,
        }),
      });
      expect(normalizeWinPathKey("/Volumes/CaseAPFS/Report.tar")).not.toBe(
        normalizeWinPathKey("/Volumes/CaseAPFS/report.tar"),
      );

      useDriveStore.setState({
        selectedVolume: makeVolume({
          volumeId: "macos-uuid:default-apfs",
          mountPoint: "/Volumes/DefaultAPFS",
          fileSystem: "APFS",
          isCaseSensitive: false,
        }),
      });
      expect(normalizeWinPathKey("/Volumes/DefaultAPFS/Report.tar")).toBe(
        normalizeWinPathKey("/Volumes/DefaultAPFS/report.tar"),
      );
    } finally {
      useSettingsStore.setState({ appInfo: prevAppInfo });
      useDriveStore.setState({ selectedVolume: prevSelected });
    }
  });
});
