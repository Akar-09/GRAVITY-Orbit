import { useEffect, useMemo, useState } from "react";
import {
  ArrowRight,
  ArrowUpRight,
  ChevronRight,
  LayoutGrid,
  Loader2,
  Lock,
  Orbit,
  Scan,
  ShieldAlert,
  Sparkles,
  X,
} from "lucide-react";
import { OrbitSizeMapStage } from "../components/orbit/OrbitSizeMapStage";
import {
  FileOrFolderBadgeIcon,
  formatOrbitDriveTitle,
  getOrbitPaletteByRank,
  LayeredFolderIcon,
  OrbitDrivePicker,
  resolveOrbitPlanetForVolume,
} from "../components/orbit/OrbitVisuals";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import type { CleanupPreviewSummary } from "../types/cleanup";
import {
  formatNonProtectedFileBadge,
  normalizeWinPathKey,
  useManualDeleteStore,
} from "../features/cleanup/manualDeleteStore";
import type { VolumeDetectiveView } from "../features/detective/detectiveStore";
import { useExplorerStore } from "../features/explorer/explorerStore";
import { useSettingsStore } from "../features/settings/settingsStore";
import { useEffectiveReducedMotion } from "../features/settings/useReducedMotion";
import type { VolumeSummaryView } from "../features/summary/summaryStore";
import { resolvePlatformProfile } from "../services/platform/platform";
import {
  formatBytes,
  formatBytesCompact,
  splitBytesParts,
} from "../services/format/bytes";
import { formatRelativeScanTime } from "../services/format/time";
import type {
  HistoryRange,
  VolumeInfo,
  VolumeObservation,
} from "../types/drive";
import type { LargestFileItem, LargestFilesScope } from "../types/explorer";
import type { GravityIpcError } from "../types/ipc";
import type { MonitoringStatusSnapshot } from "../types/monitoring";
import type { RunwayForecast } from "../types/runway";
import type {
  RootEntrySummary,
  ScanProgressEvent,
  ScanSummary,
} from "../types/scan";
import type { UserSettings } from "../types/settings";
import type { StorageSummaryRequest } from "../types/summary";

export type OrbitHeroMode = "orbit" | "size_map";
export type MyDriveShelfTab = "top_folders" | "largest_files";

const HERO_MODE_STORAGE_KEY = "gravity.orbit.heroMode.v1";

function loadInitialHeroMode(): OrbitHeroMode {
  if (typeof window === "undefined") {
    return "orbit";
  }
  try {
    const saved = window.localStorage?.getItem(HERO_MODE_STORAGE_KEY);
    return saved === "size_map" ? "size_map" : "orbit";
  } catch {
    return "orbit";
  }
}

interface OrbitCalloutSpec {
  readonly entry: RootEntrySummary;
  readonly rank: number;
  readonly centerX: number;
  readonly centerY: number;
  readonly anchorX: number;
  readonly anchorY: number;
}

/**
 * Starts the 3 Orbit folder shortcuts near `(16%, 28%)`, `(80%, 15%)`, and `(79%, 73%)`
 * of the 1320 × 720 planet stage, pushing labels outward toward safe margins when
 * names are long so pills remain identifiable and never overlap.
 */
function computeOrbitCallouts(
  folders: readonly RootEntrySummary[],
): readonly OrbitCalloutSpec[] {
  const topThree = folders.slice(0, 3);
  const presets: readonly {
    readonly cx: number;
    readonly cy: number;
    readonly ax: number;
    readonly ay: number;
  }[] = [
    { cx: 16, cy: 28, ax: 16, ay: 67 },
    { cx: 80, cy: 15, ax: 83, ay: 47 },
    { cx: 79, cy: 73, ax: 79, ay: 54 },
  ];

  const placed: {
    entry: RootEntrySummary;
    rank: number;
    cx: number;
    cy: number;
    ax: number;
    ay: number;
    halfW: number;
    halfH: number;
  }[] = topThree.map((entry, idx) => {
    const p = presets[idx] ?? presets[0]!;
    const charCount = Math.min(22, Math.max(8, entry.name.length));
    // Approximate pill half-width/height in stage percentage units
    const halfW = Math.min(18, 7.5 + charCount * 0.42);
    const halfH = 10.5;
    // Move long labels slightly outward toward edges so they stay clear of the planet core
    let cx = p.cx;
    if (idx === 0 && entry.name.length > 14) {
      cx = Math.max(halfW + 1.5, 14.5);
    } else if (idx > 0 && entry.name.length > 14) {
      cx = Math.min(98.5 - halfW, 82);
    }
    cx = Math.max(halfW + 1.5, Math.min(98.5 - halfW, cx));
    const cy = Math.max(halfH + 2, Math.min(98 - halfH, p.cy));
    return {
      entry,
      rank: idx,
      cx,
      cy,
      ax: p.ax,
      ay: p.ay,
      halfW,
      halfH,
    };
  });

  // Ensure right-top and right-bottom pills never overlap vertically even on compact heights
  if (placed.length >= 3) {
    const rightTop = placed[1]!;
    const rightBottom = placed[2]!;
    const minVerticalGap = rightTop.halfH + rightBottom.halfH + 6;
    if (
      Math.abs(rightTop.cx - rightBottom.cx) <
        rightTop.halfW + rightBottom.halfW &&
      rightBottom.cy - rightTop.cy < minVerticalGap
    ) {
      rightTop.cy = Math.max(rightTop.halfH + 2, 13);
      rightBottom.cy = Math.min(98 - rightBottom.halfH, 77);
    }
  }

  return placed.map((item) => ({
    entry: item.entry,
    rank: item.rank,
    centerX: item.cx,
    centerY: item.cy,
    anchorX: item.ax,
    anchorY: item.ay,
  }));
}

function MiniSpaceSparkline({
  observations,
}: {
  readonly observations: readonly VolumeObservation[];
}) {
  if (observations.length < 2) {
    return null;
  }
  const pts = observations.slice(-24);
  const vals = pts.map((o) => o.freeBytes);
  const minVal = Math.min(...vals);
  const maxVal = Math.max(...vals);
  const span = Math.max(1, maxVal - minVal);
  const width = 132;
  const height = 42;
  const padX = 4;
  const padY = 6;

  const coords = pts.map((pt, idx) => {
    const x =
      padX + (idx / Math.max(1, pts.length - 1)) * (width - padX * 2);
    const norm =
      maxVal === minVal ? 0.5 : (pt.freeBytes - minVal) / span;
    const y = height - padY - norm * (height - padY * 2);
    return { x, y };
  });

  const linePath = coords
    .map((c, idx) => `${idx === 0 ? "M" : "L"}${c.x.toFixed(1)},${c.y.toFixed(1)}`)
    .join(" ");
  const last = coords[coords.length - 1]!;
  const first = coords[0]!;
  const areaPath = `${linePath} L${last.x.toFixed(1)},${height} L${first.x.toFixed(1)},${height} Z`;

  return (
    <svg
      viewBox={`0 0 ${width} ${height}`}
      className="h-11 w-[132px] shrink-0 overflow-visible"
      aria-hidden="true"
    >
      <defs>
        <linearGradient id="gravityMiniSparkFill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="#A99BFF" stopOpacity="0.34" />
          <stop offset="100%" stopColor="#A99BFF" stopOpacity="0.0" />
        </linearGradient>
      </defs>
      <path d={areaPath} fill="url(#gravityMiniSparkFill)" />
      <path
        d={linePath}
        fill="none"
        stroke="#B3A6FF"
        strokeWidth="2"
        strokeLinecap="round"
        strokeLinejoin="round"
      />
      <circle
        cx={last.x}
        cy={last.y}
        r="3.2"
        fill="#ECE9FF"
        stroke="#8B7AE8"
        strokeWidth="1.5"
      />
    </svg>
  );
}

