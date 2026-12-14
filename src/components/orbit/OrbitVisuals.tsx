import { useEffect, useRef, useState } from "react";
import {
  Archive,
  ChevronDown,
  Code2,
  Download,
  FileText,
  Folder,
  Gamepad2,
  HardDrive,
  Image,
  Lock,
  Music,
  User,
  Video,
} from "lucide-react";
import orbitGlacierUrl from "../../assets/orbit-glacier.webp";
import orbitVioletUrl from "../../assets/orbit-violet.webp";
import { formatBytesCompact } from "../../services/format/bytes";
import type { VolumeInfo } from "../../types/drive";
import type { FileCategory } from "../../types/explorer";
import type { UnitSystem } from "../../types/settings";

export interface OrbitFolderPalette {
  readonly id: string;
  readonly dot: string;
  readonly bar: string;
  readonly folderFront: string;
  readonly folderBack: string;
  readonly folderGlyphInk: string;
  readonly tileBg: string;
  readonly tileBorder: string;
}

export const ORBIT_FOLDER_PALETTES: readonly OrbitFolderPalette[] = [
  {
    id: "lilac",
    dot: "#B2A3FF",
    bar: "#A99BFF",
    folderFront: "#A99BFF",
    folderBack: "#7A69DF",
    folderGlyphInk: "#1B1638",
    tileBg:
      "linear-gradient(145deg, rgba(89, 77, 165, 0.88) 0%, rgba(63, 54, 121, 0.94) 100%)",
    tileBorder: "rgba(178, 163, 255, 0.44)",
  },
  {
    id: "sky",
    dot: "#67B9FF",
    bar: "#5EB2FA",
    folderFront: "#6AB9FF",
    folderBack: "#3D89D4",
    folderGlyphInk: "#10253D",
    tileBg:
      "linear-gradient(145deg, rgba(50, 96, 140, 0.88) 0%, rgba(36, 70, 105, 0.94) 100%)",
    tileBorder: "rgba(103, 185, 255, 0.44)",
  },
  {
    id: "mint",
    dot: "#4CE0B3",
    bar: "#47DAA9",
    folderFront: "#56E0B6",
    folderBack: "#2CA681",
    folderGlyphInk: "#0D2D25",
    tileBg:
      "linear-gradient(145deg, rgba(34, 98, 92, 0.88) 0%, rgba(25, 74, 71, 0.94) 100%)",
    tileBorder: "rgba(76, 224, 179, 0.44)",
  },
  {
    id: "amber",
    dot: "#F5AE6B",
    bar: "#F3A963",
    folderFront: "#F6B374",
    folderBack: "#CC8240",
    folderGlyphInk: "#351F0B",
    tileBg:
      "linear-gradient(145deg, rgba(110, 79, 55, 0.88) 0%, rgba(82, 58, 40, 0.94) 100%)",
    tileBorder: "rgba(245, 174, 107, 0.44)",
  },
  {
    id: "rose",
    dot: "#D37CA9",
    bar: "#CA74A1",
    folderFront: "#D482AE",
    folderBack: "#A3527D",
    folderGlyphInk: "#331122",
    tileBg:
      "linear-gradient(145deg, rgba(105, 58, 86, 0.88) 0%, rgba(76, 42, 63, 0.94) 100%)",
    tileBorder: "rgba(211, 124, 169, 0.42)",
  },
  {
    id: "indigo",
    dot: "#7E90FF",
    bar: "#7588FA",
    folderFront: "#8294FF",
    folderBack: "#5365D4",
    folderGlyphInk: "#131B42",
    tileBg:
      "linear-gradient(145deg, rgba(62, 75, 145, 0.88) 0%, rgba(45, 55, 110, 0.94) 100%)",
    tileBorder: "rgba(126, 144, 255, 0.42)",
  },
];

export function getOrbitPaletteByRank(rankIndex: number): OrbitFolderPalette {
  const safeIdx =
    ((rankIndex % ORBIT_FOLDER_PALETTES.length) + ORBIT_FOLDER_PALETTES.length) %
    ORBIT_FOLDER_PALETTES.length;
  return ORBIT_FOLDER_PALETTES[safeIdx] ?? ORBIT_FOLDER_PALETTES[0]!;
}

export type OrbitPlanetKind = "glacier" | "violet";

const PLANET_STORAGE_KEY = "gravity.orbit.planetByVolumeId.v1";
const memoryPlanetMap = new Map<string, OrbitPlanetKind>();

