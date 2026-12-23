import { useState } from "react";
import {
  Archive,
  CheckCircle2,
  Files,
  Folder,
  FolderOpen,
  Loader2,
  Lock,
  Plus,
  RotateCcw,
  Scan,
  Search,
  Sparkles,
  Trash2,
  TriangleAlert,
  X,
} from "lucide-react";
import {
  formatOrbitDriveTitle,
  OrbitDrivePicker,
} from "../components/orbit/OrbitVisuals";
import { Badge } from "../components/ui/Badge";
import { Button } from "../components/ui/Button";
import { Card } from "../components/ui/Card";
import { EmptyState } from "../components/ui/EmptyState";
import { ErrorBanner } from "../components/ui/ErrorBanner";
import { CleanupApprovalModal } from "../features/cleanup/CleanupApprovalModal";
import { useCleanupStore } from "../features/cleanup/cleanupStore";
import { useManualDeleteStore } from "../features/cleanup/manualDeleteStore";
import { PermanentDeleteModal } from "../features/cleanup/PermanentDeleteModal";
import { RestoreConflictModal } from "../features/cleanup/RestoreConflictModal";
import { RunwayForecastCard } from "../features/cleanup/RunwayForecastCard";
import { useExplorerStore } from "../features/explorer/explorerStore";
import { useSettingsStore } from "../features/settings/settingsStore";
import {
  formatBytes,
  formatBytesCompact,
  formatSignedBytes,
} from "../services/format/bytes";
import { formatObservedDateTime } from "../services/format/time";
import { resolvePlatformProfile } from "../services/platform/platform";
import type {
  CleanupBatchReport,
  CleanupCandidate,
  CleanupOverviewSnapshot,
  CleanupPreviewSummary,
  CleanupRuleId,
  CleanupSkipReason,
  DeleteItemSkipReason,
  PermanentDeleteReport,
  QuarantineItemRecord,
  RestoreItemResponse,
  RestoreResolutionStrategy,
} from "../types/cleanup";
import type { VolumeInfo } from "../types/drive";
import type { GravityIpcError } from "../types/ipc";
import type { RunwayForecast } from "../types/runway";
import type { UserSettings } from "../types/settings";

export interface CleanupPageProps {
  readonly volumes?: readonly VolumeInfo[] | undefined;
  readonly selectedVolume: VolumeInfo | null;
  readonly settings: UserSettings;
  readonly overview: CleanupOverviewSnapshot | null;
  readonly runway: RunwayForecast | null;
  readonly preview: CleanupPreviewSummary | null;
  readonly selectedCandidateIds: Readonly<Record<string, boolean>>;
  readonly lastBatchReport: CleanupBatchReport | null;
  readonly lastDeleteReport: PermanentDeleteReport | null;
  readonly pendingRestoreConflict: {
    readonly item: QuarantineItemRecord;
    readonly response: RestoreItemResponse;
  } | null;
  readonly isLoadingOverview: boolean;
  readonly isMutatingScope: boolean;
  readonly isPreviewing: boolean;
  readonly isScanningDrive: boolean;
  readonly isGeneralScanRunning?: boolean | undefined;
  readonly isMoving: boolean;
  readonly isDeleting: boolean;
  readonly restoringItemId: string | null;
  readonly error: GravityIpcError | null;
  readonly statusBanner: string | null;
  readonly onSelectVolume?: ((volumeId: string) => void) | undefined;
  readonly onBrowseFolder: (title?: string) => Promise<string | null>;
  readonly onAddScope: (rootPath: string) => Promise<boolean>;
  readonly onToggleScopeEnabled: (scopeId: string, enabled: boolean) => void;
  readonly onRemoveScope: (scopeId: string) => void;
  readonly onSetQuarantineLocation: (customPath: string | null) => void;
  readonly onSetStaleBuildDays: (days: number) => void;
  readonly onRunPreview: () => void;
  readonly onRunDriveScan: () => void;
  readonly onCancelOp: () => void;
  readonly onToggleCandidate: (candidateId: string) => void;
  readonly onSelectSafeTemp: () => void;
  readonly onClearSelection: () => void;
  readonly onConfirmMoveSelected: () => Promise<void>;
  readonly onConfirmDeleteSelected: () => Promise<void>;
  readonly onRestoreItem: (
    item: QuarantineItemRecord,
    resolution: RestoreResolutionStrategy,
  ) => void;
  readonly onClearRestoreConflict: () => void;
  readonly onOpenHistory?: (() => void) | undefined;
}

function formatFriendlyRuleSource(ruleId: CleanupRuleId): string {
  switch (ruleId) {
    case "windows_installer_temp":
      return "Windows Installer";
    case "installer_unpack_temp":
      return "App installer";
    case "win32_temp_file_name":
      return "Windows app";
    case "windows_ole_scratch_temp":
      return "Windows document scratch";
    case "squirrel_updater_temp":
      return "App updater";
    case "guid_scratch_temp":
      return "App scratch file";
    case "posix_mktemp_file":
      return "POSIX mktemp scratch";
    case "posix_browser_scratch_temp":
      return "Browser scratch file";
    default:
      return "Temporary item";
  }
}

function formatAgeShort(ageSecs: number): string {
  const days = Math.max(1, Math.floor(ageSecs / 86_400));
  return days === 1
    ? "last modified 1 day ago"
    : `last modified ${days} days ago`;
}

function formatScanSkipReasonLabel(
  reason: CleanupSkipReason,
  osDisplayName = "Windows",
): string {
  switch (reason) {
    case "protected_system_location":
      return `Protected ${osDisplayName} Location`;
    case "other_user_profile":
      return "Other User Profile";
    case "gravity_data_or_vault":
      return "GRAVITY Data / Vault";
    case "backup_or_crash_dump":
      return "Backup / Crash Dump Excluded";
    case "reparse_or_junction":
      return "Junction / Symlink";
    case "cloud_placeholder":
      return "Cloud Placeholder";
    case "locked_or_in_use":
      return "Locked / In Use";
    case "multiple_hard_links":
      return "Multiple Hard Links";
    case "access_denied":
      return "Access Denied";
    case "read_only_or_system_file":
      return "System / Read-Only";
    case "io_error":
      return "I/O Error";
  }
}

