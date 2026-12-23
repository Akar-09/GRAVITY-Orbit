import type { VolumeInfo } from "../../types/drive";
import type {
  AppInfo,
  HostOsFamily,
  PlatformCapabilities,
} from "../../types/settings";

export interface PlatformUiProfile {
  readonly osFamily: HostOsFamily;
  readonly osDisplayName: string;
  readonly fileManagerName: string;
  readonly revealActionLabel: string;
  readonly trashName: string;
  readonly navShortcutPrefix: "Alt+" | "⌘";
  readonly parentFolderShortcut: "Alt+Up" | "⌘↑";
  readonly usesMacosWindowChrome: boolean;
  readonly defaultCaseSensitivePaths: boolean;
  readonly supportsVerifiedManualDelete: boolean;
  readonly supportsVerifiedCleanupDelete: boolean;
  readonly supportsVerifiedQuarantine: boolean;
  readonly supportsWindowsAppUninstall: boolean;
  readonly supportsSystemTray: boolean;
  readonly supportsSecureAiKeyStore: boolean;
  readonly destructiveReadOnlyReason: string | null;
  readonly secretStoreTitle: string;
  readonly secretStoreSubtitle: string;
  readonly defaultDbPathExample: string;
  readonly defaultLogDirExample: string;
}

export function resolveHostOsFamily(
  rawOsPlatform?: string | null,
): HostOsFamily {
  const norm = (rawOsPlatform ?? "").trim().toLowerCase();
  if (norm === "macos" || norm === "darwin" || norm === "osx") {
    return "macos";
  }
  if (norm === "linux") {
    return "linux";
  }
  return "windows";
}

export function resolvePlatformCapabilities(
  appInfo?: AppInfo | null,
): PlatformCapabilities {
  if (appInfo?.capabilities) {
    return appInfo.capabilities;
  }
  const osFamily = resolveHostOsFamily(appInfo?.osPlatform);
  const isWindows = osFamily === "windows";
  const osDisplayName =
    osFamily === "macos" ? "macOS" : osFamily === "linux" ? "Linux" : "Windows";
  const fileManagerName =
    osFamily === "macos"
      ? "Finder"
      : osFamily === "linux"
        ? "File Manager"
        : "File Explorer";
  const revealActionLabel =
    osFamily === "macos"
      ? "Reveal in Finder"
      : osFamily === "linux"
        ? "Show in File Manager"
        : "Show in Explorer";
  const trashName = isWindows ? "Recycle Bin" : "Trash";

  return {
    osFamily,
    arch: "x86_64",
    pathSeparator: isWindows ? "\\" : "/",
    defaultCaseSensitivePaths: osFamily === "linux",
    supportsVerifiedManualDelete: isWindows,
    supportsVerifiedCleanupDelete: isWindows,
    supportsVerifiedQuarantine: isWindows,
    supportsWindowsAppUninstall: isWindows,
    supportsReadOnlyCleanupInspection: true,
    supportsSystemTray: true,
    supportsSecureAiKeyStore: true,
    osDisplayName,
    fileManagerName,
    revealActionLabel,
    trashName,
    destructiveReadOnlyReason: isWindows
      ? null
      : `In-app file deletion and Quarantine moves are held in fail-closed read-only mode on ${osDisplayName} because POSIX directory-entry unlink/rename does not bind exclusively to an open file handle like Win32 SetFileInformationByHandle. Use ${revealActionLabel} to inspect items or move files to ${trashName} safely.`,
  };
}

export function resolvePlatformProfile(
  appInfo?: AppInfo | null,
): PlatformUiProfile {
  const caps = resolvePlatformCapabilities(appInfo);
  const osFamily = caps.osFamily;

  const secretStoreTitle =
    osFamily === "macos"
      ? "macOS Keychain API Key"
      : osFamily === "linux"
        ? "Linux Secret Service API Key"
        : "Windows DPAPI API Key";

  const secretStoreSubtitle = !caps.supportsSecureAiKeyStore
    ? "OS keyring (`libsecret` / D-Bus Secret Service) is unavailable in this session. GRAVITY never stores API keys in plaintext — built-in offline storage summaries remain available."
    : osFamily === "macos"
      ? "Stored locally in your macOS login Keychain. Never stored in SQLite or logs."
      : osFamily === "linux"
        ? "Stored locally in your Linux Secret Service keyring (`libsecret`). Never stored in SQLite or logs."
        : "Encrypted locally with your Windows user account (`CryptProtectData`). Never stored in SQLite or logs.";

  const defaultDbPathExample =
    osFamily === "macos"
      ? "~/Library/Application Support/com.gravity.storagedetective/gravity.db"
      : osFamily === "linux"
        ? "~/.local/share/com.gravity.storagedetective/gravity.db"
        : "%LOCALAPPDATA%\\com.gravity.storagedetective\\gravity.db";

  const defaultLogDirExample =
    osFamily === "macos"
      ? "~/Library/Application Support/com.gravity.storagedetective/logs"
      : osFamily === "linux"
        ? "~/.local/share/com.gravity.storagedetective/logs"
        : "%LOCALAPPDATA%\\com.gravity.storagedetective\\logs";

  return {
    osFamily,
    osDisplayName: caps.osDisplayName,
    fileManagerName: caps.fileManagerName,
    revealActionLabel: caps.revealActionLabel,
    trashName: caps.trashName,
    navShortcutPrefix: osFamily === "macos" ? "⌘" : "Alt+",
    parentFolderShortcut: osFamily === "macos" ? "⌘↑" : "Alt+Up",
    usesMacosWindowChrome: osFamily === "macos",
    defaultCaseSensitivePaths: caps.defaultCaseSensitivePaths,
    supportsVerifiedManualDelete: caps.supportsVerifiedManualDelete,
    supportsVerifiedCleanupDelete: caps.supportsVerifiedCleanupDelete,
    supportsVerifiedQuarantine: caps.supportsVerifiedQuarantine,
    supportsWindowsAppUninstall:
      caps.supportsWindowsAppUninstall ?? osFamily === "windows",
    supportsSystemTray: caps.supportsSystemTray,
    supportsSecureAiKeyStore: caps.supportsSecureAiKeyStore,
    destructiveReadOnlyReason: caps.destructiveReadOnlyReason,
    secretStoreTitle,
    secretStoreSubtitle,
    defaultDbPathExample,
    defaultLogDirExample,
  };
}

