import { ArrowUp, ChevronRight, FolderOpen, HardDrive } from "lucide-react";
import { Button } from "../../components/ui/Button";
import { useSettingsStore } from "../../features/settings/settingsStore";
import { formatBytes, formatExactBytes } from "../../services/format/bytes";
import { resolvePlatformProfile } from "../../services/platform/platform";
import type { BreadcrumbSegment } from "../../types/explorer";
import type { UnitSystem } from "../../types/settings";

export interface ExplorerBreadcrumbsProps {
  readonly breadcrumbs: readonly BreadcrumbSegment[];
  readonly currentDirId: number;
  readonly parentDirId: number | null;
  readonly dirTotalAllocatedBytes: number;
  readonly dirTotalLogicalBytes: number;
  readonly dirTotalFilesCount: number;
  readonly dirTotalFoldersCount: number;
  readonly isLoading: boolean;
  readonly unitSystem: UnitSystem;
  readonly onNavigateDir: (dirId: number) => void;
}

export function ExplorerBreadcrumbs({
  breadcrumbs,
  currentDirId,
  parentDirId,
  dirTotalAllocatedBytes,
  dirTotalLogicalBytes,
  dirTotalFilesCount,
  dirTotalFoldersCount,
  isLoading,
  unitSystem,
  onNavigateDir,
}: ExplorerBreadcrumbsProps) {
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);

  return (
    <div className="flex flex-wrap items-center justify-between gap-2.5 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2">
      <div className="flex min-w-0 flex-1 items-center gap-2">
        <Button
          variant="secondary"
          size="sm"
          disabled={parentDirId === null || isLoading}
          aria-label="Go to parent folder"
          title={`Go to parent folder (${platformProfile.parentFolderShortcut})`}
          onClick={() => {
            if (parentDirId !== null) {
              onNavigateDir(parentDirId);
            }
          }}
          icon={<ArrowUp className="h-3.5 w-3.5" aria-hidden="true" />}
        >
          Up
        </Button>

        <nav aria-label="Folder breadcrumbs" className="min-w-0 flex-1">
          <ol className="flex min-w-0 flex-wrap items-center gap-1 text-xs">
            {breadcrumbs.map((segment, index) => {
              const isRoot = index === 0;
              const isCurrent = segment.dirId === currentDirId;

              return (
                <li
                  key={segment.dirId}
                  className="inline-flex items-center gap-1"
                >
                  {index > 0 ? (
                    <ChevronRight
                      className="h-3.5 w-3.5 shrink-0 text-[var(--color-text-muted)]"
                      aria-hidden="true"
                    />
                  ) : null}

                  {isCurrent ? (
                    <span
                      aria-current="location"
                      title={segment.name}
                      className="inline-flex max-w-[240px] items-center gap-1.5 truncate rounded bg-[var(--color-accent-soft)] px-2 py-1 font-semibold text-[var(--color-text-primary)]"
                    >
                      {isRoot ? (
                        <HardDrive
                          className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                          aria-hidden="true"
                        />
                      ) : (
                        <FolderOpen
                          className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                          aria-hidden="true"
                        />
                      )}
                      <span className="truncate">{segment.name}</span>
                    </span>
                  ) : (
                    <button
                      type="button"
                      disabled={isLoading}
                      title={segment.name}
                      onClick={() => onNavigateDir(segment.dirId)}
                      className="inline-flex max-w-[180px] items-center gap-1 truncate rounded px-2 py-1 font-medium text-[var(--color-text-secondary)] transition-colors hover:bg-[var(--color-bg-elevated)] hover:text-[var(--color-text-primary)] disabled:opacity-50"
                    >
                      {isRoot ? (
                        <HardDrive
                          className="h-3.5 w-3.5 shrink-0 text-[var(--color-accent)]"
                          aria-hidden="true"
                        />
                      ) : null}
                      <span className="truncate">{segment.name}</span>
                    </button>
                  )}
                </li>
              );
            })}
          </ol>
        </nav>
      </div>

      <div
        title={`Estimated on-disk size: ${formatExactBytes(dirTotalAllocatedBytes)} · Logical file size: ${formatExactBytes(dirTotalLogicalBytes)}`}
        className="selectable shrink-0 text-right text-xs tabular-nums"
      >
        <span className="text-[var(--color-text-secondary)]">
          Estimated on-disk size:{" "}
        </span>
        <strong className="text-[var(--color-text-primary)]">
          {formatBytes(dirTotalAllocatedBytes, unitSystem)}
        </strong>
        <span className="ml-2 text-[11px] text-[var(--color-text-secondary)]">
          ({dirTotalFilesCount.toLocaleString()} files ·{" "}
          {dirTotalFoldersCount.toLocaleString()} subfolders)
        </span>
      </div>
    </div>
  );
}