function formatDeleteSkipReasonLabel(
  reason: DeleteItemSkipReason | null,
): string {
  switch (reason) {
    case "permission_denied":
      return "Permission Denied";
    case "system_critical_protected":
      return "Protected System File";
    case "gravity_data_protected":
      return "GRAVITY Data Protected";
    case "directory_not_allowed":
      return "Directory Not Allowed";
    case "multiple_hard_links":
      return "Multiple Hard Links";
    case "changed_since_preview":
      return "Changed After Scan";
    case "reparse_point_detected":
      return "Junction / Symlink Detected";
    case "in_use_by_another_process":
      return "Locked / In Use";
    case "vanished_before_delete":
      return "Already Removed";
    case "protected_or_invalid_path":
      return "Protected / Restricted";
    case "unverified_identity":
      return "Unverified File Identity";
    case "recycle_bin_unavailable":
      return "Recycle Bin Unavailable";
    case "cancelled":
      return "Cancelled";
    case "io_error":
    case null:
      return "Skipped";
  }
}

function quarantineStateBadge(state: QuarantineItemRecord["state"]): {
  readonly label: string;
  readonly variant: "positive" | "warning" | "negative" | "neutral" | "accent";
} {
  switch (state) {
    case "quarantined":
      return { label: "In Quarantine", variant: "accent" };
    case "needs_recovery":
      return {
        label: "Needs Recovery · Copies Preserved",
        variant: "warning",
      };
    case "restored":
      return { label: "Restored", variant: "positive" };
    case "aborted_source_intact":
      return { label: "Aborted · Source Intact", variant: "neutral" };
    case "missing_payload":
      return { label: "Payload Missing", variant: "negative" };
    case "moving":
      return { label: "Moving…", variant: "warning" };
    case "restoring":
      return { label: "Restoring…", variant: "warning" };
  }
}

