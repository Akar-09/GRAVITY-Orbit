#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::cleanup::manual_delete::{
    inspect_manual_delete_batch, InspectManualBatchParams, StoredManualDeleteSession,
    MANUAL_DELETE_SESSION_TTL, MAX_MANUAL_DELETE_TARGETS, MAX_STORED_MANUAL_SESSIONS,
};
use crate::cleanup::preview::{
    deduplicate_verified_candidates, recheck_candidate_before_move, scan_drive_read_only,
    scan_scope_read_only, verify_regular_file_delete_policy_for_os, DriveScanParams,
    ScopePreviewParams, VerifiedPreviewCandidate,
};
use crate::cleanup::safety_policy::{
    evaluate_live_entry_safety, evaluate_live_file_safety,
    validate_directory_or_target_for_cleanup_route, validate_raw_path_hygiene_for_os,
    verify_directory_eligible_as_personal_root, DirectoryPolicyPurpose, SafetyPolicyContext,
    MAX_FOLDER_BROWSE_VERIFY_ENTRIES, MAX_FOLDER_EXEC_VERIFY_ENTRIES, MAX_SAFETY_BATCH_PATHS,
};
use crate::db::{
    cleanup_repo::{self, FinalizeCleanupBatch, NewCleanupBatch, NewQuarantineItem},
    observations_repo, settings_repo, Database,
};
use crate::domain::cleanup::{
    build_collision_free_restore_path, build_free_space_explanation,
    build_permanent_delete_space_explanation, build_recycle_bin_space_explanation,
    compute_signed_free_delta, is_same_or_descendant_path_key, normalize_win_path_key,
    path_key_overlaps, BatchSafetyInspectionResponse, CandidateFingerprint, CleanupBatchReport,
    CleanupBatchStatus, CleanupCategory, CleanupConfirmationOperation, CleanupConfirmationSummary,
    CleanupEntryKind, CleanupOverviewSnapshot, CleanupPreviewMode, CleanupPreviewSummary,
    CleanupRuleId, CleanupScanOutcome, CleanupScopeRoot, DeleteItemSkipReason, DeletedFileOutcome,
    FileSafetyClass, ManualDeleteInspectionSummary, ManualRemovalMode, MoveItemSkipReason,
    MovedItemOutcome, PermanentDeleteReport, QuarantineItemState, QuarantineVaultStatus,
    RestoreConflictKind, RestoreItemResponse, RestoreResolutionStrategy, VerifiedPersonalRoot,
    DEFAULT_TEMP_STALE_HOURS,
};
use crate::domain::drive::{
    HistoryRange, StableIdKind, UnavailableReason, VolumeInfo, VolumeStatus,
};
use crate::domain::error::{AppError, AppResult};
use crate::domain::platform::{FileObjectId, HostOsFamily};
use crate::domain::runway::{compute_runway_forecast, RunwayForecast};
use crate::domain::scan::ScanPhaseStatus;
use crate::logging::BoundedLogger;
#[cfg(not(any(windows, unix)))]
use crate::platform::StaticSafetyEnvProvider;
#[cfg(unix)]
use crate::platform::UnixSafetyEnvProvider;
#[cfg(windows)]
use crate::platform::WindowsSafetyEnvProvider;
use crate::platform::{
    CleanupFsError, CleanupFsOps, CleanupNodeProbe, DriveProvider, FsEntryReader,
    SafetyEnvironmentProvider, SafetyEnvironmentSnapshot, SingleInstanceHandle,
    VerifiedDirectoryTarget, VerifiedMoveEntryKind, VerifiedMoveOutcome, VerifiedMoveTarget,
    VerifiedRecycleTarget, VerifiedRegularFileTarget,
};
use crate::scanner::ScanCoordinator;

const CLEANUP_CONFIRM_SESSION_TTL: Duration = Duration::from_secs(600);
const MAX_STORED_CLEANUP_CONFIRM_SESSIONS: usize = 8;
const MAX_STORED_PREVIEW_SESSIONS: usize = 8;

struct ActiveCleanupOp {
    label: &'static str,
    cancel_token: Arc<AtomicBool>,
}

struct StoredPreviewSession {
    preview_id: String,
    volume_id: Option<String>,
    candidates_by_id: HashMap<String, VerifiedPreviewCandidate>,
}

struct StoredCleanupConfirmationSession {
    confirmation_id: String,
    preview_id: String,
    volume_id: String,
    operation: CleanupConfirmationOperation,
    approved_candidate_ids: Vec<String>,
    created_at: Instant,
}

#[derive(Default)]
struct PreviewRegistry {
    epoch: u64,
    sessions: VecDeque<StoredPreviewSession>,
}

#[derive(Default)]
struct CleanupConfirmRegistry {
    epoch: u64,
    sessions: VecDeque<StoredCleanupConfirmationSession>,
}

#[derive(Default)]
struct ManualSessionRegistry {
    epoch: u64,
    sessions: VecDeque<StoredManualDeleteSession>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ProbePresence {
    Present(CleanupNodeProbe),
    Absent,
    Uncertain,
}

struct CleanupOpGuard<'a> {
    coord: &'a CleanupCoordinator,
}

impl Drop for CleanupOpGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.coord.active_op.lock() {
            *guard = None;
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct QuarantineDiskManifest {
    item_id: String,
    batch_id: String,
    source_volume_id: String,
    original_path: String,
    entry_kind: CleanupEntryKind,
    rule_id: String,
    reason: String,
    logical_bytes: u64,
    allocated_bytes: u64,
    moved_at: String,
    #[serde(default)]
    expected_file_id: Option<FileObjectId>,
}

#[cfg(all(test, windows))]
type BeforeRegisterPreviewHook = Box<dyn FnOnce() + Send + Sync>;

type RegisteredAppDirsProvider = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

pub struct CleanupCoordinator {
    db: Arc<Database>,
    drives: Arc<dyn DriveProvider>,
    fs_reader: Arc<dyn FsEntryReader>,
    fs_ops: Arc<dyn CleanupFsOps>,
    scanner: Arc<ScanCoordinator>,
    instance_guard: Arc<dyn SingleInstanceHandle>,
    app_local_data_dir: PathBuf,
    default_quarantine_root: PathBuf,
    logger: Arc<BoundedLogger>,
    active_op: Mutex<Option<ActiveCleanupOp>>,
    preview_registry: Mutex<PreviewRegistry>,
    cleanup_confirm_registry: Mutex<CleanupConfirmRegistry>,
    manual_session_registry: Mutex<ManualSessionRegistry>,
    latest_delete_report: Mutex<Option<PermanentDeleteReport>>,
    startup_recovery_notice: Mutex<Option<String>>,
    safety_env: Mutex<Arc<dyn SafetyEnvironmentProvider>>,
    registered_app_dirs_provider: Mutex<Option<RegisteredAppDirsProvider>>,
    user_profile_override: Mutex<Option<PathBuf>>,
    system_temp_override: Mutex<Option<PathBuf>>,
    #[cfg(all(test, windows))]
    before_register_preview_hook: Mutex<Option<BeforeRegisterPreviewHook>>,
    seq: AtomicU64,
}

pub struct CleanupCoordinatorDeps {
    pub db: Arc<Database>,
    pub drives: Arc<dyn DriveProvider>,
    pub fs_reader: Arc<dyn FsEntryReader>,
    pub fs_ops: Arc<dyn CleanupFsOps>,
    pub scanner: Arc<ScanCoordinator>,
    pub instance_guard: Arc<dyn SingleInstanceHandle>,
    pub app_local_data_dir: PathBuf,
    pub logger: Arc<BoundedLogger>,
}

impl CleanupCoordinator {
    pub fn new(deps: CleanupCoordinatorDeps) -> Arc<Self> {
        let default_quarantine_root = deps.app_local_data_dir.join("quarantine");
        #[cfg(windows)]
        let default_safety_env: Arc<dyn SafetyEnvironmentProvider> =
            Arc::new(WindowsSafetyEnvProvider::new());
        #[cfg(unix)]
        let default_safety_env: Arc<dyn SafetyEnvironmentProvider> =
            Arc::new(UnixSafetyEnvProvider::new());
        #[cfg(not(any(windows, unix)))]
        let default_safety_env: Arc<dyn SafetyEnvironmentProvider> =
            Arc::new(StaticSafetyEnvProvider::default());

        Arc::new(Self {
            db: deps.db,
            drives: deps.drives,
            fs_reader: deps.fs_reader,
            fs_ops: deps.fs_ops,
            scanner: deps.scanner,
            instance_guard: deps.instance_guard,
            app_local_data_dir: deps.app_local_data_dir,
            default_quarantine_root,
            logger: deps.logger,
            active_op: Mutex::new(None),
            preview_registry: Mutex::new(PreviewRegistry {
                epoch: 1,
                sessions: VecDeque::new(),
            }),
            cleanup_confirm_registry: Mutex::new(CleanupConfirmRegistry {
                epoch: 1,
                sessions: VecDeque::new(),
            }),
            manual_session_registry: Mutex::new(ManualSessionRegistry {
                epoch: 1,
                sessions: VecDeque::new(),
            }),
            latest_delete_report: Mutex::new(None),
            startup_recovery_notice: Mutex::new(None),
            safety_env: Mutex::new(default_safety_env),
            registered_app_dirs_provider: Mutex::new(None),
            user_profile_override: Mutex::new(None),
            system_temp_override: Mutex::new(None),
            #[cfg(all(test, windows))]
            before_register_preview_hook: Mutex::new(None),
            seq: AtomicU64::new(1),
        })
    }

    pub fn set_safety_env_provider(&self, provider: Arc<dyn SafetyEnvironmentProvider>) {
        if let Ok(mut g) = self.safety_env.lock() {
            *g = provider;
        }
    }

    pub fn set_registered_app_dirs_provider(&self, provider: RegisteredAppDirsProvider) {
        if let Ok(mut g) = self.registered_app_dirs_provider.lock() {
            *g = Some(provider);
        }
    }

    pub fn safety_environment_snapshot(&self) -> SafetyEnvironmentSnapshot {
        self.safety_env
            .lock()
            .map(|p| p.snapshot())
            .unwrap_or_default()
    }

    /// Fail-closed platform destructive gate (Section 3.1): declines all in-app destructive
    /// file deletion and Quarantine moves whenever the active OS family lacks Win32's
    /// exclusive-handle `SetFileInformationByHandle` mutation guarantee.
    pub fn ensure_destructive_supported(&self) -> AppResult<()> {
        let os_family = self.safety_environment_snapshot().os_family;
        if !matches!(os_family, HostOsFamily::Windows) {
            return Err(AppError::Validation(format!(
                "In-app file deletion and Quarantine moves are held in fail-closed read-only mode on {}. Use {} to inspect items or move files to {} safely.",
                os_family.os_display_name(),
                os_family.reveal_action_label(),
                os_family.trash_name()
            )));
        }
        Ok(())
    }

    /// Executes `f` with an authoritative `SafetyPolicyContext` anchored to `volume_id` and `mount_root`.
    pub fn with_safety_policy_context<R>(
        &self,
        volume_id: &str,
        mount_root: &Path,
        volume_has_windows_dir: bool,
        f: impl FnOnce(&SafetyPolicyContext<'_>) -> R,
    ) -> AppResult<R> {
        let (quar_root, _) = self.resolve_active_quarantine_root()?;
        let verified_roots = self
            .db
            .with_conn(|conn| settings_repo::load_verified_personal_roots(conn))?;
        let verified_root_paths: Vec<PathBuf> = verified_roots
            .iter()
            .filter(|r| r.volume_id == volume_id)
            .map(|r| PathBuf::from(&r.root_path))
            .collect();
        let env_snap = self.safety_environment_snapshot();
        let user_override = self
            .user_profile_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let temp_override = self
            .system_temp_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let has_win_dir = volume_has_windows_dir
            || self
                .fs_ops
                .probe_entry(&mount_root.join("Windows"), 4096, false)
                .is_ok_and(|p| p.exists && p.is_dir);
        let registered_app_dirs: Vec<PathBuf> = self
            .registered_app_dirs_provider
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .map(|cb| cb())
            .unwrap_or_default();

        let ctx = SafetyPolicyContext {
            expected_volume_id: volume_id,
            mount_root,
            app_local_data_dir: &self.app_local_data_dir,
            active_quarantine_root: &quar_root,
            default_quarantine_root: &self.default_quarantine_root,
            env: &env_snap,
            verified_personal_roots: &verified_root_paths,
            registered_app_install_dirs: &registered_app_dirs,
            current_user_profile_override: user_override.as_deref(),
            system_temp_override: temp_override.as_deref(),
            volume_has_windows_dir: has_win_dir,
        };
        Ok(f(&ctx))
    }

    /// Atomically revokes outstanding manual-deletion authorizations in Rust and increments the
    /// mutex-coupled `manual_session_registry.epoch` so no concurrent preparation started before
    /// cancellation, drive/scope switch, selection invalidation, or rescan can publish a session.
    pub fn revoke_manual_sessions(
        &self,
        session_id: Option<&str>,
        volume_id: Option<&str>,
    ) -> usize {
        let sid_filter = session_id.map(str::trim).filter(|s| !s.is_empty());
        let vid_filter = volume_id.map(str::trim).filter(|s| !s.is_empty());
        if let Ok(mut reg) = self.manual_session_registry.lock() {
            reg.epoch = reg.epoch.wrapping_add(1);
            let before = reg.sessions.len();
            match (sid_filter, vid_filter) {
                (Some(sid), _) => reg.sessions.retain(|s| s.session_id != sid),
                (None, Some(vid)) => reg.sessions.retain(|s| s.volume_id != vid),
                (None, None) => reg.sessions.clear(),
            }
            return before.saturating_sub(reg.sessions.len());
        }
        0
    }

    /// Atomically revokes outstanding Cleanup confirmation authorizations (Quarantine Move or
    /// Permanent Delete) in Rust while preserving cached read-only scan/preview results for
    /// convenient browsing. Increments `cleanup_confirm_registry.epoch` under the same mutex so
    /// late `prepare_cleanup_confirmation` responses cannot reinstate a revoked authorization.
    pub fn revoke_cleanup_confirmations(
        &self,
        confirmation_id: Option<&str>,
        preview_id: Option<&str>,
        volume_id: Option<&str>,
    ) -> usize {
        let cid_filter = confirmation_id.map(str::trim).filter(|s| !s.is_empty());
        let pid_filter = preview_id.map(str::trim).filter(|s| !s.is_empty());
        let vid_filter = volume_id.map(str::trim).filter(|s| !s.is_empty());
        if let Ok(mut reg) = self.cleanup_confirm_registry.lock() {
            reg.epoch = reg.epoch.wrapping_add(1);
            reg.sessions
                .retain(|s| s.created_at.elapsed() <= CLEANUP_CONFIRM_SESSION_TTL);
            let before = reg.sessions.len();
            match (cid_filter, pid_filter, vid_filter) {
                (Some(cid), _, _) => reg.sessions.retain(|s| s.confirmation_id != cid),
                (None, Some(pid), _) => reg.sessions.retain(|s| s.preview_id != pid),
                (None, None, Some(vid)) => reg.sessions.retain(|s| s.volume_id != vid),
                (None, None, None) => reg.sessions.clear(),
            }
            return before.saturating_sub(reg.sessions.len());
        }
        0
    }

    /// Atomically revokes cached Cleanup preview/scan sessions AND any associated Cleanup
    /// confirmation authorizations in Rust, incrementing `preview_registry.epoch` inside the
    /// preview mutex so no concurrent scan started earlier can register a stale preview.
    pub fn revoke_preview_session(
        &self,
        preview_id: Option<&str>,
        volume_id: Option<&str>,
    ) -> bool {
        let _ = self.revoke_cleanup_confirmations(None, preview_id, volume_id);
        let pid_filter = preview_id.map(str::trim).filter(|s| !s.is_empty());
        let vid_filter = volume_id.map(str::trim).filter(|s| !s.is_empty());
        if let Ok(mut reg) = self.preview_registry.lock() {
            reg.epoch = reg.epoch.wrapping_add(1);
            let before = reg.sessions.len();
            match (pid_filter, vid_filter) {
                (Some(pid), _) => reg.sessions.retain(|s| s.preview_id != pid),
                (None, Some(vid)) => reg.sessions.retain(|s| {
                    !(s.volume_id.as_deref().map_or(true, |sv| sv == vid)
                        || s.candidates_by_id
                            .values()
                            .any(|c| c.candidate.volume_id == vid))
                }),
                (None, None) => reg.sessions.clear(),
            }
            return reg.sessions.len() < before;
        }
        false
    }

    fn current_preview_epoch(&self) -> u64 {
        self.preview_registry.lock().map(|r| r.epoch).unwrap_or(1)
    }

    fn publish_preview_session_atomically(
        &self,
        preview_epoch_at_start: u64,
        was_cancelled: bool,
        cancel_token: &AtomicBool,
        session: StoredPreviewSession,
    ) -> bool {
        #[cfg(all(test, windows))]
        if let Some(hook) = self
            .before_register_preview_hook
            .lock()
            .ok()
            .and_then(|mut g| g.take())
        {
            hook();
        }

        let Ok(mut reg) = self.preview_registry.lock() else {
            return false;
        };
        if was_cancelled
            || cancel_token.load(Ordering::SeqCst)
            || reg.epoch != preview_epoch_at_start
        {
            return false;
        }
        if let Some(ref vid) = session.volume_id {
            reg.sessions
                .retain(|existing| existing.volume_id.as_deref() != Some(vid.as_str()));
        }
        if reg.sessions.len() >= MAX_STORED_PREVIEW_SESSIONS {
            reg.sessions.pop_front();
        }
        reg.sessions.push_back(session);
        true
    }

    fn remove_candidates_from_preview(&self, preview_id: Option<&str>, candidate_ids: &[String]) {
        if candidate_ids.is_empty() {
            return;
        }
        if let Ok(mut reg) = self.preview_registry.lock() {
            for sess in &mut reg.sessions {
                if preview_id.map_or(true, |pid| sess.preview_id == pid) {
                    for cid in candidate_ids {
                        sess.candidates_by_id.remove(cid);
                    }
                }
            }
        }
    }

    fn remove_paths_from_all_previews(&self, deleted_norm_keys: &HashSet<String>) {
        if deleted_norm_keys.is_empty() {
            return;
        }
        if let Ok(mut reg) = self.preview_registry.lock() {
            for sess in &mut reg.sessions {
                sess.candidates_by_id.retain(|_, v| {
                    !deleted_norm_keys
                        .contains(&normalize_win_path_key(Path::new(&v.candidate.path)))
                });
            }
        }
    }

    /// Issues a short-lived, single-use confirmation authorization in Rust bound to the exact
    /// `(preview_id, volume_id, operation, approved_candidate_ids)`. Publication is atomic with
    /// respect to `revoke_cleanup_confirmations` and `revoke_preview_session`.
    pub fn prepare_cleanup_confirmation(
        &self,
        preview_id: &str,
        operation: CleanupConfirmationOperation,
        selected_candidate_ids: &[String],
    ) -> AppResult<CleanupConfirmationSummary> {
        self.ensure_destructive_supported()?;
        let trimmed_pid = preview_id.trim();
        if trimmed_pid.is_empty() {
            return Err(AppError::Validation(
                "A valid cleanup scan/preview ID is required before confirming.".into(),
            ));
        }
        if selected_candidate_ids.is_empty() {
            return Err(AppError::Validation(
                "Select at least one cleanup candidate before confirming.".into(),
            ));
        }
        self.ensure_no_active_volume_scan()?;

        let confirm_epoch_at_start = self
            .cleanup_confirm_registry
            .lock()
            .map_err(|_| AppError::Internal("Cleanup confirmation lock poisoned.".into()))?
            .epoch;

        let selected_verified: Vec<VerifiedPreviewCandidate> = {
            let reg = self
                .preview_registry
                .lock()
                .map_err(|_| AppError::Internal("Preview registry lock poisoned.".into()))?;
            let session = reg
                .sessions
                .iter()
                .find(|s| s.preview_id == trimmed_pid)
                .ok_or_else(|| {
                    AppError::Validation(
                        "Cleanup scan results have expired or were invalidated. Run a fresh temporary-file check first."
                            .into(),
                    )
                })?;

            let mut seen = HashSet::new();
            let mut picked = Vec::new();
            for cid in selected_candidate_ids {
                let c_trim = cid.trim();
                if c_trim.is_empty() || !seen.insert(c_trim.to_string()) {
                    continue;
                }
                let item = session.candidates_by_id.get(c_trim).ok_or_else(|| {
                    AppError::Validation(format!(
                        "Candidate '{c_trim}' is no longer in the active cleanup scan result."
                    ))
                })?;
                picked.push(item.clone());
            }
            picked
        };

        if selected_verified.is_empty() {
            return Err(AppError::Validation(
                "Select at least one cleanup candidate before confirming.".into(),
            ));
        }

        let volume_id = selected_verified[0].candidate.volume_id.clone();
        if selected_verified
            .iter()
            .any(|v| v.candidate.volume_id != volume_id)
        {
            return Err(AppError::Validation(
                "Confirm cleanup items for one drive at a time.".into(),
            ));
        }

        let target_vol = self.drives.get_volume(&volume_id)?;
        if target_vol.status != VolumeStatus::Ready {
            return Err(AppError::Validation(format!(
                "Drive '{}' is not currently ready.",
                target_vol.display_name
            )));
        }

        if operation == CleanupConfirmationOperation::QuarantineMove {
            let (quar_root, _) = self.resolve_active_quarantine_root()?;
            let (quar_vol_id, quar_mount) = self
                .fs_ops
                .resolve_volume_for_path(&quar_root)
                .map_err(|e| AppError::Validation(format!("Quarantine Vault unavailable: {e}")))?;
            if volume_id != quar_vol_id {
                return Err(AppError::Validation(format!(
                    "Cross-drive quarantine moves are disabled to prevent non-atomic copy/remove data loss. Your Quarantine Vault is currently on '{}' while the selected items are on another drive. Choose a Quarantine Vault folder on the same drive first.",
                    quar_mount.display()
                )));
            }
        } else {
            for verified in &selected_verified {
                let c = &verified.candidate;
                if c.entry_kind != CleanupEntryKind::File
                    || !c.can_permanent_delete
                    || c.has_shared_hardlinks
                {
                    return Err(AppError::Validation(format!(
                        "'{}' cannot be permanently deleted via automatic Cleanup; use Quarantine for eligible folders.",
                        c.name
                    )));
                }
            }
        }

        let mut total_allocated_bytes = 0u64;
        let mut approved_ids: Vec<String> = Vec::with_capacity(selected_verified.len());
        for verified in &selected_verified {
            let _ = self.fs_ops.probe_entry(
                Path::new(&verified.candidate.path),
                verified.cluster_bytes.max(512),
                true,
            );
            total_allocated_bytes =
                total_allocated_bytes.saturating_add(verified.candidate.allocated_bytes);
            approved_ids.push(verified.candidate.candidate_id.clone());
        }
        let mut canonical_ids = approved_ids.clone();
        canonical_ids.sort();

        let next_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let confirmation_id = format!("cconf-{}-{next_num}", Utc::now().timestamp_millis());

        let preview_reg = self
            .preview_registry
            .lock()
            .map_err(|_| AppError::Internal("Preview registry lock poisoned.".into()))?;
        let preview_still_valid = preview_reg
            .sessions
            .iter()
            .any(|s| s.preview_id == trimmed_pid);
        let mut confirm_reg = self
            .cleanup_confirm_registry
            .lock()
            .map_err(|_| AppError::Internal("Cleanup confirmation lock poisoned.".into()))?;
        confirm_reg
            .sessions
            .retain(|s| s.created_at.elapsed() <= CLEANUP_CONFIRM_SESSION_TTL);

        if !preview_still_valid || confirm_reg.epoch != confirm_epoch_at_start {
            return Ok(CleanupConfirmationSummary {
                confirmation_id: String::new(),
                preview_id: trimmed_pid.to_string(),
                volume_id,
                operation,
                approved_candidate_ids: approved_ids,
                total_allocated_bytes,
                expires_in_secs: 0,
            });
        }

        confirm_reg.sessions.retain(|s| s.volume_id != volume_id);
        if confirm_reg.sessions.len() >= MAX_STORED_CLEANUP_CONFIRM_SESSIONS {
            confirm_reg.sessions.pop_front();
        }
        confirm_reg
            .sessions
            .push_back(StoredCleanupConfirmationSession {
                confirmation_id: confirmation_id.clone(),
                preview_id: trimmed_pid.to_string(),
                volume_id: volume_id.clone(),
                operation,
                approved_candidate_ids: canonical_ids,
                created_at: Instant::now(),
            });

        Ok(CleanupConfirmationSummary {
            confirmation_id,
            preview_id: trimmed_pid.to_string(),
            volume_id,
            operation,
            approved_candidate_ids: approved_ids,
            total_allocated_bytes,
            expires_in_secs: CLEANUP_CONFIRM_SESSION_TTL.as_secs(),
        })
    }

    fn consume_cleanup_confirmation(
        &self,
        confirmation_id: &str,
        preview_id: &str,
        expected_operation: CleanupConfirmationOperation,
        selected_candidate_ids: &[String],
    ) -> AppResult<String> {
        let trimmed_cid = confirmation_id.trim();
        if trimmed_cid.is_empty() {
            return Err(AppError::Validation(
                "An active confirmation authorization is required before modifying or deleting cleanup files."
                    .into(),
            ));
        }
        let trimmed_pid = preview_id.trim();
        if trimmed_pid.is_empty() {
            return Err(AppError::Validation(
                "A valid scan/preview ID is required.".into(),
            ));
        }
        let mut canonical_requested: Vec<String> = selected_candidate_ids
            .iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .collect();
        canonical_requested.sort();
        canonical_requested.dedup();
        if canonical_requested.is_empty() {
            return Err(AppError::Validation(
                "Select at least one cleanup candidate.".into(),
            ));
        }

        let consumed = {
            let mut reg = self
                .cleanup_confirm_registry
                .lock()
                .map_err(|_| AppError::Internal("Cleanup confirmation lock poisoned.".into()))?;
            reg.sessions
                .retain(|s| s.created_at.elapsed() <= CLEANUP_CONFIRM_SESSION_TTL);
            let pos = reg
                .sessions
                .iter()
                .position(|s| s.confirmation_id == trimmed_cid)
                .ok_or_else(|| {
                    AppError::Validation(
                        "Cleanup confirmation has expired, was cancelled, or was already processed. Review and confirm your selection again."
                            .into(),
                    )
                })?;
            reg.sessions.remove(pos).expect("matched position")
        };

        if consumed.operation != expected_operation {
            return Err(AppError::Validation(
                "Confirmation authorization does not match the requested cleanup operation.".into(),
            ));
        }
        if consumed.preview_id != trimmed_pid {
            return Err(AppError::Validation(
                "Confirmation authorization belongs to a different cleanup scan result.".into(),
            ));
        }
        if consumed.approved_candidate_ids != canonical_requested {
            return Err(AppError::Validation(
                "Selected candidates changed since confirmation opened; confirm the updated selection again."
                    .into(),
            ));
        }
        Ok(consumed.volume_id)
    }

    pub fn clear_manual_sessions_for_volume(&self, volume_id: Option<&str>) {
        let _ = self.revoke_manual_sessions(None, volume_id);
    }

    #[cfg(all(test, windows))]
    fn set_env_path_overrides_for_test(
        &self,
        user_profile: Option<PathBuf>,
        system_temp: Option<PathBuf>,
    ) {
        if let Ok(mut g) = self.user_profile_override.lock() {
            *g = user_profile;
        }
        if let Ok(mut g) = self.system_temp_override.lock() {
            *g = system_temp;
        }
    }

    fn resolve_current_user_profile_path(&self) -> Option<PathBuf> {
        if let Ok(g) = self.user_profile_override.lock() {
            if let Some(ref p) = *g {
                return Some(p.clone());
            }
        }
        std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(dirs::home_dir)
    }

    fn resolve_system_temp_path(&self) -> Option<PathBuf> {
        if let Ok(g) = self.system_temp_override.lock() {
            if let Some(ref p) = *g {
                return Some(p.clone());
            }
        }
        std::env::var("TEMP")
            .or_else(|_| std::env::var("TMPDIR"))
            .or_else(|_| std::env::var("TMP"))
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| Some(std::env::temp_dir()))
    }

    fn ensure_exclusive_instance(&self) -> AppResult<()> {
        if !self.instance_guard.is_exclusive_owner() {
            return Err(AppError::Validation(
                "Single-instance exclusivity is not held; GRAVITY refuses to move or restore files unless it owns the exclusive instance lock.".into(),
            ));
        }
        Ok(())
    }

    fn begin_op(&self, label: &'static str) -> AppResult<(CleanupOpGuard<'_>, Arc<AtomicBool>)> {
        let mut guard = self
            .active_op
            .lock()
            .map_err(|_| AppError::Internal("Cleanup lock poisoned.".into()))?;
        if let Some(ref existing) = *guard {
            return Err(AppError::CleanupBusy(format!(
                "Another cleanup operation ({}) is currently running.",
                existing.label
            )));
        }
        let token = Arc::new(AtomicBool::new(false));
        *guard = Some(ActiveCleanupOp {
            label,
            cancel_token: Arc::clone(&token),
        });
        Ok((CleanupOpGuard { coord: self }, token))
    }

    #[cfg(all(test, windows))]
    fn set_before_register_preview_hook_for_test<F>(&self, hook: F)
    where
        F: FnOnce() + Send + Sync + 'static,
    {
        if let Ok(mut g) = self.before_register_preview_hook.lock() {
            *g = Some(Box::new(hook));
        }
    }

    pub fn cancel_active_operation(&self) -> bool {
        let _ = self.revoke_manual_sessions(None, None);
        let _ = self.revoke_cleanup_confirmations(None, None, None);
        if let Ok(mut reg) = self.preview_registry.lock() {
            reg.epoch = reg.epoch.wrapping_add(1);
        }
        if let Ok(guard) = self.active_op.lock() {
            if let Some(ref op) = *guard {
                op.cancel_token.store(true, Ordering::SeqCst);
                return true;
            }
        }
        false
    }

    pub fn active_readonly_scan_label(&self) -> Option<&'static str> {
        if let Ok(guard) = self.active_op.lock() {
            if let Some(ref op) = *guard {
                if matches!(op.label, "drive_cleanup_scan" | "preview") {
                    return Some(op.label);
                }
            }
        }
        None
    }

    fn ensure_no_active_volume_scan(&self) -> AppResult<()> {
        if let Some(active) = self.scanner.active_snapshot() {
            if matches!(
                active.status,
                ScanPhaseStatus::Running | ScanPhaseStatus::Cancelling
            ) {
                return Err(AppError::CleanupBusy(format!(
                    "Wait for the active drive scan on {} to finish or cancel it before checking temporary files.",
                    active.mount_point
                )));
            }
        }
        Ok(())
    }

    pub fn reveal_path_in_explorer(
        &self,
        expected_volume_id: Option<&str>,
        raw_path: &str,
        select_item: bool,
    ) -> AppResult<()> {
        let os_family = self.safety_environment_snapshot().os_family;
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation(format!(
                "A local file or folder path is required to open in {}.",
                os_family.file_manager_name()
            )));
        }
        let path = PathBuf::from(trimmed);
        if !path.is_absolute() {
            return Err(AppError::Validation(
                "Path must be an absolute local path.".into(),
            ));
        }
        let (resolved_vid, mount_root) = self
            .fs_ops
            .resolve_volume_for_path(&path)
            .map_err(|e| AppError::Validation(format!("Could not locate drive for path: {e}")))?;
        if let Some(exp_vid) = expected_volume_id.map(str::trim).filter(|s| !s.is_empty()) {
            if resolved_vid != exp_vid {
                return Err(AppError::Validation(
                    "Path does not belong to the currently selected drive.".into(),
                ));
            }
        }
        self.fs_ops
            .verify_no_reparse_ancestors(&path, &mount_root)
            .map_err(|e| {
                AppError::Validation(format!("Cannot open path across reparse point: {e}"))
            })?;
        self.fs_ops
            .reveal_in_file_explorer(&path, select_item)
            .map_err(|e| AppError::Validation(e.to_string()))
    }

    fn resolve_active_quarantine_root(&self) -> AppResult<(PathBuf, bool)> {
        let custom = self
            .db
            .with_conn(|conn| Ok(settings_repo::load_settings(conn)?.custom_quarantine_root))?;
        match custom {
            Some(path_str) => Ok((PathBuf::from(path_str), true)),
            None => Ok((self.default_quarantine_root.clone(), false)),
        }
    }

    fn classify_probe_presence(&self, path: &Path) -> ProbePresence {
        match self.fs_ops.probe_entry(path, 4096, false) {
            Ok(p) if p.exists => ProbePresence::Present(p),
            Ok(_) | Err(CleanupFsError::NotFound) => ProbePresence::Absent,
            Err(_) => ProbePresence::Uncertain,
        }
    }

    fn load_slot_disk_manifest(&self, slot_path: &Path) -> Option<QuarantineDiskManifest> {
        let manifest_path = slot_path.join("manifest.json");
        let raw = self.fs_ops.read_small_text_prefix(&manifest_path, 65_536)?;
        serde_json::from_str::<QuarantineDiskManifest>(&raw).ok()
    }

    fn probe_matches_manifest_identity(
        item: &crate::domain::cleanup::QuarantineItemRecord,
        manifest_opt: Option<&QuarantineDiskManifest>,
        probe: &CleanupNodeProbe,
        require_manifest_file_id: bool,
    ) -> bool {
        if probe.is_name_surrogate_reparse {
            return false;
        }
        let expect_dir = item.entry_kind == CleanupEntryKind::Directory;
        if probe.is_dir != expect_dir {
            return false;
        }
        if item.entry_kind == CleanupEntryKind::File && probe.logical_bytes != item.logical_bytes {
            return false;
        }
        match manifest_opt {
            Some(m) => {
                if m.item_id != item.item_id {
                    return false;
                }
                match m.expected_file_id {
                    Some(exp_fid) => probe.file_id == Some(exp_fid),
                    None => !require_manifest_file_id,
                }
            }
            None => !require_manifest_file_id,
        }
    }

    /// Reconciles in-flight `'moving'` / `'restoring'` / `'needs_recovery'` / `'in_progress'`
    /// records AND preserves any existing or partially interrupted Quarantine Vault payloads so
    /// nothing is lost and items requiring attention stay surfaced as `NeedsRecovery`.
    /// Requires `is_exclusive_owner()`.
    pub fn recover_interrupted_items_on_startup(&self) -> AppResult<usize> {
        self.ensure_exclusive_instance()?;
        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

        let reconcilable = self
            .db
            .with_conn(|conn| cleanup_repo::list_reconcilable_quarantine_items(conn))?;

        let mut recovered_count = 0usize;

        for item in reconcilable {
            let slot_path = Path::new(&item.quarantine_slot_path);
            let staging_path = slot_path.join("payload.staging");
            let manifest_opt = self.load_slot_disk_manifest(slot_path);

            let orig_presence = self.classify_probe_presence(Path::new(&item.original_path));
            let payload_presence =
                self.classify_probe_presence(Path::new(&item.quarantine_payload_path));
            let staging_presence = self.classify_probe_presence(&staging_path);

            match item.state {
                QuarantineItemState::Moving => {
                    match (&payload_presence, &orig_presence, &staging_presence) {
                        (ProbePresence::Uncertain, _, _)
                        | (_, ProbePresence::Uncertain, _)
                        | (_, _, ProbePresence::Uncertain) => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    None,
                                    Some("Interrupted move encountered an unreadable source or vault path during reconciliation; manifest and recovery record were preserved."),
                                )
                            })?;
                        }
                        (
                            ProbePresence::Present(payload_p),
                            ProbePresence::Absent,
                            ProbePresence::Absent,
                        ) if Self::probe_matches_manifest_identity(
                            &item,
                            manifest_opt.as_ref(),
                            payload_p,
                            false,
                        ) =>
                        {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::Quarantined,
                                    None,
                                    None,
                                    Some("Recovered completed quarantine move after interruption."),
                                )
                            })?;
                        }
                        (ProbePresence::Present(_), ProbePresence::Present(_), _) => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    None,
                                    Some("Previous operation may have partially removed source files before interruption. Both remaining source files and the Quarantine Vault copy have been preserved for recovery."),
                                )
                            })?;
                        }
                        (_, _, ProbePresence::Present(_)) => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    None,
                                    Some("Interrupted staged copy ('payload.staging') preserved in Quarantine slot for recovery."),
                                )
                            })?;
                        }
                        (
                            ProbePresence::Absent,
                            ProbePresence::Present(_),
                            ProbePresence::Absent,
                        ) => {
                            self.fs_ops.cleanup_empty_quarantine_slot(slot_path);
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::AbortedSourceIntact,
                                    None,
                                    None,
                                    Some("Move was interrupted before execution; original item remained intact."),
                                )
                            })?;
                        }
                        _ => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    None,
                                    Some("Interrupted move requires recovery review (identity or path visibility could not be positively confirmed)."),
                                )
                            })?;
                        }
                    }
                    recovered_count += 1;
                }
                QuarantineItemState::Restoring => {
                    let target_check = item
                        .restored_to_path
                        .as_deref()
                        .unwrap_or(&item.original_path);
                    let target_presence = self.classify_probe_presence(Path::new(target_check));

                    match (&payload_presence, &target_presence, &staging_presence) {
                        (ProbePresence::Uncertain, _, _)
                        | (_, ProbePresence::Uncertain, _)
                        | (_, _, ProbePresence::Uncertain) => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    Some(target_check),
                                    Some("Interrupted restore encountered an unreadable vault or target path during reconciliation; manifest and recovery record were preserved."),
                                )
                            })?;
                        }
                        (ProbePresence::Present(_), ProbePresence::Present(_), _) => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    Some(target_check),
                                    Some("Previous restore was interrupted while both destination and Quarantine Vault copies existed; both copies are preserved for recovery."),
                                )
                            })?;
                        }
                        (
                            ProbePresence::Present(payload_p),
                            ProbePresence::Absent,
                            ProbePresence::Absent,
                        ) if Self::probe_matches_manifest_identity(
                            &item,
                            manifest_opt.as_ref(),
                            payload_p,
                            false,
                        ) =>
                        {
                            self.db.with_conn(|conn| {
                                cleanup_repo::set_quarantine_item_state_exact(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::Quarantined,
                                    None,
                                    None,
                                    Some("Restore was interrupted before moving; item remains safely in Quarantine."),
                                )
                            })?;
                        }
                        (
                            ProbePresence::Absent,
                            ProbePresence::Present(target_p),
                            ProbePresence::Absent,
                        ) if Self::probe_matches_manifest_identity(
                            &item,
                            manifest_opt.as_ref(),
                            target_p,
                            false,
                        ) =>
                        {
                            self.fs_ops.cleanup_empty_quarantine_slot(slot_path);
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::Restored,
                                    Some(&now_iso),
                                    Some(target_check),
                                    Some("Reconciled completed restore on startup."),
                                )
                            })?;
                        }
                        _ => {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::NeedsRecovery,
                                    None,
                                    Some(target_check),
                                    Some("Interrupted restore requires recovery review (target identity or vault payload could not be positively confirmed)."),
                                )
                            })?;
                        }
                    }
                    recovered_count += 1;
                }
                QuarantineItemState::NeedsRecovery => {
                    if let Some(target_check) = item.restored_to_path.as_deref() {
                        let target_presence = self.classify_probe_presence(Path::new(target_check));
                        if let (
                            ProbePresence::Absent,
                            ProbePresence::Present(target_p),
                            ProbePresence::Absent,
                        ) = (&payload_presence, &target_presence, &staging_presence)
                        {
                            if Self::probe_matches_manifest_identity(
                                &item,
                                manifest_opt.as_ref(),
                                target_p,
                                true,
                            ) {
                                self.fs_ops.cleanup_empty_quarantine_slot(slot_path);
                                self.db.with_conn(|conn| {
                                    cleanup_repo::set_quarantine_item_state_exact(
                                        conn,
                                        &item.item_id,
                                        QuarantineItemState::Restored,
                                        Some(&now_iso),
                                        Some(target_check),
                                        Some("Reconciled completed handle-bound restore using verified NTFS file identity and manifest."),
                                    )
                                })?;
                                recovered_count += 1;
                            }
                        } else if let (
                            ProbePresence::Present(payload_p),
                            ProbePresence::Absent,
                            ProbePresence::Absent,
                        ) = (&payload_presence, &target_presence, &staging_presence)
                        {
                            if Self::probe_matches_manifest_identity(
                                &item,
                                manifest_opt.as_ref(),
                                payload_p,
                                true,
                            ) {
                                self.db.with_conn(|conn| {
                                    cleanup_repo::set_quarantine_item_state_exact(
                                        conn,
                                        &item.item_id,
                                        QuarantineItemState::Quarantined,
                                        None,
                                        None,
                                        Some("Reconciled preserved Quarantine Vault payload using verified NTFS file identity and manifest."),
                                    )
                                })?;
                                recovered_count += 1;
                            }
                        }
                    } else if let (
                        ProbePresence::Present(payload_p),
                        ProbePresence::Absent,
                        ProbePresence::Absent,
                    ) = (&payload_presence, &orig_presence, &staging_presence)
                    {
                        if Self::probe_matches_manifest_identity(
                            &item,
                            manifest_opt.as_ref(),
                            payload_p,
                            true,
                        ) {
                            self.db.with_conn(|conn| {
                                cleanup_repo::update_quarantine_item_state(
                                    conn,
                                    &item.item_id,
                                    QuarantineItemState::Quarantined,
                                    None,
                                    None,
                                    Some("Reconciled completed handle-bound quarantine move using verified NTFS file identity and manifest."),
                                )
                            })?;
                            recovered_count += 1;
                        }
                    }
                }
                QuarantineItemState::AbortedSourceIntact | QuarantineItemState::MissingPayload => {
                    let payload_present_or_uncertain =
                        !matches!(payload_presence, ProbePresence::Absent);
                    let staging_present_or_uncertain =
                        !matches!(staging_presence, ProbePresence::Absent);
                    if payload_present_or_uncertain || staging_present_or_uncertain {
                        let next_state =
                            match (&payload_presence, &orig_presence, &staging_presence) {
                                (
                                    ProbePresence::Present(payload_p),
                                    ProbePresence::Absent,
                                    ProbePresence::Absent,
                                ) if Self::probe_matches_manifest_identity(
                                    &item,
                                    manifest_opt.as_ref(),
                                    payload_p,
                                    false,
                                ) =>
                                {
                                    QuarantineItemState::Quarantined
                                }
                                _ => QuarantineItemState::NeedsRecovery,
                            };
                        self.db.with_conn(|conn| {
                            cleanup_repo::update_quarantine_item_state(
                                conn,
                                &item.item_id,
                                next_state,
                                None,
                                None,
                                Some("Existing Quarantine Vault copy preserved for recovery; if a previous operation was interrupted, source files may have been partially removed."),
                            )
                        })?;
                        recovered_count += 1;
                    }
                }
                _ => {}
            }
        }

        // Also scan active and default Quarantine Vault roots for any on-disk slots (`manifest.json` +
        // `payload` or `payload.staging`) not yet present in `cleanup_quarantine_items` so 100% of
        // existing vault payloads remain preserved and visible for recovery.
        recovered_count += self.discover_untracked_vault_slots(&now_iso)?;

        let batches_marked = self.db.with_conn(|conn| {
            cleanup_repo::mark_all_in_progress_batches_interrupted(conn, &now_iso)
        })?;

        if recovered_count > 0 || batches_marked > 0 {
            let msg = format!(
                "Reconciled {recovered_count} Quarantine item(s) across {batches_marked} interrupted batch(es); all available source and vault copies were preserved."
            );
            self.logger.warn("cleanup.recovery", &msg);
            if let Ok(mut guard) = self.startup_recovery_notice.lock() {
                *guard = Some(msg);
            }
        }

        Ok(recovered_count + batches_marked)
    }

    fn discover_untracked_vault_slots(&self, now_iso: &str) -> AppResult<usize> {
        let mut vault_roots = vec![self.default_quarantine_root.clone()];
        if let Ok((active_root, is_custom)) = self.resolve_active_quarantine_root() {
            if is_custom
                && normalize_win_path_key(&active_root)
                    != normalize_win_path_key(&self.default_quarantine_root)
            {
                vault_roots.push(active_root);
            }
        }

        let mut discovered = 0usize;
        for vroot in vault_roots {
            let Ok((quar_vid, _)) = self.fs_ops.resolve_volume_for_path(&vroot) else {
                continue;
            };
            let mut batch_dirs = Vec::new();
            if self
                .fs_ops
                .list_dir_entries(&vroot, &mut |entry| {
                    if entry.is_dir && !entry.is_name_surrogate_reparse {
                        batch_dirs.push(vroot.join(&entry.name));
                    }
                    true
                })
                .is_err()
            {
                continue;
            }

            for bdir in batch_dirs {
                let mut slot_dirs = Vec::new();
                if self
                    .fs_ops
                    .list_dir_entries(&bdir, &mut |entry| {
                        if entry.is_dir && !entry.is_name_surrogate_reparse {
                            slot_dirs.push(bdir.join(&entry.name));
                        }
                        true
                    })
                    .is_err()
                {
                    continue;
                }

                for sdir in slot_dirs {
                    let payload_path = sdir.join("payload");
                    let staging_path = sdir.join("payload.staging");
                    let payload_exists = self
                        .fs_ops
                        .probe_entry(&payload_path, 4096, false)
                        .is_ok_and(|p| p.exists);
                    let staging_exists = self
                        .fs_ops
                        .probe_entry(&staging_path, 4096, false)
                        .is_ok_and(|p| p.exists);
                    if !payload_exists && !staging_exists {
                        continue;
                    }

                    let manifest_path = sdir.join("manifest.json");
                    let Ok(raw_bytes) = fs::read(&manifest_path) else {
                        continue;
                    };
                    let Ok(manifest) = serde_json::from_slice::<QuarantineDiskManifest>(&raw_bytes)
                    else {
                        continue;
                    };

                    let already_in_db = self
                        .db
                        .with_conn(|conn| {
                            cleanup_repo::get_quarantine_item(conn, &manifest.item_id)
                        })?
                        .is_some();
                    if already_in_db {
                        continue;
                    }

                    let orig_path = Path::new(&manifest.original_path);
                    let orig_exists = self
                        .fs_ops
                        .probe_entry(orig_path, 4096, false)
                        .is_ok_and(|p| p.exists);
                    let mount_guess = self
                        .fs_ops
                        .resolve_volume_for_path(orig_path)
                        .map(|(_, m)| m.display().to_string())
                        .unwrap_or_else(|_| {
                            orig_path
                                .components()
                                .next()
                                .map(|c| format!("{}\\", c.as_os_str().to_string_lossy()))
                                .unwrap_or_default()
                        });
                    let rule_id = CleanupRuleId::from_db_str(&manifest.rule_id);
                    let category = match rule_id {
                        CleanupRuleId::RustCargoTarget
                        | CleanupRuleId::WebBundlerCache
                        | CleanupRuleId::PythonCache
                        | CleanupRuleId::DotnetMsbuildObj
                        | CleanupRuleId::CmakeBuildDir
                        | CleanupRuleId::StandardCachedirTag => CleanupCategory::StaleBuildArtifact,
                        _ => CleanupCategory::TemporaryFile,
                    };
                    let state = if payload_exists && !orig_exists {
                        QuarantineItemState::Quarantined
                    } else {
                        QuarantineItemState::NeedsRecovery
                    };
                    let note = if state == QuarantineItemState::NeedsRecovery {
                        Some("Recovered untracked Quarantine Vault copy; source files may also exist or be partial.")
                    } else {
                        Some("Recovered existing Quarantine Vault payload on startup.")
                    };

                    let vroot_str = vroot.display().to_string();
                    let slot_str = sdir.display().to_string();
                    let payload_str = payload_path.display().to_string();
                    let started = if manifest.moved_at.is_empty() {
                        now_iso
                    } else {
                        manifest.moved_at.as_str()
                    };

                    self.db.with_conn(|conn| {
                        cleanup_repo::ensure_recovery_batch_exists(
                            conn,
                            &manifest.batch_id,
                            &manifest.source_volume_id,
                            &quar_vid,
                            &vroot_str,
                            started,
                        )?;
                        cleanup_repo::insert_quarantine_item(
                            conn,
                            &NewQuarantineItem {
                                item_id: &manifest.item_id,
                                batch_id: &manifest.batch_id,
                                source_volume_id: &manifest.source_volume_id,
                                original_path: &manifest.original_path,
                                mount_point_at_move: &mount_guess,
                                entry_kind: manifest.entry_kind,
                                category,
                                rule_id,
                                reason: &manifest.reason,
                                logical_bytes: manifest.logical_bytes,
                                allocated_bytes: manifest.allocated_bytes,
                                quarantine_volume_id: &quar_vid,
                                quarantine_slot_path: &slot_str,
                                quarantine_payload_path: &payload_str,
                                state,
                                moved_at: started,
                            },
                        )?;
                        if note.is_some() {
                            cleanup_repo::update_quarantine_item_state(
                                conn,
                                &manifest.item_id,
                                state,
                                None,
                                None,
                                note,
                            )?;
                        }
                        Ok(())
                    })?;
                    discovered += 1;
                }
            }
        }
        Ok(discovered)
    }

    pub fn pick_folder(&self, title: &str) -> Option<String> {
        self.fs_ops
            .pick_folder_dialog(title)
            .map(|p| p.display().to_string())
    }

    pub fn add_scope_root(&self, raw_path: &str) -> AppResult<CleanupScopeRoot> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation(
                "Choose or enter a folder path to add to Cleanup.".into(),
            ));
        }
        let path = PathBuf::from(trimmed);
        if !path.is_absolute() {
            return Err(AppError::Validation(
                "Enter an absolute local folder path.".into(),
            ));
        }
        let (vol_id, mount_root) = self
            .fs_ops
            .resolve_volume_for_path(&path)
            .map_err(|e| AppError::Validation(format!("Invalid cleanup folder path: {e}")))?;

        self.fs_ops
            .verify_no_reparse_ancestors(&path, &mount_root)
            .map_err(|e| AppError::Validation(e.to_string()))?;

        let probe = self
            .fs_ops
            .probe_entry(&path, 4096, false)
            .map_err(|e| AppError::Validation(e.to_string()))?;
        if !probe.exists || !probe.is_dir {
            return Err(AppError::Validation(format!(
                "'{}' is not an existing directory.",
                path.display()
            )));
        }
        if probe.is_name_surrogate_reparse
            || probe.is_reparse
            || probe.is_cloud_recall
            || probe.is_system
        {
            return Err(AppError::Validation(
                "Junctions, symlinks, cloud-offline folders, and system directories cannot be added as cleanup locations.".into(),
            ));
        }

        let canonical_scope = self
            .fs_ops
            .resolve_canonical_path_within_mount(&path, &mount_root)
            .map_err(|e| AppError::Validation(format!("Could not verify folder identity: {e}")))?;

        self.with_safety_policy_context(&vol_id, &mount_root, false, |policy_ctx| {
            validate_directory_or_target_for_cleanup_route(
                &path,
                &mount_root,
                policy_ctx,
                DirectoryPolicyPurpose::CleanupScope,
            )?;
            validate_directory_or_target_for_cleanup_route(
                &canonical_scope.mount_anchored_path,
                &mount_root,
                policy_ctx,
                DirectoryPolicyPurpose::CleanupScope,
            )
        })?
        .map_err(AppError::Validation)?;

        let clean_display = path
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_string();
        let label = Path::new(&clean_display)
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| clean_display.clone());

        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let next_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let scope_id = format!("scope-{}-{next_num}", Utc::now().timestamp_millis());
        let _ = self.revoke_preview_session(None, Some(&vol_id));

        self.db.with_conn(|conn| {
            cleanup_repo::upsert_scope_root(
                conn,
                &scope_id,
                &vol_id,
                &clean_display,
                &label,
                &now_iso,
            )?;
            let all = cleanup_repo::list_scope_roots(conn)?;
            all.into_iter()
                .find(|s| {
                    normalize_win_path_key(Path::new(&s.root_path))
                        == normalize_win_path_key(Path::new(&clean_display))
                })
                .ok_or_else(|| AppError::Internal("Inserted scope root was not found.".into()))
        })
    }

    pub fn set_scope_enabled(&self, scope_id: &str, enabled: bool) -> AppResult<()> {
        let _ = self.revoke_preview_session(None, None);
        self.db
            .with_conn(|conn| cleanup_repo::set_scope_root_enabled(conn, scope_id, enabled))
    }

    pub fn remove_scope_root(&self, scope_id: &str) -> AppResult<()> {
        let _ = self.revoke_preview_session(None, None);
        self.db
            .with_conn(|conn| cleanup_repo::remove_scope_root(conn, scope_id))
    }

    /// Explicitly verifies and registers a personal data directory on a ready local volume
    /// (for example `D:\Videos` or `E:\ProjectsArchive`) after live-checking canonical paths,
    /// protected roots, reparse ancestors, and absence of custom installation/game markers.
    pub fn add_verified_personal_root(&self, raw_path: &str) -> AppResult<VerifiedPersonalRoot> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation(
                "Choose or enter a personal folder path to verify.".into(),
            ));
        }
        let os_family = self.safety_environment_snapshot().os_family;
        validate_raw_path_hygiene_for_os(trimmed, os_family).map_err(AppError::Validation)?;
        let candidate = PathBuf::from(trimmed);
        if !candidate.is_absolute() {
            return Err(AppError::Validation(
                "Enter an absolute local folder path.".into(),
            ));
        }
        let (vol_id, mount_root) = self
            .fs_ops
            .resolve_volume_for_path(&candidate)
            .map_err(|e| AppError::Validation(format!("Could not verify drive for folder: {e}")))?;

        let live_vol = self.drives.get_volume(&vol_id)?;
        let is_readable = live_vol.status == VolumeStatus::Ready
            || live_vol.unavailable_reason == Some(UnavailableReason::UnreliableVolumeTotal);
        if !is_readable {
            return Err(AppError::Validation(format!(
                "Drive '{}' is currently unavailable.",
                live_vol.display_name
            )));
        }

        let canonical_dir = self
            .with_safety_policy_context(&vol_id, &mount_root, false, |policy_ctx| {
                verify_directory_eligible_as_personal_root(
                    &candidate,
                    policy_ctx,
                    self.fs_ops.as_ref(),
                )
            })?
            .map_err(AppError::Validation)?;

        let clean_display = canonical_dir
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .to_string();
        let label = Path::new(&clean_display)
            .file_name()
            .and_then(|s| s.to_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| clean_display.clone());
        let target_key = normalize_win_path_key(Path::new(&clean_display));
        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let next_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let new_id = format!("proot-{}-{next_num}", Utc::now().timestamp_millis());

        self.db.with_conn(|conn| {
            let mut existing = settings_repo::load_verified_personal_roots(conn)?;
            if let Some(found) = existing
                .iter()
                .find(|r| normalize_win_path_key(Path::new(&r.root_path)) == target_key)
                .cloned()
            {
                return Ok(found);
            }
            let created = VerifiedPersonalRoot {
                root_id: new_id,
                volume_id: vol_id,
                root_path: clean_display,
                label,
                added_at: now_iso,
                is_available: true,
            };
            existing.push(created.clone());
            settings_repo::save_verified_personal_roots(conn, &existing)?;
            Ok(created)
        })
    }

    pub fn remove_verified_personal_root(&self, root_id: &str) -> AppResult<()> {
        let trimmed = root_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("rootId is required.".into()));
        }
        let mut removed_vol: Option<String> = None;
        self.db.with_conn(|conn| {
            let mut existing = settings_repo::load_verified_personal_roots(conn)?;
            if let Some(pos) = existing.iter().position(|r| r.root_id == trimmed) {
                removed_vol = Some(existing.remove(pos).volume_id);
                settings_repo::save_verified_personal_roots(conn, &existing)?;
            }
            Ok(())
        })?;
        let _ = self.revoke_manual_sessions(None, removed_vol.as_deref());
        Ok(())
    }

    pub fn set_quarantine_root(
        &self,
        custom_path: Option<&str>,
        expected_volume_id: Option<&str>,
    ) -> AppResult<()> {
        self.ensure_destructive_supported()?;
        self.ensure_exclusive_instance()?;
        let normalized_opt = match custom_path.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(raw) => {
                let candidate = PathBuf::from(raw);
                if !candidate.is_absolute() {
                    return Err(AppError::Validation(
                        "Enter a full Quarantine Vault folder path including the drive letter (for example D:\\GravityQuarantine)."
                            .into(),
                    ));
                }
                let (vol_id, mount_root) = self
                    .fs_ops
                    .resolve_volume_for_path(&candidate)
                    .map_err(|e| AppError::Validation(format!("Invalid Quarantine folder: {e}")))?;

                if let Some(req_vid) = expected_volume_id {
                    if vol_id != req_vid {
                        return Err(AppError::Validation(
                            "Cross-drive quarantine moves are disabled. Choose a Quarantine Vault folder on the currently selected drive so moves stay atomic on the same volume.".into(),
                        ));
                    }
                }

                // Ensure drive is a ready local volume
                let live_vols = self.drives.list_volumes()?;
                let live_vol = live_vols
                    .iter()
                    .find(|v| v.volume_id == vol_id)
                    .ok_or_else(|| AppError::VolumeNotFound(vol_id.clone()))?;
                if live_vol.status != VolumeStatus::Ready {
                    return Err(AppError::Validation(
                        "Quarantine Vault must reside on a ready local volume.".into(),
                    ));
                }

                // Forbid drive root, Windows system/app/game dirs, GRAVITY's data/install, or overlapping any configured cleanup scope!
                self.with_safety_policy_context(&vol_id, &mount_root, false, |policy_ctx| {
                    validate_directory_or_target_for_cleanup_route(
                        &candidate,
                        &mount_root,
                        policy_ctx,
                        DirectoryPolicyPurpose::QuarantineVault,
                    )
                })?
                .map_err(AppError::Validation)?;

                let scopes = self
                    .db
                    .with_conn(|conn| cleanup_repo::list_scope_roots(conn))?;
                let cand_key = normalize_win_path_key(&candidate);
                if scopes.iter().any(|s| {
                    path_key_overlaps(&cand_key, &normalize_win_path_key(Path::new(&s.root_path)))
                }) {
                    return Err(AppError::Validation(
                        "Quarantine Vault cannot be inside or contain a configured cleanup scan folder.".into(),
                    ));
                }

                if let Ok(existing_probe) = self.fs_ops.probe_entry(&candidate, 4096, false) {
                    if existing_probe.exists {
                        if !existing_probe.is_dir {
                            return Err(AppError::Validation(format!(
                                "'{}' is an existing file rather than a folder.",
                                candidate.display()
                            )));
                        }
                        if existing_probe.is_name_surrogate_reparse
                            || existing_probe.is_cloud_recall
                            || existing_probe.is_system
                        {
                            return Err(AppError::Validation(
                                "Junctions, symlinks, cloud-offline folders, and system directories cannot be used as the Quarantine Vault.".into(),
                            ));
                        }
                    }
                }

                self.fs_ops
                    .ensure_plain_dir_all(&candidate, &mount_root)
                    .map_err(|e| {
                        AppError::Validation(format!(
                            "Could not create or verify Quarantine folder: {e}"
                        ))
                    })?;

                let canonical_vault = self
                    .fs_ops
                    .resolve_canonical_path_within_mount(&candidate, &mount_root)
                    .map_err(|e| {
                        AppError::Validation(format!(
                            "Could not verify canonical Quarantine folder path: {e}"
                        ))
                    })?;
                self.with_safety_policy_context(&vol_id, &mount_root, false, |policy_ctx| {
                    validate_directory_or_target_for_cleanup_route(
                        &canonical_vault.mount_anchored_path,
                        &mount_root,
                        policy_ctx,
                        DirectoryPolicyPurpose::QuarantineVault,
                    )
                })?
                .map_err(AppError::Validation)?;

                Some(
                    candidate
                        .to_string_lossy()
                        .trim_end_matches(['\\', '/'])
                        .to_string(),
                )
            }
        };

        let _ = self.revoke_cleanup_confirmations(None, None, expected_volume_id);
        self.db.with_conn(|conn| {
            let mut settings = settings_repo::load_settings(conn)?;
            settings.custom_quarantine_root = normalized_opt;
            let _ = settings_repo::save_settings(&mut *conn, &settings)?;
            Ok(())
        })
    }

    pub fn set_stale_build_days(&self, days: u64) -> AppResult<()> {
        let _ = self.revoke_preview_session(None, None);
        self.db.with_conn(|conn| {
            let mut settings = settings_repo::load_settings(conn)?;
            settings.cleanup_build_stale_days = days;
            let _ = settings_repo::save_settings(&mut *conn, &settings)?;
            Ok(())
        })
    }

    pub fn get_runway_for_volume(&self, volume_id: &str) -> AppResult<RunwayForecast> {
        let now_utc = Utc::now();
        let target_vol = self.drives.get_volume(volume_id)?;
        let observations = self.db.with_conn(|conn| {
            observations_repo::list_observations(conn, volume_id, HistoryRange::Days30, now_utc)
        })?;
        Ok(compute_runway_forecast(&target_vol, &observations, now_utc))
    }

    pub fn get_overview(
        &self,
        selected_volume_id: Option<&str>,
    ) -> AppResult<CleanupOverviewSnapshot> {
        let now_utc = Utc::now();
        let live_vols = self.drives.list_volumes().unwrap_or_default();
        let vol_map: HashMap<String, VolumeInfo> = live_vols
            .into_iter()
            .map(|v| (v.volume_id.clone(), v))
            .collect();

        let (settings, mut scopes, mut q_items, latest_batch, active_summary) =
            self.db.with_conn(|conn| {
                let st = settings_repo::load_settings(conn)?;
                let sc = cleanup_repo::list_scope_roots(conn)?;
                let qi = cleanup_repo::list_quarantine_items(conn, 200)?;
                let lb = cleanup_repo::get_latest_cleanup_batch(conn, selected_volume_id)?;
                let act = cleanup_repo::summarize_active_quarantine(conn)?;
                Ok((st, sc, qi, lb, act))
            })?;

        for scope in &mut scopes {
            let path = Path::new(&scope.root_path);
            scope.is_available = vol_map.contains_key(&scope.volume_id)
                && self
                    .fs_ops
                    .probe_entry(path, 4096, false)
                    .is_ok_and(|p| p.exists && p.is_dir && !p.is_name_surrogate_reparse);
        }

        for item in &mut q_items {
            item.payload_present_on_disk = if matches!(
                item.state,
                QuarantineItemState::Quarantined | QuarantineItemState::NeedsRecovery
            ) {
                self.fs_ops
                    .probe_entry(Path::new(&item.quarantine_payload_path), 4096, false)
                    .is_ok_and(|p| p.exists)
            } else {
                false
            };
        }

        let (quar_root, is_custom) = self.resolve_active_quarantine_root()?;
        let (quar_vol_id, quar_mount, quar_free) =
            match self.fs_ops.resolve_volume_for_path(&quar_root) {
                Ok((vid, mnt)) => {
                    let free = vol_map
                        .get(&vid)
                        .and_then(|v| v.capacity.as_ref().map(|c| c.free_bytes));
                    (Some(vid), Some(mnt.display().to_string()), free)
                }
                Err(_) => (None, None, None),
            };

        let suggested_user_temp_path = self.resolve_system_temp_path().and_then(|tmp_path| {
            let (tmp_vid, _) = self.fs_ops.resolve_volume_for_path(&tmp_path).ok()?;
            if let Some(sel) = selected_volume_id {
                if tmp_vid != sel {
                    return None;
                }
            }
            let tmp_key = normalize_win_path_key(&tmp_path);
            if scopes
                .iter()
                .any(|s| normalize_win_path_key(Path::new(&s.root_path)) == tmp_key)
            {
                return None;
            }
            Some(
                tmp_path
                    .to_string_lossy()
                    .trim_end_matches(['\\', '/'])
                    .to_string(),
            )
        });

        let runway = if let Some(sel_vid) = selected_volume_id {
            if let Some(vol) = vol_map.get(sel_vid) {
                let obs = self.db.with_conn(|conn| {
                    observations_repo::list_observations(
                        conn,
                        sel_vid,
                        HistoryRange::Days30,
                        now_utc,
                    )
                })?;
                Some(compute_runway_forecast(vol, &obs, now_utc))
            } else {
                None
            }
        } else {
            None
        };

        let recovery_notice = self
            .startup_recovery_notice
            .lock()
            .ok()
            .and_then(|g| g.clone());

        let latest_delete_report = self
            .latest_delete_report
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .filter(|rep| selected_volume_id.map_or(true, |vid| rep.volume_id == vid));

        let verified_personal_roots = self
            .db
            .with_conn(|conn| settings_repo::load_verified_personal_roots(conn))?
            .into_iter()
            .filter(|r| selected_volume_id.map_or(true, |vid| r.volume_id == vid))
            .map(|mut r| {
                r.is_available = self
                    .fs_ops
                    .probe_entry(Path::new(&r.root_path), 4096, false)
                    .is_ok_and(|p| p.exists && p.is_dir);
                r
            })
            .collect();

        Ok(CleanupOverviewSnapshot {
            selected_volume_id: selected_volume_id.map(str::to_string),
            suggested_user_temp_path,
            stale_build_days: settings.cleanup_build_stale_days,
            quarantine_vault: QuarantineVaultStatus {
                root_path: quar_root.display().to_string(),
                is_custom,
                volume_id: quar_vol_id,
                mount_point: quar_mount,
                free_bytes: quar_free,
                active_items_count: active_summary.0,
                active_quarantined_bytes: active_summary.1,
            },
            scopes,
            verified_personal_roots,
            quarantine_items: q_items,
            latest_batch,
            latest_delete_report,
            startup_recovery_notice: recovery_notice,
            runway,
        })
    }

    /// Runs a strictly read-only preview across enabled user-chosen scope locations on `volume_id`
    /// (or across all enabled scopes when `volume_id` is `None`). Zero files are modified.
    pub fn preview_candidates(&self, volume_id: Option<&str>) -> AppResult<CleanupPreviewSummary> {
        self.ensure_no_active_volume_scan()?;
        let (_op_guard, cancel_token) = self.begin_op("preview")?;
        let _ = self.revoke_cleanup_confirmations(None, None, volume_id);
        let preview_epoch_at_start = self.current_preview_epoch();
        let now_utc = Utc::now();
        let now_iso = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);

        let (settings, all_scopes) = self.db.with_conn(|conn| {
            let st = settings_repo::load_settings(conn)?;
            let sc = cleanup_repo::list_scope_roots(conn)?;
            Ok((st, sc))
        })?;

        let enabled_scopes: Vec<CleanupScopeRoot> = all_scopes
            .into_iter()
            .filter(|s| s.enabled && volume_id.map_or(true, |vid| s.volume_id == vid))
            .collect();

        if enabled_scopes.is_empty() {
            return Err(AppError::Validation(
                "Add and enable at least one folder location before running a cleanup preview."
                    .into(),
            ));
        }

        let (quar_root, _) = self.resolve_active_quarantine_root()?;
        let env_snap = self.safety_environment_snapshot();
        let user_profile = self
            .resolve_current_user_profile_path()
            .or_else(|| env_snap.current_user_profile_dir.clone());
        let sys_temp = self
            .resolve_system_temp_path()
            .or_else(|| env_snap.system_temp_dir.clone());
        let mut raw_verified: Vec<VerifiedPreviewCandidate> = Vec::new();
        let mut skipped_reparse_count = 0u64;
        let mut skipped_access_denied_count = 0u64;
        let mut skipped_in_use_or_cloud_count = 0u64;
        let mut skipped_hardlink_count = 0u64;
        let mut skipped_protected_count = 0u64;
        let mut skipped_samples = Vec::new();
        let mut was_cancelled = false;
        let mut id_counter = 0u64;
        let mut previewed_scope_ids = Vec::new();

        for scope in &enabled_scopes {
            if cancel_token.load(Ordering::Relaxed) {
                was_cancelled = true;
                break;
            }
            let scope_path = PathBuf::from(&scope.root_path);
            let Ok((resolved_vid, mount_root)) = self.fs_ops.resolve_volume_for_path(&scope_path)
            else {
                continue;
            };
            if resolved_vid != scope.volume_id {
                continue;
            }
            let cluster_bytes = self.fs_reader.query_cluster_bytes(&mount_root).max(512);

            let out = scan_scope_read_only(ScopePreviewParams {
                fs_ops: self.fs_ops.as_ref(),
                scope,
                mount_root: &mount_root,
                cluster_bytes,
                app_local_data_dir: &self.app_local_data_dir,
                quarantine_root: &quar_root,
                default_quarantine_root: &self.default_quarantine_root,
                current_user_profile: user_profile.as_deref(),
                system_temp_dir: sys_temp.as_deref(),
                os_family: env_snap.os_family,
                current_uid: env_snap.current_uid,
                now_utc,
                id_counter: &mut id_counter,
                cancel: &cancel_token,
            });

            skipped_reparse_count += out.skipped_reparse_count;
            skipped_access_denied_count += out.skipped_access_denied_count;
            skipped_in_use_or_cloud_count += out.skipped_in_use_or_cloud_count;
            skipped_hardlink_count += out.skipped_hardlink_count;
            skipped_protected_count += out.skipped_protected_count;
            for sample in out.skipped_samples {
                if skipped_samples.len() < 25 {
                    skipped_samples.push(sample);
                }
            }
            raw_verified.extend(out.candidates);
            previewed_scope_ids.push(scope.scope_id.clone());

            if out.was_cancelled {
                was_cancelled = true;
                break;
            }
        }

        let deduped = deduplicate_verified_candidates(raw_verified);
        let total_allocated_bytes = deduped.iter().fold(0u64, |acc, c| {
            acc.saturating_add(c.candidate.allocated_bytes)
        });
        let total_logical_bytes = deduped
            .iter()
            .fold(0u64, |acc, c| acc.saturating_add(c.candidate.logical_bytes));

        let next_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let preview_id = format!("prev-{}-{next_num}", now_utc.timestamp_millis());

        let candidates: Vec<_> = deduped.iter().map(|v| v.candidate.clone()).collect();
        let candidates_by_id: HashMap<String, VerifiedPreviewCandidate> = deduped
            .into_iter()
            .map(|v| (v.candidate.candidate_id.clone(), v))
            .collect();

        let mut effective_preview_id = preview_id.clone();
        let published = self.publish_preview_session_atomically(
            preview_epoch_at_start,
            was_cancelled,
            &cancel_token,
            StoredPreviewSession {
                preview_id,
                volume_id: volume_id.map(str::to_string),
                candidates_by_id,
            },
        );
        if !published {
            effective_preview_id.clear();
        }

        if !previewed_scope_ids.is_empty() {
            let _ = self.db.with_conn(|conn| {
                cleanup_repo::touch_scope_previewed_at(conn, &previewed_scope_ids, &now_iso)
            });
        }

        let vol_free_at_scan = volume_id.and_then(|vid| {
            self.drives
                .get_volume(vid)
                .ok()
                .and_then(|v| v.capacity.map(|c| c.free_bytes))
        });
        let target_mount =
            volume_id.and_then(|vid| self.drives.get_volume(vid).ok().map(|v| v.mount_point));
        let outcome = if was_cancelled {
            CleanupScanOutcome::Cancelled
        } else if skipped_access_denied_count > 0 {
            CleanupScanOutcome::Partial
        } else {
            CleanupScanOutcome::Completed
        };
        let zero_note = if !was_cancelled && candidates.is_empty() {
            " No files matched the documented temporary-file rules."
        } else {
            ""
        };
        let coverage_explanation = format!(
            "Checked {} configured folder location(s) using specific, documented disposable temporary-file rules (last modified at least 1 day ago). Left out unrecognized, recent, open, locked, backup, and crash-dump files.{zero_note}",
            previewed_scope_ids.len()
        );

        Ok(CleanupPreviewSummary {
            preview_id: effective_preview_id,
            generated_at: now_iso,
            mode: CleanupPreviewMode::FolderScopes,
            outcome,
            target_volume_id: volume_id.map(str::to_string),
            target_mount_point: target_mount,
            volume_free_bytes_at_scan: vol_free_at_scan,
            coverage_explanation,
            stale_build_days: settings.cleanup_build_stale_days,
            temp_stale_hours: DEFAULT_TEMP_STALE_HOURS,
            scanned_scopes_count: previewed_scope_ids.len(),
            candidates,
            total_allocated_bytes,
            total_logical_bytes,
            skipped_reparse_count,
            skipped_access_denied_count,
            skipped_in_use_or_cloud_count,
            skipped_hardlink_count,
            skipped_protected_count,
            skipped_samples,
            was_cancelled,
        })
    }

    /// Scans eligible locations on the selected drive for stale temporary files (`>= 24h`) and
    /// crash dumps (`>= 7d`), keeping the scan cancellable and strictly read-only.
    pub fn scan_drive_candidates(&self, volume_id: &str) -> AppResult<CleanupPreviewSummary> {
        let trimmed_vid = volume_id.trim();
        if trimmed_vid.is_empty() {
            return Err(AppError::Validation(
                "Select a drive before starting a drive cleanup scan.".into(),
            ));
        }

        self.ensure_no_active_volume_scan()?;
        let (_op_guard, cancel_token) = self.begin_op("drive_cleanup_scan")?;
        let _ = self.revoke_cleanup_confirmations(None, None, Some(trimmed_vid));
        let preview_epoch_at_start = self.current_preview_epoch();
        let now_utc = Utc::now();
        let now_iso = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);

        let settings = self
            .db
            .with_conn(|conn| settings_repo::load_settings(conn))?;
        let target_vol = self.drives.get_volume(trimmed_vid)?;
        if target_vol.status != VolumeStatus::Ready {
            return Err(AppError::Validation(format!(
                "Drive '{}' is not currently ready for cleanup scanning.",
                target_vol.display_name
            )));
        }

        let mount_root = PathBuf::from(&target_vol.mount_point);
        let (resolved_vid, _) = self
            .fs_ops
            .resolve_volume_for_path(&mount_root)
            .map_err(|e| AppError::Validation(format!("Could not verify drive mount path: {e}")))?;
        if resolved_vid != target_vol.volume_id {
            return Err(AppError::Validation(format!(
                "Drive mount '{}' resolved to unexpected volume identifier '{}'.",
                target_vol.mount_point, resolved_vid
            )));
        }

        let volume_free_at_scan = target_vol.capacity.as_ref().map(|c| c.free_bytes);
        let cluster_bytes = self.fs_reader.query_cluster_bytes(&mount_root).max(512);
        let (quar_root, _) = self.resolve_active_quarantine_root()?;
        let env_snap = self.safety_environment_snapshot();
        let user_profile = self
            .resolve_current_user_profile_path()
            .or_else(|| env_snap.current_user_profile_dir.clone());
        let sys_temp = self
            .resolve_system_temp_path()
            .or_else(|| env_snap.system_temp_dir.clone());

        let mut id_counter = 0u64;
        let out = scan_drive_read_only(DriveScanParams {
            fs_ops: self.fs_ops.as_ref(),
            volume_id: &target_vol.volume_id,
            drive_display_name: &target_vol.display_name,
            mount_root: &mount_root,
            cluster_bytes,
            app_local_data_dir: &self.app_local_data_dir,
            quarantine_root: &quar_root,
            default_quarantine_root: &self.default_quarantine_root,
            current_user_profile: user_profile.as_deref(),
            system_temp_dir: sys_temp.as_deref(),
            os_family: env_snap.os_family,
            current_uid: env_snap.current_uid,
            now_utc,
            id_counter: &mut id_counter,
            cancel: &cancel_token,
        });

        let deduped = deduplicate_verified_candidates(out.candidates);
        let total_allocated_bytes = deduped.iter().fold(0u64, |acc, c| {
            acc.saturating_add(c.candidate.allocated_bytes)
        });
        let total_logical_bytes = deduped
            .iter()
            .fold(0u64, |acc, c| acc.saturating_add(c.candidate.logical_bytes));

        let next_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let preview_id = format!("dscan-{}-{next_num}", now_utc.timestamp_millis());

        let candidates: Vec<_> = deduped.iter().map(|v| v.candidate.clone()).collect();
        let candidates_by_id: HashMap<String, VerifiedPreviewCandidate> = deduped
            .into_iter()
            .map(|v| (v.candidate.candidate_id.clone(), v))
            .collect();

        let mut effective_preview_id = preview_id.clone();
        let published = self.publish_preview_session_atomically(
            preview_epoch_at_start,
            out.was_cancelled,
            &cancel_token,
            StoredPreviewSession {
                preview_id: preview_id.clone(),
                volume_id: Some(target_vol.volume_id.clone()),
                candidates_by_id,
            },
        );
        if !published {
            effective_preview_id.clear();
        }

        let outcome = if out.was_cancelled {
            CleanupScanOutcome::Cancelled
        } else if out.had_partial_warning || out.skipped_access_denied_count > 0 {
            CleanupScanOutcome::Partial
        } else {
            CleanupScanOutcome::Completed
        };

        let roots_note = if out.eligible_roots_summary.is_empty() {
            format!(
                "No known Windows or application Temp folders were present on {}.",
                target_vol.mount_point
            )
        } else {
            let preview_list: Vec<&str> = out
                .eligible_roots_summary
                .iter()
                .take(4)
                .map(String::as_str)
                .collect();
            let extra = out
                .eligible_roots_total_count
                .max(out.eligible_roots_summary.len())
                .saturating_sub(preview_list.len());
            if extra > 0 {
                format!(
                    "Checked known temp locations {} (+{extra} more temp folder(s)) on {}.",
                    preview_list.join(", "),
                    target_vol.mount_point
                )
            } else {
                format!(
                    "Checked known temp locations {} on {}.",
                    preview_list.join(", "),
                    target_vol.mount_point
                )
            }
        };

        let mut status_tail = String::new();
        if out.was_cancelled {
            status_tail.push_str(
                " Scan was cancelled early; showing partial verified candidates collected before cancellation.",
            );
        } else {
            if candidates.is_empty() {
                status_tail.push_str(" Nothing qualified for cleanup on this scan.");
            }
            if out.reached_candidate_cap {
                status_tail.push_str(&format!(
                    " Keeping the largest {} of {} eligible files across the completed scan ({} smaller file(s) omitted to keep memory bounded; run another scan after cleanup to inspect remaining smaller files).",
                    candidates.len(),
                    out.total_eligible_candidates_found,
                    out.omitted_smaller_candidates_count
                ));
            }
            if outcome == CleanupScanOutcome::Partial {
                status_tail.push_str(
                    " Partial result: one or more restricted folders could not be read as a standard Windows user and were skipped safely.",
                );
            }
        }

        let coverage_explanation = format!(
            "{roots_note} Suggested only files whose name and location match a specific, documented disposable temporary-file rule (MSI*.tmp, Cab*.tmp, tmp*.tmp, rad*.tmp, ~DF*.tmp, ns*.tmp, is-*.tmp, SquirrelTemp temp*.tmp, or GUID .tmp; last modified at least 1 day ago, unlocked, single hard link). Left out unrecognized files, recent, open, locked, and uncertain files, backups, crash dumps, Windows/system folders, GRAVITY data & Quarantine Vault, other users' profiles, junctions/symlinks, and cloud placeholders.{status_tail}"
        );

        self.logger.info(
            "cleanup.drive_scan",
            &format!(
                "Drive scan {preview_id} on {} finished ({:?}): candidates={}, est_bytes={total_allocated_bytes}, skipped_protected={}, skipped_reparse={}, skipped_hardlink={}, skipped_in_use_or_cloud={}, skipped_denied={}.",
                target_vol.display_name,
                outcome,
                candidates.len(),
                out.skipped_protected_count,
                out.skipped_reparse_count,
                out.skipped_hardlink_count,
                out.skipped_in_use_or_cloud_count,
                out.skipped_access_denied_count
            ),
        );

        Ok(CleanupPreviewSummary {
            preview_id: effective_preview_id,
            generated_at: now_iso,
            mode: CleanupPreviewMode::DriveScan,
            outcome,
            target_volume_id: Some(target_vol.volume_id),
            target_mount_point: Some(target_vol.mount_point),
            volume_free_bytes_at_scan: volume_free_at_scan,
            coverage_explanation,
            stale_build_days: settings.cleanup_build_stale_days,
            temp_stale_hours: DEFAULT_TEMP_STALE_HOURS,
            scanned_scopes_count: out.eligible_roots_total_count.max(1),
            candidates,
            total_allocated_bytes,
            total_logical_bytes,
            skipped_reparse_count: out.skipped_reparse_count,
            skipped_access_denied_count: out.skipped_access_denied_count,
            skipped_in_use_or_cloud_count: out.skipped_in_use_or_cloud_count,
            skipped_hardlink_count: out.skipped_hardlink_count,
            skipped_protected_count: out.skipped_protected_count,
            skipped_samples: out.skipped_samples,
            was_cancelled: out.was_cancelled,
        })
    }

    /// Permanently deletes explicitly selected regular-file candidates from `preview_id` after
    /// consuming a single-use `confirmation_id`, resolving IDs against the active scan session,
    /// rechecking drive/path/policy, and deleting through the verified exclusive Win32 file handle.
    pub fn execute_permanent_delete(
        &self,
        confirmation_id: &str,
        preview_id: &str,
        selected_candidate_ids: &[String],
    ) -> AppResult<PermanentDeleteReport> {
        self.ensure_destructive_supported()?;
        self.ensure_exclusive_instance()?;
        if self.scanner.active_snapshot().is_some() {
            return Err(AppError::CleanupBusy(
                "Wait for the active storage scan to finish before deleting cleanup files.".into(),
            ));
        }

        let (_op_guard, cancel_token) = self.begin_op("permanent_delete")?;

        if preview_id.trim().is_empty() {
            return Err(AppError::Validation(
                "A valid scan/preview ID is required for permanent deletion.".into(),
            ));
        }
        if selected_candidate_ids.is_empty() {
            return Err(AppError::Validation(
                "Select at least one verified regular file to permanently delete.".into(),
            ));
        }

        let confirmed_volume_id = self.consume_cleanup_confirmation(
            confirmation_id,
            preview_id,
            CleanupConfirmationOperation::PermanentDelete,
            selected_candidate_ids,
        )?;

        let selected_verified: Vec<VerifiedPreviewCandidate> = {
            let reg = self
                .preview_registry
                .lock()
                .map_err(|_| AppError::Internal("Preview session lock poisoned.".into()))?;
            let session = reg
                .sessions
                .iter()
                .find(|s| s.preview_id == preview_id.trim())
                .ok_or_else(|| {
                    AppError::Validation(
                        "Selected files belong to an older or invalidated scan result. Run a fresh scan before deleting files."
                            .into(),
                    )
                })?;

            let mut seen = HashSet::new();
            let mut picked = Vec::new();
            for cid in selected_candidate_ids {
                let c_trim = cid.trim();
                if c_trim.is_empty() || !seen.insert(c_trim.to_string()) {
                    continue;
                }
                let item = session.candidates_by_id.get(c_trim).ok_or_else(|| {
                    AppError::Validation(format!(
                        "Candidate '{c_trim}' is no longer in the active scan result."
                    ))
                })?;
                picked.push(item.clone());
            }
            picked
        };

        let volume_id = selected_verified[0].candidate.volume_id.clone();
        if volume_id != confirmed_volume_id {
            return Err(AppError::Validation(
                "Confirmed volume identity does not match selected cleanup items.".into(),
            ));
        }
        if selected_verified
            .iter()
            .any(|v| v.candidate.volume_id != volume_id)
        {
            return Err(AppError::Validation(
                "Delete files on one drive at a time so Windows free-space recovery can be measured accurately."
                    .into(),
            ));
        }

        let vol_before = self.drives.get_volume(&volume_id)?;
        if vol_before.status != VolumeStatus::Ready {
            return Err(AppError::Validation(format!(
                "Drive '{}' is not ready; deletion aborted.",
                vol_before.display_name
            )));
        }
        let volume_free_before = vol_before.capacity.as_ref().map(|c| c.free_bytes);

        let (quar_root, _) = self.resolve_active_quarantine_root()?;
        let user_profile = self.resolve_current_user_profile_path();
        let sys_temp = self.resolve_system_temp_path();

        let now_start = Utc::now();
        let started_at = now_start.to_rfc3339_opts(SecondsFormat::Millis, true);
        let del_seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let deletion_id = format!("del-{}-{del_seq}", now_start.timestamp_millis());

        let mut item_outcomes: Vec<DeletedFileOutcome> =
            Vec::with_capacity(selected_verified.len());
        let mut deleted_candidate_ids: Vec<String> = Vec::new();
        let mut deleted_files_count = 0usize;
        let mut skipped_files_count = 0usize;
        let mut deleted_logical_bytes = 0u64;
        let mut deleted_allocated_bytes = 0u64;
        let mut was_interrupted = false;

        for verified in &selected_verified {
            let cand = &verified.candidate;
            if cancel_token.load(Ordering::Relaxed) {
                was_interrupted = true;
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(DeleteItemSkipReason::Cancelled),
                    message: "Skipped because the deletion batch was cancelled.".into(),
                });
                continue;
            }

            if cand.entry_kind != CleanupEntryKind::File || !cand.can_permanent_delete {
                let reason = if cand.entry_kind == CleanupEntryKind::Directory {
                    DeleteItemSkipReason::DirectoryNotAllowed
                } else if cand.has_shared_hardlinks {
                    DeleteItemSkipReason::MultipleHardLinks
                } else {
                    DeleteItemSkipReason::UnverifiedIdentity
                };
                let msg = if cand.entry_kind == CleanupEntryKind::Directory {
                    "Directories and build-cache folders are kept in the reversible Quarantine workflow."
                        .to_string()
                } else if cand.has_shared_hardlinks {
                    "Files with multiple NTFS hard links are excluded from permanent deletion."
                        .to_string()
                } else {
                    "Candidate is not eligible for permanent deletion.".to_string()
                };
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(reason),
                    message: msg,
                });
                continue;
            }

            let CandidateFingerprint::File {
                logical_bytes,
                modified_time_100ns,
                creation_time_100ns,
                file_id,
                hardlink_count,
            } = verified.fingerprint
            else {
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(DeleteItemSkipReason::DirectoryNotAllowed),
                    message: "Only verified regular files can be permanently deleted.".into(),
                });
                continue;
            };

            if hardlink_count != 1 {
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(DeleteItemSkipReason::MultipleHardLinks),
                    message: format!(
                        "Skipped because file had {hardlink_count} NTFS hard links at scan time."
                    ),
                });
                continue;
            }

            let Some(verified_fid) = file_id else {
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(DeleteItemSkipReason::UnverifiedIdentity),
                    message: "Skipped because stable NTFS file identity was unavailable.".into(),
                });
                continue;
            };

            let target_path = Path::new(&cand.path);
            let active_os = self.safety_environment_snapshot().os_family;
            if let Err(policy_err) = verify_regular_file_delete_policy_for_os(
                target_path,
                &verified.mount_root,
                &self.app_local_data_dir,
                &quar_root,
                &self.default_quarantine_root,
                user_profile.as_deref(),
                sys_temp.as_deref(),
                active_os,
            ) {
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(DeleteItemSkipReason::ProtectedOrInvalidPath),
                    message: policy_err,
                });
                continue;
            }

            // Re-run central authoritative live file-safety policy right before opening the exclusive delete handle!
            let live_verdict = self.with_safety_policy_context(
                &volume_id,
                &verified.mount_root,
                false,
                |policy_ctx| {
                    evaluate_live_file_safety(
                        &cand.path,
                        policy_ctx,
                        self.fs_ops.as_ref(),
                        verified.cluster_bytes,
                        Utc::now(),
                    )
                },
            )?;
            if live_verdict.item.safety_class != FileSafetyClass::RecognizedTemporaryFile
                || !live_verdict.item.can_auto_cleanup
                || !live_verdict.item.can_manual_delete
            {
                let skip_reason = match live_verdict.item.reason_code {
                    crate::domain::cleanup::FileSafetyReasonCode::NotFound => {
                        DeleteItemSkipReason::VanishedBeforeDelete
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::LockedOrInUse => {
                        DeleteItemSkipReason::InUseByAnotherProcess
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::MultipleHardLinks => {
                        DeleteItemSkipReason::MultipleHardLinks
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::ReparseOrSymlink => {
                        DeleteItemSkipReason::ReparsePointDetected
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::GravityApplicationData => {
                        DeleteItemSkipReason::GravityDataProtected
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::PermissionDenied
                    | crate::domain::cleanup::FileSafetyReasonCode::ReadOnlyAttribute => {
                        DeleteItemSkipReason::PermissionDenied
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::UnverifiedIdentityOrRole => {
                        let changed = self
                            .fs_ops
                            .probe_entry(target_path, verified.cluster_bytes, false)
                            .ok()
                            .is_some_and(|p| {
                                p.exists
                                    && (p.file_id != Some(verified_fid)
                                        || p.logical_bytes != logical_bytes
                                        || p.modified_time_100ns != modified_time_100ns
                                        || p.creation_time_100ns != creation_time_100ns)
                            });
                        if changed {
                            DeleteItemSkipReason::ChangedSincePreview
                        } else {
                            DeleteItemSkipReason::UnverifiedIdentity
                        }
                    }
                    _ => DeleteItemSkipReason::ProtectedOrInvalidPath,
                };
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: cand.candidate_id.clone(),
                    name: cand.name.clone(),
                    path: cand.path.clone(),
                    entry_kind: cand.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(skip_reason),
                    message: live_verdict.item.detail_reason,
                });
                continue;
            }

            let expected_target = VerifiedRegularFileTarget {
                volume_id: volume_id.clone(),
                mount_root: verified.mount_root.clone(),
                logical_bytes,
                modified_time_100ns,
                creation_time_100ns,
                file_id: verified_fid,
                require_single_hardlink: true,
            };

            match self
                .fs_ops
                .delete_verified_regular_file(target_path, &expected_target)
            {
                Ok(()) => {
                    deleted_files_count += 1;
                    deleted_logical_bytes =
                        deleted_logical_bytes.saturating_add(cand.logical_bytes);
                    deleted_allocated_bytes =
                        deleted_allocated_bytes.saturating_add(cand.allocated_bytes);
                    deleted_candidate_ids.push(cand.candidate_id.clone());
                    item_outcomes.push(DeletedFileOutcome {
                        candidate_id: cand.candidate_id.clone(),
                        name: cand.name.clone(),
                        path: cand.path.clone(),
                        entry_kind: cand.entry_kind,
                        deleted: true,
                        logical_bytes: cand.logical_bytes,
                        allocated_bytes: cand.allocated_bytes,
                        skip_reason: None,
                        message: "Permanently deleted via verified exclusive file handle.".into(),
                    });
                }
                Err(err) => {
                    if err == CleanupFsError::Cancelled {
                        was_interrupted = true;
                    }
                    let err_msg = err.to_string();
                    self.logger.warn(
                        "cleanup.delete_skip",
                        &format!("Skipped permanent deletion of '{}': {err_msg}", cand.path),
                    );
                    let skip_reason = match err {
                        CleanupFsError::NotFound => DeleteItemSkipReason::VanishedBeforeDelete,
                        CleanupFsError::InUse(_) => DeleteItemSkipReason::InUseByAnotherProcess,
                        CleanupFsError::ReparsePointDetected(_) => {
                            DeleteItemSkipReason::ReparsePointDetected
                        }
                        CleanupFsError::MultipleHardLinks(_) => {
                            DeleteItemSkipReason::MultipleHardLinks
                        }
                        CleanupFsError::IdentityMismatch(_) => {
                            DeleteItemSkipReason::ChangedSincePreview
                        }
                        CleanupFsError::ProtectedOrUnsafe(_)
                        | CleanupFsError::AccessDenied(_)
                        | CleanupFsError::CrossVolumeNotAllowed => {
                            DeleteItemSkipReason::ProtectedOrInvalidPath
                        }
                        CleanupFsError::RecycleBinUnavailable(_) => {
                            DeleteItemSkipReason::RecycleBinUnavailable
                        }
                        CleanupFsError::Cancelled => DeleteItemSkipReason::Cancelled,
                        CleanupFsError::Io(_) | CleanupFsError::AlreadyExists => {
                            DeleteItemSkipReason::IoError
                        }
                    };
                    skipped_files_count += 1;
                    item_outcomes.push(DeletedFileOutcome {
                        candidate_id: cand.candidate_id.clone(),
                        name: cand.name.clone(),
                        path: cand.path.clone(),
                        entry_kind: cand.entry_kind,
                        deleted: false,
                        logical_bytes: 0,
                        allocated_bytes: 0,
                        skip_reason: Some(skip_reason),
                        message: err_msg,
                    });
                }
            }
        }

        // Remove deleted candidates from active preview session while preserving unselected items.
        self.remove_candidates_from_preview(Some(preview_id.trim()), &deleted_candidate_ids);

        let finished_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let vol_after = self.drives.get_volume(&volume_id).ok();
        let volume_free_after = vol_after
            .as_ref()
            .and_then(|v| v.capacity.as_ref().map(|c| c.free_bytes));
        let volume_free_delta = compute_signed_free_delta(volume_free_before, volume_free_after);

        if deleted_files_count > 0 {
            if let Some(ref va) = vol_after {
                if let Some(ref cap) = va.capacity {
                    let _ = self.db.with_conn(|conn| {
                        observations_repo::insert_observation(
                            conn,
                            &volume_id,
                            &finished_at,
                            cap,
                            "cleanup_delete",
                        )
                    });
                }
            }
        }

        let unit_system = self
            .db
            .with_conn(|conn| Ok(settings_repo::load_settings(conn)?.unit_system))?;
        let explanation = build_permanent_delete_space_explanation(
            deleted_files_count,
            deleted_allocated_bytes,
            volume_free_delta,
            unit_system,
        );

        let status = if was_interrupted {
            CleanupBatchStatus::Interrupted
        } else if skipped_files_count > 0 {
            CleanupBatchStatus::Partial
        } else {
            CleanupBatchStatus::Completed
        };

        let is_stable_volume_id =
            vol_before.is_stable_id && vol_before.stable_id_kind != StableIdKind::MountFallback;
        let report = PermanentDeleteReport {
            deletion_id: deletion_id.clone(),
            volume_id,
            is_stable_volume_id,
            drive_display_name: vol_before.display_name,
            mount_point: vol_before.mount_point,
            removal_mode: ManualRemovalMode::PermanentDelete,
            started_at,
            finished_at,
            status,
            requested_files_count: selected_verified.len(),
            deleted_files_count,
            skipped_files_count,
            deleted_logical_bytes,
            deleted_allocated_bytes,
            volume_free_bytes_before: volume_free_before,
            volume_free_bytes_after: volume_free_after,
            volume_free_delta_bytes: volume_free_delta,
            free_space_explanation: explanation,
            recycle_bin_unavailable_paths: Vec::new(),
            item_outcomes,
        };

        if let Ok(mut guard) = self.latest_delete_report.lock() {
            *guard = Some(report.clone());
        }

        self.logger.info(
            "cleanup.delete",
            &format!(
                "Permanent delete {deletion_id} finished ({:?}): deleted={deleted_files_count}, skipped={skipped_files_count}, est_deleted_bytes={deleted_allocated_bytes}, measured_delta={:?}.",
                status, volume_free_delta
            ),
        );

        Ok(report)
    }

    /// Bounded, read-only live safety inspection for visible explorer / largest-file rows (`<= 250`
    /// paths per batch). Never modifies disk state, never walks directories, never hydrates cloud
    /// placeholders, and fails closed whenever volume or identity checks cannot be completed.
    pub fn inspect_files_safety(
        &self,
        volume_id: &str,
        raw_paths: &[String],
    ) -> AppResult<BatchSafetyInspectionResponse> {
        let trimmed_vid = volume_id.trim();
        if trimmed_vid.is_empty() {
            return Err(AppError::Validation(
                "volumeId is required for file-safety inspection.".into(),
            ));
        }
        if raw_paths.len() > MAX_SAFETY_BATCH_PATHS {
            return Err(AppError::Validation(format!(
                "Batch file-safety inspection is bounded to {MAX_SAFETY_BATCH_PATHS} paths per request."
            )));
        }

        let now_utc = Utc::now();
        let inspected_at = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);
        if raw_paths.is_empty() {
            return Ok(BatchSafetyInspectionResponse {
                volume_id: trimmed_vid.to_string(),
                inspected_at,
                items: Vec::new(),
            });
        }

        let target_vol = self.drives.get_volume(trimmed_vid)?;
        let is_readable = target_vol.status == VolumeStatus::Ready
            || target_vol.unavailable_reason == Some(UnavailableReason::UnreliableVolumeTotal);
        if !is_readable {
            return Err(AppError::Validation(format!(
                "Drive '{}' is currently unavailable for live file inspection.",
                target_vol.display_name
            )));
        }

        let mount_root = PathBuf::from(&target_vol.mount_point);
        let (resolved_vid, _) = self
            .fs_ops
            .resolve_volume_for_path(&mount_root)
            .map_err(|e| AppError::Validation(format!("Could not verify drive mount path: {e}")))?;
        if resolved_vid != target_vol.volume_id {
            return Err(AppError::Validation(format!(
                "Drive mount '{}' resolved to unexpected volume identifier '{}'.",
                target_vol.mount_point, resolved_vid
            )));
        }

        let cluster_bytes = self.fs_reader.query_cluster_bytes(&mount_root).max(512);
        let items = self.with_safety_policy_context(
            &target_vol.volume_id,
            &mount_root,
            false,
            |policy_ctx| {
                let mut seen = HashSet::new();
                let mut out = Vec::with_capacity(raw_paths.len());
                for raw in raw_paths {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let dedup = normalize_win_path_key(Path::new(trimmed));
                    let key = if dedup.is_empty() {
                        trimmed.to_ascii_lowercase()
                    } else {
                        dedup
                    };
                    if !seen.insert(key) {
                        continue;
                    }
                    let verdict = evaluate_live_entry_safety(
                        trimmed,
                        policy_ctx,
                        self.fs_ops.as_ref(),
                        cluster_bytes,
                        now_utc,
                        true,
                        MAX_FOLDER_BROWSE_VERIFY_ENTRIES,
                    );
                    out.push(verdict.item);
                }
                out
            },
        )?;

        Ok(BatchSafetyInspectionResponse {
            volume_id: target_vol.volume_id,
            inspected_at,
            items,
        })
    }

    /// Read-only inspection for manual file or folder selection (`Move to Recycle Bin` default or
    /// `Delete permanently` deliberate choice).
    /// Applies the central file-safety policy on canonical paths and live handles (including
    /// recursive subtree verification for folders), strips any protected, unknown, locked,
    /// junction-bearing, or multi-hardlink items from the pending confirmation session, and stores
    /// a TTL-bounded one-time session ONLY when at least one eligible item remains.
    pub fn inspect_manual_delete_targets(
        &self,
        volume_id: &str,
        raw_paths: &[String],
    ) -> AppResult<ManualDeleteInspectionSummary> {
        self.inspect_manual_removal_targets(
            volume_id,
            raw_paths,
            ManualRemovalMode::PermanentDelete,
        )
    }

    pub fn inspect_manual_removal_targets(
        &self,
        volume_id: &str,
        raw_paths: &[String],
        removal_mode: ManualRemovalMode,
    ) -> AppResult<ManualDeleteInspectionSummary> {
        self.ensure_destructive_supported()?;
        let trimmed_vid = volume_id.trim();
        if trimmed_vid.is_empty() {
            return Err(AppError::Validation(
                "Select a drive before inspecting items for removal.".into(),
            ));
        }
        if raw_paths.is_empty() {
            return Err(AppError::Validation(
                "Select at least one file or folder to inspect.".into(),
            ));
        }
        if raw_paths.len() > MAX_MANUAL_DELETE_TARGETS {
            return Err(AppError::Validation(format!(
                "Manual removal supports up to {MAX_MANUAL_DELETE_TARGETS} selected items at a time."
            )));
        }

        let target_vol = self.drives.get_volume(trimmed_vid)?;
        let is_readable = target_vol.status == VolumeStatus::Ready
            || target_vol.unavailable_reason == Some(UnavailableReason::UnreliableVolumeTotal);
        if !is_readable {
            return Err(AppError::Validation(format!(
                "Drive '{}' is currently unavailable.",
                target_vol.display_name
            )));
        }

        let mount_root = PathBuf::from(&target_vol.mount_point);
        let (resolved_vid, _) = self
            .fs_ops
            .resolve_volume_for_path(&mount_root)
            .map_err(|e| AppError::Validation(format!("Could not verify drive mount path: {e}")))?;
        if resolved_vid != target_vol.volume_id {
            return Err(AppError::Validation(format!(
                "Drive mount '{}' resolved to unexpected volume identifier '{}'.",
                target_vol.mount_point, resolved_vid
            )));
        }

        let cluster_bytes = self.fs_reader.query_cluster_bytes(&mount_root).max(512);
        let epoch_at_start = self
            .manual_session_registry
            .lock()
            .map_err(|_| AppError::Internal("Manual removal session lock poisoned.".into()))?
            .epoch;
        let now_utc = Utc::now();
        let next_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("mdel-{}-{next_num}", now_utc.timestamp_millis());

        let (mut summary, maybe_stored) = self.with_safety_policy_context(
            &target_vol.volume_id,
            &mount_root,
            false,
            |policy_ctx| {
                inspect_manual_delete_batch(InspectManualBatchParams {
                    session_id,
                    volume_id: &target_vol.volume_id,
                    drive_display_name: &target_vol.display_name,
                    mount_point: &target_vol.mount_point,
                    mount_root: &mount_root,
                    cluster_bytes,
                    raw_paths,
                    removal_mode,
                    fs_ops: self.fs_ops.as_ref(),
                    policy_ctx: policy_ctx.clone(),
                    now_utc,
                })
            },
        )?;

        if summary.targets.is_empty() {
            return Err(AppError::Validation(
                "No valid file or folder paths were provided.".into(),
            ));
        }

        if let Ok(mut reg) = self.manual_session_registry.lock() {
            reg.sessions
                .retain(|s| s.created_at.elapsed() <= MANUAL_DELETE_SESSION_TTL);
            if reg.epoch != epoch_at_start {
                summary.session_id.clear();
            } else if let Some(stored) = maybe_stored {
                reg.sessions.retain(|s| s.volume_id != target_vol.volume_id);
                if reg.sessions.len() >= MAX_STORED_MANUAL_SESSIONS {
                    reg.sessions.pop_front();
                }
                reg.sessions.push_back(stored);
            } else {
                reg.sessions.retain(|s| s.volume_id != target_vol.volume_id);
            }
        }

        Ok(summary)
    }

    /// Executes confirmed eligible manual selections from `session_id` using the session's bound
    /// removal mode (`Move to Recycle Bin` default or `Delete permanently` deliberate choice).
    /// Immediately re-runs the central file/folder safety policy (including subtree & junction
    /// checks) and verifies NTFS identity before acting. When `RecycleBin` is unavailable on a
    /// target, GRAVITY leaves the item completely untouched and reports the exact reason so the
    /// user can separately decide whether to choose permanent deletion.
    pub fn execute_manual_delete(&self, session_id: &str) -> AppResult<PermanentDeleteReport> {
        self.ensure_destructive_supported()?;
        self.ensure_exclusive_instance()?;
        if self.scanner.active_snapshot().is_some() {
            return Err(AppError::CleanupBusy(
                "Wait for the active storage scan to finish before removing items.".into(),
            ));
        }

        let trimmed_sid = session_id.trim();
        if trimmed_sid.is_empty() {
            return Err(AppError::Validation(
                "A valid confirmation session ID is required.".into(),
            ));
        }

        let (_op_guard, cancel_token) = self.begin_op("manual_delete")?;

        let session = {
            let mut reg = self
                .manual_session_registry
                .lock()
                .map_err(|_| AppError::Internal("Manual removal session lock poisoned.".into()))?;
            reg.sessions
                .retain(|s| s.created_at.elapsed() <= MANUAL_DELETE_SESSION_TTL);
            let pos = reg
                .sessions
                .iter()
                .position(|s| s.session_id == trimmed_sid)
                .ok_or_else(|| {
                    AppError::Validation(
                        "Confirmation session has expired, contained no eligible items, or was already processed. Inspect the item(s) again to retry."
                            .into(),
                    )
                })?;
            reg.sessions.remove(pos).expect("matched position")
        };

        if session.entries.is_empty() {
            return Err(AppError::Validation(
                "No eligible items were approved in this confirmation session.".into(),
            ));
        }

        let vol_before = self.drives.get_volume(&session.volume_id)?;
        let is_readable = vol_before.status == VolumeStatus::Ready
            || vol_before.unavailable_reason == Some(UnavailableReason::UnreliableVolumeTotal);
        if !is_readable {
            return Err(AppError::Validation(format!(
                "Drive '{}' is not ready; removal aborted.",
                vol_before.display_name
            )));
        }
        let (live_mount_vid, _) = self
            .fs_ops
            .resolve_volume_for_path(&session.mount_root)
            .map_err(|e| {
                AppError::Validation(format!(
                    "Drive mount '{}' is no longer reachable: {e}",
                    session.mount_root.display()
                ))
            })?;
        if live_mount_vid != session.volume_id {
            return Err(AppError::Validation(
                "Drive mount identity changed after confirmation; removal aborted safely.".into(),
            ));
        }
        let volume_free_before = vol_before.capacity.as_ref().map(|c| c.free_bytes);
        let is_stable_volume_id =
            vol_before.is_stable_id && vol_before.stable_id_kind != StableIdKind::MountFallback;
        let cluster_bytes = self
            .fs_reader
            .query_cluster_bytes(&session.mount_root)
            .max(512);

        let now_start = Utc::now();
        let started_at = now_start.to_rfc3339_opts(SecondsFormat::Millis, true);
        let del_seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let deletion_id = format!("mdel-exec-{}-{del_seq}", now_start.timestamp_millis());

        let mut item_outcomes: Vec<DeletedFileOutcome> = Vec::with_capacity(session.entries.len());
        let mut deleted_norm_keys: HashSet<String> = HashSet::new();
        let mut recycle_bin_unavailable_paths: Vec<String> = Vec::new();
        let mut deleted_files_count = 0usize;
        let mut skipped_files_count = 0usize;
        let mut deleted_logical_bytes = 0u64;
        let mut deleted_allocated_bytes = 0u64;
        let mut was_interrupted = false;

        for entry in &session.entries {
            let insp = &entry.inspection;
            let verified_id = &entry.verified_identity;
            if cancel_token.load(Ordering::Relaxed) {
                was_interrupted = true;
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: insp.target_id.clone(),
                    name: insp.name.clone(),
                    path: insp.path.clone(),
                    entry_kind: verified_id.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(DeleteItemSkipReason::Cancelled),
                    message: "Skipped because the removal batch was cancelled.".into(),
                });
                continue;
            }

            let target_path = &verified_id.canonical_mount_path;

            // Re-run central authoritative live safety evaluation (including folder subtree &
            // junction checks) immediately before acting!
            let live_verdict = self.with_safety_policy_context(
                &session.volume_id,
                &session.mount_root,
                false,
                |policy_ctx| {
                    evaluate_live_entry_safety(
                        &target_path.display().to_string(),
                        policy_ctx,
                        self.fs_ops.as_ref(),
                        cluster_bytes,
                        Utc::now(),
                        true,
                        MAX_FOLDER_EXEC_VERIFY_ENTRIES,
                    )
                },
            )?;

            let mode_allowed = match session.removal_mode {
                ManualRemovalMode::RecycleBin => live_verdict.item.can_recycle,
                ManualRemovalMode::PermanentDelete => live_verdict.item.can_manual_delete,
            };

            if !mode_allowed {
                let skip_reason = match live_verdict.item.reason_code {
                    crate::domain::cleanup::FileSafetyReasonCode::NotFound => {
                        DeleteItemSkipReason::VanishedBeforeDelete
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::LockedOrInUse => {
                        DeleteItemSkipReason::InUseByAnotherProcess
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::MultipleHardLinks => {
                        DeleteItemSkipReason::MultipleHardLinks
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::ReparseOrSymlink => {
                        DeleteItemSkipReason::ReparsePointDetected
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::GravityApplicationData => {
                        DeleteItemSkipReason::GravityDataProtected
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::PermissionDenied
                    | crate::domain::cleanup::FileSafetyReasonCode::ReadOnlyAttribute => {
                        DeleteItemSkipReason::PermissionDenied
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::WindowsOsOrBoot
                    | crate::domain::cleanup::FileSafetyReasonCode::PagingOrHibernationFile
                    | crate::domain::cleanup::FileSafetyReasonCode::SystemVolumeMetadata
                    | crate::domain::cleanup::FileSafetyReasonCode::RegistryOrCredentialStore
                    | crate::domain::cleanup::FileSafetyReasonCode::SystemAttributeProtected
                    | crate::domain::cleanup::FileSafetyReasonCode::InstalledApplicationOrRuntime
                    | crate::domain::cleanup::FileSafetyReasonCode::ManagedGameInstallation
                    | crate::domain::cleanup::FileSafetyReasonCode::ContainsProtectedItems
                    | crate::domain::cleanup::FileSafetyReasonCode::OtherUserProfile => {
                        DeleteItemSkipReason::SystemCriticalProtected
                    }
                    crate::domain::cleanup::FileSafetyReasonCode::UnverifiedIdentityOrRole => {
                        let changed = self
                            .fs_ops
                            .probe_entry(target_path, cluster_bytes, false)
                            .ok()
                            .is_some_and(|p| {
                                p.exists
                                    && (p.file_id != Some(verified_id.file_id)
                                        || (verified_id.entry_kind == CleanupEntryKind::File
                                            && (p.logical_bytes != verified_id.logical_bytes
                                                || p.modified_time_100ns
                                                    != verified_id.modified_time_100ns
                                                || p.creation_time_100ns
                                                    != verified_id.creation_time_100ns)))
                            });
                        if changed {
                            DeleteItemSkipReason::ChangedSincePreview
                        } else {
                            DeleteItemSkipReason::UnverifiedIdentity
                        }
                    }
                    _ => DeleteItemSkipReason::ProtectedOrInvalidPath,
                };
                skipped_files_count += 1;
                item_outcomes.push(DeletedFileOutcome {
                    candidate_id: insp.target_id.clone(),
                    name: insp.name.clone(),
                    path: insp.path.clone(),
                    entry_kind: verified_id.entry_kind,
                    deleted: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    skip_reason: Some(skip_reason),
                    message: live_verdict.item.detail_reason,
                });
                continue;
            }

            if let Some(ref live_id) = live_verdict.verified_identity {
                let path_changed = normalize_win_path_key(&live_id.canonical_mount_path)
                    != normalize_win_path_key(&verified_id.canonical_mount_path);
                let identity_changed = live_id.entry_kind != verified_id.entry_kind
                    || live_id.file_id != verified_id.file_id
                    || path_changed
                    || (verified_id.entry_kind == CleanupEntryKind::File
                        && (live_id.logical_bytes != verified_id.logical_bytes
                            || live_id.modified_time_100ns != verified_id.modified_time_100ns
                            || live_id.creation_time_100ns != verified_id.creation_time_100ns))
                    || (verified_id.entry_kind == CleanupEntryKind::Directory
                        && (live_id.item_count != verified_id.item_count
                            || live_id.logical_bytes != verified_id.logical_bytes));
                if identity_changed {
                    skipped_files_count += 1;
                    item_outcomes.push(DeletedFileOutcome {
                        candidate_id: insp.target_id.clone(),
                        name: insp.name.clone(),
                        path: insp.path.clone(),
                        entry_kind: verified_id.entry_kind,
                        deleted: false,
                        logical_bytes: 0,
                        allocated_bytes: 0,
                        skip_reason: Some(DeleteItemSkipReason::ChangedSincePreview),
                        message:
                            "Item identity, contents, or timestamps changed after confirmation opened."
                                .into(),
                    });
                    continue;
                }
            }

            let op_result: Result<&'static str, CleanupFsError> =
                match (session.removal_mode, verified_id.entry_kind) {
                    (ManualRemovalMode::RecycleBin, CleanupEntryKind::File) => {
                        let expected_recycle =
                            VerifiedRecycleTarget::RegularFile(VerifiedRegularFileTarget {
                                volume_id: session.volume_id.clone(),
                                mount_root: session.mount_root.clone(),
                                logical_bytes: verified_id.logical_bytes,
                                modified_time_100ns: verified_id.modified_time_100ns,
                                creation_time_100ns: verified_id.creation_time_100ns,
                                file_id: verified_id.file_id,
                                require_single_hardlink: true,
                            });
                        self.fs_ops
                            .recycle_verified_target(target_path, &expected_recycle)
                            .map(|()| "Moved to Windows Recycle Bin.")
                    }
                    (ManualRemovalMode::RecycleBin, CleanupEntryKind::Directory) => {
                        let expected_recycle =
                            VerifiedRecycleTarget::Directory(VerifiedDirectoryTarget {
                                volume_id: session.volume_id.clone(),
                                mount_root: session.mount_root.clone(),
                                root_creation_time_100ns: verified_id.creation_time_100ns,
                                root_file_id: verified_id.file_id,
                                expected_files_count: verified_id.files_count,
                                expected_dirs_count: verified_id.dirs_count,
                            });
                        self.fs_ops
                            .recycle_verified_target(target_path, &expected_recycle)
                            .map(|()| "Moved folder to Windows Recycle Bin.")
                    }
                    (ManualRemovalMode::PermanentDelete, CleanupEntryKind::File) => {
                        let expected_target = VerifiedRegularFileTarget {
                            volume_id: session.volume_id.clone(),
                            mount_root: session.mount_root.clone(),
                            logical_bytes: verified_id.logical_bytes,
                            modified_time_100ns: verified_id.modified_time_100ns,
                            creation_time_100ns: verified_id.creation_time_100ns,
                            file_id: verified_id.file_id,
                            require_single_hardlink: true,
                        };
                        self.fs_ops
                            .delete_verified_regular_file(target_path, &expected_target)
                            .map(|()| "Permanently deleted via verified exclusive file handle.")
                    }
                    (ManualRemovalMode::PermanentDelete, CleanupEntryKind::Directory) => {
                        let expected_dir = VerifiedDirectoryTarget {
                            volume_id: session.volume_id.clone(),
                            mount_root: session.mount_root.clone(),
                            root_creation_time_100ns: verified_id.creation_time_100ns,
                            root_file_id: verified_id.file_id,
                            expected_files_count: verified_id.files_count,
                            expected_dirs_count: verified_id.dirs_count,
                        };
                        self.fs_ops
                            .delete_verified_directory_tree(target_path, &expected_dir)
                            .map(|()| {
                                "Folder permanently deleted via verified non-reparse handles."
                            })
                    }
                };

            match op_result {
                Ok(success_msg) => {
                    deleted_files_count += 1;
                    deleted_logical_bytes =
                        deleted_logical_bytes.saturating_add(verified_id.logical_bytes);
                    deleted_allocated_bytes =
                        deleted_allocated_bytes.saturating_add(verified_id.allocated_bytes);
                    deleted_norm_keys.insert(normalize_win_path_key(target_path));
                    item_outcomes.push(DeletedFileOutcome {
                        candidate_id: insp.target_id.clone(),
                        name: insp.name.clone(),
                        path: insp.path.clone(),
                        entry_kind: verified_id.entry_kind,
                        deleted: true,
                        logical_bytes: verified_id.logical_bytes,
                        allocated_bytes: verified_id.allocated_bytes,
                        skip_reason: None,
                        message: success_msg.into(),
                    });
                }
                Err(err) => {
                    if err == CleanupFsError::Cancelled {
                        was_interrupted = true;
                    }
                    let err_msg = err.to_string();
                    self.logger.warn(
                        "cleanup.manual_delete_skip",
                        &format!(
                            "Skipped manual {:?} of '{}': {err_msg}",
                            session.removal_mode, insp.path
                        ),
                    );
                    let skip_reason = match err {
                        CleanupFsError::NotFound => DeleteItemSkipReason::VanishedBeforeDelete,
                        CleanupFsError::AccessDenied(_) => DeleteItemSkipReason::PermissionDenied,
                        CleanupFsError::InUse(_) => DeleteItemSkipReason::InUseByAnotherProcess,
                        CleanupFsError::ReparsePointDetected(_) => {
                            DeleteItemSkipReason::ReparsePointDetected
                        }
                        CleanupFsError::MultipleHardLinks(_) => {
                            DeleteItemSkipReason::MultipleHardLinks
                        }
                        CleanupFsError::IdentityMismatch(_) => {
                            DeleteItemSkipReason::ChangedSincePreview
                        }
                        CleanupFsError::ProtectedOrUnsafe(_) => {
                            DeleteItemSkipReason::SystemCriticalProtected
                        }
                        CleanupFsError::CrossVolumeNotAllowed => {
                            DeleteItemSkipReason::ProtectedOrInvalidPath
                        }
                        CleanupFsError::RecycleBinUnavailable(_) => {
                            recycle_bin_unavailable_paths.push(insp.path.clone());
                            DeleteItemSkipReason::RecycleBinUnavailable
                        }
                        CleanupFsError::Cancelled => DeleteItemSkipReason::Cancelled,
                        CleanupFsError::Io(_) | CleanupFsError::AlreadyExists => {
                            DeleteItemSkipReason::IoError
                        }
                    };
                    skipped_files_count += 1;
                    item_outcomes.push(DeletedFileOutcome {
                        candidate_id: insp.target_id.clone(),
                        name: insp.name.clone(),
                        path: insp.path.clone(),
                        entry_kind: verified_id.entry_kind,
                        deleted: false,
                        logical_bytes: 0,
                        allocated_bytes: 0,
                        skip_reason: Some(skip_reason),
                        message: err_msg,
                    });
                }
            }
        }

        self.remove_paths_from_all_previews(&deleted_norm_keys);

        let finished_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let vol_after = self.drives.get_volume(&session.volume_id).ok();
        let volume_free_after = vol_after
            .as_ref()
            .and_then(|v| v.capacity.as_ref().map(|c| c.free_bytes));
        let volume_free_delta = if is_stable_volume_id {
            compute_signed_free_delta(volume_free_before, volume_free_after)
        } else {
            None
        };

        if deleted_files_count > 0 {
            if let Some(ref va) = vol_after {
                if let Some(ref cap) = va.capacity {
                    let source = match session.removal_mode {
                        ManualRemovalMode::RecycleBin => "manual_recycle",
                        ManualRemovalMode::PermanentDelete => "manual_delete",
                    };
                    let _ = self.db.with_conn(|conn| {
                        observations_repo::insert_observation(
                            conn,
                            &session.volume_id,
                            &finished_at,
                            cap,
                            source,
                        )
                    });
                }
            }
        }

        let unit_system = self
            .db
            .with_conn(|conn| Ok(settings_repo::load_settings(conn)?.unit_system))?;
        let explanation = match session.removal_mode {
            ManualRemovalMode::RecycleBin => build_recycle_bin_space_explanation(
                deleted_files_count,
                deleted_allocated_bytes,
                volume_free_delta,
                unit_system,
            ),
            ManualRemovalMode::PermanentDelete => build_permanent_delete_space_explanation(
                deleted_files_count,
                deleted_allocated_bytes,
                volume_free_delta,
                unit_system,
            ),
        };

        let status = if was_interrupted {
            CleanupBatchStatus::Interrupted
        } else if skipped_files_count > 0 {
            CleanupBatchStatus::Partial
        } else {
            CleanupBatchStatus::Completed
        };

        let report = PermanentDeleteReport {
            deletion_id: deletion_id.clone(),
            volume_id: session.volume_id,
            is_stable_volume_id,
            drive_display_name: vol_before.display_name,
            mount_point: vol_before.mount_point,
            removal_mode: session.removal_mode,
            started_at,
            finished_at,
            status,
            requested_files_count: session.entries.len(),
            deleted_files_count,
            skipped_files_count,
            deleted_logical_bytes,
            deleted_allocated_bytes,
            volume_free_bytes_before: volume_free_before,
            volume_free_bytes_after: volume_free_after,
            volume_free_delta_bytes: volume_free_delta,
            free_space_explanation: explanation,
            recycle_bin_unavailable_paths,
            item_outcomes,
        };

        if let Ok(mut guard) = self.latest_delete_report.lock() {
            *guard = Some(report.clone());
        }

        self.logger.info(
            "cleanup.manual_delete",
            &format!(
                "Manual {:?} {deletion_id} finished ({:?}): removed={deleted_files_count}, skipped={skipped_files_count}, est_bytes={deleted_allocated_bytes}, measured_delta={:?}.",
                session.removal_mode, status, volume_free_delta
            ),
        );

        Ok(report)
    }

    /// Moves user-approved candidates from `preview_id` into the Quarantine Vault after
    /// consuming a single-use `confirmation_id` and rechecking every candidate immediately before acting.
    pub fn execute_move(
        &self,
        confirmation_id: &str,
        preview_id: &str,
        selected_candidate_ids: &[String],
    ) -> AppResult<CleanupBatchReport> {
        self.ensure_destructive_supported()?;
        self.ensure_exclusive_instance()?;
        if self.scanner.active_snapshot().is_some() {
            return Err(AppError::CleanupBusy(
                "Wait for the active storage scan to finish before moving cleanup items.".into(),
            ));
        }

        let (_op_guard, cancel_token) = self.begin_op("quarantine_move")?;

        if selected_candidate_ids.is_empty() {
            return Err(AppError::Validation(
                "Select at least one previewed item to move to Quarantine.".into(),
            ));
        }

        let confirmed_volume_id = self.consume_cleanup_confirmation(
            confirmation_id,
            preview_id,
            CleanupConfirmationOperation::QuarantineMove,
            selected_candidate_ids,
        )?;

        let selected_verified: Vec<VerifiedPreviewCandidate> = {
            let reg = self
                .preview_registry
                .lock()
                .map_err(|_| AppError::Internal("Preview session lock poisoned.".into()))?;
            let session = reg
                .sessions
                .iter()
                .find(|s| s.preview_id == preview_id.trim())
                .ok_or_else(|| {
                    AppError::Validation(
                        "Selected items belong to an older or invalidated preview. Run a fresh read-only preview first."
                            .into(),
                    )
                })?;
            let mut seen = HashSet::new();
            let mut picked = Vec::new();
            for cid in selected_candidate_ids {
                let c_trim = cid.trim();
                if c_trim.is_empty() || !seen.insert(c_trim.to_string()) {
                    continue;
                }
                let item = session.candidates_by_id.get(c_trim).ok_or_else(|| {
                    AppError::Validation(format!(
                        "Candidate '{c_trim}' is no longer in the active preview."
                    ))
                })?;
                picked.push(item.clone());
            }
            picked
        };

        let source_volume_id = selected_verified[0].candidate.volume_id.clone();
        if source_volume_id != confirmed_volume_id {
            return Err(AppError::Validation(
                "Confirmed volume identity does not match selected cleanup items.".into(),
            ));
        }
        if selected_verified
            .iter()
            .any(|v| v.candidate.volume_id != source_volume_id)
        {
            return Err(AppError::Validation(
                "Move items for one drive at a time so Windows free-space changes can be reconciled accurately.".into(),
            ));
        }

        let (quar_root, _) = self.resolve_active_quarantine_root()?;
        let (quar_vol_id, quar_mount) = self
            .fs_ops
            .resolve_volume_for_path(&quar_root)
            .map_err(|e| AppError::Validation(format!("Quarantine Vault unavailable: {e}")))?;

        // Strict same-drive gate BEFORE touching `quar_root`, source files, or SQLite!
        if source_volume_id != quar_vol_id {
            return Err(AppError::Validation(format!(
                "Cross-drive quarantine moves are disabled to prevent non-atomic copy/remove data loss. Your Quarantine Vault is currently on '{}' while the selected items are on another drive. Choose a Quarantine Vault folder on the same drive first.",
                quar_mount.display()
            )));
        }
        for verified in &selected_verified {
            let (cand_live_vol, _) = self
                .fs_ops
                .resolve_volume_for_path(Path::new(&verified.candidate.path))
                .map_err(|e| AppError::Validation(format!("Invalid candidate path: {e}")))?;
            if cand_live_vol != quar_vol_id {
                return Err(AppError::Validation(
                    "Cross-drive quarantine moves are disabled; all selected items must reside on the same volume as the Quarantine Vault.".into(),
                ));
            }
        }

        self.fs_ops
            .ensure_plain_dir_all(&quar_root, &quar_mount)
            .map_err(|e| AppError::Validation(format!("Failed preparing Quarantine Vault: {e}")))?;

        let same_volume_move = true;
        let vols_before = self.drives.list_volumes()?;
        let src_vol_before = vols_before
            .iter()
            .find(|v| v.volume_id == source_volume_id)
            .ok_or_else(|| AppError::VolumeNotFound(source_volume_id.clone()))?;
        let quar_vol_before = vols_before
            .iter()
            .find(|v| v.volume_id == quar_vol_id)
            .ok_or_else(|| AppError::VolumeNotFound(quar_vol_id.clone()))?;

        let source_free_before = src_vol_before.capacity.as_ref().map(|c| c.free_bytes);
        let quar_free_before = quar_vol_before.capacity.as_ref().map(|c| c.free_bytes);

        let now_start = Utc::now();
        let started_at = now_start.to_rfc3339_opts(SecondsFormat::Millis, true);
        let batch_seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let batch_id = format!("batch-{}-{batch_seq}", now_start.timestamp_millis());
        let quar_root_str = quar_root.display().to_string();

        self.db.with_conn(|conn| {
            cleanup_repo::insert_cleanup_batch_started(
                conn,
                &NewCleanupBatch {
                    batch_id: &batch_id,
                    source_volume_id: &source_volume_id,
                    quarantine_volume_id: &quar_vol_id,
                    quarantine_root_path: &quar_root_str,
                    same_volume_move,
                    started_at: &started_at,
                    requested_items_count: selected_verified.len(),
                    source_free_bytes_before: source_free_before,
                    quarantine_free_bytes_before: quar_free_before,
                },
            )
        })?;

        let mut item_outcomes: Vec<MovedItemOutcome> = Vec::with_capacity(selected_verified.len());
        let mut moved_candidate_ids: Vec<String> = Vec::new();
        let mut moved_items_count = 0usize;
        let mut skipped_items_count = 0usize;
        let mut moved_logical_bytes = 0u64;
        let mut moved_allocated_bytes = 0u64;
        let mut had_hardlinks = false;
        let mut was_interrupted = false;

        for verified in &selected_verified {
            if cancel_token.load(Ordering::Relaxed) {
                was_interrupted = true;
                skipped_items_count += 1;
                item_outcomes.push(MovedItemOutcome {
                    candidate_id: verified.candidate.candidate_id.clone(),
                    path: verified.candidate.path.clone(),
                    moved: false,
                    quarantine_item_id: None,
                    allocated_bytes: 0,
                    skip_reason: Some(MoveItemSkipReason::Cancelled),
                    message: "Skipped because the batch was cancelled.".into(),
                });
                continue;
            }

            // Just-before-acting TOCTOU & central safety policy recheck returning verified handle identity!
            let move_recheck = self.with_safety_policy_context(
                &source_volume_id,
                &verified.mount_root,
                false,
                |policy_ctx| {
                    recheck_candidate_before_move(
                        self.fs_ops.as_ref(),
                        verified,
                        policy_ctx,
                        &cancel_token,
                    )
                },
            )?;
            let mut verified_move_target = match move_recheck {
                Ok(target) => target,
                Err((skip_reason, msg)) => {
                    if skip_reason == MoveItemSkipReason::Cancelled {
                        was_interrupted = true;
                    }
                    skipped_items_count += 1;
                    self.logger.warn(
                        "cleanup.recheck_skip",
                        &format!("Skipped '{}': {msg}", verified.candidate.path),
                    );
                    item_outcomes.push(MovedItemOutcome {
                        candidate_id: verified.candidate.candidate_id.clone(),
                        path: verified.candidate.path.clone(),
                        moved: false,
                        quarantine_item_id: None,
                        allocated_bytes: 0,
                        skip_reason: Some(skip_reason),
                        message: msg,
                    });
                    continue;
                }
            };
            verified_move_target.mount_root = quar_mount.clone();

            let item_seq = self.seq.fetch_add(1, Ordering::Relaxed);
            let item_id = format!("qitem-{}-{item_seq}", Utc::now().timestamp_millis());
            let slot_dir = quar_root.join(&batch_id).join(&item_id);
            let payload_path = slot_dir.join("payload");
            let manifest_path = slot_dir.join("manifest.json");

            if let Err(err) = self.fs_ops.ensure_plain_dir_all(&slot_dir, &quar_mount) {
                skipped_items_count += 1;
                item_outcomes.push(MovedItemOutcome {
                    candidate_id: verified.candidate.candidate_id.clone(),
                    path: verified.candidate.path.clone(),
                    moved: false,
                    quarantine_item_id: None,
                    allocated_bytes: 0,
                    skip_reason: Some(MoveItemSkipReason::IoError),
                    message: format!("Failed creating Quarantine slot: {err}"),
                });
                continue;
            }

            let moved_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
            let slot_str = slot_dir.display().to_string();
            let payload_str = payload_path.display().to_string();
            let mount_at_move = verified.mount_root.display().to_string();

            let expected_fid = match verified_move_target.kind {
                VerifiedMoveEntryKind::RegularFile { file_id, .. } => file_id,
                VerifiedMoveEntryKind::Directory { root_file_id, .. } => root_file_id,
            };

            // Write durable self-describing manifest.json + SQLite `moving` journal BEFORE mutating source path!
            let manifest = QuarantineDiskManifest {
                item_id: item_id.clone(),
                batch_id: batch_id.clone(),
                source_volume_id: source_volume_id.clone(),
                original_path: verified.candidate.path.clone(),
                entry_kind: verified.candidate.entry_kind,
                rule_id: verified.candidate.rule_id.as_db_str().to_string(),
                reason: verified.candidate.reason.clone(),
                logical_bytes: verified.candidate.logical_bytes,
                allocated_bytes: verified.candidate.allocated_bytes,
                moved_at: moved_at.clone(),
                expected_file_id: Some(expected_fid),
            };
            let manifest_bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| {
                AppError::Internal(format!("Failed encoding Quarantine manifest: {e}"))
            })?;
            if let Err(write_err) = fs::write(&manifest_path, manifest_bytes) {
                self.fs_ops.cleanup_empty_quarantine_slot(&slot_dir);
                skipped_items_count += 1;
                item_outcomes.push(MovedItemOutcome {
                    candidate_id: verified.candidate.candidate_id.clone(),
                    path: verified.candidate.path.clone(),
                    moved: false,
                    quarantine_item_id: None,
                    allocated_bytes: 0,
                    skip_reason: Some(MoveItemSkipReason::IoError),
                    message: format!(
                        "Failed writing durable Quarantine manifest before move ({write_err}); original file left untouched."
                    ),
                });
                continue;
            }

            self.db.with_conn(|conn| {
                cleanup_repo::insert_quarantine_item(
                    conn,
                    &NewQuarantineItem {
                        item_id: &item_id,
                        batch_id: &batch_id,
                        source_volume_id: &source_volume_id,
                        original_path: &verified.candidate.path,
                        mount_point_at_move: &mount_at_move,
                        entry_kind: verified.candidate.entry_kind,
                        category: verified.candidate.category,
                        rule_id: verified.candidate.rule_id,
                        reason: &verified.candidate.reason,
                        logical_bytes: verified.candidate.logical_bytes,
                        allocated_bytes: verified.candidate.allocated_bytes,
                        quarantine_volume_id: &quar_vol_id,
                        quarantine_slot_path: &slot_str,
                        quarantine_payload_path: &payload_str,
                        state: QuarantineItemState::Moving,
                        moved_at: &moved_at,
                    },
                )
            })?;

            let src_path = Path::new(&verified.candidate.path);
            let move_res = self.fs_ops.move_verified_entry_same_volume(
                src_path,
                &payload_path,
                &verified_move_target,
            );

            match move_res {
                Ok(VerifiedMoveOutcome::CommittedVerified) => {
                    self.db.with_conn(|conn| {
                        cleanup_repo::update_quarantine_item_state(
                            conn,
                            &item_id,
                            QuarantineItemState::Quarantined,
                            None,
                            None,
                            None,
                        )
                    })?;
                    moved_items_count += 1;
                    moved_logical_bytes =
                        moved_logical_bytes.saturating_add(verified.candidate.logical_bytes);
                    moved_allocated_bytes =
                        moved_allocated_bytes.saturating_add(verified.candidate.allocated_bytes);
                    if verified.candidate.has_shared_hardlinks {
                        had_hardlinks = true;
                    }
                    moved_candidate_ids.push(verified.candidate.candidate_id.clone());
                    item_outcomes.push(MovedItemOutcome {
                        candidate_id: verified.candidate.candidate_id.clone(),
                        path: verified.candidate.path.clone(),
                        moved: true,
                        quarantine_item_id: Some(item_id),
                        allocated_bytes: verified.candidate.allocated_bytes,
                        skip_reason: None,
                        message: "Moved safely to Quarantine Vault via verified exclusive handle."
                            .into(),
                    });
                }
                Ok(VerifiedMoveOutcome::CommittedNeedsReconciliation { warning }) => {
                    let rec_msg = format!(
                        "Quarantine handle rename committed, but post-move path verification required recovery review ({warning}). Manifest and file are preserved under Needs Recovery."
                    );
                    self.logger.warn("cleanup.move_needs_recovery", &rec_msg);
                    self.db.with_conn(|conn| {
                        cleanup_repo::update_quarantine_item_state(
                            conn,
                            &item_id,
                            QuarantineItemState::NeedsRecovery,
                            None,
                            None,
                            Some(&rec_msg),
                        )
                    })?;
                    moved_candidate_ids.push(verified.candidate.candidate_id.clone());
                    skipped_items_count += 1;
                    item_outcomes.push(MovedItemOutcome {
                        candidate_id: verified.candidate.candidate_id.clone(),
                        path: verified.candidate.path.clone(),
                        moved: false,
                        quarantine_item_id: Some(item_id),
                        allocated_bytes: 0,
                        skip_reason: Some(MoveItemSkipReason::IoError),
                        message: rec_msg,
                    });
                }
                Err(err) => {
                    if err == CleanupFsError::Cancelled {
                        was_interrupted = true;
                    }
                    let err_str = err.to_string();
                    let src_confirmed_present = matches!(
                        self.classify_probe_presence(src_path),
                        ProbePresence::Present(_)
                    );
                    let payload_confirmed_absent =
                        self.classify_probe_presence(&payload_path) == ProbePresence::Absent;

                    if src_confirmed_present && payload_confirmed_absent {
                        self.fs_ops.cleanup_empty_quarantine_slot(&slot_dir);
                        let _ = self.db.with_conn(|conn| {
                            cleanup_repo::update_quarantine_item_state(
                                conn,
                                &item_id,
                                QuarantineItemState::AbortedSourceIntact,
                                None,
                                None,
                                Some(&err_str),
                            )
                        });
                        skipped_items_count += 1;
                        let skip_reason = match err {
                            CleanupFsError::InUse(_) => MoveItemSkipReason::InUseByAnotherProcess,
                            CleanupFsError::ReparsePointDetected(_) => {
                                MoveItemSkipReason::ReparsePointDetected
                            }
                            CleanupFsError::NotFound => MoveItemSkipReason::VanishedBeforeMove,
                            CleanupFsError::Cancelled => MoveItemSkipReason::Cancelled,
                            CleanupFsError::IdentityMismatch(_) => {
                                MoveItemSkipReason::ChangedSincePreview
                            }
                            CleanupFsError::CrossVolumeNotAllowed
                            | CleanupFsError::MultipleHardLinks(_)
                            | CleanupFsError::ProtectedOrUnsafe(_)
                            | CleanupFsError::AccessDenied(_) => {
                                MoveItemSkipReason::ProtectedOrInvalidPath
                            }
                            CleanupFsError::AlreadyExists
                            | CleanupFsError::RecycleBinUnavailable(_)
                            | CleanupFsError::Io(_) => MoveItemSkipReason::IoError,
                        };
                        item_outcomes.push(MovedItemOutcome {
                            candidate_id: verified.candidate.candidate_id.clone(),
                            path: verified.candidate.path.clone(),
                            moved: false,
                            quarantine_item_id: None,
                            allocated_bytes: 0,
                            skip_reason: Some(skip_reason),
                            message: err_str,
                        });
                    } else {
                        let rec_msg = format!(
                            "Quarantine move reported an error while source or vault status was uncertain ({err_str}); manifest and recovery record were preserved under Needs Recovery."
                        );
                        let _ = self.db.with_conn(|conn| {
                            cleanup_repo::update_quarantine_item_state(
                                conn,
                                &item_id,
                                QuarantineItemState::NeedsRecovery,
                                None,
                                None,
                                Some(&rec_msg),
                            )
                        });
                        moved_candidate_ids.push(verified.candidate.candidate_id.clone());
                        skipped_items_count += 1;
                        item_outcomes.push(MovedItemOutcome {
                            candidate_id: verified.candidate.candidate_id.clone(),
                            path: verified.candidate.path.clone(),
                            moved: false,
                            quarantine_item_id: Some(item_id),
                            allocated_bytes: 0,
                            skip_reason: Some(MoveItemSkipReason::IoError),
                            message: rec_msg,
                        });
                    }
                }
            }
        }

        // Remove moved/reconciling items from cached preview sessions so they cannot be double-submitted
        self.remove_candidates_from_preview(Some(preview_id.trim()), &moved_candidate_ids);

        let vols_after = self.drives.list_volumes().unwrap_or_default();
        let source_free_after = vols_after
            .iter()
            .find(|v| v.volume_id == source_volume_id)
            .and_then(|v| v.capacity.as_ref().map(|c| c.free_bytes));
        let quar_free_after = vols_after
            .iter()
            .find(|v| v.volume_id == quar_vol_id)
            .and_then(|v| v.capacity.as_ref().map(|c| c.free_bytes));
        let source_free_delta = compute_signed_free_delta(source_free_before, source_free_after);

        let unit_system = self
            .db
            .with_conn(|conn| Ok(settings_repo::load_settings(conn)?.unit_system))?;
        let explanation = build_free_space_explanation(
            same_volume_move,
            moved_allocated_bytes,
            source_free_delta,
            had_hardlinks,
            unit_system,
        );

        let status = if was_interrupted {
            CleanupBatchStatus::Interrupted
        } else if skipped_items_count > 0 {
            CleanupBatchStatus::Partial
        } else {
            CleanupBatchStatus::Completed
        };

        let finished_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        self.db.with_conn(|conn| {
            cleanup_repo::finalize_cleanup_batch(
                conn,
                &FinalizeCleanupBatch {
                    batch_id: &batch_id,
                    finished_at: &finished_at,
                    status,
                    moved_items_count,
                    skipped_items_count,
                    moved_logical_bytes,
                    moved_allocated_bytes,
                    source_free_bytes_after: source_free_after,
                    quarantine_free_bytes_after: quar_free_after,
                    free_space_explanation: &explanation,
                },
            )?;
            cleanup_repo::prune_terminal_quarantine_history(conn)
        })?;

        self.logger.info(
            "cleanup.move",
            &format!(
                "Batch {batch_id} finished ({:?}): moved={moved_items_count}, skipped={skipped_items_count}, moved_bytes={moved_allocated_bytes}.",
                status
            ),
        );

        Ok(CleanupBatchReport {
            batch_id,
            source_volume_id,
            quarantine_volume_id: quar_vol_id,
            quarantine_root_path: quar_root_str,
            same_volume_move,
            started_at,
            finished_at: Some(finished_at),
            status,
            requested_items_count: selected_verified.len(),
            moved_items_count,
            skipped_items_count,
            moved_logical_bytes,
            moved_allocated_bytes,
            source_free_bytes_before: source_free_before,
            source_free_bytes_after: source_free_after,
            source_free_delta_bytes: source_free_delta,
            quarantine_free_bytes_before: quar_free_before,
            quarantine_free_bytes_after: quar_free_after,
            free_space_explanation: explanation,
            item_outcomes,
        })
    }

    /// Restores a quarantined item back to its original path (or conflict-resolved destination)
    /// without EVER overwriting existing files or directories.
    pub fn restore_item(
        &self,
        item_id: &str,
        resolution: RestoreResolutionStrategy,
    ) -> AppResult<RestoreItemResponse> {
        self.ensure_destructive_supported()?;
        self.ensure_exclusive_instance()?;
        if self.scanner.active_snapshot().is_some() {
            return Err(AppError::CleanupBusy(
                "Wait for the active storage scan to finish before restoring quarantined items."
                    .into(),
            ));
        }

        let (_op_guard, _cancel_token) = self.begin_op("quarantine_restore")?;

        let item = self
            .db
            .with_conn(|conn| cleanup_repo::get_quarantine_item(conn, item_id))?
            .ok_or_else(|| {
                AppError::Validation(format!("Quarantine item '{item_id}' was not found."))
            })?;

        if !matches!(
            item.state,
            QuarantineItemState::Quarantined | QuarantineItemState::NeedsRecovery
        ) {
            return Err(AppError::Validation(format!(
                "Item '{}' is in state '{:?}' and cannot be restored.",
                item.original_path, item.state
            )));
        }
        let prior_state = item.state;
        let prior_restored_at = item.restored_at.clone();
        let prior_restored_to_path = item.restored_to_path.clone();

        let payload_path = PathBuf::from(&item.quarantine_payload_path);
        let payload_probe = self
            .fs_ops
            .probe_entry(&payload_path, 4096, false)
            .map_err(|e| AppError::Validation(e.to_string()))?;
        if !payload_probe.exists {
            let staging_exists = self
                .fs_ops
                .probe_entry(
                    &Path::new(&item.quarantine_slot_path).join("payload.staging"),
                    4096,
                    false,
                )
                .is_ok_and(|p| p.exists);
            let missing_state =
                if staging_exists || prior_state == QuarantineItemState::NeedsRecovery {
                    QuarantineItemState::NeedsRecovery
                } else {
                    QuarantineItemState::MissingPayload
                };
            self.db.with_conn(|conn| {
                cleanup_repo::update_quarantine_item_state(
                    conn,
                    item_id,
                    missing_state,
                    None,
                    None,
                    Some("Complete Quarantine payload is not present on disk; any available staged files remain preserved in the slot."),
                )
            })?;
            let updated = self
                .db
                .with_conn(|conn| cleanup_repo::get_quarantine_item(conn, item_id))?;
            return Ok(RestoreItemResponse {
                restored: false,
                item_id: item_id.to_string(),
                restored_to_path: None,
                conflict: Some(RestoreConflictKind::PayloadMissing),
                conflict_target_path: Some(item.original_path),
                suggested_suffix_path: None,
                message: "The complete quarantined payload could not be found on disk.".into(),
                updated_item: updated,
            });
        }

        let (actual_payload_vol_id, actual_payload_mount) = self
            .fs_ops
            .resolve_volume_for_path(&payload_path)
            .map_err(|e| AppError::Validation(format!("Quarantine payload volume error: {e}")))?;

        // Validate vault boundaries, canonical containment, and absence of unsafe redirection on the source payload!
        let active_os = self.safety_environment_snapshot().os_family;
        validate_raw_path_hygiene_for_os(&item.quarantine_slot_path, active_os)
            .map_err(|e| AppError::Validation(format!("Invalid Quarantine slot path: {e}")))?;
        validate_raw_path_hygiene_for_os(&item.quarantine_payload_path, active_os)
            .map_err(|e| AppError::Validation(format!("Invalid Quarantine payload path: {e}")))?;
        let slot_path_buf = PathBuf::from(&item.quarantine_slot_path);
        let slot_key = normalize_win_path_key(&slot_path_buf);
        let payload_key = normalize_win_path_key(&payload_path);
        let expected_payload_key = normalize_win_path_key(&slot_path_buf.join("payload"));
        if slot_key.is_empty() || payload_key != expected_payload_key {
            return Err(AppError::Validation(
                "Quarantine payload path does not match its verified slot boundary; refusing unsafe restore."
                    .into(),
            ));
        }

        let (active_quar_root, _) = self.resolve_active_quarantine_root()?;
        let active_quar_key = normalize_win_path_key(&active_quar_root);
        let default_quar_key = normalize_win_path_key(&self.default_quarantine_root);
        let vault_root_from_slot = slot_path_buf.parent().and_then(|b| b.parent());
        let in_known_vault = (!active_quar_key.is_empty()
            && slot_key != active_quar_key
            && is_same_or_descendant_path_key(&slot_key, &active_quar_key))
            || (!default_quar_key.is_empty()
                && slot_key != default_quar_key
                && is_same_or_descendant_path_key(&slot_key, &default_quar_key));
        let in_verified_historical_vault = if let Some(hist_vroot) = vault_root_from_slot {
            let has_vault_marker = self
                .fs_ops
                .probe_entry(&hist_vroot.join(".gravity-quarantine"), 4096, false)
                .is_ok_and(|p| p.exists && !p.is_dir);
            let hist_policy_ok = self
                .with_safety_policy_context(
                    &actual_payload_vol_id,
                    &actual_payload_mount,
                    false,
                    |policy_ctx| {
                        validate_directory_or_target_for_cleanup_route(
                            hist_vroot,
                            &actual_payload_mount,
                            policy_ctx,
                            DirectoryPolicyPurpose::QuarantineVault,
                        )
                    },
                )?
                .is_ok();
            has_vault_marker && hist_policy_ok
        } else {
            false
        };
        if !in_known_vault && !in_verified_historical_vault {
            return Err(AppError::Validation(
                "Quarantine slot lies outside any verified Quarantine Vault root; refusing unsafe restore."
                    .into(),
            ));
        }

        let manifest_on_disk = slot_path_buf.join("manifest.json");
        if let Some(raw_manifest) = self
            .fs_ops
            .read_small_text_prefix(&manifest_on_disk, 32_768)
        {
            if let Ok(parsed_manifest) =
                serde_json::from_str::<QuarantineDiskManifest>(&raw_manifest)
            {
                if parsed_manifest.item_id != item.item_id {
                    return Err(AppError::Validation(
                        "Quarantine slot manifest identity mismatch; preserving vault contents untouched."
                            .into(),
                    ));
                }
            }
        }

        self.fs_ops
            .verify_no_reparse_ancestors(&payload_path, &actual_payload_mount)
            .map_err(|e| {
                AppError::Validation(format!(
                    "Quarantine payload traverses an unsafe junction or symlink ({e}); preserving vault contents."
                ))
            })?;
        let canon_payload = self
            .fs_ops
            .resolve_canonical_path_within_mount(&payload_path, &actual_payload_mount)
            .map_err(|e| {
                AppError::Validation(format!(
                    "Could not verify canonical Quarantine payload path ({e}); preserving vault contents."
                ))
            })?;
        let live_payload_probe = self
            .fs_ops
            .probe_entry(&canon_payload.mount_anchored_path, 4096, true)
            .map_err(|e| {
                AppError::Validation(format!(
                    "Could not inspect Quarantine payload before restore ({e}); preserving vault contents."
                ))
            })?;
        if !live_payload_probe.exists
            || live_payload_probe.is_reparse
            || live_payload_probe.is_name_surrogate_reparse
            || live_payload_probe.is_cloud_recall
            || live_payload_probe.is_system
            || live_payload_probe.is_readonly
        {
            return Err(AppError::Validation(
                "Quarantine payload attributes are unsafe or protected; preserving vault contents untouched."
                    .into(),
            ));
        }
        if live_payload_probe.is_in_use {
            return Err(AppError::Validation(
                "Quarantine payload is currently open in another process; close it and retry restore."
                    .into(),
            ));
        }
        let Some(verified_payload_fid) = live_payload_probe.file_id else {
            return Err(AppError::Validation(
                "Stable NTFS file identity could not be verified for Quarantine payload; preserving vault contents."
                    .into(),
            ));
        };
        let verified_restore_entry_kind = match item.entry_kind {
            CleanupEntryKind::File => {
                if live_payload_probe.is_dir {
                    return Err(AppError::Validation(
                        "Quarantine payload kind changed from file to directory; preserving vault contents."
                            .into(),
                    ));
                }
                if live_payload_probe.hardlink_count != 1 {
                    return Err(AppError::Validation(format!(
                        "Quarantine payload has {} NTFS hard links; refusing unsafe restore.",
                        live_payload_probe.hardlink_count
                    )));
                }
                VerifiedMoveEntryKind::RegularFile {
                    logical_bytes: live_payload_probe.logical_bytes,
                    modified_time_100ns: live_payload_probe.modified_time_100ns,
                    creation_time_100ns: live_payload_probe.creation_time_100ns,
                    file_id: verified_payload_fid,
                    require_single_hardlink: true,
                }
            }
            CleanupEntryKind::Directory => {
                if !live_payload_probe.is_dir {
                    return Err(AppError::Validation(
                        "Quarantine payload kind changed from directory to file; preserving vault contents."
                            .into(),
                    ));
                }
                VerifiedMoveEntryKind::Directory {
                    root_creation_time_100ns: live_payload_probe.creation_time_100ns,
                    root_file_id: verified_payload_fid,
                }
            }
        };

        let live_vols = self.drives.list_volumes()?;
        let suffix_tag = Utc::now().format("%Y%m%d-%H%M%S").to_string();

        // Resolve target path and target volume!
        let custom_dir_opt: Option<(&str, bool)> = match &resolution {
            RestoreResolutionStrategy::CustomDirectory { directory_path } => {
                Some((directory_path.trim(), false))
            }
            RestoreResolutionStrategy::RenameWithSuffix {
                directory_path: Some(dir),
            } if !dir.trim().is_empty() => Some((dir.trim(), true)),
            _ => None,
        };

        let (target_path, target_vol_id, target_mount) = if let Some((raw_dir, add_suffix)) =
            custom_dir_opt
        {
            let custom_dir = PathBuf::from(raw_dir);
            if !custom_dir.is_absolute() {
                return Err(AppError::Validation(
                    "Enter a full destination folder path including the drive letter.".into(),
                ));
            }
            let (dest_vid, dest_mount) = match self.fs_ops.resolve_volume_for_path(&custom_dir) {
                Ok(pair) => pair,
                Err(_) => {
                    return Ok(RestoreItemResponse {
                        restored: false,
                        item_id: item_id.to_string(),
                        restored_to_path: None,
                        conflict: Some(RestoreConflictKind::SourceVolumeUnavailable),
                        conflict_target_path: Some(custom_dir.display().to_string()),
                        suggested_suffix_path: None,
                        message: "The chosen destination folder or drive is unavailable.".into(),
                        updated_item: Some(item),
                    });
                }
            };
            if dest_vid != actual_payload_vol_id || dest_vid != item.quarantine_volume_id {
                return Err(AppError::Validation(format!(
                    "Cross-drive restore is disabled to prevent non-atomic copy/remove data loss. Choose a destination folder on '{}' (same drive as this Quarantine payload) or recover the preserved copy directly from '{}'.",
                    actual_payload_mount.display(),
                    item.quarantine_payload_path
                )));
            }
            self.with_safety_policy_context(&dest_vid, &dest_mount, false, |policy_ctx| {
                validate_directory_or_target_for_cleanup_route(
                    &custom_dir,
                    &dest_mount,
                    policy_ctx,
                    DirectoryPolicyPurpose::RestoreDestination,
                )
            })?
            .map_err(AppError::Validation)?;

            if self
                .fs_ops
                .verify_no_reparse_ancestors(&custom_dir, &dest_mount)
                .is_err()
            {
                return Ok(RestoreItemResponse {
                    restored: false,
                    item_id: item_id.to_string(),
                    restored_to_path: None,
                    conflict: Some(RestoreConflictKind::UnsafeReparseAncestor),
                    conflict_target_path: Some(custom_dir.display().to_string()),
                    suggested_suffix_path: None,
                    message: "Chosen restore directory traverses a junction or symlink.".into(),
                    updated_item: Some(item),
                });
            }

            let dir_probe = self
                .fs_ops
                .probe_entry(&custom_dir, 4096, false)
                .map_err(|e| AppError::Validation(e.to_string()))?;
            if !dir_probe.exists || !dir_probe.is_dir {
                return Err(AppError::Validation(format!(
                    "Destination directory '{}' does not exist.",
                    custom_dir.display()
                )));
            }

            let leaf_name = Path::new(&item.original_path).file_name().ok_or_else(|| {
                AppError::Validation("Original item has no leaf filename.".into())
            })?;
            let base_in_custom = custom_dir.join(leaf_name);
            let desired = if add_suffix {
                let mut candidate = build_collision_free_restore_path(
                    &base_in_custom,
                    item.entry_kind,
                    &suffix_tag,
                );
                let mut attempt = 2u32;
                while self
                    .fs_ops
                    .probe_entry(&candidate, 4096, false)
                    .is_ok_and(|p| p.exists)
                {
                    candidate = build_collision_free_restore_path(
                        &base_in_custom,
                        item.entry_kind,
                        &format!("{suffix_tag}-{attempt}"),
                    );
                    attempt += 1;
                }
                candidate
            } else {
                base_in_custom
            };
            (desired, dest_vid, dest_mount)
        } else {
            let Some(src_vol) = live_vols
                .iter()
                .find(|v| v.volume_id == item.source_volume_id && v.status == VolumeStatus::Ready)
            else {
                return Ok(RestoreItemResponse {
                    restored: false,
                    item_id: item_id.to_string(),
                    restored_to_path: None,
                    conflict: Some(RestoreConflictKind::SourceVolumeUnavailable),
                    conflict_target_path: Some(item.original_path.clone()),
                    suggested_suffix_path: None,
                    message: "Original drive is currently disconnected or unavailable. Reconnect it or choose Restore to Folder…".into(),
                    updated_item: Some(item),
                });
            };

            let current_mount = PathBuf::from(&src_vol.mount_point);
            let rel_from_old_mount = item
                .original_path
                .get(item.mount_point_at_move.len()..)
                .unwrap_or(&item.original_path)
                .trim_start_matches(['\\', '/']);
            let reanchored_orig = current_mount.join(rel_from_old_mount);

            let desired = if matches!(
                resolution,
                RestoreResolutionStrategy::RenameWithSuffix { .. }
            ) {
                let mut candidate = build_collision_free_restore_path(
                    &reanchored_orig,
                    item.entry_kind,
                    &suffix_tag,
                );
                let mut attempt = 2u32;
                while self
                    .fs_ops
                    .probe_entry(&candidate, 4096, false)
                    .is_ok_and(|p| p.exists)
                {
                    candidate = build_collision_free_restore_path(
                        &reanchored_orig,
                        item.entry_kind,
                        &format!("{suffix_tag}-{attempt}"),
                    );
                    attempt += 1;
                }
                candidate
            } else {
                reanchored_orig
            };

            (desired, src_vol.volume_id.clone(), current_mount)
        };

        // Strict same-drive restore gate BEFORE creating any parent directories or touching disk/DB!
        if target_vol_id != actual_payload_vol_id || target_vol_id != item.quarantine_volume_id {
            return Err(AppError::Validation(format!(
                "Cross-drive restore is disabled to prevent non-atomic copy/remove data loss. Choose Restore to Folder… on '{}' (same drive as this Quarantine payload) or recover the preserved copy directly from '{}'.",
                actual_payload_mount.display(),
                item.quarantine_payload_path
            )));
        }

        // Central protected-roots gate on the final restore target path (including OriginalPath)
        // so a quarantined item can never be restored into a protected OS, app, game, or vault path!
        let restore_policy_check =
            self.with_safety_policy_context(&target_vol_id, &target_mount, false, |policy_ctx| {
                validate_directory_or_target_for_cleanup_route(
                    &target_path,
                    &target_mount,
                    policy_ctx,
                    DirectoryPolicyPurpose::RestoreDestination,
                )
            })?;
        if let Err(policy_err) = restore_policy_check {
            return Ok(RestoreItemResponse {
                restored: false,
                item_id: item_id.to_string(),
                restored_to_path: None,
                conflict: Some(RestoreConflictKind::ProtectedDestination),
                conflict_target_path: Some(target_path.display().to_string()),
                suggested_suffix_path: None,
                message: format!(
                    "Cannot restore into protected or restricted destination '{}': {policy_err} Choose Restore to Folder… in a user folder instead.",
                    target_path.display()
                ),
                updated_item: Some(item),
            });
        }

        // Check ancestor reparse safety on target path!
        if self
            .fs_ops
            .verify_no_reparse_ancestors(&target_path, &target_mount)
            .is_err()
        {
            return Ok(RestoreItemResponse {
                restored: false,
                item_id: item_id.to_string(),
                restored_to_path: None,
                conflict: Some(RestoreConflictKind::UnsafeReparseAncestor),
                conflict_target_path: Some(target_path.display().to_string()),
                suggested_suffix_path: None,
                message: "Cannot restore into a path whose ancestor is now a junction or symlink. Choose Restore to Folder… instead.".into(),
                updated_item: Some(item),
            });
        }

        // Check parent directory existence & canonical policy containment
        if let Some(parent_dir) = target_path.parent() {
            let parent_probe = self
                .fs_ops
                .probe_entry(parent_dir, 4096, false)
                .map_err(|e| AppError::Validation(e.to_string()))?;
            if !parent_probe.exists {
                if matches!(
                    resolution,
                    RestoreResolutionStrategy::RecreateMissingParents
                ) {
                    self.fs_ops
                        .ensure_plain_dir_all(parent_dir, &target_mount)
                        .map_err(|e| {
                            AppError::Validation(format!(
                                "Failed recreating parent directory '{}': {e}",
                                parent_dir.display()
                            ))
                        })?;
                } else {
                    return Ok(RestoreItemResponse {
                        restored: false,
                        item_id: item_id.to_string(),
                        restored_to_path: None,
                        conflict: Some(RestoreConflictKind::ParentDirectoryMissing),
                        conflict_target_path: Some(parent_dir.display().to_string()),
                        suggested_suffix_path: None,
                        message: format!(
                            "Parent folder '{}' no longer exists. Confirm recreating parent folders or choose another folder.",
                            parent_dir.display()
                        ),
                        updated_item: Some(item),
                    });
                }
            }

            let canon_parent = match self
                .fs_ops
                .resolve_canonical_path_within_mount(parent_dir, &target_mount)
            {
                Ok(c) => c,
                Err(CleanupFsError::ReparsePointDetected(_)) => {
                    return Ok(RestoreItemResponse {
                        restored: false,
                        item_id: item_id.to_string(),
                        restored_to_path: None,
                        conflict: Some(RestoreConflictKind::UnsafeReparseAncestor),
                        conflict_target_path: Some(target_path.display().to_string()),
                        suggested_suffix_path: None,
                        message: "Restore destination parent resolved across a junction or symlink. Choose Restore to Folder… instead.".into(),
                        updated_item: Some(item),
                    });
                }
                Err(e) => {
                    return Err(AppError::Validation(format!(
                        "Could not verify canonical restore destination folder '{}': {e}",
                        parent_dir.display()
                    )));
                }
            };

            if let Some(target_leaf) = target_path.file_name() {
                let canon_target = canon_parent.mount_anchored_path.join(target_leaf);
                let canon_policy_check = self.with_safety_policy_context(
                    &target_vol_id,
                    &target_mount,
                    false,
                    |policy_ctx| {
                        validate_directory_or_target_for_cleanup_route(
                            &canon_target,
                            &target_mount,
                            policy_ctx,
                            DirectoryPolicyPurpose::RestoreDestination,
                        )
                    },
                )?;
                if let Err(policy_err) = canon_policy_check {
                    return Ok(RestoreItemResponse {
                        restored: false,
                        item_id: item_id.to_string(),
                        restored_to_path: None,
                        conflict: Some(RestoreConflictKind::ProtectedDestination),
                        conflict_target_path: Some(canon_target.display().to_string()),
                        suggested_suffix_path: None,
                        message: format!(
                            "Cannot restore into protected or restricted destination '{}': {policy_err} Choose Restore to Folder… in a user folder instead.",
                            canon_target.display()
                        ),
                        updated_item: Some(item),
                    });
                }
            }
        }

        // Zero-overwrite check: NEVER overwrite an existing file or folder!
        let existing_target = self
            .fs_ops
            .probe_entry(&target_path, 4096, false)
            .map_err(|e| AppError::Validation(e.to_string()))?;
        if existing_target.exists {
            let suggested =
                build_collision_free_restore_path(&target_path, item.entry_kind, &suffix_tag);
            return Ok(RestoreItemResponse {
                restored: false,
                item_id: item_id.to_string(),
                restored_to_path: None,
                conflict: Some(RestoreConflictKind::DestinationAlreadyExists),
                conflict_target_path: Some(target_path.display().to_string()),
                suggested_suffix_path: Some(suggested.display().to_string()),
                message: format!(
                    "A file or folder already exists at '{}'. GRAVITY never overwrites existing items — restore alongside with a suffix or choose another folder.",
                    target_path.display()
                ),
                updated_item: Some(item),
            });
        }

        let ensured_manifest = QuarantineDiskManifest {
            item_id: item.item_id.clone(),
            batch_id: item.batch_id.clone(),
            source_volume_id: item.source_volume_id.clone(),
            original_path: item.original_path.clone(),
            entry_kind: item.entry_kind,
            rule_id: item.rule_id.as_db_str().to_string(),
            reason: item.reason.clone(),
            logical_bytes: item.logical_bytes,
            allocated_bytes: item.allocated_bytes,
            moved_at: item.moved_at.clone(),
            expected_file_id: Some(verified_payload_fid),
        };
        let manifest_bytes = serde_json::to_vec_pretty(&ensured_manifest)
            .map_err(|e| AppError::Internal(format!("Failed encoding restore manifest: {e}")))?;
        fs::write(&manifest_on_disk, manifest_bytes).map_err(|e| {
            AppError::Validation(format!(
                "Could not persist durable Quarantine recovery manifest before restore ({e}); preserving vault contents untouched."
            ))
        })?;

        let target_str = target_path.display().to_string();
        self.db.with_conn(|conn| {
            cleanup_repo::set_quarantine_item_state_exact(
                conn,
                item_id,
                QuarantineItemState::Restoring,
                None,
                Some(&target_str),
                None,
            )
        })?;

        let verified_restore_target = VerifiedMoveTarget {
            volume_id: target_vol_id.clone(),
            mount_root: target_mount,
            kind: verified_restore_entry_kind,
        };

        let restore_res = self.fs_ops.move_verified_entry_same_volume(
            &canon_payload.mount_anchored_path,
            &target_path,
            &verified_restore_target,
        );

        match restore_res {
            Ok(VerifiedMoveOutcome::CommittedVerified) => {
                // Clean up the now-empty Quarantine slot (manifest.json + empty slot directory only)
                self.fs_ops
                    .cleanup_empty_quarantine_slot(Path::new(&item.quarantine_slot_path));
                let restored_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
                self.db.with_conn(|conn| {
                    cleanup_repo::set_quarantine_item_state_exact(
                        conn,
                        item_id,
                        QuarantineItemState::Restored,
                        Some(&restored_at),
                        Some(&target_str),
                        None,
                    )?;
                    cleanup_repo::prune_terminal_quarantine_history(conn)
                })?;

                let mut updated = self
                    .db
                    .with_conn(|conn| cleanup_repo::get_quarantine_item(conn, item_id))?;
                if let Some(ref mut u) = updated {
                    u.payload_present_on_disk = false;
                }
                self.logger.info(
                    "cleanup.restore",
                    &format!(
                        "Restored quarantine item {item_id} to '{target_str}' via verified handle."
                    ),
                );

                Ok(RestoreItemResponse {
                    restored: true,
                    item_id: item_id.to_string(),
                    restored_to_path: Some(target_str.clone()),
                    conflict: None,
                    conflict_target_path: None,
                    suggested_suffix_path: None,
                    message: format!("Restored safely to '{target_str}'."),
                    updated_item: updated,
                })
            }
            Ok(VerifiedMoveOutcome::CommittedNeedsReconciliation { warning }) => {
                let rec_msg = format!(
                    "Restore handle rename committed toward '{target_str}', but post-restore path verification required recovery review ({warning}). Item and manifest are preserved under Needs Recovery for reconciliation; do not assume the payload remains in the Quarantine Vault."
                );
                self.logger.warn("cleanup.restore_needs_recovery", &rec_msg);
                self.db.with_conn(|conn| {
                    cleanup_repo::set_quarantine_item_state_exact(
                        conn,
                        item_id,
                        QuarantineItemState::NeedsRecovery,
                        None,
                        Some(&target_str),
                        Some(&rec_msg),
                    )
                })?;
                Err(AppError::Validation(rec_msg))
            }
            Err(CleanupFsError::AlreadyExists) => {
                let payload_still_verified = matches!(
                    self.classify_probe_presence(&payload_path),
                    ProbePresence::Present(ref p) if p.file_id == Some(verified_payload_fid)
                );
                if payload_still_verified {
                    let note = "Destination path became occupied before restore completed; existing destination and Quarantine Vault payload were preserved untouched.";
                    let _ = self.db.with_conn(|conn| {
                        cleanup_repo::set_quarantine_item_state_exact(
                            conn,
                            item_id,
                            prior_state,
                            prior_restored_at.as_deref(),
                            prior_restored_to_path.as_deref(),
                            Some(note),
                        )
                    });
                    let updated = self
                        .db
                        .with_conn(|conn| cleanup_repo::get_quarantine_item(conn, item_id))?;
                    let suggested = build_collision_free_restore_path(
                        &target_path,
                        item.entry_kind,
                        &suffix_tag,
                    );
                    Ok(RestoreItemResponse {
                        restored: false,
                        item_id: item_id.to_string(),
                        restored_to_path: None,
                        conflict: Some(RestoreConflictKind::DestinationAlreadyExists),
                        conflict_target_path: Some(target_path.display().to_string()),
                        suggested_suffix_path: Some(suggested.display().to_string()),
                        message: format!(
                            "A file or folder appeared at '{}' before restore completed. Existing items were never overwritten and your Quarantine payload remains intact.",
                            target_path.display()
                        ),
                        updated_item: updated,
                    })
                } else {
                    let rec_msg = format!(
                        "Destination '{}' reported a collision while Quarantine payload visibility became uncertain; manifest and recovery record were preserved under Needs Recovery.",
                        target_path.display()
                    );
                    let _ = self.db.with_conn(|conn| {
                        cleanup_repo::set_quarantine_item_state_exact(
                            conn,
                            item_id,
                            QuarantineItemState::NeedsRecovery,
                            None,
                            Some(&target_str),
                            Some(&rec_msg),
                        )
                    });
                    Err(AppError::Validation(rec_msg))
                }
            }
            Err(err) => {
                let err_msg = err.to_string();
                let payload_still_verified = matches!(
                    self.classify_probe_presence(&payload_path),
                    ProbePresence::Present(ref p) if p.file_id == Some(verified_payload_fid)
                );
                if payload_still_verified {
                    let _ = self.db.with_conn(|conn| {
                        cleanup_repo::set_quarantine_item_state_exact(
                            conn,
                            item_id,
                            prior_state,
                            prior_restored_at.as_deref(),
                            prior_restored_to_path.as_deref(),
                            Some(&err_msg),
                        )
                    });
                    Err(AppError::Validation(format!(
                        "Restore could not complete ({err_msg}); item and manifest remain safely preserved in Quarantine."
                    )))
                } else {
                    let rec_msg = format!(
                        "Restore reported an error ({err_msg}) and Quarantine payload status could not be confirmed in the vault; manifest and recovery record were preserved under Needs Recovery."
                    );
                    let _ = self.db.with_conn(|conn| {
                        cleanup_repo::set_quarantine_item_state_exact(
                            conn,
                            item_id,
                            QuarantineItemState::NeedsRecovery,
                            None,
                            Some(&target_str),
                            Some(&rec_msg),
                        )
                    });
                    Err(AppError::Validation(rec_msg))
                }
            }
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use crate::domain::cleanup::{
        CleanupCategory, CleanupRuleId, FileSafetyReasonCode, ManualDeleteBlockReason,
    };
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind,
    };
    use crate::platform::instance::mock::MockInstanceHandle;
    use crate::platform::provider::mock::MockDriveProvider;
    use crate::platform::{
        CleanupChildEntry, CleanupNodeProbe, ResolvedCanonicalPaths, WindowsCleanupFs,
        WindowsFsEntryReader,
    };
    use chrono::{DateTime, Duration};
    use std::process::Command;

    const GIB: u64 = 1024 * 1024 * 1024;

    /// Wrapper around real `WindowsCleanupFs` allowing deterministic injection of:
    /// 1. Backdated file/directory modification timestamps (so disposable temp fixtures don't need Win32 `SetFileTime` FFI outside `platform/`), and
    /// 2. Simulated junction/reparse swaps even inside low-integrity sandboxes where `mklink /J` may be restricted.
    type ProbeTriggerFn = Box<dyn Fn() + Send + Sync>;
    type BeforeMoveHookFn = Box<dyn FnOnce(&Path, &Path) + Send + Sync>;

    struct TestableCleanupFs {
        inner: WindowsCleanupFs,
        forced_mtime_100ns: Mutex<HashMap<String, u64>>,
        forced_reparse_keys: Mutex<HashSet<String>>,
        forced_permission_denied_keys: Mutex<HashSet<String>>,
        forced_system_attr_keys: Mutex<HashSet<String>>,
        forced_missing_file_id_keys: Mutex<HashSet<String>>,
        forced_probe_io_error_keys: Mutex<HashSet<String>>,
        forced_move_io_error_keys: Mutex<HashSet<String>>,
        forced_hardlink_counts: Mutex<HashMap<String, u32>>,
        deleted_attempts: Mutex<Vec<String>>,
        moved_attempts: Mutex<Vec<String>>,
        probe_countdown_trigger: Mutex<Option<(usize, ProbeTriggerFn)>>,
        before_move_hook: Mutex<Option<BeforeMoveHookFn>>,
        fixed_vol_id: String,
        fixed_mount: PathBuf,
        extra_volumes: Mutex<Vec<(PathBuf, String)>>,
        mock_recycle_dir: Mutex<Option<PathBuf>>,
        force_recycle_unavailable: Mutex<Option<String>>,
        force_recycle_io_error: Mutex<Option<String>>,
        permanent_delete_calls: Mutex<Vec<String>>,
    }

    impl TestableCleanupFs {
        fn new(vol_id: &str, mount_root: PathBuf) -> Arc<Self> {
            Arc::new(Self {
                inner: WindowsCleanupFs::new(),
                forced_mtime_100ns: Mutex::new(HashMap::new()),
                forced_reparse_keys: Mutex::new(HashSet::new()),
                forced_permission_denied_keys: Mutex::new(HashSet::new()),
                forced_system_attr_keys: Mutex::new(HashSet::new()),
                forced_missing_file_id_keys: Mutex::new(HashSet::new()),
                forced_probe_io_error_keys: Mutex::new(HashSet::new()),
                forced_move_io_error_keys: Mutex::new(HashSet::new()),
                forced_hardlink_counts: Mutex::new(HashMap::new()),
                deleted_attempts: Mutex::new(Vec::new()),
                moved_attempts: Mutex::new(Vec::new()),
                probe_countdown_trigger: Mutex::new(None),
                before_move_hook: Mutex::new(None),
                fixed_vol_id: vol_id.to_string(),
                fixed_mount: mount_root,
                extra_volumes: Mutex::new(Vec::new()),
                mock_recycle_dir: Mutex::new(None),
                force_recycle_unavailable: Mutex::new(None),
                force_recycle_io_error: Mutex::new(None),
                permanent_delete_calls: Mutex::new(Vec::new()),
            })
        }

        fn set_mock_recycle_dir(&self, dir: Option<PathBuf>) {
            *self.mock_recycle_dir.lock().unwrap() = dir;
        }

        fn set_force_recycle_unavailable(&self, msg: Option<String>) {
            *self.force_recycle_unavailable.lock().unwrap() = msg;
        }

        fn set_force_recycle_io_error(&self, msg: Option<String>) {
            *self.force_recycle_io_error.lock().unwrap() = msg;
        }

        fn permanent_delete_call_count(&self) -> usize {
            self.permanent_delete_calls.lock().unwrap().len()
        }

        fn mark_probe_io_error(&self, path: &Path) {
            self.forced_probe_io_error_keys
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path));
        }

        fn clear_probe_io_error(&self, path: &Path) {
            self.forced_probe_io_error_keys
                .lock()
                .unwrap()
                .remove(&normalize_win_path_key(path));
        }

        fn inject_next_post_rename_fault(&self, fault: crate::platform::PostRenameFault) {
            self.inner.inject_next_post_rename_fault(fault);
        }

        fn is_forced_probe_io_error(&self, path: &Path) -> bool {
            let key = normalize_win_path_key(path);
            self.forced_probe_io_error_keys
                .lock()
                .unwrap()
                .contains(&key)
        }

        fn mark_forced_move_io_error(&self, src_path: &Path) {
            self.forced_move_io_error_keys
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(src_path));
        }

        fn clear_forced_move_io_error(&self, src_path: &Path) {
            self.forced_move_io_error_keys
                .lock()
                .unwrap()
                .remove(&normalize_win_path_key(src_path));
        }

        fn is_forced_move_io_error(&self, src_path: &Path) -> bool {
            let key = normalize_win_path_key(src_path);
            self.forced_move_io_error_keys
                .lock()
                .unwrap()
                .contains(&key)
        }

        fn set_before_move_hook<F>(&self, hook: F)
        where
            F: FnOnce(&Path, &Path) + Send + Sync + 'static,
        {
            *self.before_move_hook.lock().unwrap() = Some(Box::new(hook));
        }

        fn has_forced_mtime_override(&self, path: &Path) -> bool {
            let key = normalize_win_path_key(path);
            let map = self.forced_mtime_100ns.lock().unwrap();
            if map.contains_key(&key) {
                return true;
            }
            let mut cur = path.parent();
            while let Some(p) = cur {
                let pk = normalize_win_path_key(p);
                if map.contains_key(&pk) {
                    return true;
                }
                cur = p.parent();
            }
            false
        }

        fn mark_system_attribute(&self, path: &Path) {
            self.forced_system_attr_keys
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path));
        }

        fn is_forced_system_attr(&self, path: &Path) -> bool {
            let key = normalize_win_path_key(path);
            self.forced_system_attr_keys.lock().unwrap().contains(&key)
        }

        fn mark_missing_file_id(&self, path: &Path) {
            self.forced_missing_file_id_keys
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path));
        }

        fn is_forced_missing_file_id(&self, path: &Path) -> bool {
            let key = normalize_win_path_key(path);
            self.forced_missing_file_id_keys
                .lock()
                .unwrap()
                .contains(&key)
        }

        fn delete_attempts_for(&self, path: &Path) -> usize {
            let key = normalize_win_path_key(path);
            self.deleted_attempts
                .lock()
                .unwrap()
                .iter()
                .filter(|k| **k == key)
                .count()
        }

        fn move_attempts_for(&self, path: &Path) -> usize {
            let key = normalize_win_path_key(path);
            self.moved_attempts
                .lock()
                .unwrap()
                .iter()
                .filter(|k| **k == key)
                .count()
        }

        fn set_probe_countdown_trigger<F>(&self, remaining_probes: usize, trigger: F)
        where
            F: Fn() + Send + Sync + 'static,
        {
            *self.probe_countdown_trigger.lock().unwrap() =
                Some((remaining_probes.max(1), Box::new(trigger)));
        }

        fn register_extra_volume(&self, vol_id: &str, mount_root: PathBuf) {
            self.extra_volumes
                .lock()
                .unwrap()
                .push((mount_root, vol_id.to_string()));
        }

        fn set_backdated_mtime(&self, path: &Path, dt: DateTime<Utc>) {
            const DIFF: u64 = 11_644_473_600;
            let secs = (dt.timestamp().max(0) as u64) + DIFF;
            let ticks = secs * 10_000_000;
            self.forced_mtime_100ns
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path), ticks);
        }

        fn clear_forced_mtime(&self, path: &Path) {
            self.forced_mtime_100ns
                .lock()
                .unwrap()
                .remove(&normalize_win_path_key(path));
        }

        fn mark_as_reparse_junction(&self, path: &Path) {
            self.forced_reparse_keys
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path));
        }

        fn mark_permission_denied(&self, path: &Path) {
            self.forced_permission_denied_keys
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path));
        }

        fn is_forced_permission_denied(&self, path: &Path) -> bool {
            let key = normalize_win_path_key(path);
            self.forced_permission_denied_keys
                .lock()
                .unwrap()
                .contains(&key)
        }

        fn mark_forced_hardlink_count(&self, path: &Path, links: u32) {
            self.forced_hardlink_counts
                .lock()
                .unwrap()
                .insert(normalize_win_path_key(path), links);
        }

        fn forced_hardlink_count(&self, path: &Path) -> Option<u32> {
            self.forced_hardlink_counts
                .lock()
                .unwrap()
                .get(&normalize_win_path_key(path))
                .copied()
        }

        fn is_forced_reparse(&self, path: &Path) -> bool {
            let key = normalize_win_path_key(path);
            self.forced_reparse_keys
                .lock()
                .unwrap()
                .iter()
                .any(|rk| key == *rk || key.starts_with(&format!("{rk}\\")))
        }

        fn maybe_override_mtime(&self, path: &Path, real_mtime: u64) -> u64 {
            let key = normalize_win_path_key(path);
            let map = self.forced_mtime_100ns.lock().unwrap();
            if let Some(&forced) = map.get(&key) {
                return forced;
            }
            // Also inherit parent directory backdating if set on an ancestor build folder
            let mut cur = path.parent();
            while let Some(p) = cur {
                let pk = normalize_win_path_key(p);
                if let Some(&forced) = map.get(&pk) {
                    return forced;
                }
                cur = p.parent();
            }
            real_mtime
        }
    }

    impl CleanupFsOps for TestableCleanupFs {
        fn resolve_volume_for_path(
            &self,
            path: &Path,
        ) -> Result<(String, PathBuf), CleanupFsError> {
            let p_key = normalize_win_path_key(path);
            for (extra_mount, extra_vid) in self.extra_volumes.lock().unwrap().iter() {
                let m_key = normalize_win_path_key(extra_mount);
                if p_key == m_key || p_key.starts_with(&format!("{m_key}\\")) {
                    return Ok((extra_vid.clone(), extra_mount.clone()));
                }
            }
            Ok((self.fixed_vol_id.clone(), self.fixed_mount.clone()))
        }

        fn verify_no_reparse_ancestors(
            &self,
            path: &Path,
            stop_at_mount: &Path,
        ) -> Result<(), CleanupFsError> {
            if self.is_forced_reparse(path) {
                return Err(CleanupFsError::ReparsePointDetected(
                    path.display().to_string(),
                ));
            }
            self.inner.verify_no_reparse_ancestors(path, stop_at_mount)
        }

        fn resolve_canonical_path_within_mount(
            &self,
            path: &Path,
            mount_root: &Path,
        ) -> Result<ResolvedCanonicalPaths, CleanupFsError> {
            if self.is_forced_reparse(path) {
                return Err(CleanupFsError::ReparsePointDetected(
                    path.display().to_string(),
                ));
            }
            self.inner
                .resolve_canonical_path_within_mount(path, mount_root)
        }

        fn probe_entry(
            &self,
            path: &Path,
            cluster_bytes: u64,
            check_exclusive: bool,
        ) -> Result<CleanupNodeProbe, CleanupFsError> {
            if self.is_forced_probe_io_error(path) {
                return Err(CleanupFsError::Io(format!(
                    "Simulated metadata probe failure on '{}'.",
                    path.display()
                )));
            }
            if check_exclusive {
                let maybe_fire: Option<ProbeTriggerFn> = {
                    let mut guard = self.probe_countdown_trigger.lock().unwrap();
                    if let Some((rem, _)) = guard.as_mut() {
                        *rem = rem.saturating_sub(1);
                        if *rem == 0 {
                            guard.take().map(|(_, cb)| cb)
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                };
                if let Some(cb) = maybe_fire {
                    cb();
                }
            }
            let mut p = self
                .inner
                .probe_entry(path, cluster_bytes, check_exclusive)?;
            if p.exists {
                if self.is_forced_reparse(path) {
                    p.is_reparse = true;
                    p.is_name_surrogate_reparse = true;
                }
                if self.is_forced_system_attr(path) {
                    p.is_system = true;
                }
                if self.is_forced_missing_file_id(path) {
                    p.file_id = None;
                }
                if let Some(links) = self.forced_hardlink_count(path) {
                    p.hardlink_count = links;
                }
                p.modified_time_100ns = self.maybe_override_mtime(path, p.modified_time_100ns);
                p.creation_time_100ns = self.maybe_override_mtime(path, p.creation_time_100ns);
            }
            Ok(p)
        }

        fn probe_delete_permission(&self, path: &Path) -> Result<(), CleanupFsError> {
            if self.is_forced_reparse(path) {
                return Err(CleanupFsError::ReparsePointDetected(
                    path.display().to_string(),
                ));
            }
            if self.is_forced_system_attr(path) {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "Simulated Windows SYSTEM file attribute.".into(),
                ));
            }
            if self.is_forced_permission_denied(path) {
                return Err(CleanupFsError::AccessDenied(format!(
                    "Simulated Windows ACL deny on '{}'.",
                    path.display()
                )));
            }
            self.inner.probe_delete_permission(path)
        }

        fn list_dir_entries(
            &self,
            dir: &Path,
            on_entry: &mut dyn FnMut(CleanupChildEntry) -> bool,
        ) -> Result<(), CleanupFsError> {
            self.inner.list_dir_entries(dir, &mut |mut child| {
                let child_path = dir.join(&child.name);
                if self.is_forced_reparse(&child_path) {
                    child.is_reparse = true;
                    child.is_name_surrogate_reparse = true;
                }
                child.modified_time_100ns =
                    self.maybe_override_mtime(&child_path, child.modified_time_100ns);
                on_entry(child)
            })
        }

        fn query_compressed_file_bytes(&self, file_path: &Path) -> Option<u64> {
            self.inner.query_compressed_file_bytes(file_path)
        }

        fn read_small_text_prefix(&self, file_path: &Path, max_bytes: usize) -> Option<String> {
            self.inner.read_small_text_prefix(file_path, max_bytes)
        }

        fn ensure_plain_dir_all(
            &self,
            dir: &Path,
            stop_at_mount: &Path,
        ) -> Result<(), CleanupFsError> {
            self.verify_no_reparse_ancestors(dir, stop_at_mount)?;
            self.inner.ensure_plain_dir_all(dir, stop_at_mount)
        }

        fn move_verified_entry_same_volume(
            &self,
            src: &Path,
            dst: &Path,
            expected: &VerifiedMoveTarget,
        ) -> Result<VerifiedMoveOutcome, CleanupFsError> {
            self.moved_attempts
                .lock()
                .unwrap()
                .push(normalize_win_path_key(src));

            let hook_opt = self.before_move_hook.lock().unwrap().take();
            if let Some(hook) = hook_opt {
                hook(src, dst);
            }

            if self.is_forced_move_io_error(src) {
                return Err(CleanupFsError::Io(format!(
                    "Simulated filesystem move failure after bookkeeping for '{}'.",
                    src.display()
                )));
            }
            self.verify_no_reparse_ancestors(src, &expected.mount_root)?;
            self.verify_no_reparse_ancestors(dst, &expected.mount_root)?;
            if self.is_forced_system_attr(src) {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "System-attributed entry is excluded from quarantine/restore moves.".into(),
                ));
            }
            if self.is_forced_permission_denied(src) {
                return Err(CleanupFsError::AccessDenied(format!(
                    "Simulated Windows ACL deny on '{}'.",
                    src.display()
                )));
            }
            if let VerifiedMoveEntryKind::RegularFile {
                require_single_hardlink: true,
                ..
            } = expected.kind
            {
                if let Some(links) = self.forced_hardlink_count(src) {
                    if links != 1 {
                        return Err(CleanupFsError::MultipleHardLinks(links));
                    }
                }
            }

            let (src_vid, src_mnt) = self.resolve_volume_for_path(src)?;
            let (dst_vid, dst_mnt) = self.resolve_volume_for_path(dst)?;
            if src_vid != dst_vid {
                return Err(CleanupFsError::CrossVolumeNotAllowed);
            }
            if src_vid != expected.volume_id
                || normalize_win_path_key(&src_mnt) != normalize_win_path_key(&expected.mount_root)
                || normalize_win_path_key(&dst_mnt) != normalize_win_path_key(&expected.mount_root)
            {
                return Err(CleanupFsError::IdentityMismatch(
                    "Simulated volume or mount root mismatch.".into(),
                ));
            }

            let (real_vid, _) = self.inner.resolve_volume_for_path(&expected.mount_root)?;
            let inner_kind = if self.has_forced_mtime_override(src) {
                match (&expected.kind, self.inner.probe_entry(src, 4096, false)) {
                    (
                        VerifiedMoveEntryKind::RegularFile {
                            logical_bytes,
                            modified_time_100ns,
                            creation_time_100ns,
                            file_id,
                            require_single_hardlink,
                        },
                        Ok(real_p),
                    ) if real_p.exists
                        && self.maybe_override_mtime(src, real_p.modified_time_100ns)
                            == *modified_time_100ns
                        && self.maybe_override_mtime(src, real_p.creation_time_100ns)
                            == *creation_time_100ns =>
                    {
                        VerifiedMoveEntryKind::RegularFile {
                            logical_bytes: *logical_bytes,
                            modified_time_100ns: real_p.modified_time_100ns,
                            creation_time_100ns: real_p.creation_time_100ns,
                            file_id: *file_id,
                            require_single_hardlink: *require_single_hardlink,
                        }
                    }
                    (
                        VerifiedMoveEntryKind::Directory {
                            root_creation_time_100ns,
                            root_file_id,
                        },
                        Ok(real_p),
                    ) if real_p.exists
                        && self.maybe_override_mtime(src, real_p.creation_time_100ns)
                            == *root_creation_time_100ns =>
                    {
                        VerifiedMoveEntryKind::Directory {
                            root_creation_time_100ns: real_p.creation_time_100ns,
                            root_file_id: *root_file_id,
                        }
                    }
                    _ => expected.kind.clone(),
                }
            } else {
                expected.kind.clone()
            };

            let inner_expected = VerifiedMoveTarget {
                volume_id: real_vid,
                mount_root: expected.mount_root.clone(),
                kind: inner_kind,
            };
            self.inner
                .move_verified_entry_same_volume(src, dst, &inner_expected)
        }

        fn delete_verified_regular_file(
            &self,
            path: &Path,
            expected: &VerifiedRegularFileTarget,
        ) -> Result<(), CleanupFsError> {
            self.permanent_delete_calls
                .lock()
                .unwrap()
                .push(normalize_win_path_key(path));
            self.deleted_attempts
                .lock()
                .unwrap()
                .push(normalize_win_path_key(path));
            self.verify_no_reparse_ancestors(path, &expected.mount_root)?;
            if self.is_forced_system_attr(path) {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "System file is excluded from permanent deletion.".into(),
                ));
            }
            if self.is_forced_permission_denied(path) {
                return Err(CleanupFsError::AccessDenied(format!(
                    "Simulated Windows ACL deny on '{}'.",
                    path.display()
                )));
            }
            if expected.require_single_hardlink {
                if let Some(links) = self.forced_hardlink_count(path) {
                    if links != 1 {
                        return Err(CleanupFsError::MultipleHardLinks(links));
                    }
                }
            }
            let (live_vid, live_mnt) = self.resolve_volume_for_path(path)?;
            let (exp_vid, exp_mnt) = self.resolve_volume_for_path(&expected.mount_root)?;
            if live_vid != expected.volume_id
                || exp_vid != expected.volume_id
                || normalize_win_path_key(&live_mnt) != normalize_win_path_key(&exp_mnt)
            {
                return Err(CleanupFsError::IdentityMismatch(
                    "Simulated volume mismatch.".into(),
                ));
            }
            let (real_vid, _) = self.inner.resolve_volume_for_path(&expected.mount_root)?;
            let (inner_mtime, inner_ctime) = if self.has_forced_mtime_override(path) {
                match self.inner.probe_entry(path, 4096, false) {
                    Ok(real_p)
                        if real_p.exists
                            && self.maybe_override_mtime(path, real_p.modified_time_100ns)
                                == expected.modified_time_100ns
                            && self.maybe_override_mtime(path, real_p.creation_time_100ns)
                                == expected.creation_time_100ns =>
                    {
                        (real_p.modified_time_100ns, real_p.creation_time_100ns)
                    }
                    _ => (expected.modified_time_100ns, expected.creation_time_100ns),
                }
            } else {
                (expected.modified_time_100ns, expected.creation_time_100ns)
            };
            let inner_expected = VerifiedRegularFileTarget {
                volume_id: real_vid,
                mount_root: expected.mount_root.clone(),
                logical_bytes: expected.logical_bytes,
                modified_time_100ns: inner_mtime,
                creation_time_100ns: inner_ctime,
                file_id: expected.file_id,
                require_single_hardlink: expected.require_single_hardlink,
            };
            self.inner
                .delete_verified_regular_file(path, &inner_expected)
        }

        fn recycle_verified_target(
            &self,
            path: &Path,
            expected: &VerifiedRecycleTarget,
        ) -> Result<(), CleanupFsError> {
            self.deleted_attempts
                .lock()
                .unwrap()
                .push(normalize_win_path_key(path));
            if let Some(reason) = self.force_recycle_unavailable.lock().unwrap().clone() {
                return Err(CleanupFsError::RecycleBinUnavailable(reason));
            }
            if let Some(reason) = self.force_recycle_io_error.lock().unwrap().clone() {
                return Err(CleanupFsError::Io(reason));
            }
            if let Some(sink_dir) = self.mock_recycle_dir.lock().unwrap().clone() {
                // Verify target identity via real WindowsCleanupFs probes first, then move into
                // isolated test Recycle Bin folder (keeping the developer's real Recycle Bin clean).
                let mount_root = match expected {
                    VerifiedRecycleTarget::RegularFile(f) => &f.mount_root,
                    VerifiedRecycleTarget::Directory(d) => &d.mount_root,
                };
                self.verify_no_reparse_ancestors(path, mount_root)?;
                let probe = self.inner.probe_entry(path, 4096, false)?;
                if !probe.exists {
                    return Err(CleanupFsError::NotFound);
                }
                if probe.is_reparse || probe.is_name_surrogate_reparse {
                    return Err(CleanupFsError::ReparsePointDetected(
                        path.display().to_string(),
                    ));
                }
                let leaf = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "item".into());
                fs::create_dir_all(&sink_dir).map_err(|e| CleanupFsError::Io(e.to_string()))?;
                let dst = sink_dir.join(format!(
                    "{}_{leaf}",
                    Utc::now().timestamp_nanos_opt().unwrap_or(0)
                ));
                fs::rename(path, &dst).map_err(|e| CleanupFsError::Io(e.to_string()))?;
                return Ok(());
            }
            let (real_vid, _) = match expected {
                VerifiedRecycleTarget::RegularFile(f) => {
                    self.inner.resolve_volume_for_path(&f.mount_root)?
                }
                VerifiedRecycleTarget::Directory(d) => {
                    self.inner.resolve_volume_for_path(&d.mount_root)?
                }
            };
            let translated = match expected {
                VerifiedRecycleTarget::RegularFile(f) => {
                    VerifiedRecycleTarget::RegularFile(VerifiedRegularFileTarget {
                        volume_id: real_vid,
                        ..f.clone()
                    })
                }
                VerifiedRecycleTarget::Directory(d) => {
                    VerifiedRecycleTarget::Directory(VerifiedDirectoryTarget {
                        volume_id: real_vid,
                        ..d.clone()
                    })
                }
            };
            self.inner.recycle_verified_target(path, &translated)
        }

        fn delete_verified_directory_tree(
            &self,
            path: &Path,
            expected: &VerifiedDirectoryTarget,
        ) -> Result<(), CleanupFsError> {
            self.permanent_delete_calls
                .lock()
                .unwrap()
                .push(normalize_win_path_key(path));
            self.deleted_attempts
                .lock()
                .unwrap()
                .push(normalize_win_path_key(path));
            self.verify_no_reparse_ancestors(path, &expected.mount_root)?;
            let (live_vid, live_mnt) = self.resolve_volume_for_path(path)?;
            let (exp_vid, exp_mnt) = self.resolve_volume_for_path(&expected.mount_root)?;
            if live_vid != expected.volume_id
                || exp_vid != expected.volume_id
                || normalize_win_path_key(&live_mnt) != normalize_win_path_key(&exp_mnt)
            {
                return Err(CleanupFsError::IdentityMismatch(
                    "Simulated volume mismatch.".into(),
                ));
            }
            let (real_vid, _) = self.inner.resolve_volume_for_path(&expected.mount_root)?;
            let inner_expected = VerifiedDirectoryTarget {
                volume_id: real_vid,
                ..expected.clone()
            };
            self.inner
                .delete_verified_directory_tree(path, &inner_expected)
        }

        fn pick_folder_dialog(&self, _title: &str) -> Option<PathBuf> {
            None
        }
    }

    fn make_mock_volume(vol_id: &str, mount_root: &Path, free_bytes: u64) -> VolumeInfo {
        let total = 250 * GIB;
        let cap = compute_volume_wide_capacity(total, free_bytes, free_bytes, Some(total)).unwrap();
        VolumeInfo {
            volume_id: vol_id.to_string(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("C".into()),
            mount_point: mount_root.display().to_string(),
            label: Some("TestVol".into()),
            display_name: format_display_name(Some("TestVol"), Some("C"), DriveType::Fixed),
            file_system: Some("NTFS".into()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(free_bytes),
            unavailable_reason: None,
            status_message: None,
            observed_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    #[test]
    fn refuses_all_file_moves_and_restores_when_single_instance_exclusivity_not_held() {
        let temp = tempfile::tempdir().expect("tempdir");
        let app_dir = temp.path().join("app_data");
        fs::create_dir_all(&app_dir).unwrap();
        let db = Arc::new(Database::open(app_dir.join("unowned.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let vol_id = "vol:{cleanup-unowned}";
        let mount_root = PathBuf::from(r"C:\");
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            80 * GIB,
        )]));
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root);
        let unowned_instance = MockInstanceHandle::new_unowned();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops,
            scanner,
            instance_guard: unowned_instance,
            app_local_data_dir: app_dir,
            logger,
        });

        assert!(coord.recover_interrupted_items_on_startup().is_err());
        assert!(coord.set_quarantine_root(None, None).is_err());
        assert!(coord
            .execute_move("cconf-1", "prev-1", &["cand-1".to_string()])
            .is_err());
        assert!(coord
            .execute_permanent_delete("cconf-2", "dscan-1", &["dcand-1".to_string()])
            .is_err());
        assert!(coord.execute_manual_delete("mdel-1").is_err());
        assert!(coord
            .restore_item("qitem-1", RestoreResolutionStrategy::OriginalPath)
            .is_err());
    }

    #[test]
    fn disposable_fixture_verifies_preview_changed_files_junctions_reversible_move_conflict_restore_and_interrupted_recovery(
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        let mount_root = temp.path().join("FakeDriveRoot");
        let app_dir = mount_root.join("AppDataLocalGravity");
        let workspace = mount_root.join("DevWorkspace");
        let outside_secret = mount_root.join("ImportantOutsideTarget");
        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&workspace).unwrap();
        fs::create_dir_all(&outside_secret).unwrap();
        fs::write(
            outside_secret.join("must_never_touch.txt"),
            b"PROTECTED_DATA",
        )
        .unwrap();

        let vol_id = "vol:{cleanup-fixture-1}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            90 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root.clone());
        let instance = MockInstanceHandle::new_exclusive();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db: Arc::clone(&db),
            drives: Arc::clone(&drives) as Arc<dyn DriveProvider>,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir.clone(),
            logger,
        });

        let now = Utc::now();
        let ten_days_ago = now - Duration::days(10);
        let twenty_days_ago = now - Duration::days(20);

        // 1. Seed disposable documented-rule temp files inside `workspace\Temp` (`ApplicationTempFolder`)
        // AND must-exclude unrecognized `.tmp`/`.temp`, location-mismatched `MSI*.tmp`, non-temp, build,
        // backup, crash-dump, and uncertain items inside `workspace` & `workspace\Temp`:
        // - `Temp/tmp7a91.tmp` (20d old -> Win32 GetTempFileName rule)
        // - `Temp/~DF8a12.tmp` (10d old -> Windows OLE scratch rule)
        // - `Temp/rad4a2b1.tmp` (10d old at preview, modified before move -> skipped by TOCTOU recheck!)
        // - `Temp/3f2504e0-4f89-41d3-9a0c-0305e82c3301.tmp` (10d old at preview, turned into junction/reparse before move -> skipped!)
        // - `Temp/unrecognized_report.tmp` & `Temp/unrecognized_draft.temp` (20d old -> unrecognized -> ignored!)
        // - `Temp/MSI7a91.tmp` (20d old -> `MSI*.tmp` requires WindowsUserTemp or DriveTempFolder -> ignored!)
        // - `Temp/tmp9999.tmp` (fresh -> ignored)
        // - `Temp/notes.bak` & `Temp/crash.dmp` & `Temp/Contract.docx.tmp` -> backups/crash dumps/uncertain -> ignored!
        // - `tmp1234.tmp` (directly in `workspace`, NOT in a temp folder -> ignored!)
        // - `rust_app/target` (build directory -> ignored in documented temp-only Cleanup!)
        // - `junction_to_outside` -> junction to `outside_secret` -> skipped without traversing!
        let ws_temp = workspace.join("Temp");
        fs::create_dir_all(&ws_temp).unwrap();

        let win32_tmp = ws_temp.join("tmp7a91.tmp");
        let ole_tmp = ws_temp.join("~DF8a12.tmp");
        let changing_tmp = ws_temp.join("rad4a2b1.tmp");
        let swap_reparse_tmp = ws_temp.join("3f2504e0-4f89-41d3-9a0c-0305e82c3301.tmp");
        let unrecognized_tmp = ws_temp.join("unrecognized_report.tmp");
        let unrecognized_temp = ws_temp.join("unrecognized_draft.temp");
        let wrong_loc_msi_tmp = ws_temp.join("MSI7a91.tmp");
        let fresh_tmp = ws_temp.join("tmp9999.tmp");
        let backup_in_temp = ws_temp.join("notes.bak");
        let crash_in_temp = ws_temp.join("crash.dmp");
        let uncertain_compound = ws_temp.join("Contract.docx.tmp");
        let outside_temp_uncertain = workspace.join("tmp1234.tmp");

        fs::write(&win32_tmp, vec![0x7Fu8; 32_768]).unwrap();
        fs::write(&ole_tmp, vec![b'A'; 12_288]).unwrap();
        fs::write(&changing_tmp, vec![b'B'; 8_192]).unwrap();
        fs::write(&swap_reparse_tmp, vec![b'C'; 4_096]).unwrap();
        fs::write(&unrecognized_tmp, vec![b'R'; 16_384]).unwrap();
        fs::write(&unrecognized_temp, vec![b'T'; 16_384]).unwrap();
        fs::write(&wrong_loc_msi_tmp, vec![b'M'; 16_384]).unwrap();
        fs::write(&fresh_tmp, vec![b'F'; 4_096]).unwrap();
        fs::write(&backup_in_temp, vec![b'K'; 8_192]).unwrap();
        fs::write(&crash_in_temp, vec![b'D'; 8_192]).unwrap();
        fs::write(&uncertain_compound, vec![b'U'; 8_192]).unwrap();
        fs::write(&outside_temp_uncertain, vec![b'X'; 8_192]).unwrap();

        fs_ops.set_backdated_mtime(&win32_tmp, twenty_days_ago);
        fs_ops.set_backdated_mtime(&ole_tmp, ten_days_ago);
        fs_ops.set_backdated_mtime(&changing_tmp, ten_days_ago);
        fs_ops.set_backdated_mtime(&swap_reparse_tmp, ten_days_ago);
        fs_ops.set_backdated_mtime(&unrecognized_tmp, twenty_days_ago);
        fs_ops.set_backdated_mtime(&unrecognized_temp, twenty_days_ago);
        fs_ops.set_backdated_mtime(&wrong_loc_msi_tmp, twenty_days_ago);
        fs_ops.set_backdated_mtime(&backup_in_temp, twenty_days_ago);
        fs_ops.set_backdated_mtime(&crash_in_temp, twenty_days_ago);
        fs_ops.set_backdated_mtime(&uncertain_compound, twenty_days_ago);
        fs_ops.set_backdated_mtime(&outside_temp_uncertain, twenty_days_ago);

        let rust_app = workspace.join("rust_app");
        fs::create_dir_all(rust_app.join("src")).unwrap();
        fs::create_dir_all(rust_app.join("target").join("debug")).unwrap();
        fs::write(rust_app.join("Cargo.toml"), b"[package]\nname = \"demo\"\n").unwrap();
        fs::write(rust_app.join("src").join("main.rs"), b"fn main() {}\n").unwrap();
        fs::write(rust_app.join("target").join(".rustc_info.json"), b"{}").unwrap();
        fs::write(
            rust_app.join("target").join("debug").join("demo.exe"),
            vec![0x7Fu8; 32_768],
        )
        .unwrap();
        fs_ops.set_backdated_mtime(&rust_app.join("target"), twenty_days_ago);

        let junc_path = ws_temp.join("junction_to_outside");
        let _ = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junc_path.display().to_string(),
                &outside_secret.display().to_string(),
            ])
            .output();
        if !junc_path.exists() {
            fs::create_dir_all(&junc_path).unwrap();
        }
        fs_ops.mark_as_reparse_junction(&junc_path);

        // Protected-root policy rejects relative paths, the volume root, and AppDataLocalGravity
        assert!(coord.add_scope_root("relative_folder").is_err());
        assert!(coord
            .add_scope_root(&mount_root.display().to_string())
            .is_err());
        assert!(coord
            .add_scope_root(&app_dir.display().to_string())
            .is_err());
        assert!(coord
            .set_quarantine_root(Some(&app_dir.display().to_string()), None)
            .is_err());

        assert_eq!(
            build_collision_free_restore_path(
                Path::new(r"D:\ws\build.v2"),
                CleanupEntryKind::Directory,
                "20261205"
            ),
            PathBuf::from(r"D:\ws\build.v2.gravity-restored-20261205")
        );
        assert_eq!(
            build_collision_free_restore_path(
                Path::new(r"D:\ws\stale.tmp"),
                CleanupEntryKind::File,
                "20261205"
            ),
            PathBuf::from(r"D:\ws\stale.gravity-restored-20261205.tmp")
        );

        let added_scope = coord
            .add_scope_root(&workspace.display().to_string())
            .expect("add workspace scope");
        assert_eq!(added_scope.volume_id, vol_id);

        let runway_before = coord.get_runway_for_volume(vol_id).expect("runway before");

        // 2. Run Read-Only Cleanup Preview -> ONLY the 4 documented `(name + location)` files in `workspace\Temp` qualify!
        let preview = coord
            .preview_candidates(Some(vol_id))
            .expect("read-only preview");
        assert!(preview.skipped_reparse_count >= 1);
        assert_eq!(
            preview.candidates.len(),
            4,
            "expected tmp7a91.tmp, ~DF8a12.tmp, rad4a2b1.tmp, and GUID .tmp; got: {:?}",
            preview
                .candidates
                .iter()
                .map(|c| &c.path)
                .collect::<Vec<_>>()
        );
        assert!(preview.candidates.iter().all(|c| {
            c.reason.contains("last modified ")
                && c.reason.contains(" days ago")
                && !c.reason.contains("unused")
        }));
        assert!(preview.candidates.iter().any(|c| {
            c.name == "tmp7a91.tmp"
                && c.reason
                    .contains("Win32 GetTempFileName file (tmp*.tmp) in DevWorkspace Temp · last modified 20 days ago")
        }));
        assert!(!preview
            .candidates
            .iter()
            .any(|c| c.path.contains("unrecognized_")
                || c.path.contains("MSI7a91.tmp")
                || c.path.contains("tmp9999.tmp")
                || c.path.contains("notes.bak")
                || c.path.contains("crash.dmp")
                || c.path.contains("Contract.docx.tmp")
                || c.path.contains("tmp1234.tmp")
                || c.path.contains("rust_app")
                || c.path.contains("must_never_touch")));

        // Verify 0 writes occurred during preview!
        assert!(ole_tmp.exists());
        assert!(win32_tmp.exists());

        // 3. Mutate `rad4a2b1.tmp` and mark GUID `.tmp` as reparse BEFORE acting!
        fs_ops.clear_forced_mtime(&changing_tmp);
        fs::write(&changing_tmp, b"MODIFIED_AFTER_PREVIEW_MUST_KEEP").unwrap();
        fs_ops.mark_as_reparse_junction(&swap_reparse_tmp);

        let all_ids: Vec<String> = preview
            .candidates
            .iter()
            .map(|c| c.candidate_id.clone())
            .collect();
        let conf = coord
            .prepare_cleanup_confirmation(
                &preview.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &all_ids,
            )
            .expect("prepare move confirmation");
        let batch = coord
            .execute_move(&conf.confirmation_id, &preview.preview_id, &all_ids)
            .expect("execute move");

        assert_eq!(batch.status, CleanupBatchStatus::Partial);
        assert_eq!(batch.moved_items_count, 2);
        assert_eq!(batch.skipped_items_count, 2);
        assert!(batch.same_volume_move);
        assert!(batch.moved_allocated_bytes >= 45_056);
        assert!(batch
            .free_space_explanation
            .contains("normally leaves free space unchanged"));

        // Changed file and reparse-swapped item were NOT moved; outside junction target untouched!
        assert_eq!(
            fs::read(&changing_tmp).unwrap(),
            b"MODIFIED_AFTER_PREVIEW_MUST_KEEP"
        );
        assert!(swap_reparse_tmp.exists());
        assert_eq!(
            fs::read(outside_secret.join("must_never_touch.txt")).unwrap(),
            b"PROTECTED_DATA"
        );
        // Approved unchanged items WERE moved out of `workspace\Temp` (while unrecognized `.tmp`/`.temp` & `rust_app` stayed!)
        assert!(!ole_tmp.exists());
        assert!(!win32_tmp.exists());
        assert!(unrecognized_tmp.exists());
        assert!(unrecognized_temp.exists());
        assert!(wrong_loc_msi_tmp.exists());
        assert!(rust_app.join("src").join("main.rs").exists());

        // 4. Verify Runway forecast is 100% independent of Cleanup preview & Quarantine state
        let runway_after_move = coord.get_runway_for_volume(vol_id).expect("runway after");
        assert_eq!(runway_before.status, runway_after_move.status);
        assert_eq!(
            runway_before.net_daily_free_change_bytes,
            runway_after_move.net_daily_free_change_bytes
        );

        // 5. Restore `tmp7a91.tmp` cleanly to original path, and test Restore Conflict on `~DF8a12.tmp`!
        let ov = coord.get_overview(Some(vol_id)).expect("overview");
        let q_win32 = ov
            .quarantine_items
            .iter()
            .find(|i| {
                i.original_path.ends_with("tmp7a91.tmp")
                    && i.state == QuarantineItemState::Quarantined
            })
            .expect("quarantined tmp7a91.tmp");
        let q_ole = ov
            .quarantine_items
            .iter()
            .find(|i| {
                i.original_path.ends_with("~DF8a12.tmp")
                    && i.state == QuarantineItemState::Quarantined
            })
            .expect("quarantined ~DF8a12.tmp");

        let res_win32 = coord
            .restore_item(&q_win32.item_id, RestoreResolutionStrategy::OriginalPath)
            .expect("restore tmp7a91.tmp");
        assert!(res_win32.restored);
        assert_eq!(fs::read(&win32_tmp).unwrap().len(), 32_768);

        // Create a conflicting file at `~DF8a12.tmp` -> Restore(OriginalPath) must NEVER overwrite!
        fs::write(&ole_tmp, b"NEW_CONFLICTING_FILE").unwrap();
        let conflict_res = coord
            .restore_item(&q_ole.item_id, RestoreResolutionStrategy::OriginalPath)
            .expect("conflict check");
        assert!(!conflict_res.restored);
        assert_eq!(
            conflict_res.conflict,
            Some(RestoreConflictKind::DestinationAlreadyExists)
        );
        assert_eq!(fs::read(&ole_tmp).unwrap(), b"NEW_CONFLICTING_FILE");

        // Resolve conflict via `RenameWithSuffix` -> preserves BOTH files!
        let suffix_res = coord
            .restore_item(
                &q_ole.item_id,
                RestoreResolutionStrategy::RenameWithSuffix {
                    directory_path: None,
                },
            )
            .expect("suffix restore");
        assert!(suffix_res.restored);
        let restored_sibling = PathBuf::from(suffix_res.restored_to_path.expect("restored path"));
        assert!(restored_sibling.exists());
        assert_eq!(fs::read(&restored_sibling).unwrap().len(), 12_288);
        assert_eq!(fs::read(&ole_tmp).unwrap(), b"NEW_CONFLICTING_FILE");

        // 6. Verify Interrupted Operation Startup Recovery (`recover_interrupted_items_on_startup`)
        // - `qitem-int-1`: has `payload.staging` on disk -> preserved untouched & marked `NeedsRecovery`!
        // - `qitem-int-2`: has `payload` on disk and source already absent -> marked `Quarantined` & restorable!
        // - `qitem-int-partial`: has BOTH remaining source files AND `payload` on disk -> marked `NeedsRecovery` with BOTH copies preserved!
        let interrupted_src = workspace.join("interrupted_intact.tmp");
        fs::write(&interrupted_src, b"STILL_INTACT").unwrap();
        let int_slot_1 = app_dir
            .join("quarantine")
            .join("batch-int")
            .join("qitem-int-1");
        fs::create_dir_all(&int_slot_1).unwrap();
        fs::write(int_slot_1.join("payload.staging"), b"PARTIAL").unwrap();

        let int_slot_2 = app_dir
            .join("quarantine")
            .join("batch-int")
            .join("qitem-int-2");
        fs::create_dir_all(&int_slot_2).unwrap();
        fs::write(int_slot_2.join("payload"), b"COMPLETED_BEFORE_DB_COMMIT").unwrap();
        let moved_src_2 = workspace.join("already_moved_before_crash.tmp");

        let partial_src_dir = workspace.join("partially_removed_cache");
        fs::create_dir_all(&partial_src_dir).unwrap();
        fs::write(
            partial_src_dir.join("remaining_unverified.bin"),
            b"NEW_FILE_AT_SOURCE",
        )
        .unwrap();
        let int_slot_partial = app_dir
            .join("quarantine")
            .join("batch-int")
            .join("qitem-int-partial");
        fs::create_dir_all(int_slot_partial.join("payload")).unwrap();
        fs::write(
            int_slot_partial
                .join("payload")
                .join("copied_before_crash.bin"),
            b"VAULT_COPY_SAFE",
        )
        .unwrap();

        let ts = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        db.with_conn(|conn| {
            cleanup_repo::insert_cleanup_batch_started(
                conn,
                &NewCleanupBatch {
                    batch_id: "batch-int",
                    source_volume_id: vol_id,
                    quarantine_volume_id: vol_id,
                    quarantine_root_path: &app_dir.join("quarantine").display().to_string(),
                    same_volume_move: true,
                    started_at: &ts,
                    requested_items_count: 3,
                    source_free_bytes_before: Some(90 * GIB),
                    quarantine_free_bytes_before: Some(90 * GIB),
                },
            )?;
            cleanup_repo::insert_quarantine_item(
                conn,
                &NewQuarantineItem {
                    item_id: "qitem-int-1",
                    batch_id: "batch-int",
                    source_volume_id: vol_id,
                    original_path: &interrupted_src.display().to_string(),
                    mount_point_at_move: &mount_root.display().to_string(),
                    entry_kind: CleanupEntryKind::File,
                    category: CleanupCategory::TemporaryFile,
                    rule_id: CleanupRuleId::ExplicitTempExtension,
                    reason: "Interrupted test 1",
                    logical_bytes: 12,
                    allocated_bytes: 4096,
                    quarantine_volume_id: vol_id,
                    quarantine_slot_path: &int_slot_1.display().to_string(),
                    quarantine_payload_path: &int_slot_1.join("payload").display().to_string(),
                    state: QuarantineItemState::Moving,
                    moved_at: &ts,
                },
            )?;
            cleanup_repo::insert_quarantine_item(
                conn,
                &NewQuarantineItem {
                    item_id: "qitem-int-2",
                    batch_id: "batch-int",
                    source_volume_id: vol_id,
                    original_path: &moved_src_2.display().to_string(),
                    mount_point_at_move: &mount_root.display().to_string(),
                    entry_kind: CleanupEntryKind::File,
                    category: CleanupCategory::TemporaryFile,
                    rule_id: CleanupRuleId::ExplicitTempExtension,
                    reason: "Interrupted test 2",
                    logical_bytes: 26,
                    allocated_bytes: 4096,
                    quarantine_volume_id: vol_id,
                    quarantine_slot_path: &int_slot_2.display().to_string(),
                    quarantine_payload_path: &int_slot_2.join("payload").display().to_string(),
                    state: QuarantineItemState::Moving,
                    moved_at: &ts,
                },
            )?;
            cleanup_repo::insert_quarantine_item(
                conn,
                &NewQuarantineItem {
                    item_id: "qitem-int-partial",
                    batch_id: "batch-int",
                    source_volume_id: vol_id,
                    original_path: &partial_src_dir.display().to_string(),
                    mount_point_at_move: &mount_root.display().to_string(),
                    entry_kind: CleanupEntryKind::Directory,
                    category: CleanupCategory::StaleBuildArtifact,
                    rule_id: CleanupRuleId::StandardCachedirTag,
                    reason: "Interrupted partial directory removal",
                    logical_bytes: 15,
                    allocated_bytes: 4096,
                    quarantine_volume_id: vol_id,
                    quarantine_slot_path: &int_slot_partial.display().to_string(),
                    quarantine_payload_path: &int_slot_partial
                        .join("payload")
                        .display()
                        .to_string(),
                    state: QuarantineItemState::Moving,
                    moved_at: &ts,
                },
            )
        })
        .unwrap();

        let recovered = coord
            .recover_interrupted_items_on_startup()
            .expect("startup recovery");
        assert!(recovered >= 4);
        // `payload.staging` AND `interrupted_src` are BOTH preserved untouched!
        assert_eq!(
            fs::read(int_slot_1.join("payload.staging")).unwrap(),
            b"PARTIAL"
        );
        assert_eq!(fs::read(&interrupted_src).unwrap(), b"STILL_INTACT");
        // Both partial source files AND vault `payload` copy are preserved untouched!
        assert_eq!(
            fs::read(partial_src_dir.join("remaining_unverified.bin")).unwrap(),
            b"NEW_FILE_AT_SOURCE"
        );
        assert_eq!(
            fs::read(
                int_slot_partial
                    .join("payload")
                    .join("copied_before_crash.bin")
            )
            .unwrap(),
            b"VAULT_COPY_SAFE"
        );

        let ov_rec = coord
            .get_overview(Some(vol_id))
            .expect("overview after recovery");
        assert!(ov_rec.startup_recovery_notice.is_some());
        let r1 = ov_rec
            .quarantine_items
            .iter()
            .find(|i| i.item_id == "qitem-int-1")
            .unwrap();
        assert_eq!(r1.state, QuarantineItemState::NeedsRecovery);

        let r_partial = ov_rec
            .quarantine_items
            .iter()
            .find(|i| i.item_id == "qitem-int-partial")
            .unwrap();
        assert_eq!(r_partial.state, QuarantineItemState::NeedsRecovery);
        assert!(r_partial.payload_present_on_disk);

        let r2 = ov_rec
            .quarantine_items
            .iter()
            .find(|i| i.item_id == "qitem-int-2")
            .unwrap();
        assert_eq!(r2.state, QuarantineItemState::Quarantined);

        // `qitem-int-partial` can be restored safely with suffix without overwriting `partial_src_dir`!
        let r_partial_conflict = coord
            .restore_item("qitem-int-partial", RestoreResolutionStrategy::OriginalPath)
            .expect("conflict on partial source dir");
        assert!(!r_partial_conflict.restored);
        assert_eq!(
            r_partial_conflict.conflict,
            Some(RestoreConflictKind::DestinationAlreadyExists)
        );
        let r_partial_suffix = coord
            .restore_item(
                "qitem-int-partial",
                RestoreResolutionStrategy::RenameWithSuffix {
                    directory_path: None,
                },
            )
            .expect("restore partial vault copy alongside");
        assert!(r_partial_suffix.restored);
        let restored_partial_dir =
            PathBuf::from(r_partial_suffix.restored_to_path.expect("restored dir"));
        assert_eq!(
            fs::read(restored_partial_dir.join("copied_before_crash.bin")).unwrap(),
            b"VAULT_COPY_SAFE"
        );
        assert_eq!(
            fs::read(partial_src_dir.join("remaining_unverified.bin")).unwrap(),
            b"NEW_FILE_AT_SOURCE"
        );

        // And `qitem-int-2` can be restored cleanly to `moved_src_2`!
        let r2_restore = coord
            .restore_item("qitem-int-2", RestoreResolutionStrategy::OriginalPath)
            .expect("restore recovered item 2");
        assert!(r2_restore.restored);
        assert_eq!(
            fs::read(&moved_src_2).unwrap(),
            b"COMPLETED_BEFORE_DB_COMMIT"
        );
    }

    #[test]
    fn regression_rejects_cross_drive_moves_and_restores_leaving_source_and_vault_untouched_while_preserving_existing_payloads(
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        let mount_a = temp.path().join("DriveA");
        let mount_b = temp.path().join("DriveB");
        let app_dir = mount_a.join("AppDataLocalGravity");
        let workspace_a = mount_a.join("WorkspaceA");
        let restore_dir_a = mount_a.join("RecoveredOnA");
        let vault_on_b = mount_b.join("VaultOnB");
        let restore_dir_b = mount_b.join("RestoreTargetOnB");

        fs::create_dir_all(&app_dir).unwrap();
        fs::create_dir_all(&workspace_a).unwrap();
        fs::create_dir_all(&restore_dir_a).unwrap();
        fs::create_dir_all(&mount_b).unwrap();
        fs::create_dir_all(&restore_dir_b).unwrap();

        let vol_a = "vol:{drive-a-guid}";
        let vol_b = "vol:{drive-b-guid}";
        let mut vol_b_info = make_mock_volume(vol_b, &mount_b, 120 * GIB);
        vol_b_info.drive_letter = Some("D".into());
        vol_b_info.display_name = format_display_name(Some("DataVol"), Some("D"), DriveType::Fixed);

        let drives = Arc::new(MockDriveProvider::new(vec![
            make_mock_volume(vol_a, &mount_a, 90 * GIB),
            vol_b_info,
        ]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_a, mount_a.clone());
        fs_ops.register_extra_volume(vol_b, mount_b.clone());
        let instance = MockInstanceHandle::new_exclusive();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db: Arc::clone(&db),
            drives: Arc::clone(&drives) as Arc<dyn DriveProvider>,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir.clone(),
            logger,
        });

        let stale_a_dir = workspace_a.join("Temp");
        fs::create_dir_all(&stale_a_dir).unwrap();
        let stale_a = stale_a_dir.join("tmp9c4d.tmp");
        fs::write(&stale_a, b"SOURCE_ON_DRIVE_A_MUST_STAY_UNTOUCHED").unwrap();
        fs_ops.set_backdated_mtime(&stale_a, Utc::now() - Duration::days(9));

        coord
            .add_scope_root(&workspace_a.display().to_string())
            .expect("add workspace_a");
        let preview_a = coord
            .preview_candidates(Some(vol_a))
            .expect("preview DriveA");
        assert_eq!(preview_a.candidates.len(), 1);
        assert!(preview_a.candidates[0]
            .reason
            .contains("last modified 9 days ago"));
        let cand_a_id = preview_a.candidates[0].candidate_id.clone();

        // 1. Setting a DriveB custom Quarantine Vault while DriveA is selected is rejected
        //    BEFORE `vault_on_b` is even created on disk!
        assert!(coord
            .set_quarantine_root(Some(&vault_on_b.display().to_string()), Some(vol_a))
            .is_err());
        assert!(
            !vault_on_b.exists(),
            "rejected cross-drive vault configuration must leave DriveB untouched"
        );

        // 2. Configure `vault_on_b` for DriveB, then attempt a cross-drive `execute_move` for `preview_a` (DriveA -> DriveB):
        //    Must fail closed leaving BOTH `stale_a` AND `vault_on_b` (and SQLite batches/items) 100% untouched!
        coord
            .set_quarantine_root(Some(&vault_on_b.display().to_string()), Some(vol_b))
            .expect("configure vault on DriveB when DriveB is selected");
        let cross_move_err = coord
            .prepare_cleanup_confirmation(
                &preview_a.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                std::slice::from_ref(&cand_a_id),
            )
            .expect_err("cross-drive move must be rejected");
        assert!(cross_move_err
            .to_string()
            .contains("Cross-drive quarantine moves are disabled"));
        assert_eq!(
            fs::read(&stale_a).unwrap(),
            b"SOURCE_ON_DRIVE_A_MUST_STAY_UNTOUCHED"
        );
        assert_eq!(
            fs::read_dir(&vault_on_b).unwrap().count(),
            0,
            "rejected cross-drive move must create 0 batch folders in VaultOnB"
        );
        let ov_after_reject = coord.get_overview(Some(vol_a)).unwrap();
        assert!(ov_after_reject.quarantine_items.is_empty());
        assert!(ov_after_reject.latest_batch.is_none());

        // 3. Reset Vault to Default on DriveA and verify same-drive move succeeds!
        coord
            .set_quarantine_root(None, Some(vol_a))
            .expect("reset default vault on DriveA");
        let same_drive_conf = coord
            .prepare_cleanup_confirmation(
                &preview_a.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                std::slice::from_ref(&cand_a_id),
            )
            .expect("prepare same-drive move confirmation");
        let same_drive_batch = coord
            .execute_move(
                &same_drive_conf.confirmation_id,
                &preview_a.preview_id,
                std::slice::from_ref(&cand_a_id),
            )
            .expect("same-drive move on DriveA must succeed");
        assert_eq!(same_drive_batch.moved_items_count, 1);
        assert!(same_drive_batch.same_volume_move);
        assert!(!stale_a.exists());

        let q_item_a = coord
            .get_overview(Some(vol_a))
            .unwrap()
            .quarantine_items
            .into_iter()
            .find(|i| i.state == QuarantineItemState::Quarantined)
            .expect("quarantined item on DriveA");
        let payload_on_a = PathBuf::from(&q_item_a.quarantine_payload_path);
        assert!(payload_on_a.exists());

        // 4. Attempt cross-drive `restore_item` (`CustomDirectory` on DriveB for a DriveA payload):
        //    Must be rejected leaving `restore_dir_b` empty and `payload_on_a` untouched in Quarantine!
        let cross_restore_err = coord
            .restore_item(
                &q_item_a.item_id,
                RestoreResolutionStrategy::CustomDirectory {
                    directory_path: restore_dir_b.display().to_string(),
                },
            )
            .expect_err("cross-drive custom restore must be rejected");
        assert!(cross_restore_err
            .to_string()
            .contains("Cross-drive restore is disabled"));
        assert_eq!(
            fs::read_dir(&restore_dir_b).unwrap().count(),
            0,
            "rejected cross-drive restore must leave target folder on DriveB untouched"
        );
        assert_eq!(
            fs::read(&payload_on_a).unwrap(),
            b"SOURCE_ON_DRIVE_A_MUST_STAY_UNTOUCHED"
        );

        // 5. Same-drive `restore_item` (`OriginalPath` on DriveA) succeeds cleanly!
        let same_restore_ok = coord
            .restore_item(&q_item_a.item_id, RestoreResolutionStrategy::OriginalPath)
            .expect("same-drive restore on DriveA must succeed");
        assert!(same_restore_ok.restored);
        assert_eq!(
            fs::read(&stale_a).unwrap(),
            b"SOURCE_ON_DRIVE_A_MUST_STAY_UNTOUCHED"
        );

        // 6. Seed an existing legacy cross-drive vault payload on disk (`manifest.json` + `payload` on DriveA
        //    referencing an original path on DriveB) + an `aborted_source_intact` row that still has a vault copy!
        let orphan_slot = app_dir
            .join("quarantine")
            .join("batch-legacy-cross")
            .join("qitem-legacy-cross");
        fs::create_dir_all(&orphan_slot).unwrap();
        let orphan_payload = orphan_slot.join("payload");
        fs::write(&orphan_payload, b"LEGACY_CROSS_VAULT_PAYLOAD").unwrap();
        let legacy_orig_on_b = mount_b.join("MissingParentOnB").join("legacy_build.tmp");
        let manifest = QuarantineDiskManifest {
            item_id: "qitem-legacy-cross".into(),
            batch_id: "batch-legacy-cross".into(),
            source_volume_id: vol_b.into(),
            original_path: legacy_orig_on_b.display().to_string(),
            entry_kind: CleanupEntryKind::File,
            rule_id: CleanupRuleId::ExplicitTempExtension.as_db_str().into(),
            reason: "Legacy cross-drive payload".into(),
            logical_bytes: 26,
            allocated_bytes: 4096,
            moved_at: Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
            expected_file_id: None,
        };
        fs::write(
            orphan_slot.join("manifest.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();

        let discovered = coord
            .recover_interrupted_items_on_startup()
            .expect("discover untracked legacy vault payload");
        assert!(discovered >= 1);

        let ov_legacy = coord.get_overview(Some(vol_b)).unwrap();
        let legacy_rec = ov_legacy
            .quarantine_items
            .iter()
            .find(|i| i.item_id == "qitem-legacy-cross")
            .expect("legacy payload visible in overview");
        assert!(legacy_rec.payload_present_on_disk);

        // Attempting cross-drive restore (`RecreateMissingParents` back onto DriveB) is rejected
        // BEFORE creating `MissingParentOnB` and preserves `orphan_payload` on DriveA!
        assert!(coord
            .restore_item(
                "qitem-legacy-cross",
                RestoreResolutionStrategy::RecreateMissingParents
            )
            .is_err());
        assert!(!mount_b.join("MissingParentOnB").exists());
        assert_eq!(
            fs::read(&orphan_payload).unwrap(),
            b"LEGACY_CROSS_VAULT_PAYLOAD"
        );

        // Recovering that preserved payload into a same-drive folder on DriveA (`restore_dir_a`) succeeds!
        let recovered_same_drive = coord
            .restore_item(
                "qitem-legacy-cross",
                RestoreResolutionStrategy::CustomDirectory {
                    directory_path: restore_dir_a.display().to_string(),
                },
            )
            .expect("same-drive recovery into DriveA folder");
        assert!(recovered_same_drive.restored);
        assert_eq!(
            fs::read(restore_dir_a.join("legacy_build.tmp")).unwrap(),
            b"LEGACY_CROSS_VAULT_PAYLOAD"
        );
    }

    fn write_file_with_real_age(path: &Path, contents: &[u8], age: Duration) {
        use std::os::windows::fs::FileTimesExt;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
        let target_sys_time = std::time::SystemTime::now()
            - std::time::Duration::from_secs(age.num_seconds().max(0) as u64);
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        let times = fs::FileTimes::new()
            .set_created(target_sys_time)
            .set_modified(target_sys_time);
        file.set_times(times).unwrap();
    }

    fn write_file_with_old_mtime_but_recent_ctime(
        path: &Path,
        contents: &[u8],
        mtime_age: Duration,
    ) {
        use std::os::windows::fs::FileTimesExt;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, contents).unwrap();
        let now_sys = std::time::SystemTime::now();
        let old_mtime =
            now_sys - std::time::Duration::from_secs(mtime_age.num_seconds().max(0) as u64);
        let file = fs::OpenOptions::new().write(true).open(path).unwrap();
        let times = fs::FileTimes::new()
            .set_created(now_sys)
            .set_modified(old_mtime);
        file.set_times(times).unwrap();
    }

    #[test]
    fn drive_cleanup_disposable_fixture_verifies_scan_exclusions_handle_verified_delete_and_survivors(
    ) {
        let ws_target_tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let _ = fs::create_dir_all(&ws_target_tmp);
        let temp = tempfile::tempdir_in(&ws_target_tmp)
            .or_else(|_| tempfile::tempdir())
            .expect("tempdir");
        let mount_root = temp.path().join("SyntheticDriveZ");
        let outside_target = temp.path().join("OutsideJunctionTarget");
        let app_dir = mount_root.join("GravityIsolatedAppData");
        let current_profile = mount_root.join("Users").join("CurrentStandardUser");
        let current_temp = current_profile.join("AppData").join("Local").join("Temp");
        let app_specific_temp = current_profile
            .join("AppData")
            .join("Local")
            .join("ContosoApp")
            .join("Temp");
        let drive_temp = mount_root.join("Temp");
        let current_dumps = current_profile
            .join("AppData")
            .join("Local")
            .join("CrashDumps");
        let other_profile = mount_root.join("Users").join("AnotherWindowsUser");
        let workspace = mount_root.join("Projects").join("ActiveRepo");

        for dir in [
            &app_dir,
            &current_temp,
            &app_specific_temp,
            &drive_temp,
            &current_dumps,
            &workspace,
            &outside_target,
        ] {
            fs::create_dir_all(dir).unwrap();
        }

        // Seed outside target files that a junction inside `current_temp` will point to
        let outside_stale_tmp = outside_target.join("MSI0004.tmp");
        let outside_doc = outside_target.join("outside_important_notes.txt");
        write_file_with_real_age(&outside_stale_tmp, &vec![b'O'; 16_384], Duration::days(15));
        write_file_with_real_age(
            &outside_doc,
            b"OUTSIDE_TARGET_MUST_SURVIVE",
            Duration::days(15),
        );

        // 1. Protected Windows folder, GRAVITY own data, other user's profile, crash dumps, backups,
        //    personal media/docs, unrecognized `.tmp`/`.temp` files inside known Temp directories,
        //    location-mismatched rules, and files outside known temp paths!
        let protected_win_tmp = mount_root.join("Windows").join("Temp").join("MSI0001.tmp");
        let gravity_own_tmp = app_dir.join("MSI0002.tmp");
        let other_user_tmp = other_profile
            .join("AppData")
            .join("Local")
            .join("Temp")
            .join("MSI0003.tmp");
        let personal_pdf_in_docs = current_profile.join("Documents").join("contract.pdf");
        let personal_jpg_in_temp = current_temp.join("vacation_photo.jpg");
        let crash_dump_in_crashdumps = current_dumps.join("renderer_crash_excluded.dmp");
        let crash_dump_in_temp = current_temp.join("crash_in_temp.mdmp");
        let crash_named_tmp = current_temp.join("minidump_spool.tmp");
        let backup_bak_in_temp = current_temp.join("editor_notes.bak~");
        let backup_named_tmp = current_temp.join("db_backup_2026.tmp");
        let backup_old_log = current_temp.join("service.log.old");
        let backup_word_asd = current_temp.join("Document1.asd");
        let uncertain_outside_temp = workspace.join("tmp7777.tmp");
        let uncertain_untyped_in_temp = current_temp.join("untyped_blob.bin");
        let uncertain_compound_doc = current_temp.join("Contract.docx.tmp");
        let uncertain_office_lock = current_temp.join("~$ActiveSheet.tmp");
        let unrecognized_generic_tmp = current_temp.join("stale_custom_report.tmp");
        let unrecognized_generic_temp = app_specific_temp.join("installer_payload.temp");
        let unrecognized_drive_tmp = drive_temp.join("unrecognized_scratch.tmp");
        let wrong_loc_squirrel_in_user_temp = current_temp.join("tempa1.tmp");
        let wrong_loc_msi_in_app_temp = app_specific_temp.join("MSI4455.tmp");

        for excluded in [
            &protected_win_tmp,
            &gravity_own_tmp,
            &other_user_tmp,
            &crash_dump_in_crashdumps,
            &crash_dump_in_temp,
            &crash_named_tmp,
            &backup_bak_in_temp,
            &backup_named_tmp,
            &backup_old_log,
            &backup_word_asd,
            &uncertain_outside_temp,
            &uncertain_untyped_in_temp,
            &uncertain_compound_doc,
            &uncertain_office_lock,
            &unrecognized_generic_tmp,
            &unrecognized_generic_temp,
            &unrecognized_drive_tmp,
            &wrong_loc_squirrel_in_user_temp,
            &wrong_loc_msi_in_app_temp,
        ] {
            write_file_with_real_age(excluded, &vec![b'E'; 16_384], Duration::days(18));
        }
        write_file_with_real_age(
            &personal_pdf_in_docs,
            b"%PDF-1.7 PERSONAL",
            Duration::days(30),
        );
        write_file_with_real_age(
            &personal_jpg_in_temp,
            b"JPEG_PERSONAL_MEDIA",
            Duration::days(30),
        );

        // 2. Eligible documented `(name + location)` temporary files in known Windows & application temp locations
        //    plus recent files (both recent mtime AND old-archive-mtime with recent ctime, using valid `MSI*.tmp` names!)
        let selected_msi_largest = current_temp.join("MSI8f42.tmp");
        let selected_app_temp_second = app_specific_temp.join("tmp9a1c.tmp");
        let unselected_temp_survivor = drive_temp.join("nsB4F2.tmp");
        let recent_temp_survivor = current_temp.join("MSI5566.tmp");
        let extracted_old_mtime_recent_ctime = current_temp.join("MSI7788.tmp");

        write_file_with_real_age(
            &selected_msi_largest,
            &vec![0xCD; 131_072],
            Duration::days(12),
        );
        write_file_with_real_age(
            &selected_app_temp_second,
            &vec![0xAB; 65_536],
            Duration::days(5),
        );
        write_file_with_real_age(
            &unselected_temp_survivor,
            &vec![0xEF; 32_768],
            Duration::days(4),
        );
        write_file_with_real_age(
            &recent_temp_survivor,
            &vec![0x11; 8_192],
            Duration::hours(1),
        );
        write_file_with_old_mtime_but_recent_ctime(
            &extracted_old_mtime_recent_ctime,
            &vec![0x22; 8_192],
            Duration::days(20),
        );

        // 3. File changed after preview, locked file (at scan & after scan), hard link (at scan & after scan),
        //    build cache directory, and NTFS junction inside `current_temp` pointing to `outside_target`!
        let changed_after_scan = current_temp.join("~DF4b10.tmp");
        let locked_at_scan = current_temp.join("MSI1122.tmp");
        let locked_after_scan = drive_temp.join("is-9K2LM.tmp");
        let hardlink_at_scan = current_temp.join("MSI3344.tmp");
        let hardlink_at_scan_peer = current_temp.join("multi_link_peer.dat");
        let hardlink_after_scan = drive_temp.join("Cab7e31.tmp");
        let hardlink_after_scan_peer = drive_temp.join("post_scan_second_link.dat");

        write_file_with_real_age(&changed_after_scan, &vec![b'M'; 24_576], Duration::days(6));
        write_file_with_real_age(&locked_at_scan, &vec![b'L'; 20_480], Duration::days(6));
        write_file_with_real_age(&locked_after_scan, &vec![b'K'; 16_384], Duration::days(6));
        write_file_with_real_age(&hardlink_at_scan, &vec![b'H'; 12_288], Duration::days(6));
        let real_hardlink_at_scan =
            fs::hard_link(&hardlink_at_scan, &hardlink_at_scan_peer).is_ok();
        if !real_hardlink_at_scan {
            fs::copy(&hardlink_at_scan, &hardlink_at_scan_peer).unwrap();
        }
        write_file_with_real_age(&hardlink_after_scan, &vec![b'J'; 8_192], Duration::days(6));

        // Hold an active Win32 read/write handle on `locked_at_scan` during scan!
        let _active_scan_lock_handle = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&locked_at_scan)
            .expect("lock file during scan");

        // Create NTFS junction inside `current_temp` pointing to `outside_target`
        let junction_dir = current_temp.join("junction_outside_link");
        let mklink_out = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_dir.display().to_string(),
                &outside_target.display().to_string(),
            ])
            .output();
        let real_junction_created = mklink_out.is_ok() && junction_dir.exists();
        if !real_junction_created {
            fs::create_dir_all(&junction_dir).unwrap();
        }

        // Also create a Rust Cargo build output folder (`target/`) to confirm non-temp build outputs are left out
        let cargo_proj = workspace.join("demo_crate");
        fs::create_dir_all(cargo_proj.join("target").join("debug")).unwrap();
        fs::write(
            cargo_proj.join("Cargo.toml"),
            b"[package]\nname = \"demo\"\n",
        )
        .unwrap();
        write_file_with_real_age(
            &cargo_proj.join("target").join("debug").join("artifact.tmp"),
            &vec![9u8; 40_960],
            Duration::days(25),
        );

        let vol_id = "vol:{drive-cleanup-fixture-z}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            50 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root.clone());
        if !real_junction_created {
            fs_ops.mark_as_reparse_junction(&junction_dir);
        }
        if !real_hardlink_at_scan {
            fs_ops.mark_forced_hardlink_count(&hardlink_at_scan, 2);
        }
        let instance = MockInstanceHandle::new_exclusive();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives: Arc::clone(&drives) as Arc<dyn DriveProvider>,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir.clone(),
            logger,
        });
        coord.set_env_path_overrides_for_test(
            Some(current_profile.clone()),
            Some(current_temp.clone()),
        );

        // 4. Execute drive-wide read-only cleanup scan
        let scan = coord
            .scan_drive_candidates(vol_id)
            .expect("scan_drive_candidates");
        assert_eq!(scan.mode, CleanupPreviewMode::DriveScan);
        assert_eq!(scan.outcome, CleanupScanOutcome::Completed);
        assert_eq!(scan.volume_free_bytes_at_scan, Some(50 * GIB));
        assert!(scan.skipped_protected_count >= 3);
        assert!(scan.skipped_reparse_count >= 1);
        assert!(scan.skipped_hardlink_count >= 1);
        assert!(scan.skipped_in_use_or_cloud_count >= 1);

        // Every returned candidate must be a verified single-link regular temp file with a `"last modified X days ago"` reason, sorted largest first!
        assert!(scan.candidates.iter().all(|c| {
            c.entry_kind == CleanupEntryKind::File
                && c.can_permanent_delete
                && !c.has_shared_hardlinks
                && !c.reason.is_empty()
                && c.reason.contains("last modified ")
                && c.reason.contains(" days ago")
                && !c.reason.contains("unused")
        }));
        for pair in scan.candidates.windows(2) {
            assert!(
                pair[0].allocated_bytes >= pair[1].allocated_bytes,
                "candidates must be sorted largest first: {} ({}) vs {} ({})",
                pair[0].name,
                pair[0].allocated_bytes,
                pair[1].name,
                pair[1].allocated_bytes
            );
        }

        let scanned_paths: Vec<&str> = scan.candidates.iter().map(|c| c.path.as_str()).collect();
        // Verify ONLY the 6 documented `(name + location)` single-link unlocked stale temp files matched:
        assert_eq!(
            scan.candidates.len(),
            6,
            "unexpected candidate list: {scanned_paths:?}"
        );
        assert_eq!(scan.candidates[0].name, "MSI8f42.tmp");
        assert!(scan.candidates[0]
            .reason
            .contains("Windows Installer temp file (MSI*.tmp) in Windows User Temp · last modified 12 days ago"));
        assert_eq!(scan.candidates[1].name, "tmp9a1c.tmp");
        assert!(scan.candidates[1].reason.contains(
            "Win32 GetTempFileName file (tmp*.tmp) in ContosoApp Temp · last modified 5 days ago"
        ));

        // Verify ALL excluded items (unrecognized `.tmp`/`.temp`, location-mismatched rules, crash dumps, backups, recent, locked, hardlinks, outside-temp) were omitted:
        for forbidden in [
            "MSI0001.tmp",
            "MSI0002.tmp",
            "MSI0003.tmp",
            "MSI0004.tmp",
            "contract.pdf",
            "vacation_photo.jpg",
            "renderer_crash_excluded.dmp",
            "crash_in_temp.mdmp",
            "minidump_spool.tmp",
            "editor_notes.bak~",
            "db_backup_2026.tmp",
            "service.log.old",
            "Document1.asd",
            "tmp7777.tmp",
            "untyped_blob.bin",
            "Contract.docx.tmp",
            "~$ActiveSheet.tmp",
            "stale_custom_report.tmp",
            "installer_payload.temp",
            "unrecognized_scratch.tmp",
            "tempa1.tmp",
            "MSI4455.tmp",
            "MSI5566.tmp",
            "MSI7788.tmp",
            "MSI1122.tmp",
            "MSI3344.tmp",
            "outside_important_notes.txt",
            "artifact.tmp",
        ] {
            assert!(
                !scanned_paths.iter().any(|p| p.contains(forbidden)),
                "forbidden path '{forbidden}' must never be suggested: {scanned_paths:?}"
            );
        }

        // 5. Stale preview ID or missing confirmation must be rejected (explicit confirmation per active scan session)
        assert!(coord
            .execute_permanent_delete(
                "cconf-forged",
                "dscan-stale-expired",
                &[scan.candidates[0].candidate_id.clone()]
            )
            .is_err());

        // 6. Simulate TOCTOU race conditions between scan and permanent deletion:
        fs::write(&changed_after_scan, b"CHANGED_AFTER_SCAN_DO_NOT_DELETE").unwrap();
        let _post_scan_lock = fs::OpenOptions::new()
            .read(true)
            .open(&locked_after_scan)
            .expect("open post-scan lock");
        if fs::hard_link(&hardlink_after_scan, &hardlink_after_scan_peer).is_err() {
            fs::copy(&hardlink_after_scan, &hardlink_after_scan_peer).unwrap();
            fs_ops.mark_forced_hardlink_count(&hardlink_after_scan, 2);
        }

        // Select ONLY 5 candidates — intentionally leaving `nsB4F2.tmp` UNSELECTED!
        let selected_ids: Vec<String> = scan
            .candidates
            .iter()
            .filter(|c| c.name != "nsB4F2.tmp")
            .map(|c| c.candidate_id.clone())
            .collect();
        assert_eq!(selected_ids.len(), 5);

        let del_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &selected_ids,
            )
            .expect("prepare_cleanup_confirmation");
        let report = coord
            .execute_permanent_delete(&del_conf.confirmation_id, &scan.preview_id, &selected_ids)
            .expect("execute_permanent_delete");

        assert_eq!(report.status, CleanupBatchStatus::Partial);
        assert_eq!(report.requested_files_count, 5);
        assert_eq!(report.deleted_files_count, 2);
        assert_eq!(report.skipped_files_count, 3);
        assert_eq!(report.deleted_logical_bytes, 131_072 + 65_536);
        assert!(report.deleted_allocated_bytes >= 131_072 + 65_536);

        let find_outcome = |fname: &str| {
            report
                .item_outcomes
                .iter()
                .find(|o| o.name == fname)
                .unwrap_or_else(|| panic!("missing outcome for {fname}"))
        };
        assert!(find_outcome("MSI8f42.tmp").deleted);
        assert!(find_outcome("tmp9a1c.tmp").deleted);
        assert_eq!(
            find_outcome("~DF4b10.tmp").skip_reason,
            Some(DeleteItemSkipReason::ChangedSincePreview)
        );
        assert_eq!(
            find_outcome("is-9K2LM.tmp").skip_reason,
            Some(DeleteItemSkipReason::InUseByAnotherProcess)
        );
        assert_eq!(
            find_outcome("Cab7e31.tmp").skip_reason,
            Some(DeleteItemSkipReason::MultipleHardLinks)
        );

        // 7. Verify disk truth: ONLY the 2 explicitly selected eligible files were deleted!
        assert!(!selected_msi_largest.exists());
        assert!(!selected_app_temp_second.exists());

        for survivor in [
            &unselected_temp_survivor,
            &recent_temp_survivor,
            &extracted_old_mtime_recent_ctime,
            &changed_after_scan,
            &locked_at_scan,
            &locked_after_scan,
            &hardlink_at_scan,
            &hardlink_at_scan_peer,
            &hardlink_after_scan,
            &hardlink_after_scan_peer,
            &protected_win_tmp,
            &gravity_own_tmp,
            &other_user_tmp,
            &personal_pdf_in_docs,
            &personal_jpg_in_temp,
            &crash_dump_in_crashdumps,
            &crash_dump_in_temp,
            &crash_named_tmp,
            &backup_bak_in_temp,
            &backup_named_tmp,
            &backup_old_log,
            &backup_word_asd,
            &uncertain_outside_temp,
            &uncertain_untyped_in_temp,
            &uncertain_compound_doc,
            &uncertain_office_lock,
            &unrecognized_generic_tmp,
            &unrecognized_generic_temp,
            &unrecognized_drive_tmp,
            &wrong_loc_squirrel_in_user_temp,
            &wrong_loc_msi_in_app_temp,
            &outside_stale_tmp,
            &outside_doc,
        ] {
            assert!(
                survivor.exists(),
                "survivor '{}' must remain intact",
                survivor.display()
            );
        }

        // 8. Remove the remaining unselected/changed/unlocked eligible temp files (leaving ONLY
        //    recent, locked, hardlinked, backup, crash-dump, and uncertain files) and confirm
        //    the scanner explicitly reports that nothing qualifies!
        drop(_post_scan_lock);
        let _ = fs::remove_file(&unselected_temp_survivor);
        let _ = fs::remove_file(&changed_after_scan);
        let _ = fs::remove_file(&locked_after_scan);
        let _ = fs::remove_file(&hardlink_after_scan);
        let _ = fs::remove_file(&hardlink_after_scan_peer);

        let clean_scan = coord
            .scan_drive_candidates(vol_id)
            .expect("scan when nothing qualifies");
        assert!(
            clean_scan.candidates.is_empty(),
            "expected 0 qualifying candidates, got: {:?}",
            clean_scan.candidates
        );
        assert!(
            clean_scan
                .coverage_explanation
                .contains("Nothing qualified for cleanup on this scan."),
            "expected explicit zero-match explanation, got: {}",
            clean_scan.coverage_explanation
        );

        if real_junction_created {
            let _ = fs::remove_dir(&junction_dir);
        }
    }

    #[test]
    fn regression_appdata_local_sibling_gravity_data_traverses_parents_and_excludes_gravity_and_other_profiles(
    ) {
        use crate::domain::cleanup::CleanupSkipReason;

        let ws_target_tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let _ = fs::create_dir_all(&ws_target_tmp);
        let temp = tempfile::tempdir_in(&ws_target_tmp)
            .or_else(|_| tempfile::tempdir())
            .expect("tempdir");
        let mount_root = temp.path().join("SyntheticDriveC");

        // Exact production Windows layout: GRAVITY's `app_local_data_dir` sits directly beside
        // `Temp`, `CrashDumps`, `SquirrelTemp`, `Packages\...\TempState`, and `<App>\Temp` under
        // `<mount>\Users\<CurrentUser>\AppData\Local\`.
        let current_profile = mount_root.join("Users").join("ContosoStandardUser");
        let appdata_local = current_profile.join("AppData").join("Local");
        let app_dir = appdata_local.join("com.gravity.storagedetective");
        let default_vault = app_dir.join("quarantine");
        let current_temp = appdata_local.join("Temp");
        let squirrel_temp = appdata_local.join("SquirrelTemp");
        let pkg_tempstate = appdata_local
            .join("Packages")
            .join("Microsoft.WindowsCalculator_8wekyb3d8bbwe")
            .join("TempState");
        let pkg_localstate = appdata_local
            .join("Packages")
            .join("Microsoft.WindowsCalculator_8wekyb3d8bbwe")
            .join("LocalState");
        let vendor_app_temp = appdata_local.join("ContosoEditor").join("Temp");
        let vendor_app_root = appdata_local.join("ContosoEditor");
        let current_dumps = appdata_local.join("CrashDumps");
        let appdata_roaming = current_profile.join("AppData").join("Roaming");

        // Other Windows profiles under `<mount>\Users\`
        let other_profile = mount_root.join("Users").join("OtherLocalAccount");
        let public_profile = mount_root.join("Users").join("Public");

        // Drive-level `Temp` parent containing BOTH a custom Quarantine Vault AND a sibling `.tmp` file
        let drive_temp_parent = mount_root.join("Temp");
        let custom_vault = drive_temp_parent.join("CustomGravityVault");

        for dir in [
            &app_dir,
            &default_vault,
            &current_temp,
            &squirrel_temp,
            &pkg_tempstate,
            &pkg_localstate,
            &vendor_app_temp,
            &current_dumps,
            &appdata_roaming,
            &other_profile,
            &public_profile,
            &custom_vault,
        ] {
            fs::create_dir_all(dir).unwrap();
        }

        // 1. Seed eligible documented `(name + location)` temporary files across all 5 known temp folder kinds
        let eligible_user_temp = current_temp.join("MSI4f2a.tmp");
        let eligible_pkg_tempstate = pkg_tempstate.join("3f2504e0-4f89-11d3-9a0c-0305e82c3301.tmp");
        let eligible_app_temp = vendor_app_temp.join("tmp8c4e.tmp");
        let eligible_squirrel_temp = squirrel_temp.join("tempa1.tmp");
        let eligible_drive_temp = drive_temp_parent.join("nsB4F2.tmp");

        write_file_with_real_age(&eligible_user_temp, &vec![0xA1; 163_840], Duration::days(6));
        write_file_with_real_age(
            &eligible_pkg_tempstate,
            &vec![0xB2; 98_304],
            Duration::days(8),
        );
        write_file_with_real_age(&eligible_app_temp, &vec![0xC3; 49_152], Duration::days(5));
        write_file_with_real_age(
            &eligible_squirrel_temp,
            &vec![0xD4; 32_768],
            Duration::days(9),
        );
        write_file_with_real_age(&eligible_drive_temp, &vec![0xE5; 16_384], Duration::days(4));

        // 2. Seed decoy files that MUST stay excluded: unrecognized `.tmp`/`.temp` files inside `Temp`,
        //    GRAVITY data/vaults (even with valid `MSI*.tmp` names!), CrashDumps, backups, untyped files,
        //    non-Temp app folders (`LocalState`, `ContosoEditor` root, `Roaming`), and other users' profiles!
        let excluded_unrecognized_tmp = current_temp.join("old_bundle_extract.tmp");
        let excluded_unrecognized_temp = vendor_app_temp.join("scratch_export.temp");
        let excluded_crash_dump = current_dumps.join("gpu_process_crash.dmp");
        let excluded_untyped_in_temp = current_temp.join("stale_untyped_temp_blob.bin");
        let excluded_backup_in_temp = current_temp.join("settings_backup.bak");
        let excluded_profile_log_old = current_profile
            .join("source")
            .join("repos")
            .join("service.log.old");
        let excluded_pkg_localstate_tmp = pkg_localstate.join("tmp1234.tmp");
        let excluded_vendor_non_temp = vendor_app_root.join("tmp5678.tmp");
        let gravity_data_tmp = app_dir.join("MSI9999.tmp");
        let gravity_data_dmp = app_dir.join("gravity_self_diagnostic.dmp");
        let default_vault_tmp = default_vault
            .join("batch-old")
            .join("slot-1")
            .join("MSI9998.tmp");
        let custom_vault_tmp = custom_vault
            .join("batch-custom")
            .join("slot-2")
            .join("MSI9997.tmp");
        let roaming_appdata_tmp = appdata_roaming.join("tmp9012.tmp");
        let other_user_temp_tmp = other_profile
            .join("AppData")
            .join("Local")
            .join("Temp")
            .join("MSI9996.tmp");
        let public_user_tmp = public_profile
            .join("AppData")
            .join("Local")
            .join("Temp")
            .join("MSI9995.tmp");

        for excluded_file in [
            &excluded_unrecognized_tmp,
            &excluded_unrecognized_temp,
            &excluded_crash_dump,
            &excluded_untyped_in_temp,
            &excluded_backup_in_temp,
            &excluded_profile_log_old,
            &excluded_pkg_localstate_tmp,
            &excluded_vendor_non_temp,
            &gravity_data_tmp,
            &gravity_data_dmp,
            &default_vault_tmp,
            &custom_vault_tmp,
            &roaming_appdata_tmp,
            &other_user_temp_tmp,
            &public_user_tmp,
        ] {
            write_file_with_real_age(excluded_file, &vec![0x7F; 65_536], Duration::days(20));
        }

        let vol_id = "vol:{appdata-local-sibling-regression}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            80 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root.clone());
        let instance = MockInstanceHandle::new_exclusive();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives: Arc::clone(&drives) as Arc<dyn DriveProvider>,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir.clone(),
            logger,
        });
        coord.set_env_path_overrides_for_test(
            Some(current_profile.clone()),
            Some(current_temp.clone()),
        );

        coord
            .set_quarantine_root(Some(&custom_vault.display().to_string()), Some(vol_id))
            .expect("set custom quarantine vault inside drive Temp parent");

        let scan = coord
            .scan_drive_candidates(vol_id)
            .expect("scan_drive_candidates with AppData\\Local sibling GRAVITY data");
        assert_eq!(scan.outcome, CleanupScanOutcome::Completed);

        let names: Vec<&str> = scan.candidates.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "MSI4f2a.tmp",
                "3f2504e0-4f89-11d3-9a0c-0305e82c3301.tmp",
                "tmp8c4e.tmp",
                "tempa1.tmp",
                "nsB4F2.tmp",
            ],
            "expected all 5 documented-rule temp files in known Windows/app temp folders largest-first; got: {names:?}"
        );
        assert!(scan.candidates.iter().all(|c| {
            c.reason.contains("last modified ")
                && c.reason.contains(" days ago")
                && !c.reason.contains("unused")
        }));

        // Confirm GRAVITY data/vault, CrashDumps, and other user profiles were explicitly recorded as excluded
        assert!(
            scan.skipped_samples
                .iter()
                .any(|s| s.reason == CleanupSkipReason::GravityDataOrVault
                    && normalize_win_path_key(Path::new(&s.path))
                        == normalize_win_path_key(&app_dir)),
            "expected com.gravity.storagedetective in skipped_samples: {:?}",
            scan.skipped_samples
        );
        assert!(
            scan.skipped_samples
                .iter()
                .any(|s| s.reason == CleanupSkipReason::GravityDataOrVault
                    && normalize_win_path_key(Path::new(&s.path))
                        == normalize_win_path_key(&custom_vault)),
            "expected custom vault in skipped_samples: {:?}",
            scan.skipped_samples
        );
        assert!(
            scan.skipped_samples
                .iter()
                .any(|s| s.reason == CleanupSkipReason::BackupOrCrashDump
                    && normalize_win_path_key(Path::new(&s.path))
                        == normalize_win_path_key(&current_dumps)),
            "expected CrashDumps in skipped_samples: {:?}",
            scan.skipped_samples
        );
        assert!(
            scan.skipped_samples
                .iter()
                .any(|s| s.reason == CleanupSkipReason::OtherUserProfile
                    && normalize_win_path_key(Path::new(&s.path))
                        == normalize_win_path_key(&other_profile)),
            "expected OtherLocalAccount in skipped_samples: {:?}",
            scan.skipped_samples
        );

        // Permanently delete the top 3 selected temp files and verify GRAVITY's data, vaults,
        // CrashDumps, backups, and other profiles remain untouched on disk.
        let selected_ids: Vec<String> = scan
            .candidates
            .iter()
            .take(3)
            .map(|c| c.candidate_id.clone())
            .collect();
        let del_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &selected_ids,
            )
            .expect("prepare delete confirmation");
        let del_report = coord
            .execute_permanent_delete(&del_conf.confirmation_id, &scan.preview_id, &selected_ids)
            .expect("delete top 3 eligible temp files");
        assert_eq!(del_report.deleted_files_count, 3);
        assert_eq!(del_report.skipped_files_count, 0);

        assert!(!eligible_user_temp.exists());
        assert!(!eligible_pkg_tempstate.exists());
        assert!(!eligible_app_temp.exists());
        assert!(eligible_squirrel_temp.exists());
        assert!(eligible_drive_temp.exists());

        for must_survive in [
            &app_dir.join("gravity.db"),
            &excluded_unrecognized_tmp,
            &excluded_unrecognized_temp,
            &excluded_crash_dump,
            &excluded_untyped_in_temp,
            &excluded_backup_in_temp,
            &excluded_profile_log_old,
            &excluded_pkg_localstate_tmp,
            &excluded_vendor_non_temp,
            &gravity_data_tmp,
            &gravity_data_dmp,
            &default_vault_tmp,
            &custom_vault_tmp,
            &roaming_appdata_tmp,
            &other_user_temp_tmp,
            &public_user_tmp,
        ] {
            assert!(
                must_survive.exists(),
                "excluded path '{}' must survive untouched",
                must_survive.display()
            );
        }
    }

    #[test]
    fn drive_scan_retains_largest_2000_candidates_across_completed_scan_and_supports_cancellation()
    {
        use crate::cleanup::preview::{
            compare_candidates_largest_first, MAX_CANDIDATES_PER_PREVIEW,
        };
        use std::cmp::Ordering as CmpOrdering;

        let ws_target_tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let _ = fs::create_dir_all(&ws_target_tmp);
        let temp = tempfile::tempdir_in(&ws_target_tmp)
            .or_else(|_| tempfile::tempdir())
            .expect("tempdir");
        let mount_root = temp.path().join("SyntheticTop2000Drive");

        let current_profile = mount_root.join("Users").join("TopCapUser");
        let appdata_local = current_profile.join("AppData").join("Local");
        let app_dir = appdata_local.join("com.gravity.storagedetective");
        let current_temp = appdata_local.join("Temp");
        let app_huge_temp = appdata_local.join("ContosoHuge").join("Temp");
        let current_dumps = appdata_local.join("CrashDumps");

        // Place large `.tmp` files across BOTH `Temp\AAA_EarlyBranch`, `Temp\ZZZ_LateBranch`, and
        // `AppData\Local\ContosoHuge\Temp`, with 2,020 small 4 KiB `.tmp` files in
        // `Temp\MMM_BulkSmallBranch`, so large files discovered AFTER the first 2,000 candidates
        // must evict smaller ones!
        let drive_temp = mount_root.join("Temp");
        let early_large_dir = drive_temp.join("AAA_EarlyBranch");
        let middle_small_dir = drive_temp.join("MMM_BulkSmallBranch");
        let late_large_dir = drive_temp.join("ZZZ_LateBranch");

        for dir in [
            &app_dir,
            &current_temp,
            &app_huge_temp,
            &current_dumps,
            &early_large_dir,
            &middle_small_dir,
            &late_large_dir,
        ] {
            fs::create_dir_all(dir).unwrap();
        }

        // Seed 2,020 small eligible Win32 `tmp*.tmp` files (4,096 B each)
        let small_payload = vec![0x53u8; 4_096];
        for i in 0..2_020usize {
            let p = middle_small_dir.join(format!("tmp{i:05x}.tmp"));
            fs::write(&p, &small_payload).unwrap();
        }

        // Seed 25 large eligible Windows OLE `~DF*.tmp` files in `Temp\AAA_EarlyBranch` (81,920 B .. 180,224 B)
        for i in 0..25usize {
            let sz = 81_920 + i * 4_096;
            let p = early_large_dir.join(format!("~DF10{i:04x}.tmp"));
            fs::write(&p, vec![0xA5u8; sz]).unwrap();
        }

        // Seed 25 large eligible Windows Cabinet `Cab*.tmp` files in `Temp\ZZZ_LateBranch` (262,144 B .. 360,448 B)
        for i in 0..25usize {
            let sz = 262_144 + i * 4_096;
            let p = late_large_dir.join(format!("Cab20{i:04x}.tmp"));
            fs::write(&p, vec![0xC7u8; sz]).unwrap();
        }

        // Seed 10 huge GUID `.tmp` files in `AppData\Local\ContosoHuge\Temp` (`ApplicationTempFolder`, 524,288 B .. 561,152 B)
        for i in 0..10usize {
            let sz = 524_288 + i * 4_096;
            let p = app_huge_temp.join(format!("3f2504e0-4f89-41d3-9a0c-{i:012x}.tmp"));
            fs::write(&p, vec![0xE9u8; sz]).unwrap();
        }

        // Seed decoy unrecognized `.tmp` in `WindowsUserTemp`, crash dumps in `CrashDumps`, and GRAVITY data in `app_dir` — none may enter candidates!
        fs::write(
            current_temp.join("unrecognized_huge.tmp"),
            vec![0xBBu8; 920_000],
        )
        .unwrap();
        fs::write(
            current_dumps.join("excluded_huge_crash.dmp"),
            vec![0xDDu8; 950_000],
        )
        .unwrap();
        fs::write(app_dir.join("MSI9999.tmp"), vec![0xFFu8; 900_000]).unwrap();

        let vol_id = "vol:{top-2000-cap-and-cancel}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            120 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root.clone());
        fs_ops.set_backdated_mtime(&mount_root, Utc::now() - Duration::days(15));
        let instance = MockInstanceHandle::new_exclusive();

        let coord = Arc::new(CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives: Arc::clone(&drives) as Arc<dyn DriveProvider>,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir,
            logger,
        }));
        coord.set_env_path_overrides_for_test(
            Some(current_profile.clone()),
            Some(current_temp.clone()),
        );

        // 1. Run full drive scan to completion across all 2,080 eligible temp files
        let scan = coord
            .scan_drive_candidates(vol_id)
            .expect("completed top-2000 drive scan");
        assert_eq!(scan.outcome, CleanupScanOutcome::Completed);
        assert!(!scan.was_cancelled);
        assert_eq!(scan.candidates.len(), MAX_CANDIDATES_PER_PREVIEW);
        assert!(
            scan.coverage_explanation.contains(
                "Keeping the largest 2000 of 2080 eligible files across the completed scan (80 smaller file(s) omitted"
            ),
            "unexpected coverage explanation: {}",
            scan.coverage_explanation
        );

        for pair in scan.candidates.windows(2) {
            assert_ne!(
                compare_candidates_largest_first(&pair[0], &pair[1]),
                CmpOrdering::Greater,
                "candidates out of largest-first order: {} ({}) vs {} ({})",
                pair[0].name,
                pair[0].allocated_bytes,
                pair[1].name,
                pair[1].allocated_bytes
            );
        }

        assert!(!scan.candidates.iter().any(|c| {
            c.name == "MSI9999.tmp"
                || c.name == "unrecognized_huge.tmp"
                || c.name == "excluded_huge_crash.dmp"
        }));
        assert_eq!(
            scan.candidates
                .iter()
                .filter(|c| c.name.starts_with("3f2504e0-4f89-41d3-9a0c-"))
                .count(),
            10
        );
        assert_eq!(
            scan.candidates
                .iter()
                .filter(|c| c.name.starts_with("Cab20"))
                .count(),
            25
        );
        assert_eq!(
            scan.candidates
                .iter()
                .filter(|c| c.name.starts_with("~DF10"))
                .count(),
            25
        );
        assert_eq!(
            scan.candidates
                .iter()
                .filter(|c| c.name.starts_with("tmp"))
                .count(),
            MAX_CANDIDATES_PER_PREVIEW - 60
        );

        // 2. Verify deterministic mid-scan cancellation returns bounded partial results cleanly
        let coord_for_cancel = Arc::clone(&coord);
        fs_ops.set_probe_countdown_trigger(300, move || {
            let _ = coord_for_cancel.cancel_active_operation();
        });
        let cancelled = coord
            .scan_drive_candidates(vol_id)
            .expect("cancelled mid-way drive scan");
        assert!(cancelled.was_cancelled);
        assert_eq!(cancelled.outcome, CleanupScanOutcome::Cancelled);
        assert!(!cancelled.candidates.is_empty());
        assert!(
            cancelled.candidates.len() <= 300,
            "expected cancellation after ~300 probes, got {} candidates",
            cancelled.candidates.len()
        );
        assert!(cancelled.coverage_explanation.contains("cancelled early"));
    }

    #[test]
    fn manual_delete_supports_any_file_type_or_age_detects_installed_games_enforces_permissions_protects_system_and_gravity_rechecks_identity_and_leaves_automatic_cleanup_unchanged(
    ) {
        let ws_target_tmp = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        let _ = fs::create_dir_all(&ws_target_tmp);
        let temp = tempfile::tempdir_in(&ws_target_tmp)
            .or_else(|_| tempfile::tempdir())
            .expect("tempdir");
        let mount_root = temp.path().join("SyntheticManualDeleteDrive");

        let current_profile = mount_root.join("Users").join("Alice");
        let appdata_local = current_profile.join("AppData").join("Local");
        let app_dir = appdata_local.join("com.gravity.storagedetective");
        let current_temp = appdata_local.join("Temp");
        let videos_dir = current_profile.join("Videos");
        let downloads_dir = current_profile.join("Downloads");
        let workspace_dir = mount_root.join("Workspace");
        let steam_game_dir = mount_root
            .join("SteamLibrary")
            .join("steamapps")
            .join("common")
            .join("SpaceOdyssey")
            .join("content");
        let win_sys32 = mount_root.join("Windows").join("System32");

        for dir in [
            &app_dir,
            &current_temp,
            &videos_dir,
            &downloads_dir,
            &workspace_dir,
            &steam_game_dir,
            &win_sys32,
        ] {
            fs::create_dir_all(dir).unwrap();
        }

        // 1. Fresh non-temp user files of arbitrary types, ages (minutes old), and sizes (including 0 B)
        let fresh_video = videos_dir.join("recording_4k.mp4");
        let fresh_archive = downloads_dir.join("release_bundle.zip");
        let empty_note = workspace_dir.join("empty_scratch.txt");
        let game_pak = steam_game_dir.join("world01.pak");
        let changed_before_confirm = workspace_dir.join("mutated_before_confirm.log");
        let locked_in_editor = workspace_dir.join("open_in_editor.docx");
        let readonly_file = workspace_dir.join("readonly_protected.cfg");
        let acl_denied_file = workspace_dir.join("acl_denied.dat");

        // System-critical & GRAVITY-owned files
        let sys_kernel = win_sys32.join("kernel32.dll");
        let sys_pagefile = mount_root.join("pagefile.sys");
        let sys_ntuser = current_profile.join("NTUSER.DAT");
        let gravity_own_file = app_dir.join("gravity_state.json");

        // One documented temporary file (`>= 24h` old) to confirm automatic Cleanup stays unchanged
        let documented_temp_file = current_temp.join("MSI8f42.tmp");

        write_file_with_real_age(&fresh_video, &vec![0xAA; 65_536], Duration::minutes(3));
        write_file_with_real_age(&fresh_archive, &vec![0xBB; 32_768], Duration::minutes(5));
        fs::write(&empty_note, b"").unwrap();
        write_file_with_real_age(&game_pak, &vec![0xCC; 49_152], Duration::minutes(2));
        write_file_with_real_age(
            &changed_before_confirm,
            &vec![0xDD; 16_384],
            Duration::minutes(10),
        );
        write_file_with_real_age(&locked_in_editor, &vec![0xEE; 12_288], Duration::minutes(4));
        write_file_with_real_age(&readonly_file, b"READONLY_CONFIG", Duration::days(30));
        write_file_with_real_age(&acl_denied_file, b"ACL_DENIED_DATA", Duration::days(30));
        write_file_with_real_age(&sys_kernel, b"MZ_KERNEL32", Duration::days(90));
        write_file_with_real_age(&sys_pagefile, b"PAGEFILE", Duration::days(90));
        write_file_with_real_age(&sys_ntuser, b"REGF_HIVE", Duration::days(90));
        write_file_with_real_age(&gravity_own_file, b"{}", Duration::days(10));
        write_file_with_real_age(
            &documented_temp_file,
            &vec![0x77; 24_576],
            Duration::days(10),
        );

        // Set real Windows Read-Only attribute on `readonly_file`
        let mut ro_perms = fs::metadata(&readonly_file).unwrap().permissions();
        ro_perms.set_readonly(true);
        fs::set_permissions(&readonly_file, ro_perms).unwrap();

        // Hold an active Win32 handle without delete sharing on `locked_in_editor`
        let _editor_lock = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&locked_in_editor)
            .expect("hold open lock on docx");

        let vol_id = "vol:{manual-delete-fixture}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            60 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root.clone());
        fs_ops.mark_permission_denied(&acl_denied_file);
        let instance = MockInstanceHandle::new_exclusive();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives: Arc::clone(&drives) as Arc<dyn DriveProvider>,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir.clone(),
            logger,
        });
        coord.set_env_path_overrides_for_test(
            Some(current_profile.clone()),
            Some(current_temp.clone()),
        );

        // Before `workspace_dir` is verified as a personal data directory, files inside it are
        // rejected with `ManualDeleteBlockReason::UnverifiedLocation` (positive evidence required!).
        let unverified_ws_insp = coord
            .inspect_manual_delete_targets(vol_id, &[empty_note.display().to_string()])
            .expect("inspect unverified workspace folder");
        assert_eq!(unverified_ws_insp.removable_count, 0);
        assert!(unverified_ws_insp.session_id.is_empty());
        assert_eq!(
            unverified_ws_insp.targets[0].block_reason,
            Some(ManualDeleteBlockReason::UnverifiedLocation)
        );

        // Explicitly verify `workspace_dir` as a personal data directory for the remaining test matrix
        coord
            .add_verified_personal_root(&workspace_dir.display().to_string())
            .expect("verify workspace_dir as personal root");

        // 2. Automatic Cleanup scan MUST stay strictly limited to the existing temporary-file rules!
        let auto_scan = coord
            .scan_drive_candidates(vol_id)
            .expect("automatic drive cleanup scan");
        assert_eq!(
            auto_scan
                .candidates
                .iter()
                .map(|c| c.name.as_str())
                .collect::<Vec<_>>(),
            vec!["MSI8f42.tmp"],
            "automatic Cleanup must only suggest documented temporary files"
        );

        // 3. Disallowed single-file inspections return `removable_count == 0` and do NOT register a session
        for (blocked_path, expected_reason) in [
            (&sys_kernel, ManualDeleteBlockReason::SystemCritical),
            (&sys_pagefile, ManualDeleteBlockReason::SystemCritical),
            (&sys_ntuser, ManualDeleteBlockReason::SystemCritical),
            (&game_pak, ManualDeleteBlockReason::InstalledAppOrGame),
            (&locked_in_editor, ManualDeleteBlockReason::LockedOrInUse),
            (&gravity_own_file, ManualDeleteBlockReason::GravityData),
            (&readonly_file, ManualDeleteBlockReason::PermissionDenied),
            (&acl_denied_file, ManualDeleteBlockReason::PermissionDenied),
        ] {
            let insp = coord
                .inspect_manual_delete_targets(vol_id, &[blocked_path.display().to_string()])
                .expect("inspect blocked target");
            assert_eq!(insp.removable_count, 0);
            assert!(insp.session_id.is_empty());
            assert_eq!(insp.targets[0].block_reason, Some(expected_reason));
        }

        // 4. Cancel safety & mixed-selection pruning: managed game files are stripped as Protected
        let cancelled_preview = coord
            .inspect_manual_delete_targets(
                vol_id,
                &[
                    fresh_video.display().to_string(),
                    game_pak.display().to_string(),
                ],
            )
            .expect("inspect before cancel");
        assert_eq!(cancelled_preview.removable_count, 1);
        assert_eq!(cancelled_preview.blocked_count, 1);
        assert_eq!(cancelled_preview.eligible_targets.len(), 1);
        assert_eq!(cancelled_preview.excluded_targets.len(), 1);
        assert!(cancelled_preview.has_installed_game_files);
        assert_eq!(cancelled_preview.affected_games, vec!["SpaceOdyssey"]);
        assert!(fresh_video.exists());
        assert!(game_pak.exists());

        // 5. Multi-file selection containing fresh non-temp files, 0-byte file, installed game file,
        //    post-inspection modified file, locked file, ACL-denied file, GRAVITY data, and system-critical file.
        //    In v1.2.1, blocked/protected/locked/game items are pruned BEFORE session creation!
        let batch_paths = vec![
            fresh_video.display().to_string(),
            fresh_archive.display().to_string(),
            empty_note.display().to_string(),
            game_pak.display().to_string(),
            changed_before_confirm.display().to_string(),
            locked_in_editor.display().to_string(),
            acl_denied_file.display().to_string(),
            gravity_own_file.display().to_string(),
            sys_kernel.display().to_string(),
        ];
        let batch_insp = coord
            .inspect_manual_delete_targets(vol_id, &batch_paths)
            .expect("inspect mixed multi-file selection");
        assert_eq!(batch_insp.targets.len(), 9);
        assert_eq!(batch_insp.removable_count, 4);
        assert_eq!(batch_insp.blocked_count, 5);
        assert_eq!(batch_insp.eligible_targets.len(), 4);
        assert_eq!(batch_insp.excluded_targets.len(), 5);
        assert!(batch_insp.has_installed_game_files);
        assert_eq!(batch_insp.affected_games, vec!["SpaceOdyssey"]);
        let game_target = batch_insp
            .targets
            .iter()
            .find(|t| t.name == "world01.pak")
            .unwrap();
        assert!(!game_target.can_remove);
        assert_eq!(game_target.installed_game.as_deref(), Some("SpaceOdyssey"));
        assert_eq!(
            batch_insp
                .targets
                .iter()
                .find(|t| t.name == "recording_4k.mp4")
                .unwrap()
                .installed_game,
            None
        );

        // Mutate `changed_before_confirm` AFTER inspection and BEFORE confirming deletion!
        fs::write(
            &changed_before_confirm,
            b"UPDATED_AFTER_CONFIRMATION_OPENED",
        )
        .unwrap();

        let report = coord
            .execute_manual_delete(&batch_insp.session_id)
            .expect("execute manual delete");
        assert_eq!(report.status, CleanupBatchStatus::Partial);
        assert_eq!(report.requested_files_count, 4);
        assert_eq!(report.deleted_files_count, 3);
        assert_eq!(report.skipped_files_count, 1);
        assert_eq!(report.deleted_logical_bytes, 65_536 + 32_768);

        // Consumed confirmation session cannot be replayed
        assert!(coord.execute_manual_delete(&batch_insp.session_id).is_err());

        let outcome_for = |fname: &str| {
            report
                .item_outcomes
                .iter()
                .find(|o| o.name == fname)
                .unwrap_or_else(|| panic!("missing outcome for {fname}"))
        };
        assert!(outcome_for("recording_4k.mp4").deleted);
        assert!(outcome_for("release_bundle.zip").deleted);
        assert!(outcome_for("empty_scratch.txt").deleted);
        assert_eq!(
            outcome_for("mutated_before_confirm.log").skip_reason,
            Some(DeleteItemSkipReason::ChangedSincePreview)
        );

        // Assert `delete_verified_regular_file` was NEVER invoked for any prohibited/pruned target!
        for prohibited in [
            &game_pak,
            &changed_before_confirm,
            &locked_in_editor,
            &readonly_file,
            &acl_denied_file,
            &sys_kernel,
            &sys_pagefile,
            &sys_ntuser,
            &gravity_own_file,
        ] {
            assert_eq!(
                fs_ops.delete_attempts_for(prohibited),
                0,
                "delete_verified_regular_file must never be invoked for '{}'",
                prohibited.display()
            );
        }

        // Verify disk truth
        assert!(!fresh_video.exists());
        assert!(!fresh_archive.exists());
        assert!(!empty_note.exists());
        for survivor in [
            &game_pak,
            &changed_before_confirm,
            &locked_in_editor,
            &readonly_file,
            &acl_denied_file,
            &sys_kernel,
            &sys_pagefile,
            &sys_ntuser,
            &gravity_own_file,
            &documented_temp_file,
        ] {
            assert!(
                survivor.exists(),
                "survivor '{}' must remain intact",
                survivor.display()
            );
        }

        // Clear Windows FILE_ATTRIBUTE_READONLY bit so tempdir drops cleanly on Windows
        #[allow(clippy::permissions_set_readonly_false)]
        {
            let mut cleanup_perms = fs::metadata(&readonly_file).unwrap().permissions();
            cleanup_perms.set_readonly(false);
            let _ = fs::set_permissions(&readonly_file, cleanup_perms);
        }
    }

    #[test]
    fn coordinates_readonly_scanners_and_validates_reveal_in_explorer() {
        let temp = tempfile::tempdir().expect("tempdir");
        let mount_root = temp.path().join("CoordDriveRoot");
        let app_dir = mount_root.join("AppDataLocalGravity");
        fs::create_dir_all(&app_dir).unwrap();
        let sample_file = mount_root.join("sample.txt");
        fs::write(&sample_file, b"hello").unwrap();

        let vol_id = "vol:{coord-orbit-1}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_id,
            &mount_root,
            90 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_id, mount_root.clone());
        let instance = MockInstanceHandle::new_exclusive();

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops,
            scanner,
            instance_guard: instance,
            app_local_data_dir: app_dir,
            logger,
        });

        assert_eq!(coord.active_readonly_scan_label(), None);
        {
            let (_guard, _tok) = coord.begin_op("drive_cleanup_scan").expect("begin op");
            assert_eq!(
                coord.active_readonly_scan_label(),
                Some("drive_cleanup_scan")
            );
        }
        assert_eq!(coord.active_readonly_scan_label(), None);

        // Reject empty, relative, or wrong-volume paths before invoking Explorer shell
        assert!(coord
            .reveal_path_in_explorer(Some(vol_id), "", true)
            .is_err());
        assert!(coord
            .reveal_path_in_explorer(Some(vol_id), "relative\\file.txt", true)
            .is_err());
        assert!(coord
            .reveal_path_in_explorer(
                Some("vol:{different-drive}"),
                &sample_file.display().to_string(),
                true
            )
            .is_err());
    }

    #[test]
    fn v121_safety_matrix_live_inspection_and_manual_delete_enforce_system_attr_missing_id_hardlinks_aliases_and_toctou(
    ) {
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("SyntheticC");
        let mount_d = temp.path().join("SyntheticD");
        let app_dir = temp.path().join("IsolatedGravityData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&mount_d).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        // Build synthetic OS, non-C: custom Windows/Apps, standalone Xbox game, other profile, and Alice user folders
        let d_pagefile = mount_d.join("pagefile.sys");
        let d_hiberfil = mount_d.join("hiberfil.sys");
        let d_swapfile = mount_d.join("swapfile.sys");
        let d_custom_win_sys32 = mount_d.join(r"CustomWin11\System32");
        let d_custom_apps = mount_d.join(r"CustomApps\StudioPro");
        let d_standalone_game_dir = mount_d.join(r"MyStandaloneGames\StarOdyssey");
        fs::create_dir_all(&d_custom_win_sys32).unwrap();
        fs::create_dir_all(&d_custom_apps).unwrap();
        fs::create_dir_all(&d_standalone_game_dir).unwrap();

        fs::write(&d_pagefile, vec![0xAAu8; 8192]).unwrap();
        fs::write(&d_hiberfil, vec![0xBBu8; 4096]).unwrap();
        fs::write(&d_swapfile, vec![0xCCu8; 4096]).unwrap();
        let d_kernel = d_custom_win_sys32.join("ntoskrnl.exe");
        fs::write(&d_kernel, b"MZ-SYNTHETIC-KERNEL").unwrap();
        let d_app_mp4 = d_custom_apps.join("huge_tutorial_asset.mp4");
        fs::write(&d_app_mp4, vec![0x55u8; 16384]).unwrap();
        fs::write(
            d_standalone_game_dir.join("MicrosoftGame.config"),
            b"<Game config/>",
        )
        .unwrap();
        let d_standalone_game_pak = d_standalone_game_dir.join("StarOdyssey_Data.xpak");
        fs::write(&d_standalone_game_pak, vec![0x77u8; 8192]).unwrap();

        let c_win_sys32 = mount_c.join(r"Windows\System32");
        let c_alice_videos = mount_c.join(r"Users\Alice\Videos");
        let c_alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        let c_bob_videos = mount_c.join(r"Users\Bob\Videos");
        fs::create_dir_all(&c_win_sys32).unwrap();
        fs::create_dir_all(&c_alice_videos).unwrap();
        fs::create_dir_all(&c_alice_temp).unwrap();
        fs::create_dir_all(&c_bob_videos).unwrap();

        let sys_attr_mp4 = c_alice_videos.join("disguised_system_attr.mp4");
        let missing_id_mp4 = c_alice_videos.join("unverified_no_file_id.mp4");
        let hardlinked_at_inspect = c_alice_videos.join("hardlinked_at_inspect.zip");
        let hardlink_post_inspect = c_alice_videos.join("hardlink_post_inspect.zip");
        let hardlink_post_sibling = c_alice_videos.join("hardlink_post_sibling.zip");
        let swap_dir = c_alice_videos.join("toctou_swap_subdir");
        fs::create_dir_all(&swap_dir).unwrap();
        let toctou_target = swap_dir.join("after_inspect_reparse.mp4");
        let unrecognized_tmp = c_alice_videos.join("mystery_draft.tmp");
        let recent_msi_tmp = c_alice_temp.join("MSI9912.tmp");
        let old_msi_tmp = c_alice_temp.join("MSI1024.tmp");
        let bob_private_mp4 = c_bob_videos.join("bob_family.mp4");
        let eligible_user_mp4 = c_alice_videos.join("verified_vacation_clip.mp4");

        for f in [
            &sys_attr_mp4,
            &missing_id_mp4,
            &hardlinked_at_inspect,
            &hardlink_post_inspect,
            &toctou_target,
            &unrecognized_tmp,
            &recent_msi_tmp,
            &bob_private_mp4,
            &eligible_user_mp4,
        ] {
            fs::write(f, b"SYNTHETIC-PAYLOAD-BYTES-1234567890").unwrap();
        }
        write_file_with_real_age(
            &old_msi_tmp,
            b"SYNTHETIC-PAYLOAD-BYTES-1234567890",
            Duration::days(5),
        );

        let vol_c = "vol:{v121-c}";
        let vol_d = "vol:{v121-d}";
        let drives = Arc::new(MockDriveProvider::new(vec![
            make_mock_volume(vol_c, &mount_c, 80 * GIB),
            make_mock_volume(vol_d, &mount_d, 200 * GIB),
        ]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());
        fs_ops.register_extra_volume(vol_d, mount_d.clone());

        // Inject deterministic OS attributes / missing file_id / hardlink counts
        fs_ops.mark_system_attribute(&sys_attr_mp4);
        fs_ops.mark_missing_file_id(&missing_id_mp4);
        fs_ops.mark_forced_hardlink_count(&hardlinked_at_inspect, 2);

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir.clone(),
            logger,
        });
        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                windows_dir: Some(mount_c.join("Windows")),
                system_dir: Some(c_win_sys32.clone()),
                system_x86_dir: None,
                program_files_dirs: vec![mount_d.join("CustomApps")],
                program_data_dir: None,
                users_root_dir: Some(mount_c.join("Users")),
                public_profile_dir: Some(mount_c.join(r"Users\Public")),
                current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                current_user_local_appdata_dir: Some(mount_c.join(r"Users\Alice\AppData\Local")),
                current_user_roaming_appdata_dir: Some(
                    mount_c.join(r"Users\Alice\AppData\Roaming"),
                ),
                current_user_locallow_appdata_dir: None,
                current_user_approved_known_dirs: vec![c_alice_videos.clone()],
                system_temp_dir: Some(c_alice_temp.clone()),
                current_exe_path: None,
                gravity_install_dirs: Vec::new(),
                ..Default::default()
            },
        )));
        coord.set_env_path_overrides_for_test(
            Some(mount_c.join(r"Users\Alice")),
            Some(c_alice_temp.clone()),
        );

        // 1. Secondary drive D: paging/hibernation/swap, custom Windows root, custom Program Files `.mp4`,
        //    and standalone Xbox game (`MicrosoftGame.config`) are ALL Protected with 0 removable bytes!
        let d_paths: Vec<String> = [
            &d_pagefile,
            &d_hiberfil,
            &d_swapfile,
            &d_kernel,
            &d_app_mp4,
            &d_standalone_game_pak,
        ]
        .iter()
        .map(|p| p.display().to_string())
        .collect();

        let d_batch = coord
            .inspect_files_safety(vol_d, &d_paths)
            .expect("batch inspect D:");
        assert_eq!(d_batch.items.len(), 6);
        for item in &d_batch.items {
            assert_eq!(
                item.safety_class,
                FileSafetyClass::Protected,
                "expected Protected for {}",
                item.requested_path
            );
            assert!(!item.can_manual_delete);
            assert!(!item.can_auto_cleanup);
        }
        assert!(d_batch
            .items
            .iter()
            .any(|i| i.badge_label.contains("Uninstall through Xbox")));

        let d_manual = coord
            .inspect_manual_delete_targets(vol_d, &d_paths)
            .expect("manual inspect D:");
        assert_eq!(d_manual.removable_count, 0);
        assert_eq!(d_manual.total_estimated_bytes, 0);
        assert!(d_manual.session_id.is_empty());

        // 2. C: matrix: system-attributed `.mp4`, missing `file_id`, `hardlink_count == 2`,
        //    unrecognized `.tmp`, recent `< 24h` `MSI9912.tmp`, and `Users\Bob` are ALL blocked;
        //    only `old_msi_tmp` (recognized stale temp) and `eligible_user_mp4` (ordinary user file) are removable!
        let c_paths: Vec<String> = [
            &sys_attr_mp4,
            &missing_id_mp4,
            &hardlinked_at_inspect,
            &unrecognized_tmp,
            &recent_msi_tmp,
            &bob_private_mp4,
            &old_msi_tmp,
            &eligible_user_mp4,
            &hardlink_post_inspect,
            &toctou_target,
        ]
        .iter()
        .map(|p| p.display().to_string())
        .collect();

        let c_batch = coord
            .inspect_files_safety(vol_c, &c_paths)
            .expect("batch inspect C:");
        let by_name = |leaf: &str| -> &crate::domain::cleanup::FileSafetyInspectionItem {
            c_batch
                .items
                .iter()
                .find(|i| i.requested_path.ends_with(leaf))
                .unwrap_or_else(|| panic!("missing item {leaf}"))
        };

        assert_eq!(
            by_name("disguised_system_attr.mp4").reason_code,
            FileSafetyReasonCode::SystemAttributeProtected
        );
        assert!(!by_name("disguised_system_attr.mp4").can_manual_delete);

        assert_eq!(
            by_name("unverified_no_file_id.mp4").safety_class,
            FileSafetyClass::UnknownOrUnverified
        );
        assert!(!by_name("unverified_no_file_id.mp4").can_manual_delete);

        assert_eq!(
            by_name("hardlinked_at_inspect.zip").reason_code,
            FileSafetyReasonCode::MultipleHardLinks
        );
        assert!(!by_name("hardlinked_at_inspect.zip").can_manual_delete);

        assert!(!by_name("mystery_draft.tmp").can_manual_delete);
        assert!(!by_name("MSI9912.tmp").can_manual_delete);
        assert!(!by_name("MSI9912.tmp").can_auto_cleanup);
        assert_eq!(
            by_name("bob_family.mp4").reason_code,
            FileSafetyReasonCode::OtherUserProfile
        );

        assert_eq!(
            by_name("MSI1024.tmp").safety_class,
            FileSafetyClass::RecognizedTemporaryFile
        );
        assert!(by_name("MSI1024.tmp").can_auto_cleanup);

        assert_eq!(
            by_name("verified_vacation_clip.mp4").safety_class,
            FileSafetyClass::OrdinaryEligibleUserFile
        );
        assert!(by_name("verified_vacation_clip.mp4").can_manual_delete);
        assert!(!by_name("verified_vacation_clip.mp4").can_auto_cleanup);

        // 3. Mixed manual inspection strips the 6 blocked items from the session!
        let c_manual = coord
            .inspect_manual_delete_targets(vol_c, &c_paths)
            .expect("mixed manual inspect C:");
        assert_eq!(c_manual.removable_count, 4);
        assert_eq!(c_manual.blocked_count, 6);
        assert_eq!(c_manual.eligible_targets.len(), 4);
        assert_eq!(c_manual.excluded_targets.len(), 6);

        // 4. Before executing the confirmed session:
        //    - Add a 2nd NTFS hard link to `hardlink_post_inspect` (falling back to simulated link count inside low-integrity sandboxes)
        //    - Swap `swap_dir` into a reparse junction (`mark_as_reparse_junction`)
        if fs::hard_link(&hardlink_post_inspect, &hardlink_post_sibling).is_err() {
            fs_ops.mark_forced_hardlink_count(&hardlink_post_inspect, 2);
        }
        fs_ops.mark_as_reparse_junction(&swap_dir);

        // Forged session ID direct IPC is rejected immediately
        assert!(coord.execute_manual_delete("mdel-forged-session").is_err());

        let report = coord
            .execute_manual_delete(&c_manual.session_id)
            .expect("execute pruned manual delete");
        assert_eq!(report.requested_files_count, 4);
        assert_eq!(report.deleted_files_count, 2);
        assert_eq!(report.skipped_files_count, 2);

        // Replayed session ID is rejected!
        assert!(coord.execute_manual_delete(&c_manual.session_id).is_err());

        let outcome_for = |leaf: &str| {
            report
                .item_outcomes
                .iter()
                .find(|o| o.name == leaf)
                .unwrap_or_else(|| panic!("missing outcome for {leaf}"))
        };
        assert_eq!(
            outcome_for("hardlink_post_inspect.zip").skip_reason,
            Some(DeleteItemSkipReason::MultipleHardLinks)
        );
        assert_eq!(
            outcome_for("after_inspect_reparse.mp4").skip_reason,
            Some(DeleteItemSkipReason::ReparsePointDetected)
        );
        assert!(outcome_for("verified_vacation_clip.mp4").deleted);
        assert!(outcome_for("MSI1024.tmp").deleted);

        // Negative spy assertions: `delete_verified_regular_file` was invoked 0 times for every prohibited target!
        for prohibited in [
            &d_pagefile,
            &d_hiberfil,
            &d_swapfile,
            &d_kernel,
            &d_app_mp4,
            &d_standalone_game_pak,
            &sys_attr_mp4,
            &missing_id_mp4,
            &hardlinked_at_inspect,
            &hardlink_post_inspect,
            &toctou_target,
            &unrecognized_tmp,
            &recent_msi_tmp,
            &bob_private_mp4,
        ] {
            assert_eq!(
                fs_ops.delete_attempts_for(prohibited),
                0,
                "delete_verified_regular_file must NEVER be invoked for '{}'",
                prohibited.display()
            );
            assert!(
                prohibited.exists(),
                "prohibited target '{}' must survive byte-for-byte unchanged",
                prohibited.display()
            );
        }
        assert!(!eligible_user_mp4.exists());
        assert!(!old_msi_tmp.exists());
    }

    #[test]
    fn v121_quarantine_move_and_restore_enforce_central_safety_policy_and_zero_move_attempts_for_prohibited_targets(
    ) {
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("QuarPolicyRoot");
        let app_dir = temp.path().join("QuarAppData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let sys32_dir = mount_c.join(r"Windows\System32");
        let prog_files_dir = mount_c.join(r"Program Files\VendorSuite");
        let bob_dir = mount_c.join(r"Users\Bob\Downloads");
        let alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        let alice_vault = mount_c.join(r"Users\Alice\GravityVault");
        let alice_restored = mount_c.join(r"Users\Alice\RestoredClean");
        for d in [
            &sys32_dir,
            &prog_files_dir,
            &bob_dir,
            &alice_temp,
            &alice_vault,
            &alice_restored,
        ] {
            fs::create_dir_all(d).unwrap();
        }

        let eligible_tmp = alice_temp.join("MSI4001.tmp");
        let substituted_sys_tmp = alice_temp.join("MSI4002.tmp");
        fs::write(&eligible_tmp, b"ELIGIBLE-TEMP-PAYLOAD").unwrap();
        fs::write(&substituted_sys_tmp, b"BECAME-SYSTEM-PROTECTED").unwrap();

        let vol_c = "vol:{v121-quar}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_c,
            &mount_c,
            60 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());
        let old_dt = Utc::now() - Duration::days(6);
        fs_ops.set_backdated_mtime(&eligible_tmp, old_dt);
        fs_ops.set_backdated_mtime(&substituted_sys_tmp, old_dt);

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir.clone(),
            logger,
        });
        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                windows_dir: Some(mount_c.join("Windows")),
                system_dir: Some(sys32_dir.clone()),
                system_x86_dir: None,
                program_files_dirs: vec![mount_c.join("Program Files")],
                program_data_dir: None,
                users_root_dir: Some(mount_c.join("Users")),
                public_profile_dir: Some(mount_c.join(r"Users\Public")),
                current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                current_user_local_appdata_dir: Some(mount_c.join(r"Users\Alice\AppData\Local")),
                current_user_roaming_appdata_dir: None,
                current_user_locallow_appdata_dir: None,
                current_user_approved_known_dirs: vec![alice_restored.clone()],
                system_temp_dir: Some(alice_temp.clone()),
                current_exe_path: None,
                gravity_install_dirs: Vec::new(),
                ..Default::default()
            },
        )));
        coord.set_env_path_overrides_for_test(
            Some(mount_c.join(r"Users\Alice")),
            Some(alice_temp.clone()),
        );

        // 1. Protected directories cannot be registered as Cleanup scopes or Quarantine Vaults!
        for bad_dir in [&sys32_dir, &prog_files_dir, &bob_dir, &app_dir] {
            let p = bad_dir.display().to_string();
            assert!(
                coord.add_scope_root(&p).is_err(),
                "add_scope_root must reject {p}"
            );
            assert!(
                coord.set_quarantine_root(Some(&p), Some(vol_c)).is_err(),
                "set_quarantine_root must reject {p}"
            );
        }

        // Set custom Quarantine Vault on the same volume inside Alice's approved folder
        coord
            .set_quarantine_root(Some(&alice_vault.display().to_string()), Some(vol_c))
            .expect("set valid vault");
        coord
            .add_scope_root(&alice_temp.display().to_string())
            .expect("add valid temp scope");

        let preview = coord
            .preview_candidates(Some(vol_c))
            .expect("preview temp scope");
        assert_eq!(preview.candidates.len(), 2);

        // 2. Right before `execute_move`, `substituted_sys_tmp` acquires SYSTEM attribute ->
        //    must be skipped BEFORE `atomic_move_same_volume` is ever invoked (`move_attempts_for == 0`)!
        fs_ops.mark_system_attribute(&substituted_sys_tmp);

        let all_ids: Vec<String> = preview
            .candidates
            .iter()
            .map(|c| c.candidate_id.clone())
            .collect();
        let move_conf = coord
            .prepare_cleanup_confirmation(
                &preview.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &all_ids,
            )
            .expect("prepare move confirmation");
        let batch = coord
            .execute_move(&move_conf.confirmation_id, &preview.preview_id, &all_ids)
            .expect("execute_move");
        assert_eq!(batch.moved_items_count, 1);
        assert_eq!(batch.skipped_items_count, 1);
        assert_eq!(
            fs_ops.move_attempts_for(&substituted_sys_tmp),
            0,
            "atomic_move_same_volume must NEVER be called for a system-protected file"
        );
        assert!(substituted_sys_tmp.exists());
        assert!(!eligible_tmp.exists());

        // 3. Attempting to restore the quarantined item into a protected folder (`System32`, `Program Files`, `Users\Bob`)
        //    is refused while preserving the payload safely in Quarantine!
        let ov = coord.get_overview(Some(vol_c)).expect("get overview");
        assert_eq!(ov.quarantine_items.len(), 1);
        let qitem = &ov.quarantine_items[0];

        for bad_dest in [&sys32_dir, &prog_files_dir, &bob_dir] {
            assert!(
                coord
                    .restore_item(
                        &qitem.item_id,
                        RestoreResolutionStrategy::CustomDirectory {
                            directory_path: bad_dest.display().to_string(),
                        },
                    )
                    .is_err(),
                "restore_item must reject protected destination {}",
                bad_dest.display()
            );
        }
        assert!(Path::new(&qitem.quarantine_payload_path).exists());

        // Restoring into an approved clean user folder succeeds
        let restored = coord
            .restore_item(
                &qitem.item_id,
                RestoreResolutionStrategy::CustomDirectory {
                    directory_path: alice_restored.display().to_string(),
                },
            )
            .expect("restore to approved folder");
        assert!(restored.restored);
        assert!(alice_restored.join("MSI4001.tmp").exists());
    }

    #[test]
    fn v121_followup_positive_personal_location_redirected_folders_custom_install_data_and_failed_metadata(
    ) {
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("PosEvidenceC");
        let mount_d = temp.path().join("PosEvidenceD");
        let app_dir = temp.path().join("PosEvidenceAppData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&mount_d).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let c_alice_videos = mount_c.join(r"Users\Alice\Videos");
        let c_alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        let c_unknown_writable = mount_c.join("MysteryWritable");
        let c_probe_fail_subdir = c_alice_videos.join("MetadataFailFolder");

        // Redirected Windows Known Folder (`FOLDERID_Downloads` redirected onto D:\)
        let d_redirected_downloads = mount_d.join("AliceRedirectedDownloads");
        // Unverified writable directory on D:\ before explicit personal verification
        let d_custom_projects = mount_d.join("AliceProjectsOnD");
        // Custom standalone software installation on D:\ containing an Inno Setup uninstaller
        // alongside non-binary data files (.json, .mp4) — EVEN if nested inside an approved personal folder!
        let d_custom_app_root = d_redirected_downloads.join("ExtractedStudioApp");
        let d_custom_app_data = d_custom_app_root.join("data");

        for dir in [
            &c_alice_videos,
            &c_alice_temp,
            &c_unknown_writable,
            &c_probe_fail_subdir,
            &d_redirected_downloads,
            &d_custom_projects,
            &d_custom_app_data,
        ] {
            fs::create_dir_all(dir).unwrap();
        }

        let eligible_personal_mp4 = c_alice_videos.join("home_movie.mp4");
        let changed_since_inspect_mp4 = c_alice_videos.join("mutable_render.mp4");
        let failed_metadata_mp4 = c_probe_fail_subdir.join("clip_with_io_error.mp4");
        let unknown_writable_c = c_unknown_writable.join("stray_archive.zip");
        let redirected_known_zip = d_redirected_downloads.join("release_download.zip");
        let unverified_d_file = d_custom_projects.join("project_backup.tar");
        let custom_app_unins = d_custom_app_root.join("unins000.exe");
        let custom_app_json = d_custom_app_data.join("templates_catalog.json");
        let custom_app_mp4 = d_custom_app_data.join("onboarding_guide.mp4");

        for f in [
            &eligible_personal_mp4,
            &changed_since_inspect_mp4,
            &failed_metadata_mp4,
            &unknown_writable_c,
            &redirected_known_zip,
            &unverified_d_file,
            &custom_app_unins,
            &custom_app_json,
            &custom_app_mp4,
        ] {
            fs::write(f, b"SYNTHETIC-TEST-CONTENT-0123456789").unwrap();
        }

        let vol_c = "vol:{pos-c}";
        let vol_d = "vol:{pos-d}";
        let drives = Arc::new(MockDriveProvider::new(vec![
            make_mock_volume(vol_c, &mount_c, 90 * GIB),
            make_mock_volume(vol_d, &mount_d, 180 * GIB),
        ]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());
        fs_ops.register_extra_volume(vol_d, mount_d.clone());

        // Inject deterministic metadata probe failure on `c_probe_fail_subdir\unins000.exe`
        // so marker verification fails with I/O error instead of verified `NotFound`!
        fs_ops.mark_probe_io_error(&c_probe_fail_subdir.join("unins000.exe"));

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir,
            logger,
        });
        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                windows_dir: Some(mount_c.join("Windows")),
                system_dir: Some(mount_c.join(r"Windows\System32")),
                system_x86_dir: None,
                program_files_dirs: vec![mount_c.join("Program Files")],
                program_data_dir: None,
                users_root_dir: Some(mount_c.join("Users")),
                public_profile_dir: Some(mount_c.join(r"Users\Public")),
                current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                current_user_local_appdata_dir: Some(mount_c.join(r"Users\Alice\AppData\Local")),
                current_user_roaming_appdata_dir: None,
                current_user_locallow_appdata_dir: None,
                // Resolved Windows Known Personal Folders include `C:\Users\Alice\Videos` AND redirected `D:\AliceRedirectedDownloads`!
                current_user_approved_known_dirs: vec![
                    c_alice_videos.clone(),
                    d_redirected_downloads.clone(),
                ],
                system_temp_dir: Some(c_alice_temp.clone()),
                current_exe_path: None,
                gravity_install_dirs: Vec::new(),
                ..Default::default()
            },
        )));
        coord.set_env_path_overrides_for_test(
            Some(mount_c.join(r"Users\Alice")),
            Some(c_alice_temp),
        );

        // 1. Unknown writable paths on C: and D:, non-binary data files under a custom installation
        //    (`unins000.exe`), and failed metadata probe MUST all be rejected by direct backend commands!
        let c_check = coord
            .inspect_files_safety(
                vol_c,
                &[
                    eligible_personal_mp4.display().to_string(),
                    unknown_writable_c.display().to_string(),
                    failed_metadata_mp4.display().to_string(),
                ],
            )
            .expect("inspect C:");
        let find_c = |leaf: &str| {
            c_check
                .items
                .iter()
                .find(|i| i.requested_path.ends_with(leaf))
                .unwrap()
        };
        assert_eq!(
            find_c("home_movie.mp4").safety_class,
            FileSafetyClass::OrdinaryEligibleUserFile
        );
        assert!(find_c("home_movie.mp4").can_manual_delete);
        assert!(!find_c("home_movie.mp4").can_auto_cleanup);

        assert_eq!(
            find_c("stray_archive.zip").safety_class,
            FileSafetyClass::UnknownOrUnverified
        );
        assert_eq!(
            find_c("stray_archive.zip").reason_code,
            FileSafetyReasonCode::UnverifiedPersonalLocation
        );
        assert!(!find_c("stray_archive.zip").can_manual_delete);

        assert_eq!(
            find_c("clip_with_io_error.mp4").safety_class,
            FileSafetyClass::UnknownOrUnverified
        );
        assert_eq!(
            find_c("clip_with_io_error.mp4").reason_code,
            FileSafetyReasonCode::UnverifiedIdentityOrRole
        );
        assert!(!find_c("clip_with_io_error.mp4").can_manual_delete);

        // Direct `inspect_manual_delete_targets` rejects unknown writable path & failed metadata with 0 sessions
        for blocked_c in [&unknown_writable_c, &failed_metadata_mp4] {
            let direct = coord
                .inspect_manual_delete_targets(vol_c, &[blocked_c.display().to_string()])
                .expect("direct manual inspect C:");
            assert_eq!(direct.removable_count, 0);
            assert!(direct.session_id.is_empty());
        }

        // 2. On D:, redirected Known Folder (`AliceRedirectedDownloads\release_download.zip`) is eligible,
        //    NON-BINARY `.json` and `.mp4` data files under `ExtractedStudioApp` (`unins000.exe`) are Protected,
        //    and `AliceProjectsOnD\project_backup.tar` is `UnverifiedPersonalLocation` until explicitly verified!
        let d_check = coord
            .inspect_files_safety(
                vol_d,
                &[
                    redirected_known_zip.display().to_string(),
                    unverified_d_file.display().to_string(),
                    custom_app_json.display().to_string(),
                    custom_app_mp4.display().to_string(),
                ],
            )
            .expect("inspect D:");
        let find_d = |leaf: &str| {
            d_check
                .items
                .iter()
                .find(|i| i.requested_path.ends_with(leaf))
                .unwrap()
        };
        assert_eq!(
            find_d("release_download.zip").safety_class,
            FileSafetyClass::OrdinaryEligibleUserFile
        );
        assert!(find_d("release_download.zip").can_manual_delete);

        assert_eq!(
            find_d("project_backup.tar").reason_code,
            FileSafetyReasonCode::UnverifiedPersonalLocation
        );
        assert!(!find_d("project_backup.tar").can_manual_delete);

        for data_leaf in ["templates_catalog.json", "onboarding_guide.mp4"] {
            assert_eq!(
                find_d(data_leaf).safety_class,
                FileSafetyClass::Protected,
                "custom installation data file {data_leaf} must be Protected"
            );
            assert_eq!(
                find_d(data_leaf).reason_code,
                FileSafetyReasonCode::InstalledApplicationOrRuntime
            );
            assert!(!find_d(data_leaf).can_manual_delete);
        }

        let direct_d_blocked = coord
            .inspect_manual_delete_targets(
                vol_d,
                &[
                    unverified_d_file.display().to_string(),
                    custom_app_json.display().to_string(),
                    custom_app_mp4.display().to_string(),
                ],
            )
            .expect("direct manual inspect blocked D:");
        assert_eq!(direct_d_blocked.removable_count, 0);
        assert!(direct_d_blocked.session_id.is_empty());

        // Attempting to register `ExtractedStudioApp` (which has `unins000.exe`) or drive root as a personal folder MUST fail!
        assert!(coord
            .add_verified_personal_root(&d_custom_app_root.display().to_string())
            .is_err());
        assert!(coord
            .add_verified_personal_root(&mount_d.display().to_string())
            .is_err());

        // Explicitly verifying `AliceProjectsOnD` enables manual eligibility for `project_backup.tar`
        coord
            .add_verified_personal_root(&d_custom_projects.display().to_string())
            .expect("verify AliceProjectsOnD");
        let after_verify_d = coord
            .inspect_manual_delete_targets(vol_d, &[unverified_d_file.display().to_string()])
            .expect("inspect verified personal folder on D:");
        assert_eq!(after_verify_d.removable_count, 1);
        assert!(!after_verify_d.session_id.is_empty());

        // 3. File changed since inspection (`changed_since_inspect_mp4`) is skipped safely while
        //    unchanged `eligible_personal_mp4` is removed
        let c_session = coord
            .inspect_manual_delete_targets(
                vol_c,
                &[
                    eligible_personal_mp4.display().to_string(),
                    changed_since_inspect_mp4.display().to_string(),
                ],
            )
            .expect("prepare C: personal files");
        assert_eq!(c_session.removable_count, 2);
        fs::write(
            &changed_since_inspect_mp4,
            b"MODIFIED-AFTER-INSPECTION-LARGER-PAYLOAD",
        )
        .unwrap();

        let del_rep = coord
            .execute_manual_delete(&c_session.session_id)
            .expect("execute C: delete");
        assert_eq!(del_rep.deleted_files_count, 1);
        assert_eq!(del_rep.skipped_files_count, 1);
        assert!(!eligible_personal_mp4.exists());
        assert!(changed_since_inspect_mp4.exists());

        for untouched in [
            &unknown_writable_c,
            &failed_metadata_mp4,
            &custom_app_json,
            &custom_app_mp4,
        ] {
            assert_eq!(fs_ops.delete_attempts_for(untouched), 0);
            assert!(untouched.exists());
        }
    }

    #[test]
    fn v121_followup_handle_bound_quarantine_and_restore_prevent_replacement_collision_and_bookkeeping_loss(
    ) {
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("HandleMoveRoot");
        let app_dir = temp.path().join("HandleMoveAppData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        let temp_sub_parent = alice_temp.join("ns_parent.tmp");
        let alice_vault = mount_c.join(r"Users\Alice\GravityVault");
        let alice_restored = mount_c.join(r"Users\Alice\RestoredClean");
        for d in [&alice_temp, &temp_sub_parent, &alice_vault, &alice_restored] {
            fs::create_dir_all(d).unwrap();
        }

        let replace_src_tmp = alice_temp.join("MSI5001.tmp");
        let changed_parent_tmp = temp_sub_parent.join("MSI5002.tmp");
        let move_io_fail_tmp = alice_temp.join("MSI5003.tmp");
        let roundtrip_tmp = alice_temp.join("MSI5004.tmp");

        write_file_with_real_age(&replace_src_tmp, b"ORIGINAL-CANDIDATE-1", Duration::days(4));
        write_file_with_real_age(
            &changed_parent_tmp,
            b"ORIGINAL-CANDIDATE-2",
            Duration::days(4),
        );
        write_file_with_real_age(
            &move_io_fail_tmp,
            b"ORIGINAL-CANDIDATE-3",
            Duration::days(4),
        );
        write_file_with_real_age(
            &roundtrip_tmp,
            b"VERIFIED-HANDLE-ROUNDTRIP-PAYLOAD",
            Duration::days(4),
        );

        let vol_c = "vol:{handle-quar}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_c,
            &mount_c,
            80 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir,
            logger,
        });
        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                windows_dir: Some(mount_c.join("Windows")),
                system_dir: Some(mount_c.join(r"Windows\System32")),
                system_x86_dir: None,
                program_files_dirs: vec![mount_c.join("Program Files")],
                program_data_dir: None,
                users_root_dir: Some(mount_c.join("Users")),
                public_profile_dir: Some(mount_c.join(r"Users\Public")),
                current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                current_user_local_appdata_dir: Some(mount_c.join(r"Users\Alice\AppData\Local")),
                current_user_roaming_appdata_dir: None,
                current_user_locallow_appdata_dir: None,
                current_user_approved_known_dirs: vec![alice_restored.clone()],
                system_temp_dir: Some(alice_temp.clone()),
                current_exe_path: None,
                gravity_install_dirs: Vec::new(),
                ..Default::default()
            },
        )));
        coord.set_env_path_overrides_for_test(
            Some(mount_c.join(r"Users\Alice")),
            Some(alice_temp.clone()),
        );
        coord
            .set_quarantine_root(Some(&alice_vault.display().to_string()), Some(vol_c))
            .expect("set vault");
        coord
            .add_scope_root(&alice_temp.display().to_string())
            .expect("add temp scope");

        let preview = coord.preview_candidates(Some(vol_c)).expect("preview");
        let cid_for = |leaf: &str| -> String {
            preview
                .candidates
                .iter()
                .find(|c| c.name == leaf)
                .unwrap_or_else(|| panic!("missing candidate {leaf}"))
                .candidate_id
                .clone()
        };

        let confirm_and_move_one = |leaf: &str| -> CleanupBatchReport {
            let ids = vec![cid_for(leaf)];
            let c = coord
                .prepare_cleanup_confirmation(
                    &preview.preview_id,
                    CleanupConfirmationOperation::QuarantineMove,
                    &ids,
                )
                .expect("prepare move confirmation");
            coord
                .execute_move(&c.confirmation_id, &preview.preview_id, &ids)
                .expect("execute move")
        };

        // 1. Source replacement at the EXACT same path right after bookkeeping (before handle open):
        //    `WindowsCleanupFs::move_verified_entry_same_volume` detects NTFS `file_id` mismatch on the
        //    opened handle, refuses `SetFileInformationByHandle`, leaves replacement untouched, and
        //    never reports `moved: true`!
        let replace_target_clone = replace_src_tmp.clone();
        fs_ops.set_before_move_hook(move |_src, _dst| {
            fs::remove_file(&replace_target_clone).unwrap();
            fs::write(&replace_target_clone, b"REPLACEMENT-FILE-MUST-NOT-BE-MOVED").unwrap();
        });
        let rep1 = confirm_and_move_one("MSI5001.tmp");
        assert_eq!(rep1.moved_items_count, 0);
        assert_eq!(rep1.skipped_items_count, 1);
        assert!(!rep1.item_outcomes[0].moved);
        assert_eq!(
            rep1.item_outcomes[0].skip_reason,
            Some(MoveItemSkipReason::ChangedSincePreview)
        );
        assert_eq!(
            fs::read(&replace_src_tmp).unwrap(),
            b"REPLACEMENT-FILE-MUST-NOT-BE-MOVED"
        );

        // 2. Changed parent directory right after bookkeeping (parent swapped/marked reparse):
        let fs_ops_for_parent = Arc::clone(&fs_ops);
        let parent_clone = temp_sub_parent.clone();
        fs_ops.set_before_move_hook(move |_src, _dst| {
            fs_ops_for_parent.mark_as_reparse_junction(&parent_clone);
        });
        let rep2 = confirm_and_move_one("MSI5002.tmp");
        assert_eq!(rep2.moved_items_count, 0);
        assert_eq!(rep2.skipped_items_count, 1);
        assert!(!rep2.item_outcomes[0].moved);
        assert_eq!(
            rep2.item_outcomes[0].skip_reason,
            Some(MoveItemSkipReason::ReparsePointDetected)
        );
        assert_eq!(
            fs::read(&changed_parent_tmp).unwrap(),
            b"ORIGINAL-CANDIDATE-2"
        );

        // 3. Failure after `Moving` SQLite bookkeeping:
        fs_ops.mark_forced_move_io_error(&move_io_fail_tmp);
        let rep3 = confirm_and_move_one("MSI5003.tmp");
        fs_ops.clear_forced_move_io_error(&move_io_fail_tmp);
        assert_eq!(rep3.moved_items_count, 0);
        assert_eq!(rep3.skipped_items_count, 1);
        assert!(!rep3.item_outcomes[0].moved);
        assert_eq!(
            fs::read(&move_io_fail_tmp).unwrap(),
            b"ORIGINAL-CANDIDATE-3"
        );

        // 4. Normal handle-bound Quarantine move (`SetFileInformationByHandle`):
        let orig_probe = fs_ops.probe_entry(&roundtrip_tmp, 4096, false).unwrap();
        let orig_fid = orig_probe.file_id.expect("NTFS file_id");
        let rep4 = confirm_and_move_one("MSI5004.tmp");
        assert_eq!(rep4.moved_items_count, 1);
        assert_eq!(rep4.skipped_items_count, 0);
        assert!(!roundtrip_tmp.exists());

        let ov = coord.get_overview(Some(vol_c)).expect("overview");
        let active_q = ov
            .quarantine_items
            .iter()
            .find(|q| q.state == QuarantineItemState::Quarantined)
            .expect("quarantined MSI5004.tmp");
        let vault_payload_path = PathBuf::from(&active_q.quarantine_payload_path);
        let vault_manifest_path =
            PathBuf::from(&active_q.quarantine_slot_path).join("manifest.json");
        assert!(vault_payload_path.exists());
        assert!(vault_manifest_path.exists());
        // Verify exact same NTFS file object was moved into the vault!
        let vault_probe = fs_ops
            .probe_entry(&vault_payload_path, 4096, false)
            .unwrap();
        assert_eq!(vault_probe.file_id, Some(orig_fid));

        // 5. Destination collision race AFTER `Restoring` SQLite bookkeeping:
        //    Create an existing file at `roundtrip_tmp` right before `SetFileInformationByHandle` runs.
        //    Existing file must NEVER be overwritten, and vault payload + manifest must remain intact!
        let collision_path = roundtrip_tmp.clone();
        fs_ops.set_before_move_hook(move |_src, _dst| {
            fs::write(&collision_path, b"EXISTING-USER-FILE-NEVER-OVERWRITE").unwrap();
        });
        let collided_restore = coord
            .restore_item(&active_q.item_id, RestoreResolutionStrategy::OriginalPath)
            .expect("restore with destination collision race");
        assert!(!collided_restore.restored);
        assert_eq!(
            collided_restore.conflict,
            Some(RestoreConflictKind::DestinationAlreadyExists)
        );
        assert_eq!(
            fs::read(&roundtrip_tmp).unwrap(),
            b"EXISTING-USER-FILE-NEVER-OVERWRITE"
        );
        assert!(vault_payload_path.exists());
        assert!(vault_manifest_path.exists());
        fs::remove_file(&roundtrip_tmp).unwrap();

        // 6. Failure AFTER `Restoring` SQLite bookkeeping preserves vault payload, manifest, and `Quarantined` state!
        fs_ops.mark_forced_move_io_error(&vault_payload_path);
        let failed_restore =
            coord.restore_item(&active_q.item_id, RestoreResolutionStrategy::OriginalPath);
        fs_ops.clear_forced_move_io_error(&vault_payload_path);
        assert!(failed_restore.is_err());
        assert!(vault_payload_path.exists());
        assert!(vault_manifest_path.exists());
        let ov_after_fail = coord.get_overview(Some(vol_c)).unwrap();
        let still_q = ov_after_fail
            .quarantine_items
            .iter()
            .find(|q| q.item_id == active_q.item_id)
            .unwrap();
        assert_eq!(still_q.state, QuarantineItemState::Quarantined);

        // 7. Complete normal handle-bound Restore round trip and confirm NTFS identity + bytes!
        let ok_restore = coord
            .restore_item(&active_q.item_id, RestoreResolutionStrategy::OriginalPath)
            .expect("normal handle-bound restore");
        assert!(ok_restore.restored);
        assert_eq!(
            fs::read(&roundtrip_tmp).unwrap(),
            b"VERIFIED-HANDLE-ROUNDTRIP-PAYLOAD"
        );
        let restored_probe = fs_ops.probe_entry(&roundtrip_tmp, 4096, false).unwrap();
        assert_eq!(restored_probe.file_id, Some(orig_fid));
    }

    #[test]
    fn v121_followup_revokes_cancelled_and_stale_confirmations_in_rust_across_all_transitions() {
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("RevokeRootC");
        let app_dir = temp.path().join("RevokeAppData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let alice_videos = mount_c.join(r"Users\Alice\Videos");
        let alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        fs::create_dir_all(&alice_videos).unwrap();
        fs::create_dir_all(&alice_temp).unwrap();

        let f1 = alice_videos.join("clip_one.mp4");
        let f2 = alice_videos.join("clip_two.mp4");
        fs::write(&f1, b"CLIP-ONE-BYTES").unwrap();
        fs::write(&f2, b"CLIP-TWO-BYTES").unwrap();

        let vol_c = "vol:{revoke-c}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_c,
            &mount_c,
            50 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir,
            logger,
        });
        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                windows_dir: Some(mount_c.join("Windows")),
                system_dir: Some(mount_c.join(r"Windows\System32")),
                system_x86_dir: None,
                program_files_dirs: Vec::new(),
                program_data_dir: None,
                users_root_dir: Some(mount_c.join("Users")),
                public_profile_dir: None,
                current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                current_user_local_appdata_dir: Some(mount_c.join(r"Users\Alice\AppData\Local")),
                current_user_roaming_appdata_dir: None,
                current_user_locallow_appdata_dir: None,
                current_user_approved_known_dirs: vec![alice_videos.clone()],
                system_temp_dir: Some(alice_temp.clone()),
                current_exe_path: None,
                gravity_install_dirs: Vec::new(),
                ..Default::default()
            },
        )));
        coord.set_env_path_overrides_for_test(Some(mount_c.join(r"Users\Alice")), Some(alice_temp));

        let f1_str = f1.display().to_string();
        let f2_str = f2.display().to_string();

        // 1. Explicit cancellation revokes session by ID in Rust -> old session_id cannot execute
        let s_cancel = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f1_str))
            .unwrap();
        assert!(!s_cancel.session_id.is_empty());
        assert_eq!(
            coord.revoke_manual_sessions(Some(&s_cancel.session_id), Some(vol_c)),
            1
        );
        assert!(coord.execute_manual_delete(&s_cancel.session_id).is_err());

        // 2. Volume switch / global invalidation (`None, None`) revokes all pending authorizations
        let s_vol = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f1_str))
            .unwrap();
        assert_eq!(coord.revoke_manual_sessions(None, None), 1);
        assert!(coord.execute_manual_delete(&s_vol.session_id).is_err());

        // 3. Scope switch / selection invalidation / rescan (`None, Some(vol_c)`) revokes volume sessions
        let s_scope = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f1_str))
            .unwrap();
        assert_eq!(coord.revoke_manual_sessions(None, Some(vol_c)), 1);
        assert!(coord.execute_manual_delete(&s_scope.session_id).is_err());

        // 4. Starting a new review for a modified selection supersedes the prior session on that volume
        let s_old_sel = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f1_str))
            .unwrap();
        let s_new_sel = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f2_str))
            .unwrap();
        assert!(coord.execute_manual_delete(&s_old_sel.session_id).is_err());
        let _ = coord.revoke_manual_sessions(Some(&s_new_sel.session_id), Some(vol_c));
        assert!(coord.execute_manual_delete(&s_new_sel.session_id).is_err());

        // 5. Cancellation DURING preparation (late prepare response after cancellation):
        //    Trigger `revoke_manual_sessions` mid-flight while `inspect_manual_delete_targets` is probing `f1`!
        let coord_for_cancel = Arc::clone(&coord);
        fs_ops.set_probe_countdown_trigger(1, move || {
            let _ = coord_for_cancel.revoke_manual_sessions(None, Some("vol:{revoke-c}"));
        });
        let cancelled_mid_prepare = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f1_str))
            .expect("cancelled mid-prepare returns summary with empty session_id");
        assert!(
            cancelled_mid_prepare.session_id.is_empty(),
            "late prepare after cancellation must NOT issue or store a session_id"
        );
        assert_eq!(coord.revoke_manual_sessions(None, None), 0);

        // Zero filesystem delete attempts occurred across all revoked transitions!
        assert_eq!(fs_ops.delete_attempts_for(&f1), 0);
        assert_eq!(fs_ops.delete_attempts_for(&f2), 0);
        assert!(f1.exists());
        assert!(f2.exists());

        // 6. Fresh review after cancellation succeeds once, and single-use blocks replay!
        let fresh = coord
            .inspect_manual_delete_targets(vol_c, std::slice::from_ref(&f1_str))
            .unwrap();
        assert!(!fresh.session_id.is_empty());
        let exec = coord
            .execute_manual_delete(&fresh.session_id)
            .expect("fresh review executes");
        assert_eq!(exec.deleted_files_count, 1);
        assert!(coord.execute_manual_delete(&fresh.session_id).is_err());
        assert!(!f1.exists());
        assert!(f2.exists());
    }

    #[test]
    fn v121_rc3_cleanup_confirmations_enforce_single_use_revocation_and_atomic_preview_publication()
    {
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("Rc3CleanupRevokeC");
        let app_dir = temp.path().join("Rc3CleanupRevokeAppData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        let alice_vault = mount_c.join(r"Users\Alice\GravityVault");
        fs::create_dir_all(&alice_temp).unwrap();
        fs::create_dir_all(&alice_vault).unwrap();

        let f_quar = alice_temp.join("MSI7001.tmp");
        let f_del = alice_temp.join("MSI7002.tmp");
        let f_keep = alice_temp.join("MSI7003.tmp");
        write_file_with_real_age(&f_quar, b"RC3-QUARANTINE-CANDIDATE", Duration::days(5));
        write_file_with_real_age(&f_del, b"RC3-DELETE-CANDIDATE", Duration::days(5));
        write_file_with_real_age(&f_keep, b"RC3-UNSELECTED-CANDIDATE", Duration::days(5));

        let vol_c = "vol:{rc3-cleanup-c}";
        let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
            vol_c,
            &mount_c,
            75 * GIB,
        )]));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let fs_reader = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(
            Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
        ));
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());

        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir,
            logger,
        });
        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                windows_dir: Some(mount_c.join("Windows")),
                system_dir: Some(mount_c.join(r"Windows\System32")),
                system_x86_dir: None,
                program_files_dirs: Vec::new(),
                program_data_dir: None,
                users_root_dir: Some(mount_c.join("Users")),
                public_profile_dir: None,
                current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                current_user_local_appdata_dir: Some(mount_c.join(r"Users\Alice\AppData\Local")),
                current_user_roaming_appdata_dir: None,
                current_user_locallow_appdata_dir: None,
                current_user_approved_known_dirs: vec![alice_vault.clone()],
                system_temp_dir: Some(alice_temp.clone()),
                current_exe_path: None,
                gravity_install_dirs: Vec::new(),
                ..Default::default()
            },
        )));
        coord.set_env_path_overrides_for_test(
            Some(mount_c.join(r"Users\Alice")),
            Some(alice_temp.clone()),
        );
        coord
            .set_quarantine_root(Some(&alice_vault.display().to_string()), Some(vol_c))
            .expect("set vault");
        let scope = coord
            .add_scope_root(&alice_temp.display().to_string())
            .expect("add temp scope");

        // 1. Atomic preview publication race:
        //    Revoking preview right after scanning finishes and immediately BEFORE `preview_registry.lock()`
        //    must prevent registration on BOTH `preview_candidates` and `scan_drive_candidates`!
        let coord_hook_1 = Arc::clone(&coord);
        coord.set_before_register_preview_hook_for_test(move || {
            let _ = coord_hook_1.revoke_preview_session(None, Some("vol:{rc3-cleanup-c}"));
        });
        let revoked_preview = coord
            .preview_candidates(Some(vol_c))
            .expect("preview cancelled during registration");
        assert!(
            revoked_preview.preview_id.is_empty(),
            "revoked preview must return empty preview_id and never publish a stale session"
        );
        if let Some(first_cand) = revoked_preview.candidates.first() {
            assert!(coord
                .prepare_cleanup_confirmation(
                    "forged-or-stale-preview",
                    CleanupConfirmationOperation::PermanentDelete,
                    std::slice::from_ref(&first_cand.candidate_id),
                )
                .is_err());
        }

        let coord_hook_2 = Arc::clone(&coord);
        coord.set_before_register_preview_hook_for_test(move || {
            let _ = coord_hook_2.revoke_preview_session(None, Some("vol:{rc3-cleanup-c}"));
        });
        let revoked_dscan = coord
            .scan_drive_candidates(vol_c)
            .expect("drive scan cancelled during registration");
        assert!(
            revoked_dscan.preview_id.is_empty(),
            "revoked drive scan must return empty preview_id and never publish a stale session"
        );

        // 2. Run clean drive scan and verify unconfirmed / forged / wrong-op / altered-selection rejections
        let scan = coord
            .scan_drive_candidates(vol_c)
            .expect("clean drive scan");
        assert!(!scan.preview_id.is_empty());
        let cid_for = |leaf: &str| -> String {
            scan.candidates
                .iter()
                .find(|c| c.name == leaf)
                .unwrap_or_else(|| panic!("missing candidate {leaf}"))
                .candidate_id
                .clone()
        };
        let quar_ids = vec![cid_for("MSI7001.tmp")];
        let del_ids = vec![cid_for("MSI7002.tmp")];
        let both_ids = vec![cid_for("MSI7001.tmp"), cid_for("MSI7002.tmp")];

        // Empty or forged confirmation IDs fail immediately
        assert!(coord.execute_move("", &scan.preview_id, &quar_ids).is_err());
        assert!(coord
            .execute_move("cconf-forged", &scan.preview_id, &quar_ids)
            .is_err());
        assert!(coord
            .execute_permanent_delete("", &scan.preview_id, &del_ids)
            .is_err());
        assert!(coord
            .execute_permanent_delete("cconf-forged", &scan.preview_id, &del_ids)
            .is_err());

        // Operation mismatch (QuarantineMove confirmation used for PermanentDelete) consumes & rejects!
        let wrong_op_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &del_ids,
            )
            .unwrap();
        assert!(coord
            .execute_permanent_delete(&wrong_op_conf.confirmation_id, &scan.preview_id, &del_ids)
            .is_err());
        // Consumed on failed mismatch attempt -> replay on execute_move also rejected!
        assert!(coord
            .execute_move(&wrong_op_conf.confirmation_id, &scan.preview_id, &del_ids)
            .is_err());

        // Candidate list alteration after confirmation fails with 0 mutations
        let altered_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &del_ids,
            )
            .unwrap();
        assert!(coord
            .execute_permanent_delete(&altered_conf.confirmation_id, &scan.preview_id, &both_ids)
            .is_err());

        // 3. Explicit Cancel / Escape revocation on BOTH modals:
        let cancel_move_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &quar_ids,
            )
            .unwrap();
        assert_eq!(
            coord.revoke_cleanup_confirmations(
                Some(&cancel_move_conf.confirmation_id),
                Some(&scan.preview_id),
                Some(vol_c),
            ),
            1
        );
        assert!(coord
            .execute_move(
                &cancel_move_conf.confirmation_id,
                &scan.preview_id,
                &quar_ids
            )
            .is_err());

        let cancel_del_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &del_ids,
            )
            .unwrap();
        assert_eq!(
            coord.revoke_cleanup_confirmations(
                Some(&cancel_del_conf.confirmation_id),
                Some(&scan.preview_id),
                Some(vol_c),
            ),
            1
        );
        assert!(coord
            .execute_permanent_delete(&cancel_del_conf.confirmation_id, &scan.preview_id, &del_ids)
            .is_err());

        // 4. Drive switch (`revoke_cleanup_confirmations(None, None, Some(vol_c))`) revokes pending
        //    destructive authorization while preserving cached read-only `scan.preview_id` for browsing!
        let drive_switch_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &del_ids,
            )
            .unwrap();
        assert_eq!(
            coord.revoke_cleanup_confirmations(None, None, Some(vol_c)),
            1
        );
        assert!(coord
            .execute_permanent_delete(
                &drive_switch_conf.confirmation_id,
                &scan.preview_id,
                &del_ids
            )
            .is_err());

        // Selection edit (`revoke_cleanup_confirmations(None, Some(&scan.preview_id), Some(vol_c))`)
        // and general scan start (`revoke_cleanup_confirmations(None, None, None)`) also revoke!
        let sel_change_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &quar_ids,
            )
            .unwrap();
        assert_eq!(
            coord.revoke_cleanup_confirmations(None, Some(&scan.preview_id), Some(vol_c)),
            1
        );
        assert!(coord
            .execute_move(
                &sel_change_conf.confirmation_id,
                &scan.preview_id,
                &quar_ids
            )
            .is_err());

        let general_scan_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &del_ids,
            )
            .unwrap();
        assert_eq!(coord.revoke_cleanup_confirmations(None, None, None), 1);
        assert!(coord
            .execute_permanent_delete(
                &general_scan_conf.confirmation_id,
                &scan.preview_id,
                &del_ids
            )
            .is_err());

        // 5. Cancellation DURING `prepare_cleanup_confirmation` (late response after user cancels):
        let coord_mid_prepare = Arc::clone(&coord);
        fs_ops.set_probe_countdown_trigger(1, move || {
            let _ = coord_mid_prepare.revoke_cleanup_confirmations(
                None,
                None,
                Some("vol:{rc3-cleanup-c}"),
            );
        });
        let late_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &del_ids,
            )
            .expect("cancelled mid-prepare returns empty confirmation_id");
        assert!(
            late_conf.confirmation_id.is_empty(),
            "late prepare after cancellation must never register a confirmation session"
        );
        assert_eq!(coord.revoke_cleanup_confirmations(None, None, None), 0);

        // 6. Scope toggle invalidates both the confirmation AND the underlying preview session!
        let scope_conf = coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &quar_ids,
            )
            .unwrap();
        coord
            .set_scope_enabled(&scope.scope_id, false)
            .expect("disable scope");
        coord
            .set_scope_enabled(&scope.scope_id, true)
            .expect("re-enable scope");
        assert!(coord
            .execute_move(&scope_conf.confirmation_id, &scan.preview_id, &quar_ids)
            .is_err());
        assert!(coord
            .prepare_cleanup_confirmation(
                &scan.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &quar_ids
            )
            .is_err());

        // Confirm ZERO filesystem mutations happened across every cancelled/revoked/forged path!
        for untouched in [&f_quar, &f_del, &f_keep] {
            assert_eq!(fs_ops.move_attempts_for(untouched), 0);
            assert_eq!(fs_ops.delete_attempts_for(untouched), 0);
            assert!(untouched.exists());
        }

        // 7. Genuine fresh scan + explicit confirmations for Quarantine Move AND Permanent Delete work once,
        //    and single-use blocks replay!
        let fresh_scan = coord
            .preview_candidates(Some(vol_c))
            .expect("fresh preview");
        let fresh_cid = |leaf: &str| -> String {
            fresh_scan
                .candidates
                .iter()
                .find(|c| c.name == leaf)
                .unwrap()
                .candidate_id
                .clone()
        };
        let fresh_quar_ids = vec![fresh_cid("MSI7001.tmp")];
        let fresh_del_ids = vec![fresh_cid("MSI7002.tmp")];

        let ok_move_conf = coord
            .prepare_cleanup_confirmation(
                &fresh_scan.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &fresh_quar_ids,
            )
            .expect("fresh move confirmation");
        let move_rep = coord
            .execute_move(
                &ok_move_conf.confirmation_id,
                &fresh_scan.preview_id,
                &fresh_quar_ids,
            )
            .expect("execute fresh move");
        assert_eq!(move_rep.moved_items_count, 1);
        assert!(coord
            .execute_move(
                &ok_move_conf.confirmation_id,
                &fresh_scan.preview_id,
                &fresh_quar_ids
            )
            .is_err());

        let ok_del_conf = coord
            .prepare_cleanup_confirmation(
                &fresh_scan.preview_id,
                CleanupConfirmationOperation::PermanentDelete,
                &fresh_del_ids,
            )
            .expect("fresh delete confirmation");
        let del_rep = coord
            .execute_permanent_delete(
                &ok_del_conf.confirmation_id,
                &fresh_scan.preview_id,
                &fresh_del_ids,
            )
            .expect("execute fresh delete");
        assert_eq!(del_rep.deleted_files_count, 1);
        assert!(coord
            .execute_permanent_delete(
                &ok_del_conf.confirmation_id,
                &fresh_scan.preview_id,
                &fresh_del_ids
            )
            .is_err());

        assert!(!f_quar.exists());
        assert!(!f_del.exists());
        assert!(f_keep.exists());
    }

    #[test]
    fn v121_rc3_post_rename_faults_preserve_recovery_records_and_reconcile_on_reopen() {
        use crate::platform::{PostRenameFault, StaticSafetyEnvProvider};

        let temp = tempfile::tempdir().expect("tempdir");
        let mount_c = temp.path().join("Rc3PostRenameRoot");
        let app_dir = temp.path().join("Rc3PostRenameAppData");
        fs::create_dir_all(&mount_c).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let alice_temp = mount_c.join(r"Users\Alice\AppData\Local\Temp");
        let alice_vault = mount_c.join(r"Users\Alice\GravityVault");
        fs::create_dir_all(&alice_temp).unwrap();
        fs::create_dir_all(&alice_vault).unwrap();

        let f_move_fault_io = alice_temp.join("MSI8001.tmp");
        let f_move_fault_path = alice_temp.join("MSI8002.tmp");
        let f_pre_fail = alice_temp.join("MSI8003.tmp");
        let bytes_1 = b"RC3-POST-RENAME-MOVE-FAULT-IO-PAYLOAD";
        let bytes_2 = b"RC3-POST-RENAME-MOVE-FAULT-UNEXPECTED-PATH-PAYLOAD";
        let bytes_3 = b"RC3-PRE-MUTATION-FAILURE-PAYLOAD";
        write_file_with_real_age(&f_move_fault_io, bytes_1, Duration::days(5));
        write_file_with_real_age(&f_move_fault_path, bytes_2, Duration::days(5));
        write_file_with_real_age(&f_pre_fail, bytes_3, Duration::days(5));

        let vol_c = "vol:{rc3-post-rename}";
        let fs_ops = TestableCleanupFs::new(vol_c, mount_c.clone());
        let fid_1 = fs_ops
            .probe_entry(&f_move_fault_io, 4096, false)
            .unwrap()
            .file_id
            .expect("NTFS file_id 1");
        let fid_2 = fs_ops
            .probe_entry(&f_move_fault_path, 4096, false)
            .unwrap()
            .file_id
            .expect("NTFS file_id 2");
        let fid_3 = fs_ops
            .probe_entry(&f_pre_fail, 4096, false)
            .unwrap()
            .file_id
            .expect("NTFS file_id 3");

        let build_coordinator = |fs_ops_ref: &Arc<TestableCleanupFs>| -> Arc<CleanupCoordinator> {
            let drives = Arc::new(MockDriveProvider::new(vec![make_mock_volume(
                vol_c,
                &mount_c,
                80 * GIB,
            )]));
            let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
            let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
            let fs_reader = Arc::new(WindowsFsEntryReader::new());
            let scanner = Arc::new(ScanCoordinator::new(
                Arc::clone(&fs_reader) as Arc<dyn FsEntryReader>
            ));
            let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
                db,
                drives,
                fs_reader,
                fs_ops: Arc::clone(fs_ops_ref) as Arc<dyn CleanupFsOps>,
                scanner,
                instance_guard: MockInstanceHandle::new_exclusive(),
                app_local_data_dir: app_dir.clone(),
                logger,
            });
            coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
                SafetyEnvironmentSnapshot {
                    windows_dir: Some(mount_c.join("Windows")),
                    system_dir: Some(mount_c.join(r"Windows\System32")),
                    system_x86_dir: None,
                    program_files_dirs: Vec::new(),
                    program_data_dir: None,
                    users_root_dir: Some(mount_c.join("Users")),
                    public_profile_dir: None,
                    current_user_profile_dir: Some(mount_c.join(r"Users\Alice")),
                    current_user_local_appdata_dir: Some(
                        mount_c.join(r"Users\Alice\AppData\Local"),
                    ),
                    current_user_roaming_appdata_dir: None,
                    current_user_locallow_appdata_dir: None,
                    current_user_approved_known_dirs: vec![alice_vault.clone()],
                    system_temp_dir: Some(alice_temp.clone()),
                    current_exe_path: None,
                    gravity_install_dirs: Vec::new(),
                    ..Default::default()
                },
            )));
            coord.set_env_path_overrides_for_test(
                Some(mount_c.join(r"Users\Alice")),
                Some(alice_temp.clone()),
            );
            coord
        };

        let coord = build_coordinator(&fs_ops);
        coord
            .set_quarantine_root(Some(&alice_vault.display().to_string()), Some(vol_c))
            .expect("set vault");
        coord
            .add_scope_root(&alice_temp.display().to_string())
            .expect("add temp scope");

        let preview = coord.preview_candidates(Some(vol_c)).expect("preview");
        let cid_for = |leaf: &str| -> String {
            preview
                .candidates
                .iter()
                .find(|c| c.name == leaf)
                .unwrap_or_else(|| panic!("missing candidate {leaf}"))
                .candidate_id
                .clone()
        };

        // 1. Pre-mutation move failure leaves source untouched (`fid_3`, `bytes_3`), marks DB row
        //    `AbortedSourceIntact` (NOT `NeedsRecovery`), and cleans up the empty slot cleanly!
        fs_ops.mark_forced_move_io_error(&f_pre_fail);
        let pre_ids = vec![cid_for("MSI8003.tmp")];
        let pre_conf = coord
            .prepare_cleanup_confirmation(
                &preview.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &pre_ids,
            )
            .unwrap();
        let pre_batch = coord
            .execute_move(&pre_conf.confirmation_id, &preview.preview_id, &pre_ids)
            .expect("pre-mutation move fail");
        fs_ops.clear_forced_move_io_error(&f_pre_fail);
        assert_eq!(pre_batch.moved_items_count, 0);
        assert_eq!(pre_batch.skipped_items_count, 1);
        assert!(f_pre_fail.exists());
        assert_eq!(fs::read(&f_pre_fail).unwrap(), bytes_3);
        assert_eq!(
            fs_ops
                .probe_entry(&f_pre_fail, 4096, false)
                .unwrap()
                .file_id,
            Some(fid_3)
        );
        let pre_items = coord.get_overview(Some(vol_c)).unwrap().quarantine_items;
        assert_eq!(pre_items.len(), 1);
        assert_eq!(pre_items[0].state, QuarantineItemState::AbortedSourceIntact);
        assert!(!Path::new(&pre_items[0].quarantine_slot_path)
            .join("manifest.json")
            .exists());

        // 2. Post-rename move fault #1 (`PostRenameFault::PathQueryError`) AFTER actual Win32
        //    `SetFileInformationByHandle` rename commits:
        fs_ops.inject_next_post_rename_fault(PostRenameFault::PathQueryError(
            "simulated handle-path query error after SetFileInformationByHandle".into(),
        ));
        let ids_1 = vec![cid_for("MSI8001.tmp")];
        let conf_1 = coord
            .prepare_cleanup_confirmation(
                &preview.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &ids_1,
            )
            .unwrap();
        let batch_1 = coord
            .execute_move(&conf_1.confirmation_id, &preview.preview_id, &ids_1)
            .expect("move with post-rename PathQueryError");
        // Must NEVER falsely claim source is intact OR falsely report a verified clean move!
        assert_eq!(batch_1.moved_items_count, 0);
        assert_eq!(batch_1.skipped_items_count, 1);
        assert!(!batch_1.item_outcomes[0].moved);
        assert!(
            !batch_1.item_outcomes[0]
                .message
                .to_ascii_lowercase()
                .contains("source intact"),
            "must never claim source remained intact after kernel rename"
        );
        // Real Win32 rename DID move the exact NTFS file object into the Quarantine slot!
        assert!(!f_move_fault_io.exists());

        // 3. Post-rename move fault #2 (`PostRenameFault::UnexpectedResolvedPath`) AFTER actual
        //    Win32 `SetFileInformationByHandle` rename commits:
        fs_ops.inject_next_post_rename_fault(PostRenameFault::UnexpectedResolvedPath(
            alice_vault.join("unexpected_resolved_target"),
        ));
        let ids_2 = vec![cid_for("MSI8002.tmp")];
        let conf_2 = coord
            .prepare_cleanup_confirmation(
                &preview.preview_id,
                CleanupConfirmationOperation::QuarantineMove,
                &ids_2,
            )
            .unwrap();
        let batch_2 = coord
            .execute_move(&conf_2.confirmation_id, &preview.preview_id, &ids_2)
            .expect("move with post-rename UnexpectedResolvedPath");
        assert_eq!(batch_2.moved_items_count, 0);
        assert_eq!(batch_2.skipped_items_count, 1);
        assert!(!f_move_fault_path.exists());

        // Verify DB state, recovery visibility, preserved bytes, NTFS file_id, and preserved `manifest.json`
        // (and verify `cleanup_empty_quarantine_slot` ALSO preserves `manifest.json` when payload probe errors!)
        let ov_mid = coord
            .get_overview(Some(vol_c))
            .expect("overview after faults");
        let rec_1 = ov_mid
            .quarantine_items
            .iter()
            .find(|q| q.original_path.ends_with("MSI8001.tmp"))
            .expect("recovery item 1");
        let rec_2 = ov_mid
            .quarantine_items
            .iter()
            .find(|q| q.original_path.ends_with("MSI8002.tmp"))
            .expect("recovery item 2");
        assert_eq!(rec_1.state, QuarantineItemState::NeedsRecovery);
        assert_eq!(rec_2.state, QuarantineItemState::NeedsRecovery);
        assert!(rec_1.payload_present_on_disk);
        assert!(rec_2.payload_present_on_disk);

        let slot_1 = PathBuf::from(&rec_1.quarantine_slot_path);
        let payload_1 = PathBuf::from(&rec_1.quarantine_payload_path);
        let manifest_1 = slot_1.join("manifest.json");
        let slot_2 = PathBuf::from(&rec_2.quarantine_slot_path);
        let payload_2 = PathBuf::from(&rec_2.quarantine_payload_path);
        let manifest_2 = slot_2.join("manifest.json");

        assert!(manifest_1.exists() && manifest_2.exists());
        assert_eq!(fs::read(&payload_1).unwrap(), bytes_1);
        assert_eq!(fs::read(&payload_2).unwrap(), bytes_2);
        assert_eq!(
            fs_ops.probe_entry(&payload_1, 4096, false).unwrap().file_id,
            Some(fid_1)
        );
        assert_eq!(
            fs_ops.probe_entry(&payload_2, 4096, false).unwrap().file_id,
            Some(fid_2)
        );

        // Even if `probe_entry` fails with an I/O error on `payload_1`, `cleanup_empty_quarantine_slot`
        // treats failed probes as UNCERTAIN (never absence) and preserves `manifest_1`!
        fs_ops.mark_probe_io_error(&payload_1);
        fs_ops.cleanup_empty_quarantine_slot(&slot_1);
        fs_ops.clear_probe_io_error(&payload_1);
        assert!(
            manifest_1.exists(),
            "manifest.json must NEVER be deleted when payload status is uncertain"
        );

        // 4. Reopen a fresh `CleanupCoordinator` on the same SQLite DB and run `recover_interrupted_items_on_startup()`:
        //    Both `NeedsRecovery` move items reconcile cleanly to `Quarantined` via verified `file_id` + `manifest.json`!
        drop(coord);
        let coord_reopen_1 = build_coordinator(&fs_ops);
        coord_reopen_1
            .recover_interrupted_items_on_startup()
            .expect("reconcile post-rename moves on startup");
        let ov_reconciled = coord_reopen_1
            .get_overview(Some(vol_c))
            .expect("overview after startup reconciliation");
        assert!(ov_reconciled.startup_recovery_notice.is_some());
        for leaf in ["MSI8001.tmp", "MSI8002.tmp"] {
            let q = ov_reconciled
                .quarantine_items
                .iter()
                .find(|q| q.original_path.ends_with(leaf))
                .expect("reconciled item");
            assert_eq!(
                q.state,
                QuarantineItemState::Quarantined,
                "expected reconciled Quarantined state for {}",
                q.original_path
            );
            assert!(q.payload_present_on_disk);
        }

        // 5. Pre-mutation Restore failure leaves vault payload + manifest untouched and reverts DB to `Quarantined`
        //    with `restored_to_path == None`:
        fs_ops.mark_forced_move_io_error(&payload_1);
        let pre_restore_err =
            coord_reopen_1.restore_item(&rec_1.item_id, RestoreResolutionStrategy::OriginalPath);
        fs_ops.clear_forced_move_io_error(&payload_1);
        assert!(pre_restore_err.is_err());
        assert!(payload_1.exists() && manifest_1.exists());
        assert!(!f_move_fault_io.exists());
        let after_pre_restore = coord_reopen_1
            .get_overview(Some(vol_c))
            .unwrap()
            .quarantine_items
            .into_iter()
            .find(|q| q.item_id == rec_1.item_id)
            .unwrap();
        assert_eq!(after_pre_restore.state, QuarantineItemState::Quarantined);
        assert_eq!(after_pre_restore.restored_to_path, None);

        // 6. Post-rename Restore fault (`PostRenameFault::PathQueryError`) AFTER actual Win32
        //    `SetFileInformationByHandle` restores `payload_1` back to `f_move_fault_io`:
        fs_ops.inject_next_post_rename_fault(PostRenameFault::PathQueryError(
            "simulated post-rename path query failure on restore".into(),
        ));
        let post_restore_res =
            coord_reopen_1.restore_item(&rec_1.item_id, RestoreResolutionStrategy::OriginalPath);
        // Must return Err (never report `restored: true`) AND must NOT claim payload remains safely in the vault!
        let err_text = post_restore_res
            .expect_err("post-rename restore fault must surface reconciliation notice")
            .to_string();
        assert!(
            !err_text.to_ascii_lowercase().contains("remains safely in"),
            "must never falsely claim payload remains in vault after kernel rename: {err_text}"
        );
        // Real Win32 rename DID restore the exact NTFS file object to `f_move_fault_io`!
        assert!(f_move_fault_io.exists());
        assert!(!payload_1.exists());
        assert_eq!(fs::read(&f_move_fault_io).unwrap(), bytes_1);
        assert_eq!(
            fs_ops
                .probe_entry(&f_move_fault_io, 4096, false)
                .unwrap()
                .file_id,
            Some(fid_1)
        );
        // `manifest.json` is preserved on disk and DB state is `NeedsRecovery` (NEVER reverted to `Quarantined`!)
        assert!(manifest_1.exists());
        let mid_restore_item = coord_reopen_1
            .get_overview(Some(vol_c))
            .unwrap()
            .quarantine_items
            .into_iter()
            .find(|q| q.item_id == rec_1.item_id)
            .unwrap();
        assert_eq!(mid_restore_item.state, QuarantineItemState::NeedsRecovery);
        assert_eq!(
            mid_restore_item.restored_to_path.as_deref(),
            Some(f_move_fault_io.display().to_string().as_str())
        );

        // 7. Reopen a fresh `CleanupCoordinator` and run `recover_interrupted_items_on_startup()`:
        //    Reconciles `rec_1` from `NeedsRecovery -> Restored` using verified NTFS `file_id` + `manifest.json`
        //    and removes the now-verified empty slot (`manifest_1`), while `rec_2` stays `Quarantined`!
        drop(coord_reopen_1);
        let coord_reopen_2 = build_coordinator(&fs_ops);
        coord_reopen_2
            .recover_interrupted_items_on_startup()
            .expect("reconcile post-rename restore on startup");
        let ov_final = coord_reopen_2.get_overview(Some(vol_c)).unwrap();
        let final_1 = ov_final
            .quarantine_items
            .iter()
            .find(|q| q.item_id == rec_1.item_id)
            .unwrap();
        let final_2 = ov_final
            .quarantine_items
            .iter()
            .find(|q| q.item_id == rec_2.item_id)
            .unwrap();
        assert_eq!(final_1.state, QuarantineItemState::Restored);
        assert!(!manifest_1.exists());
        assert_eq!(fs::read(&f_move_fault_io).unwrap(), bytes_1);
        assert_eq!(final_2.state, QuarantineItemState::Quarantined);
        assert_eq!(fs::read(&payload_2).unwrap(), bytes_2);
    }

    #[test]
    fn declines_all_destructive_commands_in_fail_closed_read_only_mode_on_linux_and_macos() {
        use crate::domain::platform::PlatformCapabilities;
        use crate::platform::StaticSafetyEnvProvider;

        let temp = tempfile::tempdir().expect("tempdir");
        let app_dir = temp.path().join("app_data");
        let mount_c = temp.path().join("posix_sim_root");
        let videos_dir = mount_c.join("Videos");
        fs::create_dir_all(&videos_dir).unwrap();
        let user_file = videos_dir.join("clip.mp4");
        fs::write(&user_file, b"untouched-posix-user-file").unwrap();

        let vol_id = "vol:{posix-sim}";
        let fs_ops = TestableCleanupFs::new(vol_id, mount_c.clone());
        let drives: Arc<dyn DriveProvider> =
            Arc::new(MockDriveProvider::new(vec![make_mock_volume(
                vol_id,
                &mount_c,
                60 * GIB,
            )]));
        let reader: Arc<dyn FsEntryReader> = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(Arc::clone(&reader)));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader: reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir,
            logger,
        });

        for non_win_os in [HostOsFamily::Linux, HostOsFamily::Macos] {
            let caps = PlatformCapabilities::for_host(non_win_os, "x86_64", true, true);
            assert!(!caps.supports_verified_manual_delete);
            assert!(!caps.supports_verified_cleanup_delete);
            assert!(!caps.supports_verified_quarantine);
            assert!(caps.supports_read_only_cleanup_inspection);
            assert!(caps.destructive_read_only_reason.is_some());

            coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
                SafetyEnvironmentSnapshot {
                    os_family: non_win_os,
                    current_uid: Some(1000),
                    current_user_approved_known_dirs: vec![videos_dir.clone()],
                    ..Default::default()
                },
            )));

            let p_str = user_file.display().to_string();
            assert!(coord
                .inspect_manual_delete_targets(vol_id, std::slice::from_ref(&p_str))
                .is_err());
            assert!(coord.execute_manual_delete("forged-session").is_err());
            assert!(coord
                .prepare_cleanup_confirmation(
                    "prev-1",
                    CleanupConfirmationOperation::PermanentDelete,
                    &["cand-1".into()]
                )
                .is_err());
            assert!(coord
                .prepare_cleanup_confirmation(
                    "prev-1",
                    CleanupConfirmationOperation::QuarantineMove,
                    &["cand-1".into()]
                )
                .is_err());
            assert!(coord
                .execute_permanent_delete("cconf-1", "prev-1", &["cand-1".into()])
                .is_err());
            assert!(coord
                .execute_move("cconf-1", "prev-1", &["cand-1".into()])
                .is_err());
            assert!(coord
                .restore_item("qitem-1", RestoreResolutionStrategy::OriginalPath)
                .is_err());
            assert!(coord
                .set_quarantine_root(Some(&videos_dir.display().to_string()), Some(vol_id))
                .is_err());
        }

        assert_eq!(fs_ops.delete_attempts_for(&user_file), 0);
        assert_eq!(fs_ops.move_attempts_for(&user_file), 0);
        assert_eq!(fs::read(&user_file).unwrap(), b"untouched-posix-user-file");
    }

    #[test]
    fn direct_management_recycles_deletes_folders_standalone_apps_and_blocks_junction_to_protected_target(
    ) {
        use crate::domain::cleanup::{FileSafetyReasonCode, ManualRemovalMode};
        use crate::platform::StaticSafetyEnvProvider;
        use std::process::Command;

        let temp = tempfile::tempdir().expect("tempdir");
        let app_dir = temp.path().join("app_data");
        let mount_d = temp.path().join("drive_d");
        let mock_bin = temp.path().join("mock_recycle_bin");
        let user_profile = mount_d.join("Users").join("TestUser");
        let downloads = user_profile.join("Downloads");

        // 1. Disposable personal file & subfolder (Recycle Bin + Permanent Delete + Cancel)
        let personal_file = downloads.join("clip_to_recycle.mp4");
        let personal_dir = downloads.join("old_exports");
        let cancel_file = downloads.join("keep_on_cancel.txt");
        fs::create_dir_all(&personal_dir).unwrap();
        fs::write(&personal_file, vec![b'R'; 16_384]).unwrap();
        fs::write(personal_dir.join("export_a.bin"), vec![b'E'; 8_192]).unwrap();
        fs::write(&cancel_file, b"must-survive-cancel").unwrap();

        // 2. Verified standalone / portable app folder on secondary drive (outside Known Folders!)
        let portable_dir = mount_d.join("PortableTools").join("FastViewer");
        fs::create_dir_all(portable_dir.join("plugins")).unwrap();
        fs::write(portable_dir.join("FastViewer.exe"), b"MZ-portable-exe").unwrap();
        fs::write(portable_dir.join("plugins").join("codec.dll"), b"dll-data").unwrap();

        // 3. Registered installed app folder (MUST be blocked from raw file/folder deletion!)
        let registered_app_dir = mount_d.join("InstalledSoftware").join("AcmeSuite");
        fs::create_dir_all(&registered_app_dir).unwrap();
        fs::write(
            registered_app_dir.join("AcmeSuite.exe"),
            b"MZ-installed-exe",
        )
        .unwrap();

        // 4. Protected target on secondary drive + folder containing a REAL Windows NTFS junction
        //    pointing to that protected directory!
        let protected_win_dir = mount_d.join("Windows").join("System32");
        fs::create_dir_all(&protected_win_dir).unwrap();
        let protected_target_file = protected_win_dir.join("critical_driver.sys");
        fs::write(&protected_target_file, b"windows-critical-bytes").unwrap();

        let folder_with_junction = downloads.join("sneaky_folder_with_junction");
        fs::create_dir_all(&folder_with_junction).unwrap();
        fs::write(folder_with_junction.join("normal.txt"), b"ordinary").unwrap();
        let junction_path = folder_with_junction.join("link_to_sys");
        let mklink_ok = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_path.display().to_string(),
                &protected_win_dir.display().to_string(),
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !mklink_ok {
            fs::create_dir_all(&junction_path).unwrap();
        }

        let vol_d = "vol:{direct-mgmt-d}";
        let fs_ops = TestableCleanupFs::new(vol_d, mount_d.clone());
        if !mklink_ok {
            fs_ops.mark_as_reparse_junction(&junction_path);
        }
        fs_ops.set_mock_recycle_dir(Some(mock_bin.clone()));

        let drives: Arc<dyn DriveProvider> =
            Arc::new(MockDriveProvider::new(vec![make_mock_volume(
                vol_d,
                &mount_d,
                120 * GIB,
            )]));
        let reader: Arc<dyn FsEntryReader> = Arc::new(WindowsFsEntryReader::new());
        let scanner = Arc::new(ScanCoordinator::new(Arc::clone(&reader)));
        let db = Arc::new(Database::open(app_dir.join("gravity.db")).unwrap());
        let logger = Arc::new(BoundedLogger::new(app_dir.join("logs")).unwrap());
        let coord = CleanupCoordinator::new(CleanupCoordinatorDeps {
            db,
            drives,
            fs_reader: reader,
            fs_ops: Arc::clone(&fs_ops) as Arc<dyn CleanupFsOps>,
            scanner,
            instance_guard: MockInstanceHandle::new_exclusive(),
            app_local_data_dir: app_dir,
            logger,
        });

        coord.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot {
                os_family: HostOsFamily::Windows,
                windows_dir: Some(mount_d.join("Windows")),
                system_dir: Some(protected_win_dir.clone()),
                current_user_profile_dir: Some(user_profile.clone()),
                current_user_approved_known_dirs: vec![downloads.clone()],
                ..Default::default()
            },
        )));
        let reg_dir_clone = registered_app_dir.clone();
        coord.set_registered_app_dirs_provider(Arc::new(move || vec![reg_dir_clone.clone()]));

        // A. Cancellation revokes session and leaves file completely untouched!
        let cancel_insp = coord
            .inspect_manual_removal_targets(
                vol_d,
                &[cancel_file.display().to_string()],
                ManualRemovalMode::RecycleBin,
            )
            .expect("inspect cancel target");
        assert_eq!(cancel_insp.removable_count, 1);
        assert_eq!(cancel_insp.removal_mode, ManualRemovalMode::RecycleBin);
        coord.revoke_manual_sessions(Some(&cancel_insp.session_id), None);
        assert!(coord
            .execute_manual_delete(&cancel_insp.session_id)
            .is_err());
        assert!(cancel_file.exists());

        // B. Recycle Bin unavailable NEVER silently permanently deletes — leaves file intact!
        fs_ops.set_force_recycle_unavailable(Some(
            "Windows Recycle Bin is disabled or unsupported on this volume.".into(),
        ));
        let unavail_insp = coord
            .inspect_manual_removal_targets(
                vol_d,
                &[personal_file.display().to_string()],
                ManualRemovalMode::RecycleBin,
            )
            .expect("inspect for recycle bin");
        let unavail_report = coord
            .execute_manual_delete(&unavail_insp.session_id)
            .expect("returns structured skipped report");
        assert_eq!(unavail_report.removal_mode, ManualRemovalMode::RecycleBin);
        assert_eq!(unavail_report.deleted_files_count, 0);
        assert_eq!(unavail_report.skipped_files_count, 1);
        assert_eq!(unavail_report.recycle_bin_unavailable_paths.len(), 1);
        assert_eq!(
            unavail_report.item_outcomes[0].skip_reason,
            Some(DeleteItemSkipReason::RecycleBinUnavailable)
        );
        assert!(
            personal_file.exists(),
            "file must stay untouched when Recycle Bin is unavailable"
        );
        assert_eq!(
            fs_ops.permanent_delete_call_count(),
            0,
            "unavailable Recycle Bin must NEVER fall back to permanent deletion"
        );

        // B2. Unverified Recycle Bin outcome (e.g., item not verified inside $Recycle.Bin)
        //     must NEVER be reported as success and NEVER trigger permanent deletion!
        fs_ops.set_force_recycle_unavailable(None);
        fs_ops.set_force_recycle_io_error(Some(
            "Windows Recycle Bin did not confirm a verified Recycle Bin destination for this item."
                .into(),
        ));
        let unverified_insp = coord
            .inspect_manual_removal_targets(
                vol_d,
                &[personal_file.display().to_string()],
                ManualRemovalMode::RecycleBin,
            )
            .expect("inspect for unverified recycle");
        let unverified_report = coord
            .execute_manual_delete(&unverified_insp.session_id)
            .expect("returns structured error report");
        assert_eq!(
            unverified_report.removal_mode,
            ManualRemovalMode::RecycleBin
        );
        assert_eq!(unverified_report.deleted_files_count, 0);
        assert_eq!(unverified_report.skipped_files_count, 1);
        assert!(unverified_report.recycle_bin_unavailable_paths.is_empty());
        assert_eq!(
            unverified_report.item_outcomes[0].skip_reason,
            Some(DeleteItemSkipReason::IoError)
        );
        assert_eq!(
            fs_ops.permanent_delete_call_count(),
            0,
            "unverified Recycle Bin failure must NEVER fall back to permanent deletion"
        );
        assert!(personal_file.exists());
        fs_ops.set_force_recycle_io_error(None);

        // C. Recycle Bin enabled moves personal file cleanly to Recycle Bin!
        fs_ops.set_force_recycle_unavailable(None);
        let recycle_insp = coord
            .inspect_manual_removal_targets(
                vol_d,
                &[personal_file.display().to_string()],
                ManualRemovalMode::RecycleBin,
            )
            .expect("inspect for recycle");
        let recycle_report = coord
            .execute_manual_delete(&recycle_insp.session_id)
            .expect("recycle succeeds");
        assert_eq!(recycle_report.deleted_files_count, 1);
        assert_eq!(recycle_report.skipped_files_count, 0);
        assert!(!personal_file.exists());

        // D. Permanent deletion removes personal folder AND verified standalone portable app folder!
        let folder_insp = coord
            .inspect_manual_removal_targets(
                vol_d,
                &[
                    personal_dir.display().to_string(),
                    portable_dir.display().to_string(),
                ],
                ManualRemovalMode::PermanentDelete,
            )
            .expect("inspect folders for permanent delete");
        assert_eq!(folder_insp.removable_count, 2);
        assert_eq!(folder_insp.blocked_count, 0);
        assert!(folder_insp
            .eligible_targets
            .iter()
            .any(|t| t.reason_code == FileSafetyReasonCode::StandalonePortableApp));
        let folder_report = coord
            .execute_manual_delete(&folder_insp.session_id)
            .expect("permanent folder delete succeeds");
        assert_eq!(folder_report.deleted_files_count, 2);
        assert!(!personal_dir.exists());
        assert!(!portable_dir.exists());

        // E. Backend MUST block:
        //    1) Protected file (`D:\Windows\System32\critical_driver.sys`)
        //    2) Folder containing a junction pointing to that protected folder!
        //    3) Registered installed app directory (`D:\InstalledSoftware\AcmeSuite`)!
        let blocked_insp = coord
            .inspect_manual_removal_targets(
                vol_d,
                &[
                    protected_target_file.display().to_string(),
                    folder_with_junction.display().to_string(),
                    registered_app_dir.display().to_string(),
                ],
                ManualRemovalMode::PermanentDelete,
            )
            .expect("blocked inspection returns excluded summary");
        assert_eq!(blocked_insp.removable_count, 0);
        assert_eq!(blocked_insp.blocked_count, 3);
        assert!(blocked_insp.session_id.is_empty());
        assert!(blocked_insp
            .excluded_targets
            .iter()
            .any(|t| t.reason_code == FileSafetyReasonCode::ContainsProtectedItems));
        assert!(blocked_insp
            .excluded_targets
            .iter()
            .any(|t| t.reason_code == FileSafetyReasonCode::InstalledApplicationOrRuntime));

        // Every blocked target AND the junction's protected target MUST survive untouched!
        assert!(protected_target_file.exists());
        assert_eq!(
            fs::read(&protected_target_file).unwrap(),
            b"windows-critical-bytes"
        );
        assert!(folder_with_junction.exists());
        assert!(registered_app_dir.exists());
        assert!(cancel_file.exists());
    }
}
