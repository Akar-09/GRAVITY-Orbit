import { useEffect, useMemo, useState } from "react";
import {
  AppWindow,
  ExternalLink,
  Gamepad2,
  HardDrive,
  Lock,
  RefreshCw,
  Search,
  ShieldCheck,
} from "lucide-react";
import { formatOrbitDriveTitle } from "../../components/orbit/OrbitVisuals";
import { Badge } from "../../components/ui/Badge";
import { Button } from "../../components/ui/Button";
import { ErrorBanner } from "../../components/ui/ErrorBanner";
import { Skeleton } from "../../components/ui/Skeleton";
import { formatBytes, formatBytesCompact } from "../../services/format/bytes";
import type { VolumeInfo } from "../../types/drive";
import type { InstalledAppEntry } from "../../types/installedApps";
import type { GravityIpcError } from "../../types/ipc";
import type { UnitSystem } from "../../types/settings";

type AppSortMode = "size_desc" | "name_asc" | "launcher_asc";

export interface AppsGamesViewProps {
  readonly volumes: readonly VolumeInfo[];
  readonly selectedVolume: VolumeInfo | null;
  readonly entries: readonly InstalledAppEntry[];
  readonly protectedOrFilteredCount: number;
  readonly warnings: readonly string[];
  readonly isLoading: boolean;
  readonly error: GravityIpcError | null;
  readonly unitSystem: UnitSystem;
  readonly activeSessionAppId: string | null;
  readonly onRefresh: () => void;
  readonly onStartUninstallReview: (entry: InstalledAppEntry) => void;
}