export function CleanupPage({
  volumes = [],
  selectedVolume,
  settings,
  overview,
  runway,
  preview,
  selectedCandidateIds,
  lastBatchReport,
  lastDeleteReport,
  pendingRestoreConflict,
  isMutatingScope,
  isPreviewing,
  isScanningDrive,
  isGeneralScanRunning = false,
  isMoving,
  isDeleting,
  restoringItemId,
  error,
  statusBanner,
  onSelectVolume,
  onBrowseFolder,
  onAddScope,
  onToggleScopeEnabled,
  onRemoveScope,
  onSetQuarantineLocation,
  onRunPreview,
  onRunDriveScan,
  onCancelOp,
  onToggleCandidate,
  onSelectSafeTemp,
  onClearSelection,
  onConfirmMoveSelected,
  onConfirmDeleteSelected,
  onRestoreItem,
  onClearRestoreConflict,
  onOpenHistory,
}: CleanupPageProps) {
  const [scopeDraft, setScopeDraft] = useState("");
  const [vaultDraft, setVaultDraft] = useState("");
  const [showCustomVaultInput, setShowCustomVaultInput] = useState(false);
  const [restoreToFolderTarget, setRestoreToFolderTarget] =
    useState<QuarantineItemRecord | null>(null);
  const [restoreFolderDraft, setRestoreFolderDraft] = useState("");
  const activeModalKind = useCleanupStore((s) => s.activeModalKind);
  const activeConfirmation = useCleanupStore((s) => s.activeConfirmation);
  const isPreparingConfirmation = useCleanupStore(
    (s) => s.isPreparingConfirmation,
  );
  const openCleanupConfirmation = useCleanupStore(
    (s) => s.openCleanupConfirmation,
  );
  const cancelCleanupConfirmation = useCleanupStore(
    (s) => s.cancelCleanupConfirmation,
  );
  const openContextMenuForFile = useManualDeleteStore(
    (s) => s.openContextMenuForFile,
  );
  const showInExplorer = useExplorerStore((s) => s.showInExplorer);
  const appInfo = useSettingsStore((s) => s.appInfo);
  const platformProfile = resolvePlatformProfile(appInfo);
  const isCleanupDeleteSupported =
    platformProfile.supportsVerifiedCleanupDelete;
  const isQuarantineSupported = platformProfile.supportsVerifiedQuarantine;
  const isDestructiveCleanupSupported =
    isCleanupDeleteSupported || isQuarantineSupported;

  const unitSystem = settings.unitSystem;
  const isAnyCleanupOpBusy =
    isPreviewing || isScanningDrive || isMoving || isDeleting;

  const allScopes = overview?.scopes ?? [];
  const scopesForSelectedVolume =
    selectedVolume !== null
      ? allScopes.filter((s) => s.volumeId === selectedVolume.volumeId)
      : allScopes;
  const enabledScopesCount = scopesForSelectedVolume.filter(
    (s) => s.enabled && s.isAvailable,
  ).length;

  const rawCandidates = preview?.candidates ?? [];
  const candidates = (
    selectedVolume !== null
      ? rawCandidates.filter((c) => c.volumeId === selectedVolume.volumeId)
      : [...rawCandidates]
  ).sort(
    (a, b) =>
      b.allocatedBytes - a.allocatedBytes || a.path.localeCompare(b.path),
  );

  const eligibleSafeTempCandidates = candidates.filter(
    (c) => c.safetyLevel === "safe_temp",
  );
  const eligibleSafeTempBytes = eligibleSafeTempCandidates.reduce(
    (acc, c) => acc + c.allocatedBytes,
    0,
  );
  const allEligibleSelected =
    eligibleSafeTempCandidates.length > 0 &&
    eligibleSafeTempCandidates.every((c) => selectedCandidateIds[c.candidateId]);

  const previewTotalBytes = candidates.reduce(
    (acc, c) => acc + c.allocatedBytes,
    0,
  );
  const selectedCandidates: CleanupCandidate[] = candidates.filter(
    (c) => selectedCandidateIds[c.candidateId],
  );
  const selectedTotalBytes = selectedCandidates.reduce(
    (acc, c) => acc + c.allocatedBytes,
    0,
  );
  const selectedNonDeletableCount = selectedCandidates.filter(
    (c) =>
      c.entryKind !== "file" || !c.canPermanentDelete || c.hasSharedHardlinks,
  ).length;
  const canPermanentDeleteSelection =
    selectedCandidates.length > 0 &&
    selectedNonDeletableCount === 0 &&
    !isAnyCleanupOpBusy;

  const quarantineItems = overview?.quarantineItems ?? [];
  const needsRecoveryCount = quarantineItems.filter(
    (item) => item.state === "needs_recovery",
  ).length;
  const isCrossDriveVaultForSelectedVolume =
    selectedVolume !== null &&
    overview !== null &&
    overview.quarantineVault.volumeId !== null &&
    overview.quarantineVault.volumeId !== selectedVolume.volumeId;
  const effectiveRunway = runway ?? overview?.runway ?? null;

  const matchingLastDelete =
    lastDeleteReport &&
    (selectedVolume === null ||
      lastDeleteReport.volumeId === selectedVolume.volumeId)
      ? lastDeleteReport
      : null;
  const deleteReportToShow =
    matchingLastDelete ??
    (overview?.latestDeleteReport &&
    (selectedVolume === null ||
      overview.latestDeleteReport.volumeId === selectedVolume.volumeId)
      ? overview.latestDeleteReport
      : null);

  const matchingLastBatch =
    lastBatchReport &&
    (selectedVolume === null ||
      lastBatchReport.sourceVolumeId === selectedVolume.volumeId)
      ? lastBatchReport
      : null;
  const batchToShow = matchingLastBatch ?? overview?.latestBatch ?? null;

  const cap = selectedVolume?.capacity ?? null;
  const liveFreeBytes = cap?.freeBytes ?? null;
  const liveTotalBytes = cap?.totalBytes ?? null;

  const projectedFreeBytes =
    liveFreeBytes !== null && liveTotalBytes !== null
      ? Math.min(liveTotalBytes, liveFreeBytes + selectedTotalBytes)
      : null;
  const freeNowPct =
    liveFreeBytes !== null && liveTotalBytes !== null && liveTotalBytes > 0
      ? (liveFreeBytes / liveTotalBytes) * 100
      : 0;
  const gainPct =
    liveTotalBytes !== null && liveTotalBytes > 0
      ? Math.min(100 - freeNowPct, (selectedTotalBytes / liveTotalBytes) * 100)
      : 0;

  const totalSkippedCount = preview
    ? preview.skippedProtectedCount +
      preview.skippedReparseCount +
      preview.skippedHardlinkCount +
      preview.skippedInUseOrCloudCount +
      preview.skippedAccessDeniedCount
    : 0;

  const handleAddDraftScope = async () => {
    const trimmed = scopeDraft.trim();
    if (!trimmed) {
      return;
    }
    const ok = await onAddScope(trimmed);
    if (ok) {
      setScopeDraft("");
    }
  };

  return (
    <div className="space-y-5">
      {/* Page Header matching cleanup.png & selected.png */}
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div className="flex flex-wrap items-center gap-3.5">
          <h1 className="text-xl font-semibold tracking-tight text-[var(--color-text-primary)]">
            Cleanup
          </h1>
          {onSelectVolume && volumes.length > 0 ? (
            <OrbitDrivePicker
              volumes={volumes}
              selectedVolume={selectedVolume}
              unitSystem={unitSystem}
              onSelectVolume={onSelectVolume}
            />
          ) : selectedVolume ? (
            <span className="rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-3 py-1.5 text-xs font-medium text-[var(--color-text-primary)]">
              {formatOrbitDriveTitle(selectedVolume)}
            </span>
          ) : null}
        </div>

        <div className="flex flex-wrap items-center gap-2">
          {isScanningDrive || isPreviewing ? (
            <Button
              variant="secondary"
              size="md"
              onClick={onCancelOp}
              icon={<X className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Cancel Scan
            </Button>
          ) : (
            <Button
              variant="secondary"
              size="md"
              disabled={
                selectedVolume === null ||
                selectedVolume.status !== "ready" ||
                isAnyCleanupOpBusy ||
                isGeneralScanRunning
              }
              onClick={onRunDriveScan}
              icon={<Scan className="h-3.5 w-3.5" aria-hidden="true" />}
            >
              Scan drive for cleanup
            </Button>
          )}
        </div>
      </div>

      {error ? (
        <ErrorBanner
          title="Cleanup action could not complete"
          message={error.message}
          details={error.details}
        />
      ) : null}

      {overview?.startupRecoveryNotice ? (
        <div
          role="status"
          className="flex items-start gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-4 py-3 text-xs text-[var(--color-text-primary)]"
        >
          <TriangleAlert
            className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
            aria-hidden="true"
          />
          <span>{overview.startupRecoveryNotice}</span>
        </div>
      ) : null}

      {statusBanner ? (
        <div
          role="status"
          className="flex items-center gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-positive)]/35 bg-[var(--color-positive-soft)] px-4 py-2.5 text-xs text-[var(--color-text-primary)]"
        >
          <CheckCircle2
            className="h-4 w-4 shrink-0 text-[var(--color-positive)]"
            aria-hidden="true"
          />
          <span>{statusBanner}</span>
        </div>
      ) : null}

      {!isDestructiveCleanupSupported &&
      platformProfile.destructiveReadOnlyReason ? (
        <div
          role="note"
          data-testid="platform-readonly-cleanup-banner"
          className="flex items-start gap-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] px-4 py-3 text-xs text-[var(--color-text-secondary)]"
        >
          <Lock
            className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-text-muted)]"
            aria-hidden="true"
          />
          <span>{platformProfile.destructiveReadOnlyReason}</span>
        </div>
      ) : null}

      {/* Main Master-Detail Workspace (cleanup.png & selected.png) */}
      <div className="grid grid-cols-1 items-start gap-5 lg:grid-cols-12">
        {/* Left Column (~66%): Temporary files card */}
        <Card className="space-y-4 lg:col-span-8">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div>
              <h2 className="text-[15px] font-semibold text-[var(--color-text-primary)]">
                Temporary files
              </h2>
              <p className="text-xs text-[var(--color-text-secondary)]">
                High-confidence disposable temporary files matching GRAVITY&rsquo;s
                documented {platformProfile.osDisplayName} and app temp rules (&ge;
                24h old, unlocked).
              </p>
            </div>

            {isDestructiveCleanupSupported &&
            eligibleSafeTempCandidates.length > 0 ? (
              <label className="inline-flex cursor-pointer items-center gap-2 text-xs font-medium text-[var(--color-text-primary)] tabular-nums select-none">
                <input
                  type="checkbox"
                  checked={allEligibleSelected}
                  onChange={() => {
                    if (allEligibleSelected) {
                      onClearSelection();
                    } else {
                      onSelectSafeTemp();
                    }
                  }}
                  aria-label={`Select all eligible temporary files (${formatBytesCompact(eligibleSafeTempBytes, unitSystem)})`}
                  className="h-4 w-4 cursor-pointer accent-[var(--color-accent)]"
                />
                <span>
                  Select all &middot;{" "}
                  {formatBytesCompact(eligibleSafeTempBytes, unitSystem)}
                </span>
              </label>
            ) : null}
          </div>

          {isScanningDrive || isPreviewing ? (
            <div className="flex flex-col items-center justify-center gap-3 py-12 text-center">
              <Loader2
                className="h-6 w-6 animate-spin text-[var(--color-accent-text)]"
                aria-hidden="true"
              />
              <div className="space-y-1">
                <div className="text-sm font-semibold text-[var(--color-text-primary)]">
                  Checking known temporary locations…
                </div>
                <p className="text-xs text-[var(--color-text-secondary)]">
                  Read-only check in progress. Personal files, games, backups,
                  and crash dumps are left untouched.
                </p>
              </div>
              <Button variant="secondary" size="sm" onClick={onCancelOp}>
                Cancel
              </Button>
            </div>
          ) : !preview ? (
            <div className="flex flex-col items-center justify-center gap-3 rounded-[var(--radius-md)] border border-dashed border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-6 py-10 text-center">
              <Sparkles
                className="h-7 w-7 text-[var(--color-cleanup-accent)]"
                aria-hidden="true"
              />
              <div className="space-y-1">
                <h3 className="text-sm font-semibold text-[var(--color-text-primary)]">
                  Find temporary files on{" "}
                  {selectedVolume
                    ? formatOrbitDriveTitle(selectedVolume)
                    : "this drive"}
                </h3>
                <p className="max-w-md text-xs text-[var(--color-text-secondary)]">
                  {isDestructiveCleanupSupported
                    ? "Checks Windows and app temp folders using six specific, documented rules. Nothing is preselected or removed without your confirmation."
                    : `Read-only check of ${platformProfile.osDisplayName} temporary folders using narrowly documented rules. Found items can be revealed in ${platformProfile.fileManagerName}.`}
                </p>
              </div>
              <Button
                variant="primary"
                size="lg"
                disabled={
                  selectedVolume === null ||
                  selectedVolume.status !== "ready" ||
                  isAnyCleanupOpBusy ||
                  isGeneralScanRunning
                }
                onClick={onRunDriveScan}
                icon={<Sparkles className="h-4 w-4" aria-hidden="true" />}
              >
                Find temporary files
              </Button>
            </div>
          ) : candidates.length === 0 ? (
            <EmptyState
              icon={<CheckCircle2 className="h-5 w-5" />}
              title={
                preview.wasCancelled
                  ? "Scan cancelled before any qualifying temporary files were found"
                  : "No qualifying disposable temporary files found"
              }
              description={
                preview.wasCancelled
                  ? "The check was stopped early before any documented temporary files matched."
                  : "Nothing needs cleanup right now. Unrecognized files, recent files (< 24 hours), open/locked files, backups, and crash dumps were left out."
              }
            />
          ) : (
            <div className="divide-y divide-[var(--color-border-subtle)] overflow-hidden rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
              {candidates.map((cand) => {
                const checked = Boolean(selectedCandidateIds[cand.candidateId]);
                return (
                  <div
                    key={cand.candidateId}
                    onContextMenu={(ev) => {
                      if (cand.entryKind !== "file") {
                        return;
                      }
                      ev.preventDefault();
                      const checkedRegularFiles = selectedCandidates
                        .filter((c) => c.entryKind === "file")
                        .map((c) => ({
                          path: c.path,
                          name: c.name,
                          estimatedBytes: c.allocatedBytes,
                        }));
                      void openContextMenuForFile({
                        x: ev.clientX,
                        y: ev.clientY,
                        volumeId: cand.volumeId,
                        clickedFile: {
                          path: cand.path,
                          name: cand.name,
                          estimatedBytes: cand.allocatedBytes,
                        },
                        explicitGroupFiles: checkedRegularFiles,
                      });
                    }}
                    className={`flex items-center justify-between gap-3 px-4 py-3 text-xs transition-colors ${
                      isDestructiveCleanupSupported && checked
                        ? "bg-[var(--color-accent-soft)]"
                        : "hover:bg-[var(--color-bg-elevated)]/70"
                    }`}
                  >
                    <div className="flex min-w-0 items-center gap-3.5">
                      {isDestructiveCleanupSupported ? (
                        <input
                          type="checkbox"
                          checked={checked}
                          onChange={() => onToggleCandidate(cand.candidateId)}
                          aria-label={`Select ${cand.name} (${cand.path})`}
                          className="h-4 w-4 shrink-0 cursor-pointer accent-[var(--color-accent)]"
                        />
                      ) : null}

                      <span
                        aria-hidden="true"
                        className="flex h-9 w-9 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-surface)] text-[var(--color-accent-text)]"
                      >
                        {cand.entryKind === "directory" ? (
                          <Folder className="h-4 w-4" />
                        ) : (
                          <Files className="h-4 w-4" />
                        )}
                      </span>

                      <div className="min-w-0 space-y-0.5">
                        <div className="flex flex-wrap items-center gap-2">
                          <span className="truncate text-[13px] font-semibold text-[var(--color-text-primary)]">
                            {cand.name}
                          </span>
                          {cand.entryKind === "directory" ? (
                            <Badge variant="accent">
                              Folder · Quarantine Only
                            </Badge>
                          ) : null}
                        </div>
                        <div className="text-[11px] text-[var(--color-text-secondary)]">
                          {formatFriendlyRuleSource(cand.ruleId)} &middot;{" "}
                          {formatAgeShort(cand.ageSecs)}
                        </div>
                        <div className="selectable truncate font-mono text-[11px] text-[var(--color-text-muted)]">
                          {cand.path}
                        </div>
                      </div>
                    </div>

                    <div className="flex shrink-0 items-center gap-2.5">
                      {!isDestructiveCleanupSupported ? (
                        <Button
                          variant="secondary"
                          size="sm"
                          onClick={() => {
                            void showInExplorer(
                              cand.volumeId,
                              cand.path,
                              cand.entryKind === "file",
                            );
                          }}
                          icon={
                            <FolderOpen
                              className="h-3.5 w-3.5"
                              aria-hidden="true"
                            />
                          }
                        >
                          {platformProfile.revealActionLabel}
                        </Button>
                      ) : null}
                      <div className="text-right font-mono text-[13px] font-semibold text-[var(--color-text-primary)] tabular-nums">
                        {formatBytes(cand.allocatedBytes, unitSystem)}
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>
          )}

          {preview ? (
            <details className="text-[11px] text-[var(--color-text-secondary)]">
              <summary className="cursor-pointer font-medium select-none">
                Details &middot; Scan coverage and{" "}
                {totalSkippedCount.toLocaleString()} protected/skipped items
              </summary>
              <div className="mt-2 space-y-2 border-t border-[var(--color-border-subtle)] pt-2">
                <p>{preview.coverageExplanation}</p>
                {preview.skippedSamples.length > 0 ? (
                  <div className="max-h-36 divide-y divide-[var(--color-border-subtle)] overflow-y-auto rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)]">
                    {preview.skippedSamples.map((s, idx) => (
                      <div
                        key={`${s.path}-${idx}`}
                        className="flex flex-wrap items-center justify-between gap-2 px-2.5 py-1.5"
                      >
                        <span className="selectable break-all font-mono">
                          {s.path}
                        </span>
                        <Badge variant="neutral">
                          {formatScanSkipReasonLabel(
                            s.reason,
                            platformProfile.osDisplayName,
                          )}
                        </Badge>
                      </div>
                    ))}
                  </div>
                ) : null}
              </div>
            </details>
          ) : null}
        </Card>

        {/* Right Column (~34%): Sticky Detail Pane (cleanup.png & selected.png) */}
        <aside
          aria-label="Temporary file selection summary"
          className="lg:sticky lg:top-4 lg:col-span-4"
        >
          <Card className="space-y-4">
            {isDestructiveCleanupSupported && selectedCandidates.length > 0 ? (
              <>
                <div className="flex items-start justify-between gap-2.5">
                  <div className="flex min-w-0 items-center gap-3">
                    <span
                      aria-hidden="true"
                      className="flex h-10 w-10 shrink-0 items-center justify-center rounded-xl border border-[var(--color-border-subtle)] bg-[var(--color-bg-elevated)] text-[var(--color-accent-text)]"
                    >
                      <Files className="h-5 w-5" />
                    </span>
                    <div className="min-w-0">
                      <h2 className="truncate text-[15px] font-semibold text-[var(--color-text-primary)]">
                        {selectedCandidates.length === 1
                          ? selectedCandidates[0]!.name
                          : `${selectedCandidates.length.toLocaleString()} files selected`}
                      </h2>
                      <div className="selectable truncate font-mono text-[11px] text-[var(--color-text-secondary)]">
                        {selectedCandidates.length === 1
                          ? selectedCandidates[0]!.path
                          : `${formatBytes(selectedTotalBytes, unitSystem)} total estimated`}
                      </div>
                    </div>
                  </div>

                  <button
                    type="button"
                    onClick={onClearSelection}
                    className="shrink-0 cursor-pointer text-xs font-medium text-[var(--color-text-secondary)] hover:text-[var(--color-text-primary)]"
                  >
                    Clear
                  </button>
                </div>

                <div>
                  <div className="text-xs text-[var(--color-text-secondary)]">
                    Estimated size
                  </div>
                  <div className="mt-0.5 text-[28px] leading-tight font-bold text-[var(--color-text-primary)] tabular-nums">
                    {formatBytesCompact(selectedTotalBytes, unitSystem)}
                  </div>
                </div>

                {liveFreeBytes !== null && liveTotalBytes !== null ? (
                  <div className="space-y-2.5 rounded-[var(--radius-md)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3.5 text-xs tabular-nums">
                    <div className="flex items-center justify-between">
                      <span className="text-[var(--color-text-secondary)]">
                        Free now
                      </span>
                      <span className="font-semibold text-[var(--color-text-primary)]">
                        {formatBytesCompact(liveFreeBytes, unitSystem)}
                      </span>
                    </div>

                    <div className="flex h-2 w-full overflow-hidden rounded-full bg-[var(--color-bg-elevated)]">
                      <div
                        style={{ width: `${freeNowPct}%` }}
                        className="h-full bg-[var(--color-accent)]"
                      />
                      <div
                        style={{ width: `${gainPct}%` }}
                        className="h-full bg-[var(--color-cleanup-accent)]"
                      />
                    </div>

                    <div className="flex items-center justify-between">
                      <span className="text-[var(--color-text-secondary)]">
                        After deletion (estimated)
                      </span>
                      <span className="font-semibold text-[var(--color-cleanup-accent)]">
                        {"\u2248 "}
                        {formatBytesCompact(
                          projectedFreeBytes ?? liveFreeBytes,
                          unitSystem,
                        )}
                      </span>
                    </div>
                  </div>
                ) : null}

                {selectedNonDeletableCount > 0 ? (
                  <div className="rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3 py-2 text-[11px] text-[var(--color-warning)]">
                    Folder items use reversible <strong>Quarantine…</strong>{" "}
                    rather than permanent file deletion.
                  </div>
                ) : null}

                {/* Primary & Secondary Actions (lilac trigger; red is reserved for final confirm modal) */}
                <div className="space-y-2.5">
                  <Button
                    variant="primary"
                    size="lg"
                    disabled={
                      !canPermanentDeleteSelection || isPreparingConfirmation
                    }
                    aria-label="Permanently delete selected files"
                    onClick={() => {
                      void openCleanupConfirmation(
                        "permanent_delete",
                        selectedVolume?.volumeId ?? null,
                      );
                    }}
                    icon={<Trash2 className="h-4 w-4" aria-hidden="true" />}
                    className="w-full"
                  >
                    Delete permanently…
                  </Button>

                  <Button
                    variant="ghost"
                    size="md"
                    disabled={
                      selectedCandidates.length === 0 ||
                      isAnyCleanupOpBusy ||
                      isPreparingConfirmation ||
                      isCrossDriveVaultForSelectedVolume
                    }
                    aria-label="Move Selected to Quarantine…"
                    title="Reversible same-drive move to Quarantine Vault (generally leaves Windows free space unchanged)"
                    onClick={() => {
                      void openCleanupConfirmation(
                        "quarantine_move",
                        selectedVolume?.volumeId ?? null,
                      );
                    }}
                    icon={<Archive className="h-4 w-4" aria-hidden="true" />}
                    className="w-full text-[var(--color-accent-text)]"
                  >
                    Quarantine…
                  </Button>

                  <p className="text-center text-[11px] text-[var(--color-text-secondary)]">
                    {isCrossDriveVaultForSelectedVolume
                      ? "Same-drive Quarantine Vault required for reversible moves."
                      : "Same-drive Quarantine is reversible and generally leaves free space unchanged."}
                  </p>
                </div>
              </>
            ) : (
              /* Empty selection summary matching cleanup.png */
              <>
                <div className="space-y-1">
                  <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                    Space to review
                  </h2>
                  <div className="text-[32px] leading-tight font-bold text-[var(--color-accent-text)] tabular-nums">
                    {formatBytesCompact(previewTotalBytes, unitSystem)}
                  </div>
                </div>

                <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  {!isDestructiveCleanupSupported
                    ? preview && candidates.length > 0
                      ? `Read-only inspection on ${platformProfile.osDisplayName}. Use ${platformProfile.revealActionLabel} to review any candidate or move it to ${platformProfile.trashName}.`
                      : "Run a read-only temporary-file check to inspect documented scratch files safely."
                    : preview && candidates.length > 0
                      ? "Select temporary files to see the estimated space you could free."
                      : "Run a read-only temporary-file check to see safe candidates you can review."}
                </p>

                {liveFreeBytes !== null ? (
                  <div className="flex items-center justify-between border-t border-[var(--color-border-subtle)] pt-3 text-xs tabular-nums">
                    <span className="text-[var(--color-text-secondary)]">
                      {platformProfile.osDisplayName} Free Space (Current)
                    </span>
                    <span className="font-semibold text-[var(--color-text-primary)]">
                      {formatBytes(liveFreeBytes, unitSystem)}
                    </span>
                  </div>
                ) : null}
              </>
            )}
          </Card>
        </aside>
      </div>

      {/* Post-Deletion Report: Estimated Size vs. Measured Windows Free Space */}
      {deleteReportToShow ? (
        <Card
          aria-label="Latest permanent deletion report"
          className="space-y-3.5"
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <CheckCircle2
                className="h-4 w-4 text-[var(--color-positive)]"
                aria-hidden="true"
              />
              <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
                Latest Permanent Deletion Report &mdash;{" "}
                {deleteReportToShow.driveDisplayName}
              </h2>
            </div>
            <Badge
              variant={
                deleteReportToShow.status === "completed"
                  ? "positive"
                  : deleteReportToShow.status === "interrupted"
                    ? "warning"
                    : "neutral"
              }
            >
              {deleteReportToShow.deletedFilesCount} deleted &middot;{" "}
              {deleteReportToShow.skippedFilesCount} skipped
            </Badge>
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Estimated Size of Deleted Files
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]">
                {formatBytes(deleteReportToShow.deletedAllocatedBytes, unitSystem)}
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Measured Change in Windows Free Space
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-positive)]">
                {deleteReportToShow.volumeFreeDeltaBytes !== null
                  ? formatSignedBytes(
                      deleteReportToShow.volumeFreeDeltaBytes,
                      unitSystem,
                    )
                  : "Unavailable"}
              </div>
            </div>

            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Refreshed Windows Free Space
              </div>
              <div className="mt-0.5 font-mono font-semibold text-[var(--color-text-primary)]">
                {liveFreeBytes !== null
                  ? formatBytes(liveFreeBytes, unitSystem)
                  : deleteReportToShow.volumeFreeBytesAfter !== null
                    ? formatBytes(
                        deleteReportToShow.volumeFreeBytesAfter,
                        unitSystem,
                      )
                    : "Unavailable"}
              </div>
            </div>
          </div>

          <p className="text-xs text-[var(--color-text-secondary)]">
            {deleteReportToShow.freeSpaceExplanation}
          </p>

          <div className="max-h-56 divide-y divide-[var(--color-border-subtle)] overflow-y-auto rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs">
            {deleteReportToShow.itemOutcomes.map((out) => (
              <div
                key={out.candidateId}
                className="flex flex-wrap items-start justify-between gap-2 px-3 py-2"
              >
                <div className="min-w-0 space-y-0.5">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="font-semibold text-[var(--color-text-primary)]">
                      {out.name}
                    </span>
                    <Badge variant={out.deleted ? "positive" : "warning"}>
                      {out.deleted
                        ? "Deleted"
                        : formatDeleteSkipReasonLabel(out.skipReason)}
                    </Badge>
                  </div>
                  <div className="selectable break-all font-mono text-[11px] text-[var(--color-text-secondary)]">
                    {out.path}
                  </div>
                  {!out.deleted ? (
                    <div className="text-[11px] text-[var(--color-warning)]">
                      {out.message}
                    </div>
                  ) : null}
                </div>
                <span className="shrink-0 font-mono text-[11px] text-[var(--color-text-secondary)] tabular-nums">
                  {out.deleted
                    ? formatBytes(out.allocatedBytes, unitSystem)
                    : "0 B"}
                </span>
              </div>
            ))}
          </div>
        </Card>
      ) : null}

      {/* Latest Quarantine Move Report */}
      {batchToShow ? (
        <Card className="space-y-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Latest Quarantine Move Report
            </h2>
            <Badge variant="accent">
              {batchToShow.movedItemsCount} moved &middot;{" "}
              {batchToShow.skippedItemsCount} skipped
            </Badge>
          </div>
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Bytes Moved to Quarantine
              </div>
              <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                {formatBytes(batchToShow.movedAllocatedBytes, unitSystem)}
              </div>
            </div>
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs tabular-nums">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Measured Windows Free-Space Change
              </div>
              <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                {batchToShow.sourceFreeDeltaBytes !== null
                  ? formatSignedBytes(
                      batchToShow.sourceFreeDeltaBytes,
                      unitSystem,
                    )
                  : "Unavailable"}
              </div>
            </div>
            <div className="rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-3 py-2 text-xs">
              <div className="text-[11px] text-[var(--color-text-secondary)]">
                Move Mode
              </div>
              <div className="mt-0.5 font-semibold text-[var(--color-text-primary)]">
                {batchToShow.sameVolumeMove
                  ? "Same-Drive Quarantine Relocation (Free Space Normally Unchanged)"
                  : "Legacy Cross-Drive Batch"}
              </div>
            </div>
          </div>
          <p className="text-xs text-[var(--color-text-secondary)]">
            {batchToShow.freeSpaceExplanation}
          </p>
        </Card>
      ) : null}

      {/* Quarantine Vault & Restore Section (Preserving 100% of Quarantine, Recovery & Restore workflows on Windows) */}
      {isQuarantineSupported || quarantineItems.length > 0 ? (
      <Card className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Quarantine Vault &amp; Restore
            </h2>
            <p className="text-xs text-[var(--color-text-secondary)]">
              Reversible same-drive Quarantine copies can be restored anytime
              without overwriting existing files.
            </p>
          </div>
          <div className="flex items-center gap-2">
            <Badge variant="neutral">{quarantineItems.length} item(s)</Badge>
            <Button
              variant="secondary"
              size="sm"
              onClick={() => setShowCustomVaultInput((prev) => !prev)}
            >
              Vault Location
            </Button>
          </div>
        </div>

        {isCrossDriveVaultForSelectedVolume ? (
          <div
            role="status"
            className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-primary)]"
          >
            <TriangleAlert
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
              aria-hidden="true"
            />
            <span>
              <strong>Cross-drive Quarantine moves disabled:</strong> The active
              Quarantine Vault ({overview?.quarantineVault.rootPath}) is on a
              different drive than {selectedVolume?.displayName}. Choose a
              same-drive Vault folder to enable reversible Quarantine moves on
              this drive.
            </span>
          </div>
        ) : null}

        {showCustomVaultInput ? (
          <div className="flex flex-wrap items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] p-3 text-xs">
            <span className="selectable font-mono text-[11px] text-[var(--color-text-secondary)]">
              Current: {overview?.quarantineVault.rootPath ?? "Default"}
            </span>
            <input
              type="text"
              aria-label="Custom Quarantine Vault folder"
              value={vaultDraft}
              onChange={(e) => setVaultDraft(e.target.value)}
              placeholder="Enter same-drive Quarantine Vault folder path"
              className="min-w-[220px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] px-2.5 py-1.5 font-mono text-xs text-[var(--color-text-primary)]"
            />
            <Button
              variant="secondary"
              size="sm"
              disabled={isMutatingScope || vaultDraft.trim().length === 0}
              onClick={() => {
                onSetQuarantineLocation(vaultDraft.trim());
                setVaultDraft("");
              }}
            >
              Set Vault
            </Button>
            {overview?.quarantineVault.isCustom ? (
              <Button
                variant="ghost"
                size="sm"
                disabled={isMutatingScope}
                onClick={() => onSetQuarantineLocation(null)}
              >
                Use Default Vault
              </Button>
            ) : null}
          </div>
        ) : null}

        {needsRecoveryCount > 0 ? (
          <div
            role="status"
            className="flex items-start gap-2 rounded-[var(--radius-sm)] border border-[var(--color-warning-banner-border)] bg-[var(--color-warning-banner-bg)] px-3.5 py-2.5 text-xs text-[var(--color-text-primary)]"
          >
            <TriangleAlert
              className="mt-0.5 h-4 w-4 shrink-0 text-[var(--color-warning)]"
              aria-hidden="true"
            />
            <span>
              <strong>
                {needsRecoveryCount} item(s) need recovery review:
              </strong>{" "}
              Preserved copies remain intact below for safe inspection or
              restore.
            </span>
          </div>
        ) : null}

        {restoreToFolderTarget ? (
          <div className="flex flex-wrap items-center gap-2 rounded-[var(--radius-sm)] border border-[var(--color-border-accent)] bg-[var(--color-accent-soft)] p-3 text-xs">
            <span className="font-medium text-[var(--color-text-primary)]">
              Restore &lsquo;{restoreToFolderTarget.originalPath}&rsquo; into a
              same-drive folder:
            </span>
            <input
              type="text"
              aria-label="Custom restore folder path"
              value={restoreFolderDraft}
              onChange={(e) => setRestoreFolderDraft(e.target.value)}
              placeholder="Destination folder on the same drive"
              className="min-w-[220px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] px-2.5 py-1.5 font-mono text-xs text-[var(--color-text-primary)]"
            />
            <Button
              variant="secondary"
              size="sm"
              onClick={() => {
                void onBrowseFolder("Choose Folder for Restore").then(
                  (picked) => {
                    if (picked) {
                      setRestoreFolderDraft(picked);
                    }
                  },
                );
              }}
            >
              Browse…
            </Button>
            <Button
              variant="primary"
              size="sm"
              disabled={restoreFolderDraft.trim().length === 0}
              onClick={() => {
                const target = restoreToFolderTarget;
                const dest = restoreFolderDraft.trim();
                setRestoreToFolderTarget(null);
                setRestoreFolderDraft("");
                onRestoreItem(target, {
                  strategy: "custom_directory",
                  directoryPath: dest,
                });
              }}
            >
              Confirm Folder Restore
            </Button>
            <Button
              variant="ghost"
              size="sm"
              onClick={() => {
                setRestoreToFolderTarget(null);
                setRestoreFolderDraft("");
              }}
            >
              Cancel
            </Button>
          </div>
        ) : null}

        {quarantineItems.length === 0 ? (
          <div className="rounded-[var(--radius-sm)] border border-dashed border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] px-4 py-3.5 text-xs text-[var(--color-text-secondary)]">
            No items are currently in Quarantine.
          </div>
        ) : (
          <div className="divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs">
            {quarantineItems.map((item) => {
              const stBadge = quarantineStateBadge(item.state);
              const isRestoringThis = restoringItemId === item.itemId;
              const isCrossDriveOriginal =
                item.sourceVolumeId !== item.quarantineVolumeId;
              const canRestoreFromVault =
                (item.state === "quarantined" ||
                  item.state === "needs_recovery") &&
                item.payloadPresentOnDisk;
              const showPreservedPaths =
                item.state === "needs_recovery" ||
                isCrossDriveOriginal ||
                item.payloadPresentOnDisk;
              return (
                <div
                  key={item.itemId}
                  className="flex flex-wrap items-center justify-between gap-3 px-3.5 py-2.5"
                >
                  <div className="min-w-0 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="selectable break-all font-mono font-semibold text-[var(--color-text-primary)]">
                        {item.originalPath}
                      </span>
                      <Badge variant={stBadge.variant}>{stBadge.label}</Badge>
                      {isCrossDriveOriginal ? (
                        <Badge variant="warning">
                          Cross-Drive Original Disabled
                        </Badge>
                      ) : null}
                      <span className="font-mono text-[11px] text-[var(--color-text-secondary)] tabular-nums">
                        {formatBytes(item.allocatedBytes, unitSystem)}
                      </span>
                    </div>
                    <div className="text-[11px] text-[var(--color-text-secondary)]">
                      {item.reason} &middot; Moved{" "}
                      {formatObservedDateTime(item.movedAt)}
                      {item.restoredToPath
                        ? ` · Restored to ${item.restoredToPath}`
                        : ""}
                      {item.lastError ? ` · ${item.lastError}` : ""}
                    </div>
                    {showPreservedPaths ? (
                      <div className="selectable break-all font-mono text-[10px] text-[var(--color-text-secondary)]">
                        Preserved Vault Copy:{" "}
                        {item.payloadPresentOnDisk
                          ? item.quarantinePayloadPath
                          : item.quarantineSlotPath}
                      </div>
                    ) : null}
                  </div>

                  {canRestoreFromVault ? (
                    <div className="flex items-center gap-2">
                      {!isCrossDriveOriginal ? (
                        <Button
                          variant="secondary"
                          size="sm"
                          disabled={restoringItemId !== null}
                          onClick={() =>
                            onRestoreItem(item, { strategy: "original_path" })
                          }
                          icon={
                            <RotateCcw
                              className="h-3.5 w-3.5"
                              aria-hidden="true"
                            />
                          }
                        >
                          {isRestoringThis ? "Restoring…" : "Restore"}
                        </Button>
                      ) : null}
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={restoringItemId !== null}
                        onClick={() => {
                          setRestoreToFolderTarget(item);
                          setRestoreFolderDraft("");
                        }}
                      >
                        Restore to Folder…
                      </Button>
                    </div>
                  ) : null}
                </div>
              );
            })}
          </div>
        )}
      </Card>
      ) : null}

      {/* Folder-Specific Cleanup Preview & Independent Runway Forecast */}
      <Card className="space-y-3">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div>
            <h2 className="text-sm font-semibold text-[var(--color-text-primary)]">
              Specific Temp Folder Preview
            </h2>
            <p className="text-xs text-[var(--color-text-secondary)]">
              Optional: inspect a specific <span className="font-mono">Temp</span>{" "}
              folder on this drive using the same documented rules.
            </p>
          </div>
          <Button
            variant="secondary"
            size="sm"
            disabled={
              enabledScopesCount === 0 ||
              isAnyCleanupOpBusy ||
              isGeneralScanRunning
            }
            onClick={onRunPreview}
            icon={<Search className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Run Read-Only Preview
          </Button>
        </div>

        <div className="flex flex-wrap items-center gap-2">
          <input
            type="text"
            aria-label="Cleanup folder path"
            value={scopeDraft}
            onChange={(e) => setScopeDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter") {
                e.preventDefault();
                void handleAddDraftScope();
              }
            }}
            placeholder={
              platformProfile.osFamily === "macos"
                ? "Enter a specific Temp folder path (e.g. /tmp or /private/var/folders/...)"
                : platformProfile.osFamily === "linux"
                  ? "Enter a specific Temp folder path (e.g. /tmp or /var/tmp)"
                  : "Enter a specific Temp folder path (e.g. C:\\Users\\...\\AppData\\Local\\Temp)"
            }
            className="min-w-[240px] flex-1 rounded-[var(--radius-sm)] border border-[var(--color-border-strong)] bg-[var(--color-bg-surface)] px-3 py-1.5 font-mono text-xs text-[var(--color-text-primary)]"
          />
          <Button
            variant="secondary"
            size="sm"
            disabled={isMutatingScope || scopeDraft.trim().length === 0}
            onClick={() => void handleAddDraftScope()}
            icon={<Plus className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Add Location
          </Button>
          <Button
            variant="secondary"
            size="sm"
            disabled={isMutatingScope}
            onClick={() => {
              void onBrowseFolder("Choose Folder for Cleanup Preview").then(
                (picked) => {
                  if (picked) {
                    void onAddScope(picked);
                  }
                },
              );
            }}
            icon={<FolderOpen className="h-3.5 w-3.5" aria-hidden="true" />}
          >
            Browse…
          </Button>
          {overview?.suggestedUserTempPath ? (
            <Button
              variant="ghost"
              size="sm"
              disabled={isMutatingScope}
              onClick={() => {
                if (overview.suggestedUserTempPath) {
                  void onAddScope(overview.suggestedUserTempPath);
                }
              }}
            >
              Add My %TEMP% Folder
            </Button>
          ) : null}
        </div>

        {scopesForSelectedVolume.length > 0 ? (
          <div className="divide-y divide-[var(--color-border-subtle)] rounded-[var(--radius-sm)] border border-[var(--color-border-subtle)] bg-[var(--color-bg-subtle)] text-xs">
            {scopesForSelectedVolume.map((sc) => (
              <div
                key={sc.scopeId}
                className="flex flex-wrap items-center justify-between gap-2 px-3 py-2"
              >
                <label className="flex min-w-0 cursor-pointer items-center gap-2">
                  <input
                    type="checkbox"
                    checked={sc.enabled}
                    disabled={isMutatingScope}
                    onChange={(e) =>
                      onToggleScopeEnabled(sc.scopeId, e.target.checked)
                    }
                    className="h-4 w-4 accent-[var(--color-accent)]"
                  />
                  <span className="selectable truncate font-mono text-[var(--color-text-primary)]">
                    {sc.rootPath}
                  </span>
                </label>
                <Button
                  variant="ghost"
                  size="sm"
                  disabled={isMutatingScope}
                  onClick={() => onRemoveScope(sc.scopeId)}
                >
                  Remove
                </Button>
              </div>
            ))}
          </div>
        ) : null}
      </Card>

      <RunwayForecastCard
        forecast={effectiveRunway}
        unitSystem={unitSystem}
        onOpenHistory={onOpenHistory}
      />

      {/* Modals */}
      {overview ? (
        <CleanupApprovalModal
          open={activeModalKind === "quarantine_move"}
          selectedCandidates={selectedCandidates}
          quarantineVault={overview.quarantineVault}
          unitSystem={unitSystem}
          isMoving={isMoving}
          isPreparing={isPreparingConfirmation}
          canConfirm={
            activeConfirmation !== null &&
            activeConfirmation.operation === "quarantine_move" &&
            activeConfirmation.confirmationId.length > 0
          }
          onCancel={() => {
            cancelCleanupConfirmation(selectedVolume?.volumeId ?? null);
          }}
          onConfirmMove={() => {
            void onConfirmMoveSelected().then(() => {
              useCleanupStore.setState({ activeModalKind: null });
            });
          }}
        />
      ) : null}

      <PermanentDeleteModal
        open={activeModalKind === "permanent_delete"}
        selectedFiles={selectedCandidates}
        driveLabel={
          selectedVolume
            ? `${selectedVolume.displayName} (${selectedVolume.mountPoint})`
            : "Selected Drive"
        }
        unitSystem={unitSystem}
        isDeleting={isDeleting}
        isPreparing={isPreparingConfirmation}
        canConfirm={
          activeConfirmation !== null &&
          activeConfirmation.operation === "permanent_delete" &&
          activeConfirmation.confirmationId.length > 0
        }
        onCancel={() => {
          cancelCleanupConfirmation(selectedVolume?.volumeId ?? null);
        }}
        onConfirmDelete={() => {
          void onConfirmDeleteSelected().then(() => {
            useCleanupStore.setState({ activeModalKind: null });
          });
        }}
      />

      <RestoreConflictModal
        conflictState={pendingRestoreConflict}
        isRestoring={restoringItemId !== null}
        onBrowseFolder={() => onBrowseFolder("Choose Destination Folder")}
        onResolve={(item, resolution) => {
          onRestoreItem(item, resolution);
        }}
        onClose={onClearRestoreConflict}
      />
    </div>
  );
}