export interface OverviewPageProps {
  readonly volumes: readonly VolumeInfo[];
  readonly selectedVolume: VolumeInfo | null;
  readonly selectedVolumeId: string | null;
  readonly historyRange: HistoryRange;
  readonly observations: readonly VolumeObservation[];
  readonly isInitialLoading: boolean;
  readonly isRefreshing: boolean;
  readonly isSwitchingVolume: boolean;
  readonly isLoadingHistory: boolean;
  readonly error: GravityIpcError | null;
  readonly volumeDetailError: GravityIpcError | null;
  readonly activeScan: ScanProgressEvent | null;
  readonly usableScanSummary: ScanSummary | null;
  readonly lastScanAttempt: ScanSummary | null;
  readonly isLoadingScanSummary: boolean;
  readonly isStartingScan: boolean;
  readonly isCancellingScan: boolean;
  readonly scanError: GravityIpcError | null;
  readonly cleanupPreviewForVolume?: CleanupPreviewSummary | null | undefined;
  readonly isCleanupScanRunning?: boolean | undefined;
  readonly detectiveView?: VolumeDetectiveView | undefined;
  readonly monitoringStatus?: MonitoringStatusSnapshot | null | undefined;
  readonly isMutatingMonitoring?: boolean | undefined;
  readonly runwayForecast?: RunwayForecast | null | undefined;
  readonly summaryView?: VolumeSummaryView | undefined;
  readonly settings: UserSettings;
  readonly onSelectVolume: (volumeId: string) => void;
  readonly onRefresh: () => void;
  readonly onRangeChange: (range: HistoryRange) => void;
  readonly onStartScan: (volumeId: string) => void;
  readonly onCancelScan: () => void;
  readonly onOpenExplorer: () => void;
  readonly onOpenLargestFilesAll?: (() => void) | undefined;
  readonly onOpenLargestFileItem?: ((item: LargestFileItem) => void) | undefined;
  readonly onOpenRootFolder: (folderName: string) => void;
  readonly onOpenDetective?: (() => void) | undefined;
  readonly onOpenHistory?: (() => void) | undefined;
  readonly onOpenChanges?: (() => void) | undefined;
  readonly onOpenCleanup?: (() => void) | undefined;
  readonly onFindTemporaryFiles?: (() => void) | undefined;
  readonly onToggleVolumeMonitoring?:
    | ((volumeId: string, enabled: boolean) => void)
    | undefined;
  readonly onSaveCurrentScanAsSnapshot?: (() => void) | undefined;
  readonly onAskSummaryQuestion?:
    | ((request: StorageSummaryRequest) => void)
    | undefined;
}