export function isPosixPath(rawPath: string): boolean {
  return (
    /^\/+$/.test(rawPath) ||
    (rawPath.startsWith("/") && !rawPath.startsWith("//"))
  );
}

export function collapsePosixSlashes(rawPath: string): string {
  const collapsed = rawPath.replace(/\/+/g, "/");
  if (collapsed.length > 1 && collapsed.endsWith("/")) {
    return collapsed.slice(0, -1);
  }
  return collapsed;
}

/**
 * Joins a parent directory (`"C:\\"`, `"C:\\Users"`, `"/"`, or `"/Volumes/Data"`) with a
 * child segment or relative path using the parent's native path separator.
 */
export function joinPlatformPath(
  parentDir: string,
  childRelative: string,
): string {
  if (isPosixPath(parentDir)) {
    const cleanChild = childRelative
      .replace(/\\/g, "/")
      .replace(/^\/+/, "")
      .replace(/\/+/g, "/");
    if (!cleanChild) {
      return collapsePosixSlashes(parentDir);
    }
    if (parentDir === "/") {
      return `/${cleanChild}`;
    }
    const cleanParent = collapsePosixSlashes(parentDir);
    return `${cleanParent}/${cleanChild}`;
  }

  const cleanChild = childRelative.replace(/\//g, "\\").replace(/^\\+/, "");
  if (!parentDir) {
    return cleanChild;
  }
  const cleanParent = parentDir.replace(/\//g, "\\").replace(/\\+$/, "");
  return `${cleanParent}\\${cleanChild}`;
}

/**
 * Normalizes a Windows or POSIX path into a canonical lookup key:
 * - Windows paths normalize separators to `\\`, strip trailing `\\`, and fold case.
 * - POSIX paths preserve `"/"` as `"/"`, collapse duplicate slashes, preserve exact case when
 *   `caseSensitive === true` (Linux), and fold case when `caseSensitive === false` (macOS).
 */
export function normalizePlatformPathKey(
  rawPath: string,
  caseSensitive = false,
): string {
  const trimmed = rawPath.trim();
  if (!trimmed) {
    return "";
  }
  if (isPosixPath(trimmed)) {
    const collapsed = collapsePosixSlashes(trimmed);
    return caseSensitive ? collapsed : collapsed.toLowerCase();
  }
  const withoutExt = trimmed.startsWith("\\\\?\\UNC\\")
    ? `\\\\${trimmed.slice(8)}`
    : trimmed.startsWith("\\\\?\\")
      ? trimmed.slice(4)
      : trimmed;
  return withoutExt.replace(/\//g, "\\").replace(/\\+$/, "").toLowerCase();
}

export function parentPlatformFolderPath(filePath: string): string | null {
  const trimmed = filePath.trim();
  if (isPosixPath(trimmed)) {
    const collapsed = collapsePosixSlashes(trimmed);
    const lastSep = collapsed.lastIndexOf("/");
    if (lastSep <= 0) {
      return null;
    }
    return collapsed.slice(0, lastSep);
  }
  const norm = trimmed.replace(/\//g, "\\");
  const lastSep = norm.lastIndexOf("\\");
  if (lastSep <= 2) {
    return null;
  }
  return norm.slice(0, lastSep);
}

export function extractFirstRelativeSegment(relativePath: string): string {
  const clean = relativePath.replace(/^[\\/]+/, "");
  const firstSeg = clean.split(/[\\/]/)[0];
  return firstSeg && firstSeg.length > 0 ? firstSeg : relativePath;
}

export function isPrimarySystemVolume(volume: VolumeInfo): boolean {
  if (volume.driveLetter?.toUpperCase() === "C") {
    return true;
  }
  if (volume.mountPoint.trim() === "/") {
    return true;
  }
  const mp = volume.mountPoint.replace(/\//g, "\\").toUpperCase();
  return mp === "C:\\" || mp === "C:";
}