function loadPersistedPlanetMap(): Record<string, OrbitPlanetKind> {
  if (typeof window === "undefined") {
    return {};
  }
  try {
    const raw = window.localStorage?.getItem(PLANET_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw) as Record<string, unknown>;
    const clean: Record<string, OrbitPlanetKind> = {};
    for (const [k, v] of Object.entries(parsed)) {
      if (v === "glacier" || v === "violet") {
        clean[k] = v;
      }
    }
    return clean;
  } catch {
    return {};
  }
}

function persistPlanetAssignment(
  volumeId: string,
  kind: OrbitPlanetKind,
): void {
  memoryPlanetMap.set(volumeId, kind);
  if (typeof window === "undefined") {
    return;
  }
  try {
    const cur = loadPersistedPlanetMap();
    cur[volumeId] = kind;
    window.localStorage?.setItem(PLANET_STORAGE_KEY, JSON.stringify(cur));
  } catch {
    // Non-fatal in restricted storage environments
  }
}

export function isWindowsSystemVolume(volume: VolumeInfo): boolean {
  if (volume.driveLetter?.toUpperCase() === "C") {
    return true;
  }
  const mp = volume.mountPoint.replace(/\//g, "\\").toUpperCase();
  return mp === "C:\\" || mp === "C:";
}

/**
 * Stable planet background assignment by `volumeId`:
 * - Windows drive (`C:`) -> `glacier` (`orbit-glacier.webp`)
 * - First data drive -> `violet` (`orbit-violet.webp`)
 * - Additional drives -> deterministically reuse `violet` and `glacier`, kept stable by `volumeId`.
 */
export function resolveOrbitPlanetForVolume(
  volume: VolumeInfo | null,
  allVolumes: readonly VolumeInfo[],
): { readonly kind: OrbitPlanetKind; readonly imageUrl: string } {
  if (!volume) {
    return { kind: "violet", imageUrl: orbitVioletUrl };
  }

  // Windows system volume always uses glacier (do not store under volumeId so subst/folder-mounted
  // aliases backed by C: do not inherit glacier when evaluated as non-system drives).
  if (isWindowsSystemVolume(volume)) {
    return { kind: "glacier", imageUrl: orbitGlacierUrl };
  }

  const mem = memoryPlanetMap.get(volume.volumeId);
  if (mem) {
    return {
      kind: mem,
      imageUrl: mem === "glacier" ? orbitGlacierUrl : orbitVioletUrl,
    };
  }

  const persisted = loadPersistedPlanetMap()[volume.volumeId];
  if (persisted) {
    memoryPlanetMap.set(volume.volumeId, persisted);
    return {
      kind: persisted,
      imageUrl: persisted === "glacier" ? orbitGlacierUrl : orbitVioletUrl,
    };
  }

  const nonSystemReady = allVolumes.filter(
    (v) => !isWindowsSystemVolume(v) && v.status === "ready",
  );
  const pool =
    nonSystemReady.length > 0
      ? nonSystemReady
      : allVolumes.filter((v) => !isWindowsSystemVolume(v));
  const dataIdx = pool.findIndex(
    (v) =>
      v.volumeId === volume.volumeId && v.mountPoint === volume.mountPoint,
  );
  const resolvedIdx =
    dataIdx >= 0
      ? dataIdx
      : pool.findIndex((v) => v.volumeId === volume.volumeId);
  const chosen: OrbitPlanetKind =
    resolvedIdx <= 0 || resolvedIdx % 2 === 0 ? "violet" : "glacier";
  persistPlanetAssignment(volume.volumeId, chosen);
  return {
    kind: chosen,
    imageUrl: chosen === "glacier" ? orbitGlacierUrl : orbitVioletUrl,
  };
}

/**
 * Formats a drive's real label and drive letter clearly for screen display,
 * e.g. `Windows (C:)`, `Data (D:)`, or `Local Disk (E:)`.
 */
export function formatOrbitDriveTitle(volume: VolumeInfo): string {
  const letter = volume.driveLetter
    ? `${volume.driveLetter.toUpperCase()}:`
    : null;
  const trimmedLabel = volume.label?.trim() ?? "";
  if (trimmedLabel && letter) {
    if (trimmedLabel.toUpperCase().includes(`(${letter})`)) {
      return trimmedLabel;
    }
    return `${trimmedLabel} (${letter})`;
  }
  if (letter) {
    if (volume.displayName.includes(`(${letter})`)) {
      return volume.displayName;
    }
    return `${volume.displayName} (${letter})`;
  }
  return volume.displayName || volume.mountPoint;
}

export type FolderSemanticKind =
  | "games"
  | "videos"
  | "downloads"
  | "backups"
  | "system"
  | "users"
  | "code"
  | "generic";

export function inferFolderSemanticKind(folderName: string): FolderSemanticKind {
  const low = folderName.trim().toLowerCase();
  if (
    low === "xboxgames" ||
    low === "modifiablewindowsapps" ||
    low === "steamlibrary" ||
    low === "steam" ||
    low === "epic games" ||
    low === "gog games" ||
    low === "gog galaxy" ||
    low === "ea games" ||
    low === "origin games" ||
    low === "riot games" ||
    low === "battle.net" ||
    low === "games" ||
    low === "installed games"
  ) {
    return "games";
  }
  if (
    low === "videos" ||
    low === "movies" ||
    low === "captures" ||
    low === "recordings"
  ) {
    return "videos";
  }
  if (low === "downloads" || low === "download") {
    return "downloads";
  }
  if (
    low === "backups" ||
    low === "backup" ||
    low === "archives" ||
    low === "recovery"
  ) {
    return "backups";
  }
  if (
    low === "windows" ||
    low === "program files" ||
    low === "program files (x86)" ||
    low === "programdata" ||
    low === "system volume information"
  ) {
    return "system";
  }
  if (low === "users") {
    return "users";
  }
  if (
    low === "code" ||
    low === "projects" ||
    low === "repos" ||
    low === "src" ||
    low === "dev"
  ) {
    return "code";
  }
  return "generic";
}

export function LayeredFolderIcon({
  folderName,
  palette,
  className = "h-10 w-11",
}: {
  readonly folderName: string;
  readonly palette: OrbitFolderPalette;
  readonly className?: string;
}) {
  const kind = inferFolderSemanticKind(folderName);
  return (
    <div className={`relative shrink-0 ${className}`} aria-hidden="true">
      <svg
        viewBox="0 0 48 42"
        fill="none"
        xmlns="http://www.w3.org/2000/svg"
        className="h-full w-full drop-shadow-sm"
      >
        {/* Back folder tab */}
        <path
          d="M4 9C4 6.79086 5.79086 5 8 5H17.6C18.88 5 20.0853 5.6122 20.84 6.64754L22.8 9.33333H40C42.2091 9.33333 44 11.1242 44 13.3333V33C44 35.7614 41.7614 38 39 38H9C6.23858 38 4 35.7614 4 33V9Z"
          fill={palette.folderBack}
        />
        {/* Subtle white paper sheet peek */}
        <rect
          x="8.5"
          y="10.5"
          width="31"
          height="10"
          rx="2.5"
          fill="#FFFFFF"
          fillOpacity="0.82"
        />
        {/* Front layered flap */}
        <rect
          x="3.5"
          y="13.5"
          width="41"
          height="24.5"
          rx="5.5"
          fill={palette.folderFront}
        />
      </svg>
      <span
        style={{ color: palette.folderGlyphInk }}
        className="pointer-events-none absolute inset-x-0 top-[14px] bottom-0 flex items-center justify-center opacity-85"
      >
        {kind === "games" ? (
          <Gamepad2 className="h-4 w-4" strokeWidth={2.1} />
        ) : kind === "videos" ? (
          <Video className="h-4 w-4" strokeWidth={2.1} />
        ) : kind === "downloads" ? (
          <Download className="h-4 w-4" strokeWidth={2.1} />
        ) : kind === "backups" ? (
          <Archive className="h-4 w-4" strokeWidth={2.1} />
        ) : kind === "system" ? (
          <Lock className="h-3.5 w-3.5" strokeWidth={2.1} />
        ) : kind === "users" ? (
          <User className="h-4 w-4" strokeWidth={2.1} />
        ) : kind === "code" ? (
          <Code2 className="h-4 w-4" strokeWidth={2.1} />
        ) : null}
      </span>
    </div>
  );
}

export function FileOrFolderBadgeIcon({
  isDirectory,
  name,
  category,
  isGameContext = false,
}: {
  readonly isDirectory: boolean;
  readonly name: string;
  readonly category: FileCategory | null;
  readonly isGameContext?: boolean;
}) {
  if (isDirectory) {
    const kind = inferFolderSemanticKind(name);
    return (
      <span
        aria-hidden="true"
        className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
      >
        {isGameContext || kind === "games" ? (
          <Gamepad2 className="h-4 w-4" />
        ) : kind === "videos" ? (
          <Video className="h-4 w-4" />
        ) : kind === "downloads" ? (
          <Download className="h-4 w-4" />
        ) : kind === "backups" ? (
          <Archive className="h-4 w-4" />
        ) : kind === "system" ? (
          <Lock className="h-4 w-4" />
        ) : (
          <Folder className="h-4 w-4" />
        )}
      </span>
    );
  }

  return (
    <span
      aria-hidden="true"
      className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
    >
      {isGameContext ? (
        <Gamepad2 className="h-4 w-4" />
      ) : category === "videos" ? (
        <Video className="h-4 w-4 text-[#67B9FF]" />
      ) : category === "archives" || category === "disk_and_vm_images" ? (
        <Archive className="h-4 w-4 text-[#4CE0B3]" />
      ) : category === "images" ? (
        <Image className="h-4 w-4 text-[#4CE0B3]" />
      ) : category === "audio" ? (
        <Music className="h-4 w-4 text-[#67B9FF]" />
      ) : category === "code_and_data" ? (
        <Code2 className="h-4 w-4 text-[#F5AE6B]" />
      ) : (
        <FileText className="h-4 w-4" />
      )}
    </span>
  );
}

export interface GameFolderGuidance {
  readonly gameTitle: string;
  readonly launcherName: string;
  readonly uninstallBanner: string;
  readonly deleteBreakWarning: string;
}

/**
 * Detects whether a folder path in `Files` belongs to an installed game library (such as
 * `D:\XboxGames\Call of Duty`, `SteamLibrary\steamapps\common\<Game>`, `Epic Games\<Game>`, etc.)
 * so we guide whole-game uninstallation to its launcher while warning before deleting individual game files.
 */
export function detectGameFolderGuidance(
  folderPath: string,
  directFileNames: readonly string[] = [],
): GameFolderGuidance | null {
  const clean = folderPath.replace(/\//g, "\\").replace(/\\+$/, "");
  const segs = clean.split("\\").filter((s) => s.length > 0);
  if (segs.length < 2) {
    return null;
  }
  const dirSegs = segs.slice(1);
  const low = dirSegs.map((s) => s.toLowerCase());

  const make = (gameTitle: string, launcherName: string): GameFolderGuidance => ({
    gameTitle,
    launcherName,
    uninstallBanner: `To uninstall ${gameTitle}, use ${launcherName}.`,
    deleteBreakWarning: `Deleting game files may break ${gameTitle}.`,
  });

  for (let i = 0; i < low.length; i += 1) {
    const cur = low[i];
    if ((cur === "xboxgames" || cur === "modifiablewindowsapps") && i + 1 < dirSegs.length) {
      return make(dirSegs[i + 1]!, "the Xbox app");
    }
    if (cur === "steamapps" && i + 2 < dirSegs.length && low[i + 1] === "common") {
      return make(dirSegs[i + 2]!, "Steam");
    }
    if (cur === "epic games" && i + 1 < dirSegs.length) {
      const nextLow = low[i + 1]!;
      if (
        nextLow !== "launcher" &&
        nextLow !== "directxredist" &&
        nextLow !== "epiconlineservices"
      ) {
        return make(dirSegs[i + 1]!, "the Epic Games Launcher");
      }
    }
    if (cur === "gog games" && i + 1 < dirSegs.length) {
      return make(dirSegs[i + 1]!, "GOG Galaxy");
    }
    if (cur === "gog galaxy" && i + 2 < dirSegs.length && low[i + 1] === "games") {
      return make(dirSegs[i + 2]!, "GOG Galaxy");
    }
    if ((cur === "ea games" || cur === "origin games") && i + 1 < dirSegs.length) {
      return make(dirSegs[i + 1]!, "the EA app");
    }
    if (
      cur === "ubisoft game launcher" &&
      i + 2 < dirSegs.length &&
      low[i + 1] === "games"
    ) {
      return make(dirSegs[i + 2]!, "Ubisoft Connect");
    }
    if (cur === "battle.net" && i + 2 < dirSegs.length && low[i + 1] === "games") {
      return make(dirSegs[i + 2]!, "Battle.net");
    }
    if (cur === "riot games" && i + 1 < dirSegs.length && low[i + 1] !== "riot client") {
      return make(dirSegs[i + 1]!, "the Riot Client");
    }
  }

  if ((low[0] === "games" || low[0] === "installed games") && dirSegs.length >= 2) {
    return make(dirSegs[1]!, "its game launcher or Windows Installed Apps");
  }

  const lowerFiles = new Set(directFileNames.map((n) => n.toLowerCase()));
  const leafName = dirSegs[dirSegs.length - 1] ?? "this game";
  if (lowerFiles.has("microsoftgame.config")) {
    return make(leafName, "the Xbox app");
  }
  if (lowerFiles.has("steam_api64.dll") || lowerFiles.has("steam_api.dll")) {
    return make(leafName, "Steam");
  }
  if (lowerFiles.has("eossdk-win64-shipping.dll")) {
    return make(leafName, "its game launcher");
  }
  if (lowerFiles.has("unityplayer.dll")) {
    return make(leafName, "its game launcher or Windows Installed Apps");
  }

  return null;
}

export interface OrbitDrivePickerProps {
  readonly volumes: readonly VolumeInfo[];
  readonly selectedVolume: VolumeInfo | null;
  readonly unitSystem: UnitSystem;
  readonly onSelectVolume: (volumeId: string) => void;
  readonly variant?: "hero" | "surface";
}

export function OrbitDrivePicker({
  volumes,
  selectedVolume,
  unitSystem,
  onSelectVolume,
  variant = "surface",
}: OrbitDrivePickerProps) {
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    if (!open) return;
    const onDocDown = (ev: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(ev.target as Node)) {
        setOpen(false);
      }
    };
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onDocDown);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("mousedown", onDocDown);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  const currentLabel = selectedVolume
    ? formatOrbitDriveTitle(selectedVolume)
    : "No drive selected";

  const triggerClasses =
    variant === "hero"
      ? "border-[#2A334D] bg-[#13192B]/90 text-[#F4F3FF] hover:border-[#435078] hover:bg-[#192138]"
      : "border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] text-[var(--color-text-primary)] hover:bg-[var(--color-bg-elevated)]";

  return (
    <div ref={rootRef} className="relative inline-block">
      <button
        type="button"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-label={`Select drive, current drive ${currentLabel}`}
        onClick={() => setOpen((prev) => !prev)}
        className={`inline-flex h-10 min-w-[168px] cursor-pointer items-center justify-between gap-3 rounded-xl border px-3.5 text-[13px] font-medium shadow-sm transition-colors ${triggerClasses}`}
      >
        <span className="flex min-w-0 items-center gap-2.5">
          <HardDrive
            className={`h-4 w-4 shrink-0 ${
              variant === "hero"
                ? "text-[#B4A7FF]"
                : "text-[var(--color-accent-text)]"
            }`}
            aria-hidden="true"
          />
          <span className="truncate">{currentLabel}</span>
        </span>
        <ChevronDown
          className={`h-4 w-4 shrink-0 opacity-70 transition-transform ${
            open ? "rotate-180" : ""
          }`}
          aria-hidden="true"
        />
      </button>

      {open ? (
        <div
          role="listbox"
          aria-label="Available drives"
          className="absolute left-0 z-40 mt-1.5 min-w-[264px] overflow-hidden rounded-xl border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] py-1.5 text-[var(--color-text-primary)] shadow-2xl"
        >
          {volumes.length === 0 ? (
            <div className="px-3.5 py-2.5 text-xs text-[var(--color-text-secondary)]">
              No local drives detected
            </div>
          ) : (
            volumes.map((vol) => {
              const isSelected = vol.volumeId === selectedVolume?.volumeId;
              const title = formatOrbitDriveTitle(vol);
              const cap = vol.capacity;
              return (
                <button
                  key={vol.volumeId}
                  type="button"
                  role="option"
                  aria-selected={isSelected}
                  onClick={() => {
                    setOpen(false);
                    onSelectVolume(vol.volumeId);
                  }}
                  className={`flex w-full cursor-pointer items-center justify-between gap-3 px-3.5 py-2 text-left text-xs transition-colors ${
                    isSelected
                      ? "bg-[var(--color-accent-soft)] font-semibold text-[var(--color-text-primary)]"
                      : "hover:bg-[var(--color-bg-elevated)]"
                  }`}
                >
                  <span className="flex min-w-0 items-center gap-2">
                    <HardDrive
                      className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
                      aria-hidden="true"
                    />
                    <span className="truncate">{title}</span>
                  </span>
                  <span className="shrink-0 font-mono text-[11px] tabular-nums">
                    {vol.status === "ready" && cap ? (
                      <span className="text-[var(--color-text-secondary)]">
                        {formatBytesCompact(cap.freeBytes, unitSystem)} free
                      </span>
                    ) : (
                      <span className="text-[var(--color-negative)]">
                        {vol.unavailableReason === "locked"
                          ? "Locked"
                          : vol.unavailableReason === "media_not_present"
                            ? "No media"
                            : vol.unavailableReason === "access_denied"
                              ? "Blocked"
                              : "Unavailable"}
                      </span>
                    )}
                  </span>
                </button>
              );
            })
          )}
        </div>
      ) : null}
    </div>
  );
}