export function OverviewPage({
  volumes,
  selectedVolume,
  selectedVolumeId,
  observations,
  isInitialLoading,
  error,
  volumeDetailError,
  activeScan,
  usableScanSummary,
  lastScanAttempt,
  isStartingScan,
  isCancellingScan,
  scanError,
  cleanupPreviewForVolume = null,
  isCleanupScanRunning = false,
  detectiveView,
  settings,
  onSelectVolume,
  onRefresh,
  onStartScan,
  onCancelScan,
  onOpenExplorer,
  onOpenLargestFilesAll,
  onOpenLargestFileItem,
  onOpenRootFolder,
  onOpenDetective,
  onOpenHistory,
  onOpenChanges,
  onOpenCleanup,
  onFindTemporaryFiles,
}: OverviewPageProps) {
  const reducedMotion = useEffectiveReducedMotion(settings.motionPreference);
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);
  const [heroMode, setHeroMode] = useState<OrbitHeroMode>(loadInitialHeroMode);
  const [shelfTab, setShelfTab] = useState<MyDriveShelfTab>("top_folders");
  const [largestScope, setLargestScope] =
    useState<LargestFilesScope>("user_files");
  const [hoveredFolderName, setHoveredFolderName] = useState<string | null>(
    null,
  );

  const largestFilesByVolume = useExplorerStore((s) => s.largestFilesByVolume);
  const loadLargestFiles = useExplorerStore((s) => s.loadLargestFiles);
  const safetyByVolume = useManualDeleteStore((s) => s.safetyByVolume);
  const checkingPathsByVolume = useManualDeleteStore(
    (s) => s.checkingPathsByVolume,
  );
  const inspectVisibleFilesSafety = useManualDeleteStore(
    (s) => s.inspectVisibleFilesSafety,
  );
  const setReadOnlyProtectedView = useManualDeleteStore(
    (s) => s.setReadOnlyProtectedView,
  );
  const revokeBackendAuthorizations = useManualDeleteStore(
    (s) => s.revokeBackendAuthorizations,
  );

  const handleSelectOverviewLargestScope = (nextScope: LargestFilesScope) => {
    setLargestScope(nextScope);
    if (selectedVolumeId !== null) {
      setReadOnlyProtectedView(
        selectedVolumeId,
        nextScope === "system_and_protected",
      );
      revokeBackendAuthorizations({ volumeId: selectedVolumeId });
    }
  };

  const handleSetHeroMode = (next: OrbitHeroMode) => {
    setHeroMode(next);
    if (typeof window !== "undefined") {
      try {
        window.localStorage?.setItem(HERO_MODE_STORAGE_KEY, next);
      } catch {
        // Non-fatal
      }
    }
  };

  const unitSystem = settings.unitSystem;
  const cap = selectedVolume?.capacity ?? null;

  const isScanningAny =
    isStartingScan ||
    (activeScan !== null &&
      (activeScan.status === "running" || activeScan.status === "cancelling"));
  const isScanningSelected =
    selectedVolume !== null &&
    activeScan !== null &&
    activeScan.volumeId === selectedVolume.volumeId &&
    (activeScan.status === "running" || activeScan.status === "cancelling");

  const isVolumeReadableForScan =
    selectedVolume !== null &&
    (selectedVolume.status === "ready" ||
      selectedVolume.unavailableReason === "unreliable_volume_total");

  // Load largest files lazily when a usable nested scan exists and user views Largest files
  const activeScanId = usableScanSummary?.scanId ?? null;
  const hasNestedTree = usableScanSummary?.hasNestedTree ?? false;
  const largestView =
    selectedVolumeId !== null ? largestFilesByVolume[selectedVolumeId] : undefined;

  useEffect(() => {
    if (
      shelfTab === "largest_files" &&
      selectedVolumeId !== null &&
      activeScanId !== null &&
      hasNestedTree &&
      (largestView?.scanId !== activeScanId ||
        largestView?.scope !== largestScope) &&
      !largestView?.isLoading
    ) {
      void loadLargestFiles(
        selectedVolumeId,
        activeScanId,
        null,
        100,
        largestScope,
      );
    }
  }, [
    shelfTab,
    largestScope,
    selectedVolumeId,
    activeScanId,
    hasNestedTree,
    largestView?.scanId,
    largestView?.scope,
    largestView?.isLoading,
    loadLargestFiles,
  ]);

  const liveSafetyForVolume = useMemo(
    () =>
      selectedVolumeId !== null ? (safetyByVolume[selectedVolumeId] ?? {}) : {},
    [safetyByVolume, selectedVolumeId],
  );
  const checkingForVolume = useMemo(
    () =>
      selectedVolumeId !== null
        ? (checkingPathsByVolume[selectedVolumeId] ?? {})
        : {},
    [checkingPathsByVolume, selectedVolumeId],
  );

  useEffect(() => {
    if (
      shelfTab !== "largest_files" ||
      largestScope === "system_and_protected" ||
      selectedVolumeId === null ||
      activeScanId === null ||
      !largestView ||
      largestView.scanId !== activeScanId ||
      largestView.scope !== largestScope
    ) {
      return;
    }
    const visiblePaths = largestView.items.slice(0, 4).map((f) => f.path);
    if (visiblePaths.length > 0) {
      void inspectVisibleFilesSafety(
        selectedVolumeId,
        activeScanId,
        visiblePaths,
      );
    }
  }, [
    activeScanId,
    inspectVisibleFilesSafety,
    largestScope,
    largestView,
    selectedVolumeId,
    shelfTab,
  ]);

  const topFolders = useMemo(
    () =>
      (usableScanSummary?.topEntries ?? []).filter(
        (e) => e.kind === "directory" && e.allocatedBytes > 0,
      ),
    [usableScanSummary],
  );

  const orbitCallouts = useMemo(
    () => computeOrbitCallouts(topFolders),
    [topFolders],
  );

  const planet = useMemo(
    () => resolveOrbitPlanetForVolume(selectedVolume, volumes),
    [selectedVolume, volumes],
  );

  // Build truthful segmented capacity bar proportions from Windows totalBytes & usedBytes
  const capacitySegments = useMemo(() => {
    if (!cap || cap.totalBytes <= 0) {
      return [];
    }
    const usedRatio = Math.min(
      1,
      Math.max(0, cap.usedBytes / cap.totalBytes),
    );
    if (topFolders.length === 0 || !usableScanSummary) {
      return usedRatio > 0
        ? [
            {
              key: "__used__",
              folderName: null as string | null,
              label: `Windows used space (${formatBytesCompact(cap.usedBytes, unitSystem)})`,
              widthPct: usedRatio * 100,
              color: "#A99BFF",
            },
          ]
        : [];
    }

    const topFour = topFolders.slice(0, 4);
    const topFourSum = topFour.reduce((acc, f) => acc + f.allocatedBytes, 0);
    // Scale within Windows' authoritative used share so segments never exceed Windows used space
    const denom = Math.max(cap.usedBytes, topFourSum, 1);
    const segs: {
      key: string;
      folderName: string | null;
      label: string;
      widthPct: number;
      color: string;
    }[] = [];
    let allocatedPct = 0;

    topFour.forEach((folder, idx) => {
      const palette = getOrbitPaletteByRank(idx);
      const pct = Math.max(
        1.2,
        (folder.allocatedBytes / denom) * (usedRatio * 100),
      );
      if (allocatedPct + pct <= usedRatio * 100 + 0.2) {
        segs.push({
          key: folder.name,
          folderName: folder.name,
          label: `${folder.name} · ${formatBytesCompact(folder.allocatedBytes, unitSystem)} estimated`,
          widthPct: Math.min(pct, usedRatio * 100 - allocatedPct),
          color: palette.bar,
        });
        allocatedPct += pct;
      }
    });

    const remainderPct = usedRatio * 100 - allocatedPct;
    if (remainderPct > 1.2) {
      const remainderBytes = Math.max(0, cap.usedBytes - topFourSum);
      segs.push({
        key: "__other_used__",
        folderName: null,
        label: `Other & system usage · ${formatBytesCompact(remainderBytes, unitSystem)}`,
        widthPct: remainderPct,
        color: "#4A5575",
      });
    }
    return segs;
  }, [cap, topFolders, unitSystem, usableScanSummary]);

  // Measured recent free-space change from actual observations or snapshot comparison
  const recentChangeSummary = useMemo(() => {
    const compDelta = detectiveView?.comparison?.windowsFreeDeltaBytes ?? null;
    if (compDelta !== null && Math.abs(compDelta) >= 16 * 1024 * 1024) {
      const absStr = formatBytesCompact(Math.abs(compDelta), unitSystem);
      return {
        hasData: true,
        headline:
          compDelta < 0 ? `${absStr} less free` : `${absStr} more free`,
        subline: "What changed between saved scans?",
      };
    }

    if (observations.length >= 2) {
      const first = observations[0]!;
      const last = observations[observations.length - 1]!;
      const delta = last.freeBytes - first.freeBytes;
      if (Math.abs(delta) >= 16 * 1024 * 1024) {
        const absStr = formatBytesCompact(Math.abs(delta), unitSystem);
        return {
          hasData: true,
          headline: delta < 0 ? `${absStr} less free` : `${absStr} more free`,
          subline: "What changed this week?",
        };
      }
      return {
        hasData: true,
        headline: "Free space steady",
        subline: "What changed this week?",
      };
    }

    return {
      hasData: false,
      headline: "Track space changes",
      subline: "Save a scan or enable monitoring to see what changed",
    };
  }, [detectiveView?.comparison?.windowsFreeDeltaBytes, observations, unitSystem]);

  const navigateToChanges = () => {
    if (onOpenChanges) {
      onOpenChanges();
    } else if (onOpenDetective) {
      onOpenDetective();
    } else if (onOpenHistory) {
      onOpenHistory();
    }
  };

  const scanTimestampNote = useMemo(() => {
    if (isScanningSelected && activeScan) {
      if (activeScan.filesCount > 0) {
        return `${activeScan.filesCount.toLocaleString()} files · ${formatBytesCompact(activeScan.scannedAllocatedBytes, unitSystem)}`;
      }
      return "Scanning drive…";
    }
    if (isCleanupScanRunning) {
      return "Temporary-file check running…";
    }
    if (usableScanSummary) {
      const rel = formatRelativeScanTime(usableScanSummary.finishedAt);
      if (
        lastScanAttempt &&
        lastScanAttempt.outcome === "cancelled" &&
        lastScanAttempt.scanId !== usableScanSummary.scanId
      ) {
        return `${rel} · Cancel kept previous scan`;
      }
      return rel;
    }
    if (lastScanAttempt?.outcome === "cancelled") {
      return "Scan cancelled";
    }
    return null;
  }, [
    activeScan,
    isCleanupScanRunning,
    isScanningSelected,
    lastScanAttempt,
    unitSystem,
    usableScanSummary,
  ]);

  const freeHeroParts =
    selectedVolume?.status === "ready" && cap
      ? splitBytesParts(cap.freeBytes, unitSystem)
      : null;

  return (
    <div className="flex flex-1 flex-col">
      {/* Top Dark Sky Hero Band — stays dark sky in both Dark and Light themes */}
      <section
        aria-label="Drive overview"
        style={{
          backgroundImage:
            "radial-gradient(circle at 68% 46%, rgba(92, 76, 190, 0.16) 0%, rgba(10, 14, 24, 0) 58%)",
        }}
        className="relative w-full border-b border-[#182034] bg-[var(--color-bg-hero)] px-6 py-5 text-[#F4F3FF] sm:px-8 lg:py-6"
      >
        <div className="mx-auto w-full max-w-[1380px]">
          {error ? (
            <div className="mb-4">
              <ErrorBanner
                title="Could not read Windows volumes"
                message={error.message}
                details={error.details}
                onRetry={onRefresh}
              />
            </div>
          ) : null}
          {volumeDetailError ? (
            <div className="mb-4">
              <ErrorBanner
                title="Drive status update problem"
                message={volumeDetailError.message}
                details={volumeDetailError.details}
                onRetry={onRefresh}
              />
            </div>
          ) : null}
          {scanError ? (
            <div className="mb-4">
              <ErrorBanner
                title="Scan could not start"
                message={scanError.message}
                details={scanError.details}
              />
            </div>
          ) : null}

          <div className="grid grid-cols-1 items-center gap-6 md:grid-cols-[minmax(268px,34%)_minmax(0,66%)] lg:gap-8">
            {/* Left 34%: Drive Picker, Big Free Space Figure, Capacity Bar, Scan Action */}
            <div className="flex flex-col gap-5">
              <div>
                <OrbitDrivePicker
                  volumes={volumes}
                  selectedVolume={selectedVolume}
                  unitSystem={unitSystem}
                  onSelectVolume={onSelectVolume}
                  variant="hero"
                />
              </div>

              {isInitialLoading && !selectedVolume ? (
                <div className="space-y-3 py-2">
                  <div className="h-12 w-44 rounded-lg bg-[#182034]" />
                  <div className="h-2.5 w-full rounded-full bg-[#182034]" />
                </div>
              ) : selectedVolume && freeHeroParts && cap ? (
                <div className="space-y-3.5">
                  <div
                    aria-label={`${freeHeroParts.value} ${freeHeroParts.unit} free on ${formatOrbitDriveTitle(selectedVolume)}`}
                    className="flex items-baseline gap-2 tabular-nums"
                  >
                    <span className="text-[48px] leading-none font-semibold tracking-tight text-white sm:text-[56px]">
                      {freeHeroParts.value}
                    </span>
                    <span className="text-[22px] font-bold text-white sm:text-[25px]">
                      {freeHeroParts.unit}
                    </span>
                    <span className="text-[19px] font-normal text-[#C3CBE0] sm:text-[21px]">
                      free
                    </span>
                  </div>

                  {/* Segmented capacity bar matching folder colors across shortcut, tile, and map */}
                  <div className="max-w-[330px] space-y-2">
                    <div
                      role="img"
                      aria-label={`${formatBytesCompact(cap.usedBytes, unitSystem)} used of ${formatBytesCompact(cap.totalBytes, unitSystem)} total`}
                      className="flex h-2.5 w-full overflow-hidden rounded-full bg-[#242C42] p-[1px]"
                    >
                      {capacitySegments.map((seg, idx) => {
                        const isHighlighted =
                          seg.folderName !== null &&
                          hoveredFolderName === seg.folderName;
                        return (
                          <div
                            key={seg.key}
                            title={seg.label}
                            onMouseEnter={() => {
                              if (seg.folderName) {
                                setHoveredFolderName(seg.folderName);
                              }
                            }}
                            onMouseLeave={() => setHoveredFolderName(null)}
                            onClick={() => {
                              if (seg.folderName) {
                                onOpenRootFolder(seg.folderName);
                              }
                            }}
                            style={{
                              width: `${seg.widthPct}%`,
                              backgroundColor: seg.color,
                            }}
                            className={`h-full transition-opacity ${
                              seg.folderName ? "cursor-pointer" : ""
                            } ${idx > 0 ? "ml-[2px]" : ""} ${
                              hoveredFolderName !== null && !isHighlighted
                                ? "opacity-50"
                                : "opacity-100"
                            }`}
                          />
                        );
                      })}
                    </div>

                    <div className="flex items-center justify-between text-xs text-[#9EA7C0] tabular-nums">
                      <span>
                        {formatBytesCompact(cap.usedBytes, unitSystem)} used
                      </span>
                      <span>
                        {formatBytesCompact(cap.totalBytes, unitSystem)} total
                      </span>
                    </div>

                    {selectedVolume?.capacityNote ? (
                      <p
                        data-testid="volume-capacity-note"
                        className="text-[11px] leading-snug text-[#8C95B1]"
                      >
                        {selectedVolume.capacityNote}
                      </p>
                    ) : null}
                  </div>
                </div>
              ) : selectedVolume ? (
                <div
                  role="status"
                  className="max-w-[330px] rounded-xl border border-[#313B56] bg-[#141A2C] p-3.5 text-xs"
                >
                  <div className="font-semibold text-[#FF9BA2]">
                    {selectedVolume.unavailableReason === "locked"
                      ? "Drive is locked"
                      : selectedVolume.unavailableReason === "media_not_present"
                        ? "No media in drive"
                        : selectedVolume.unavailableReason === "access_denied"
                          ? `Access denied by ${platformProfile.osDisplayName}`
                          : `${platformProfile.osDisplayName} capacity unavailable`}
                  </div>
                  <p className="mt-1 text-[#A2ABC2]">
                    {selectedVolume.statusMessage ??
                      `${platformProfile.osDisplayName} could not read free space on this volume under standard user permissions.`}
                  </p>
                  {selectedVolume.callerAvailableFreeBytes !== null ? (
                    <p className="mt-1.5 font-mono text-[#D5DCF0] tabular-nums">
                      Available to your account:{" "}
                      {formatBytes(
                        selectedVolume.callerAvailableFreeBytes,
                        unitSystem,
                      )}
                    </p>
                  ) : null}
                </div>
              ) : null}

              {/* Scan Action & Last Scan Time */}
              <div className="flex flex-wrap items-center gap-x-3.5 gap-y-2 pt-0.5">
                {isScanningSelected ? (
                  <button
                    type="button"
                    disabled={isCancellingScan}
                    onClick={onCancelScan}
                    className="inline-flex h-11 cursor-pointer items-center gap-2 rounded-xl border border-[#445074] bg-[#1B2237] px-5 text-[13px] font-semibold text-[#F4F3FF] transition-colors hover:bg-[#242E49] disabled:opacity-50"
                  >
                    {isCancellingScan ? (
                      <Loader2
                        className="h-4 w-4 animate-spin"
                        aria-hidden="true"
                      />
                    ) : (
                      <X className="h-4 w-4" aria-hidden="true" />
                    )}
                    <span>{isCancellingScan ? "Cancelling…" : "Cancel"}</span>
                  </button>
                ) : (
                  <button
                    type="button"
                    disabled={
                      !isVolumeReadableForScan ||
                      isScanningAny ||
                      isCleanupScanRunning
                    }
                    onClick={() => {
                      if (selectedVolume) {
                        onStartScan(selectedVolume.volumeId);
                      }
                    }}
                    className="inline-flex h-11 cursor-pointer items-center gap-2.5 rounded-xl bg-[#B3A6FF] px-5 text-[13px] font-semibold text-[#0B0F19] shadow-[0_6px_22px_rgba(169,155,255,0.24)] transition-colors hover:bg-[#C4B9FF] disabled:cursor-not-allowed disabled:opacity-45"
                  >
                    <Scan className="h-4 w-4" aria-hidden="true" />
                    <span>Scan drive</span>
                  </button>
                )}

                {scanTimestampNote ? (
                  <span className="text-xs text-[#9EA7C0] tabular-nums">
                    {scanTimestampNote}
                  </span>
                ) : null}
              </div>
            </div>

            {/* Right 66%: Orbit Planet Stage OR Proportional Size Map */}
            <div className="relative flex min-h-[270px] flex-col justify-center">
              {heroMode === "orbit" ? (
                <div className="relative mx-auto aspect-[1320/720] max-h-[348px] w-full">
                  {/* Decorative Planet Artwork (1320 × 720 aspect ratio preserved, outer ~9.5% feathered) */}
                  <img
                    src={planet.imageUrl}
                    alt=""
                    aria-hidden="true"
                    draggable={false}
                    className="orbit-planet-feathered pointer-events-none h-full w-full object-contain select-none"
                  />

                  {/* Brief scan sweep ONLY while actively scanning (respects reduced motion) */}
                  {isScanningSelected && !reducedMotion ? (
                    <div
                      aria-hidden="true"
                      className="pointer-events-none absolute inset-0 overflow-hidden rounded-3xl"
                    >
                      <div
                        style={{
                          background:
                            "linear-gradient(90deg, transparent 0%, rgba(179,166,255,0.16) 50%, transparent 100%)",
                        }}
                        className="orbit-scan-sweep h-full w-1/2"
                      />
                    </div>
                  ) : null}

                  {/* Fine Leader Lines & Crisp Circular Ring Anchor Dots for the 3 Largest Scanned Folders */}
                  {orbitCallouts.length > 0 ? (
                    <>
                      <svg
                        viewBox="0 0 100 100"
                        preserveAspectRatio="none"
                        aria-hidden="true"
                        className="pointer-events-none absolute inset-0 h-full w-full"
                      >
                        {orbitCallouts.map((c) => {
                          const palette = getOrbitPaletteByRank(c.rank);
                          const isHighlighted =
                            hoveredFolderName === c.entry.name;
                          return (
                            <line
                              key={`line-${c.entry.name}`}
                              x1={c.centerX}
                              y1={c.centerY}
                              x2={c.anchorX}
                              y2={c.anchorY}
                              opacity={
                                hoveredFolderName !== null && !isHighlighted
                                  ? 0.35
                                  : 0.85
                              }
                              stroke={
                                isHighlighted
                                  ? palette.dot
                                  : "rgba(226, 232, 255, 0.36)"
                              }
                              strokeWidth={isHighlighted ? "0.42" : "0.26"}
                            />
                          );
                        })}
                      </svg>
                      {orbitCallouts.map((c) => {
                        const isHighlighted =
                          hoveredFolderName === c.entry.name;
                        return (
                          <span
                            key={`dot-${c.entry.name}`}
                            aria-hidden="true"
                            style={{
                              left: `${c.anchorX}%`,
                              top: `${c.anchorY}%`,
                              transform: "translate(-50%, -50%)",
                            }}
                            className={`pointer-events-none absolute rounded-full bg-[#F6F5FF] transition-all ${
                              isHighlighted
                                ? "h-2 w-2 opacity-100 shadow-[0_0_10px_rgba(246,245,255,0.9)]"
                                : hoveredFolderName !== null
                                  ? "h-1.5 w-1.5 opacity-40"
                                  : "h-1.5 w-1.5 opacity-90 shadow-[0_0_6px_rgba(246,245,255,0.65)]"
                            }`}
                          />
                        );
                      })}
                    </>
                  ) : null}

                  {/* Three Real, Keyboard-Accessible Folder Shortcuts Above the Planet */}
                  {orbitCallouts.map((c) => {
                    const palette = getOrbitPaletteByRank(c.rank);
                    const isHighlighted = hoveredFolderName === c.entry.name;
                    const compactSize = formatBytesCompact(
                      c.entry.allocatedBytes,
                      unitSystem,
                    );
                    return (
                      <button
                        key={c.entry.name}
                        type="button"
                        title={`Open ${c.entry.name} (${formatBytes(c.entry.allocatedBytes, unitSystem)} estimated)`}
                        aria-label={`Open folder ${c.entry.name}, ${compactSize} estimated`}
                        onMouseEnter={() => setHoveredFolderName(c.entry.name)}
                        onMouseLeave={() => setHoveredFolderName(null)}
                        onFocus={() => setHoveredFolderName(c.entry.name)}
                        onBlur={() => setHoveredFolderName(null)}
                        onClick={() => onOpenRootFolder(c.entry.name)}
                        style={{
                          left: `${c.centerX}%`,
                          top: `${c.centerY}%`,
                          transform: "translate(-50%, -50%)",
                        }}
                        className={`absolute z-10 flex max-w-[186px] min-w-[114px] cursor-pointer flex-col gap-0.5 rounded-2xl border px-3.5 py-2 text-left backdrop-blur-md transition-all ${
                          isHighlighted
                            ? "border-[#B4A7FF] bg-[#192038]/95 shadow-[0_0_24px_rgba(179,166,255,0.32)]"
                            : "border-white/14 bg-[#121729]/86 shadow-xl hover:border-white/30"
                        }`}
                      >
                        <span className="flex items-center gap-1.5 text-xs font-medium text-[#E5E9F8]">
                          <span
                            aria-hidden="true"
                            style={{ backgroundColor: palette.dot }}
                            className="h-2 w-2 shrink-0 rounded-full"
                          />
                          <span className="truncate">{c.entry.name}</span>
                        </span>
                        <span className="pl-3.5 text-[16px] leading-snug font-bold text-white tabular-nums">
                          {compactSize}
                        </span>
                      </button>
                    );
                  })}
                </div>
              ) : (
                <div className="pb-11">
                  <OrbitSizeMapStage
                    entries={usableScanSummary?.topEntries ?? []}
                    scannedAllocatedBytes={
                      usableScanSummary?.scannedAllocatedBytes ?? 0
                    }
                    windowsUsedBytes={cap?.usedBytes ?? null}
                    windowsFreeBytes={cap?.freeBytes ?? null}
                    skippedTotalCount={
                      (usableScanSummary?.skippedAccessDeniedCount ?? 0) +
                      (usableScanSummary?.skippedReparseCount ?? 0) +
                      (usableScanSummary?.skippedIoErrorCount ?? 0)
                    }
                    unitSystem={unitSystem}
                    reducedMotion={reducedMotion}
                    hoveredEntryName={hoveredFolderName}
                    onHoverEntry={setHoveredFolderName}
                    onActivateEntry={(entry) => {
                      if (!entry.name) {
                        onOpenExplorer();
                      } else if (entry.kind === "directory") {
                        onOpenRootFolder(entry.name);
                      } else {
                        onOpenExplorer();
                      }
                    }}
                  />
                </div>
              )}

              {/* Instant Orbit / Size map Mode Toggle */}
              <div
                role="group"
                aria-label="Drive visual mode"
                className="mt-2 flex items-center justify-end md:absolute md:right-0 md:bottom-0 md:mt-0"
              >
                <div className="inline-flex items-center rounded-xl border border-[#27314A] bg-[#101524]/92 p-1 shadow-lg">
                  <button
                    type="button"
                    aria-pressed={heroMode === "orbit"}
                    onClick={() => handleSetHeroMode("orbit")}
                    className={`inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                      heroMode === "orbit"
                        ? "bg-[#1E2740] text-white shadow-sm"
                        : "text-[#9AA3BC] hover:text-white"
                    }`}
                  >
                    <Orbit className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>Orbit</span>
                  </button>
                  <button
                    type="button"
                    aria-pressed={heroMode === "size_map"}
                    onClick={() => handleSetHeroMode("size_map")}
                    className={`inline-flex cursor-pointer items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition-colors ${
                      heroMode === "size_map"
                        ? "bg-[#1E2740] text-white shadow-sm"
                        : "text-[#9AA3BC] hover:text-white"
                    }`}
                  >
                    <LayoutGrid className="h-3.5 w-3.5" aria-hidden="true" />
                    <span>Size map</span>
                  </button>
                </div>
              </div>
            </div>
          </div>
        </div>
      </section>

      {/* Lower Canvas: Action Cards + Top Folders / Largest Files Shelf */}
      <div className="mx-auto flex w-full max-w-[1380px] flex-1 flex-col gap-6 px-6 py-6 sm:px-8">
        {/* Short Row: Cleanup Card & Recent Space Change Card */}
        <div className="grid grid-cols-1 gap-4 md:grid-cols-2">
          {/* Left: Temporary Files Card (strictly separate from general scan) */}
          <button
            type="button"
            onClick={() => {
              if (cleanupPreviewForVolume) {
                onOpenCleanup?.();
              } else if (onFindTemporaryFiles) {
                onFindTemporaryFiles();
              } else {
                onOpenCleanup?.();
              }
            }}
            className="group flex cursor-pointer items-center justify-between gap-4 rounded-[var(--radius-lg)] border border-[var(--color-cleanup-card-border)] bg-[var(--color-cleanup-card-bg)] px-5 py-4 text-left transition-all hover:brightness-105"
          >
            <div className="flex min-w-0 items-center gap-3.5">
              <span className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl bg-[var(--color-cleanup-icon-bg)] text-[var(--color-cleanup-accent)]">
                {isCleanupScanRunning ? (
                  <Loader2 className="h-5 w-5 animate-spin" aria-hidden="true" />
                ) : (
                  <Sparkles className="h-5 w-5" aria-hidden="true" />
                )}
              </span>

              <div className="min-w-0">
                {isCleanupScanRunning ? (
                  <>
                    <div className="text-[15px] font-semibold text-[var(--color-text-primary)]">
                      Checking temporary files…
                    </div>
                    <div className="text-xs text-[var(--color-text-secondary)]">
                      Scanning known Windows and app temp locations
                    </div>
                  </>
                ) : cleanupPreviewForVolume ? (
                  cleanupPreviewForVolume.candidates.length > 0 ? (
                    <>
                      <div className="text-[16px] font-semibold text-[var(--color-text-primary)] tabular-nums">
                        {formatBytesCompact(
                          cleanupPreviewForVolume.totalAllocatedBytes,
                          unitSystem,
                        )}{" "}
                        to review
                      </div>
                      <div className="text-xs text-[var(--color-text-secondary)] tabular-nums">
                        {cleanupPreviewForVolume.candidates.length.toLocaleString()}{" "}
                        temporary{" "}
                        {cleanupPreviewForVolume.candidates.length === 1
                          ? "file"
                          : "files"}
                      </div>
                    </>
                  ) : (
                    <>
                      <div className="text-[15px] font-semibold text-[var(--color-text-primary)]">
                        No temporary files to review
                      </div>
                      <div className="text-xs text-[var(--color-text-secondary)]">
                        Checked known Windows and app temp locations
                      </div>
                    </>
                  )
                ) : (
                  <>
                    <div className="text-[15px] font-semibold text-[var(--color-text-primary)]">
                      Find temporary files
                    </div>
                    <div className="text-xs text-[var(--color-text-secondary)]">
                      Check safe Windows and app temp locations on this drive
                    </div>
                  </>
                )}
              </div>
            </div>

            <span className="inline-flex shrink-0 items-center gap-1.5 text-xs font-semibold text-[var(--color-cleanup-accent)]">
              <span>
                {cleanupPreviewForVolume &&
                cleanupPreviewForVolume.candidates.length > 0
                  ? "Review files"
                  : cleanupPreviewForVolume
                    ? "Open Cleanup"
                    : "Find temporary files"}
              </span>
              <ArrowRight
                className="h-4 w-4 transition-transform group-hover:translate-x-0.5"
                aria-hidden="true"
              />
            </span>
          </button>

          {/* Right: Recent Space Change Card */}
          <button
            type="button"
            onClick={navigateToChanges}
            className="group flex cursor-pointer items-center justify-between gap-4 rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-5 py-4 text-left transition-colors hover:bg-[var(--color-bg-elevated)]"
          >
            <div className="min-w-0">
              <div className="text-[16px] font-semibold text-[var(--color-text-primary)] tabular-nums">
                {recentChangeSummary.headline}
              </div>
              <div className="mt-0.5 text-xs text-[var(--color-text-secondary)]">
                {recentChangeSummary.subline}
              </div>
            </div>

            <div className="flex shrink-0 items-center gap-3">
              {recentChangeSummary.hasData ? (
                <MiniSpaceSparkline observations={observations} />
              ) : null}
              <ChevronRight
                className="h-4 w-4 text-[var(--color-text-secondary)] transition-transform group-hover:translate-x-0.5"
                aria-hidden="true"
              />
            </div>
          </button>
        </div>

        {/* Bottom Shelf: Top folders | Largest files + View all */}
        <section aria-label="Drive items preview" className="space-y-3.5">
          <div className="flex items-center justify-between border-b border-[var(--color-border-subtle)]">
            <div
              role="tablist"
              aria-label="Preview folders or largest files"
              className="flex items-center gap-5"
            >
              <button
                type="button"
                role="tab"
                aria-selected={shelfTab === "top_folders"}
                onClick={() => setShelfTab("top_folders")}
                className={`relative cursor-pointer pb-2.5 text-[14px] transition-colors ${
                  shelfTab === "top_folders"
                    ? "font-semibold text-[var(--color-text-primary)]"
                    : "font-medium text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                <span>Top folders</span>
                {shelfTab === "top_folders" ? (
                  <span
                    aria-hidden="true"
                    className="absolute right-0 bottom-0 left-0 h-[2px] rounded-full bg-[var(--color-accent-text)]"
                  />
                ) : null}
              </button>

              <button
                type="button"
                role="tab"
                aria-selected={shelfTab === "largest_files"}
                onClick={() => setShelfTab("largest_files")}
                className={`relative cursor-pointer pb-2.5 text-[14px] transition-colors ${
                  shelfTab === "largest_files"
                    ? "font-semibold text-[var(--color-text-primary)]"
                    : "font-medium text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                }`}
              >
                <span>Large user files</span>
                {shelfTab === "largest_files" ? (
                  <span
                    aria-hidden="true"
                    className="absolute right-0 bottom-0 left-0 h-[2px] rounded-full bg-[var(--color-accent-text)]"
                  />
                ) : null}
              </button>
            </div>

            <div className="flex flex-wrap items-center gap-2.5 pb-2">
              {shelfTab === "largest_files" &&
              usableScanSummary?.hasNestedTree ? (
                <div
                  role="group"
                  aria-label="Largest files safety filter"
                  className="inline-flex items-center rounded-full border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] p-0.5 text-[11px]"
                >
                  {(
                    [
                      { id: "user_files", label: "Large user files" },
                      { id: "all_files", label: "All files" },
                      {
                        id: "system_and_protected",
                        label: "System & protected",
                      },
                    ] as const
                  ).map((opt) => {
                    const active = largestScope === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        aria-pressed={active}
                        onClick={() => handleSelectOverviewLargestScope(opt.id)}
                        className={`cursor-pointer rounded-full px-2.5 py-0.5 font-medium transition-colors ${
                          active
                            ? "bg-[var(--color-accent-soft)] text-[var(--color-text-primary)]"
                            : "text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                        }`}
                      >
                        {opt.label}
                      </button>
                    );
                  })}
                </div>
              ) : null}

              {usableScanSummary ? (
                <button
                  type="button"
                  onClick={() => {
                    if (shelfTab === "largest_files" && onOpenLargestFilesAll) {
                      onOpenLargestFilesAll();
                    } else {
                      onOpenExplorer();
                    }
                  }}
                  className="inline-flex cursor-pointer items-center gap-1 text-xs font-semibold text-[var(--color-accent-text)] hover:underline"
                >
                  <span>View all</span>
                  <ArrowUpRight className="h-3.5 w-3.5" aria-hidden="true" />
                </button>
              ) : null}
            </div>
          </div>

          {shelfTab === "top_folders" ? (
            topFolders.length > 0 ? (
              <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
                {topFolders.slice(0, 4).map((folder, idx) => {
                  const palette = getOrbitPaletteByRank(idx);
                  const isHighlighted = hoveredFolderName === folder.name;
                  return (
                    <button
                      key={folder.name}
                      type="button"
                      title={`${folder.name} · ${formatBytes(folder.allocatedBytes, unitSystem)} estimated`}
                      onMouseEnter={() => setHoveredFolderName(folder.name)}
                      onMouseLeave={() => setHoveredFolderName(null)}
                      onFocus={() => setHoveredFolderName(folder.name)}
                      onBlur={() => setHoveredFolderName(null)}
                      onClick={() => onOpenRootFolder(folder.name)}
                      className={`group flex cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-lg)] border px-4 py-3.5 text-left transition-all ${
                        isHighlighted
                          ? "border-[var(--color-accent)] bg-[var(--color-bg-elevated)] shadow-md"
                          : "border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] hover:bg-[var(--color-bg-elevated)]"
                      }`}
                    >
                      <div className="flex min-w-0 items-center gap-3.5">
                        <LayeredFolderIcon
                          folderName={folder.name}
                          palette={palette}
                        />
                        <div className="min-w-0">
                          <div className="truncate text-[14px] font-semibold text-[var(--color-text-primary)]">
                            {folder.name}
                          </div>
                          <div className="mt-0.5 text-xs text-[var(--color-text-secondary)] tabular-nums">
                            {formatBytesCompact(
                              folder.allocatedBytes,
                              unitSystem,
                            )}
                          </div>
                        </div>
                      </div>
                      <ChevronRight
                        className="h-4 w-4 shrink-0 text-[var(--color-text-secondary)] transition-transform group-hover:translate-x-0.5"
                        aria-hidden="true"
                      />
                    </button>
                  );
                })}
              </div>
            ) : (
              <div className="rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-5 py-6 text-center text-xs text-[var(--color-text-secondary)]">
                {usableScanSummary
                  ? "No non-empty folders were found at the root of this drive."
                  : "Scan this drive to discover its largest folders."}
              </div>
            )
          ) : !usableScanSummary ? (
            <div className="rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-5 py-6 text-center text-xs text-[var(--color-text-secondary)]">
              Scan this drive to see its largest individual files.
            </div>
          ) : !usableScanSummary.hasNestedTree ? (
            <div className="rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-5 py-6 text-center text-xs text-[var(--color-text-secondary)]">
              Re-scan this drive once to index individual nested files.
            </div>
          ) : largestView?.isLoading ? (
            <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
              {[0, 1, 2, 3].map((n) => (
                <div
                  key={n}
                  className="h-[72px] rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)]"
                />
              ))}
            </div>
          ) : largestView && largestView.items.length > 0 ? (
            <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2 lg:grid-cols-4">
              {largestView.items.slice(0, 4).map((file) => {
                const hint = file.safetyHint;
                const fKey = normalizeWinPathKey(file.path);
                const isReadOnlyScope =
                  largestScope === "system_and_protected";
                const liveItem = isReadOnlyScope
                  ? undefined
                  : liveSafetyForVolume[fKey];
                const isProtected =
                  isReadOnlyScope ||
                  hint?.safetyClass === "protected" ||
                  liveItem?.safetyClass === "protected";
                const isChecking =
                  !isProtected &&
                  !liveItem &&
                  Boolean(fKey && checkingForVolume[fKey]);
                const isApprovedUserFile =
                  !isProtected &&
                  liveItem?.safetyClass === "ordinary_eligible_user_file" &&
                  liveItem.canManualDelete === true;
                const isCheckRequired = !isProtected && !isApprovedUserFile;
                const statusBadge = isProtected
                  ? (liveItem?.badgeLabel ?? hint?.badgeLabel ?? "Protected")
                  : formatNonProtectedFileBadge(hint, liveItem, isChecking);
                return (
                  <button
                    key={file.path}
                    type="button"
                    title={`${file.path} · ${formatBytes(file.allocatedBytes, unitSystem)} estimated · ${statusBadge}`}
                    onClick={() => {
                      if (onOpenLargestFileItem) {
                        onOpenLargestFileItem(file);
                      } else {
                        onOpenExplorer();
                      }
                    }}
                    className="group flex cursor-pointer items-center justify-between gap-3 rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-4 py-3.5 text-left transition-colors hover:bg-[var(--color-bg-elevated)]"
                  >
                    <div className="flex min-w-0 items-center gap-3">
                      <FileOrFolderBadgeIcon
                        isDirectory={false}
                        name={file.name}
                        category={file.category}
                      />
                      <div className="min-w-0">
                        <div className="truncate text-[13px] font-semibold text-[var(--color-text-primary)]">
                          {file.name}
                        </div>
                        <div className="mt-0.5 flex items-center gap-1.5 text-xs text-[var(--color-text-secondary)] tabular-nums">
                          <span>
                            {formatBytesCompact(
                              file.allocatedBytes,
                              unitSystem,
                            )}
                          </span>
                          <span aria-hidden="true">&middot;</span>
                          <span className="inline-flex min-w-0 items-center gap-1 truncate text-[11px]">
                            {isProtected ? (
                              <Lock
                                className="h-3 w-3 shrink-0 text-[var(--color-text-muted)]"
                                aria-hidden="true"
                              />
                            ) : isChecking ? (
                              <Loader2
                                className="h-3 w-3 shrink-0 animate-spin text-[var(--color-text-muted)]"
                                aria-hidden="true"
                              />
                            ) : isCheckRequired ? (
                              <ShieldAlert
                                className="h-3 w-3 shrink-0 text-[var(--color-warning)]"
                                aria-hidden="true"
                              />
                            ) : null}
                            <span className="truncate">{statusBadge}</span>
                          </span>
                        </div>
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          ) : (
            <div className="space-y-2 rounded-[var(--radius-lg)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-5 py-6 text-center text-xs text-[var(--color-text-secondary)]">
              <div>
                {largestScope === "user_files"
                  ? "No large ordinary user files found in this scan."
                  : largestScope === "system_and_protected"
                    ? "No system or protected files found in this scan."
                    : "No individual files found in this scan."}
              </div>
              {largestScope === "user_files" &&
              (largestView?.protectedFilesMatched ?? 0) > 0 ? (
                <div>
                  <span>
                    {(
                      largestView?.protectedFilesMatched ?? 0
                    ).toLocaleString()}{" "}
                    protected system, app, or game{" "}
                    {largestView?.protectedFilesMatched === 1
                      ? "file is"
                      : "files are"}{" "}
                    counted in Windows used space.{" "}
                  </span>
                  <button
                    type="button"
                    onClick={() =>
                      handleSelectOverviewLargestScope("system_and_protected")
                    }
                    className="cursor-pointer font-semibold text-[var(--color-accent-text)] hover:underline"
                  >
                    Inspect System &amp; protected (read-only)
                  </button>
                </div>
              ) : null}
            </div>
          )}
        </section>

        {/* Technical Scan & Windows Accounting Details kept clean inside Details disclosure */}
        {usableScanSummary ? (
          <details className="rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-4 py-2.5 text-xs text-[var(--color-text-secondary)]">
            <summary className="cursor-pointer font-medium text-[var(--color-text-primary)] select-none">
              Details · Scan coverage and Windows space comparison
            </summary>
            <div className="selectable mt-2.5 grid grid-cols-1 gap-3 border-t border-[var(--color-border-subtle)] pt-2.5 sm:grid-cols-3">
              <div>
                <div className="text-[11px] text-[var(--color-text-muted)]">
                  Estimated on-disk size (scanned)
                </div>
                <div className="font-mono font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {formatBytes(
                    usableScanSummary.scannedAllocatedBytes,
                    unitSystem,
                  )}
                </div>
                <div className="text-[11px]">
                  {usableScanSummary.filesCount.toLocaleString()} files ·{" "}
                  {usableScanSummary.foldersCount.toLocaleString()} folders (
                  {formatBytes(
                    usableScanSummary.scannedLogicalBytes,
                    unitSystem,
                  )}{" "}
                  logical)
                </div>
              </div>

              <div>
                <div className="text-[11px] text-[var(--color-text-muted)]">
                  Windows used space at scan time
                </div>
                <div className="font-mono font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {usableScanSummary.volumeUsedBytesAtScan !== null
                    ? formatBytes(
                        usableScanSummary.volumeUsedBytesAtScan,
                        unitSystem,
                      )
                    : "Unavailable"}
                </div>
                <div className="text-[11px]">
                  {usableScanSummary.windowsComparison.relation ===
                    "lower_than_windows" &&
                  usableScanSummary.windowsComparison.differenceBytes !== null
                    ? `Estimate is ${formatBytes(usableScanSummary.windowsComparison.differenceBytes, unitSystem)} below Windows’ figure (protected folders or NTFS metadata)`
                    : usableScanSummary.windowsComparison.relation ===
                          "higher_than_windows" &&
                        usableScanSummary.windowsComparison.differenceBytes !==
                          null
                      ? `Estimate is ${formatBytes(usableScanSummary.windowsComparison.differenceBytes, unitSystem)} above Windows’ figure (hard links or compression)`
                      : "Folder estimates are never forced to match Windows"}
                </div>
              </div>

              <div>
                <div className="text-[11px] text-[var(--color-text-muted)]">
                  Excluded &amp; skipped paths
                </div>
                <div className="font-mono font-semibold text-[var(--color-text-primary)] tabular-nums">
                  {(
                    usableScanSummary.skippedAccessDeniedCount +
                    usableScanSummary.skippedReparseCount +
                    usableScanSummary.skippedIoErrorCount
                  ).toLocaleString()}{" "}
                  skipped
                </div>
                <div className="text-[11px]">
                  {usableScanSummary.skippedAccessDeniedCount.toLocaleString()}{" "}
                  protected/access denied ·{" "}
                  {usableScanSummary.skippedReparseCount.toLocaleString()}{" "}
                  junctions/symlinks
                </div>
              </div>
            </div>
          </details>
        ) : null}
      </div>
    </div>
  );
}