export function AppsGamesView({
  volumes,
  selectedVolume,
  entries,
  protectedOrFilteredCount,
  warnings,
  isLoading,
  error,
  unitSystem,
  activeSessionAppId,
  onRefresh,
  onStartUninstallReview,
}: AppsGamesViewProps) {
  const [driveFilter, setDriveFilter] = useState<string>(
    selectedVolume?.volumeId ?? "all",
  );
  const [searchQuery, setSearchQuery] = useState("");
  const [sortMode, setSortMode] = useState<AppSortMode>("size_desc");

  // Keep the default drive filter synchronized when the user switches the page's active drive
  // (unless they explicitly selected "all" or "unknown").
  useEffect(() => {
    if (
      selectedVolume?.volumeId &&
      driveFilter !== "all" &&
      driveFilter !== "unknown"
    ) {
      setDriveFilter(selectedVolume.volumeId);
    }
  }, [driveFilter, selectedVolume?.volumeId]);

  const unknownLocationCount = useMemo(
    () => entries.filter((e) => e.volumeId === null).length,
    [entries],
  );

  const filteredAndSorted = useMemo(() => {
    const q = searchQuery.trim().toLowerCase();
    const list = entries.filter((entry) => {
      if (driveFilter === "unknown") {
        if (entry.volumeId !== null) return false;
      } else if (driveFilter !== "all") {
        if (entry.volumeId !== driveFilter) return false;
      }

      if (q.length > 0) {
        const haystack = [
          entry.displayName,
          entry.publisher ?? "",
          entry.launcherDisplayName,
          entry.installLocation ?? "",
          entry.driveLabel ?? "",
        ]
          .join(" ")
          .toLowerCase();
        if (!haystack.includes(q)) {
          return false;
        }
      }
      return true;
    });

    const sorted = [...list];
    sorted.sort((a, b) => {
      if (sortMode === "name_asc") {
        return a.displayName
          .toLowerCase()
          .localeCompare(b.displayName.toLowerCase());
      }
      if (sortMode === "launcher_asc") {
        const la = (a.publisher || a.launcherDisplayName).toLowerCase();
        const lb = (b.publisher || b.launcherDisplayName).toLowerCase();
        const cmp = la.localeCompare(lb);
        return cmp !== 0
          ? cmp
          : a.displayName
              .toLowerCase()
              .localeCompare(b.displayName.toLowerCase());
      }
      // size_desc: known sizes largest-first, then Size unavailable alphabetically
      const aKnown = a.estimatedOnDiskBytes !== null ? 1 : 0;
      const bKnown = b.estimatedOnDiskBytes !== null ? 1 : 0;
      if (aKnown !== bKnown) {
        return bKnown - aKnown;
      }
      if (
        a.estimatedOnDiskBytes !== null &&
        b.estimatedOnDiskBytes !== null &&
        a.estimatedOnDiskBytes !== b.estimatedOnDiskBytes
      ) {
        return b.estimatedOnDiskBytes - a.estimatedOnDiskBytes;
      }
      return a.displayName
        .toLowerCase()
        .localeCompare(b.displayName.toLowerCase());
    });
    return sorted;
  }, [driveFilter, entries, searchQuery, sortMode]);

  const filterLabel = useMemo(() => {
    if (driveFilter === "all") return "all drives";
    if (driveFilter === "unknown") return "unknown locations";
    const vol = volumes.find((v) => v.volumeId === driveFilter);
    return vol ? formatOrbitDriveTitle(vol) : "this drive";
  }, [driveFilter, volumes]);

  return (
    <div className="space-y-4" data-testid="apps-games-view">
      {/* Header & Controls */}
      <div className="flex flex-wrap items-start justify-between gap-3">
        <div>
          <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
            Installed apps &amp; games
          </h2>
          <p className="text-xs text-[var(--color-text-secondary)]">
            Start a verified official uninstaller or supported launcher removal
            flow directly from GRAVITY, then rescan the drive to measure the
            actual free-space change.
          </p>
        </div>

        <Button
          variant="secondary"
          size="sm"
          disabled={isLoading}
          onClick={onRefresh}
          icon={
            <RefreshCw
              className={`h-3.5 w-3.5 ${isLoading ? "animate-spin" : ""}`}
              aria-hidden="true"
            />
          }
        >
          Refresh
        </Button>
      </div>

      {/* Filter Toolbar: Drive filter, Search, Sort */}
      <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-12">
        <div className="relative sm:col-span-5">
          <Search
            className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--color-text-muted)]"
            aria-hidden="true"
          />
          <input
            type="search"
            value={searchQuery}
            onChange={(ev) => setSearchQuery(ev.target.value)}
            placeholder="Search apps, games, launchers…"
            aria-label="Search installed apps and games"
            className="h-9 w-full rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] pr-3 pl-8 text-xs text-[var(--color-text-primary)] placeholder:text-[var(--color-text-muted)] focus:border-[var(--color-accent)] focus:outline-none"
          />
        </div>

        <div className="sm:col-span-4">
          <select
            aria-label="Filter apps by drive"
            value={driveFilter}
            onChange={(ev) => setDriveFilter(ev.target.value)}
            className="h-9 w-full cursor-pointer rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 text-xs text-[var(--color-text-primary)] focus:border-[var(--color-accent)] focus:outline-none"
          >
            <option value="all">All drives ({entries.length})</option>
            {volumes.map((v) => {
              const count = entries.filter(
                (e) => e.volumeId === v.volumeId,
              ).length;
              return (
                <option key={v.volumeId} value={v.volumeId}>
                  {formatOrbitDriveTitle(v)} ({count})
                </option>
              );
            })}
            {unknownLocationCount > 0 ? (
              <option value="unknown">
                Location unknown ({unknownLocationCount})
              </option>
            ) : null}
          </select>
        </div>

        <div className="sm:col-span-3">
          <select
            aria-label="Sort apps and games"
            value={sortMode}
            onChange={(ev) => setSortMode(ev.target.value as AppSortMode)}
            className="h-9 w-full cursor-pointer rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-2.5 text-xs text-[var(--color-text-primary)] focus:border-[var(--color-accent)] focus:outline-none"
          >
            <option value="size_desc">Sort: Largest size</option>
            <option value="name_asc">Sort: Name (A–Z)</option>
            <option value="launcher_asc">Sort: Launcher / publisher</option>
          </select>
        </div>
      </div>

      {error ? (
        <ErrorBanner
          title="Could not load installed apps and games"
          message={error.message}
          details={error.details}
          onRetry={onRefresh}
        />
      ) : null}

      {warnings.length > 0 ? (
        <div
          role="note"
          className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-[11px] text-[var(--color-text-secondary)]"
        >
          {warnings.join(" ")}
        </div>
      ) : null}

      {/* List */}
      {isLoading && entries.length === 0 ? (
        <div className="space-y-2">
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
          <Skeleton className="h-16 w-full" />
        </div>
      ) : filteredAndSorted.length === 0 ? (
        <div className="space-y-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-4 py-8 text-center text-xs text-[var(--color-text-secondary)]">
          <div>
            {searchQuery.trim().length > 0
              ? `No verified installed apps or games matched "${searchQuery.trim()}".`
              : `No verified installed apps or games were attributed to ${filterLabel}.`}
          </div>
          {driveFilter !== "all" && entries.length > 0 ? (
            <div>
              <button
                type="button"
                onClick={() => setDriveFilter("all")}
                className="cursor-pointer font-semibold text-[var(--color-accent-text)] hover:underline"
              >
                Show all drives ({entries.length})
              </button>
            </div>
          ) : null}
        </div>
      ) : (
        <div
          className="max-h-[540px] divide-y divide-[var(--color-border-subtle)] overflow-y-auto rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]"
          role="list"
          aria-label="Verified installed apps and games"
        >
          {filteredAndSorted.map((entry) => {
            const isTracked = activeSessionAppId === entry.appId;
            return (
              <div
                key={entry.appId}
                role="listitem"
                data-testid={`installed-app-row-${entry.appId}`}
                className={`flex flex-wrap items-center justify-between gap-3 px-3.5 py-3 text-xs transition-colors ${
                  isTracked
                    ? "bg-[var(--color-accent-soft)]"
                    : "hover:bg-[var(--color-bg-elevated)]/60"
                }`}
              >
                <div className="flex min-w-0 flex-1 items-start gap-3">
                  <span
                    aria-hidden="true"
                    className="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
                  >
                    {entry.kind === "managed_game" ? (
                      <Gamepad2 className="h-4 w-4" />
                    ) : (
                      <AppWindow className="h-4 w-4" />
                    )}
                  </span>

                  <div className="min-w-0 flex-1 space-y-1">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="truncate font-semibold text-[var(--color-text-primary)]">
                        {entry.displayName}
                      </span>
                      {entry.displayVersion ? (
                        <span className="text-[10px] text-[var(--color-text-muted)]">
                          v{entry.displayVersion}
                        </span>
                      ) : null}
                      <Badge variant="neutral">
                        {entry.kind === "managed_game"
                          ? entry.launcherDisplayName
                          : entry.publisher || entry.launcherDisplayName}
                      </Badge>
                      {entry.kind === "managed_game" && entry.publisher ? (
                        <span className="text-[11px] text-[var(--color-text-secondary)]">
                          &middot; {entry.publisher}
                        </span>
                      ) : null}
                    </div>

                    <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1 text-[11px] text-[var(--color-text-secondary)]">
                      <span className="inline-flex items-center gap-1 font-medium text-[var(--color-text-primary)]">
                        <HardDrive
                          className="h-3 w-3 shrink-0 text-[var(--color-accent-text)]"
                          aria-hidden="true"
                        />
                        <span>{entry.driveLabel ?? "Location unknown"}</span>
                      </span>

                      {entry.launcherDriveLabel ? (
                        <span className="text-[10px] text-[var(--color-text-muted)]">
                          ({entry.launcherDisplayName} on{" "}
                          {entry.launcherDriveLabel})
                        </span>
                      ) : null}

                      {entry.installLocation ? (
                        <span
                          title={entry.installLocation}
                          className="selectable max-w-[360px] truncate font-mono text-[10px] text-[var(--color-text-muted)]"
                        >
                          {entry.installLocation}
                        </span>
                      ) : null}
                    </div>

                    {entry.canUninstall && entry.routeSummary ? (
                      <div className="text-[10px] text-[var(--color-text-muted)]">
                        Route: {entry.routeSummary}
                      </div>
                    ) : !entry.canUninstall &&
                      entry.uninstallUnavailableReason ? (
                      <div
                        data-testid={`uninstall-unavailable-reason-${entry.appId}`}
                        className="text-[11px] leading-snug text-[var(--color-warning)]"
                      >
                        {entry.uninstallUnavailableReason}
                      </div>
                    ) : null}
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-3">
                  <div className="min-w-[104px] text-right tabular-nums">
                    {entry.estimatedOnDiskBytes !== null ? (
                      <>
                        <div
                          title={`Estimated on-disk size: ${formatBytes(entry.estimatedOnDiskBytes, unitSystem)}`}
                          className="font-semibold text-[var(--color-text-primary)]"
                        >
                          {formatBytesCompact(
                            entry.estimatedOnDiskBytes,
                            unitSystem,
                          )}
                        </div>
                        <div className="text-[10px] text-[var(--color-text-muted)]">
                          Estimated on-disk
                        </div>
                      </>
                    ) : (
                      <>
                        <div className="font-medium text-[var(--color-text-secondary)]">
                          Size unavailable
                        </div>
                        {entry.volumeId !== null ? (
                          <div className="text-[10px] text-[var(--color-text-muted)]">
                            Scan drive to estimate
                          </div>
                        ) : null}
                      </>
                    )}
                  </div>

                  {entry.canUninstall ? (
                    <Button
                      variant={isTracked ? "primary" : "secondary"}
                      size="sm"
                      onClick={() => onStartUninstallReview(entry)}
                      icon={
                        <ExternalLink
                          className="h-3.5 w-3.5"
                          aria-hidden="true"
                        />
                      }
                    >
                      {entry.actionLabel}
                    </Button>
                  ) : (
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled
                      title={
                        entry.uninstallUnavailableReason ??
                        "No verified direct uninstall route is available."
                      }
                      icon={<Lock className="h-3.5 w-3.5" aria-hidden="true" />}
                    >
                      Uninstall unavailable
                    </Button>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      )}

      {/* Honest safety & accounting footer */}
      <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-[11px] text-[var(--color-text-secondary)]">
        <span className="inline-flex items-center gap-1.5">
          <ShieldCheck
            className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent-text)]"
            aria-hidden="true"
          />
          <span>
            Estimated on-disk sizes reflect verified install folders and are not
            guaranteed recoverable space.
          </span>
        </span>
        {protectedOrFilteredCount > 0 ? (
          <span className="inline-flex items-center gap-1 text-[var(--color-text-muted)]">
            <Lock className="h-3 w-3 shrink-0" aria-hidden="true" />
            <span>
              {protectedOrFilteredCount.toLocaleString()} system components,
              drivers, runtimes, or unverified entries kept protected
            </span>
          </span>
        ) : null}
      </div>
    </div>
  );
}
