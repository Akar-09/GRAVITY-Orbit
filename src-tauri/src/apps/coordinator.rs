#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, SecondsFormat, Utc};

use crate::apps::discovery::{build_installed_apps_catalog, BuiltCatalog, ResolvedCatalogEntry};
use crate::db::{scans_repo, trees_repo, Database};
use crate::domain::drive::{StableIdKind, VolumeInfo, VolumeStatus};
use crate::domain::error::{AppError, AppResult};
use crate::domain::installed_apps::{
    compute_signed_free_space_delta, InstalledAppsDiscoveryResponse, InstalledEntryKind,
    MeasurementIssueKind, UninstallBaselineSnapshot, UninstallCompletionVerification,
    UninstallRouteKind, UninstallSessionStatus, UninstallSpaceMeasurement,
    UninstallTrackingSession,
};
use crate::domain::platform::{normalize_path_key_for_os, HostOsFamily};
use crate::domain::scan::ScanOutcome;
use crate::logging::BoundedLogger;
use crate::platform::{
    DirectUninstallExecutionOutcome, DirectUninstallPlan, DriveProvider, InstalledAppProvider,
    LauncherHandoffError, SafetyEnvironmentProvider,
};
use crate::scanner::{ScanCoordinator, ScanTreeIndex};

const OTHER_DISK_ACTIVITY_NOTE: &str =
    "Other disk activity (Windows updates, browser caches, downloads, or shadow copies) can also affect this volume's free space.";

const UNSTABLE_BASELINE_REASON: &str =
    "Windows only reported a drive-letter mount fallback for this volume rather than a stable volume ID, so a reliable before-and-after free-space baseline is unavailable.";

const PARTIAL_SCAN_COVERAGE_NOTE: &str =
    "The post-uninstall folder scan view is partial because some folders were skipped or inaccessible. Free before and Free after still reflect fresh Windows volume-wide readings.";

#[derive(Debug, Clone)]
struct StoredUninstallSession {
    session: UninstallTrackingSession,
    started_at: DateTime<Utc>,
    tracked_rescan_scan_id: Option<String>,
}

#[derive(Debug, Default)]
struct SessionRegistryState {
    transition_epoch: u64,
    active_session_id: Option<String>,
    sessions: HashMap<String, StoredUninstallSession>,
}

fn has_stable_volume_identity(vol: &VolumeInfo) -> bool {
    vol.is_stable_id && vol.stable_id_kind != StableIdKind::MountFallback
}

fn baseline_has_valid_stable_reading(baseline: Option<&UninstallBaselineSnapshot>) -> bool {
    baseline.is_some_and(|b| b.is_stable_volume_id && b.free_bytes_before.is_some())
}

fn parse_rfc3339_utc(raw: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.with_timezone(&Utc))
}

/// Authoritative backend coordinator for Windows installed app/game discovery, allowlisted
/// Settings/launcher handoff, and verified volume free-space baseline/after measurement.
/// Deliberately holds ZERO references to file-deletion or Quarantine mutation APIs.
pub struct AppUninstallCoordinator {
    provider: Arc<dyn InstalledAppProvider>,
    drives: Arc<dyn DriveProvider>,
    scanner: Arc<ScanCoordinator>,
    db: Arc<Database>,
    safety_env: Arc<dyn SafetyEnvironmentProvider>,
    app_local_data_dir: PathBuf,
    logger: Arc<BoundedLogger>,
    seq: AtomicU64,
    catalog: Mutex<Option<BuiltCatalog>>,
    state: Mutex<SessionRegistryState>,
}

impl AppUninstallCoordinator {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        provider: Arc<dyn InstalledAppProvider>,
        drives: Arc<dyn DriveProvider>,
        scanner: Arc<ScanCoordinator>,
        db: Arc<Database>,
        safety_env: Arc<dyn SafetyEnvironmentProvider>,
        app_local_data_dir: PathBuf,
        logger: Arc<BoundedLogger>,
    ) -> Self {
        Self {
            provider,
            drives,
            scanner,
            db,
            safety_env,
            app_local_data_dir,
            logger,
            seq: AtomicU64::new(1),
            catalog: Mutex::new(None),
            state: Mutex::new(SessionRegistryState::default()),
        }
    }

    fn ensure_supported(&self) -> AppResult<()> {
        if !self.provider.is_supported() {
            return Err(AppError::PlatformUnsupported(
                "App and game uninstall handoffs are available on Windows only. On Linux and macOS, GRAVITY provides read-only storage inspection."
                    .into(),
            ));
        }
        Ok(())
    }

    fn load_latest_scan_trees_for_volumes(
        &self,
        volumes: &[VolumeInfo],
    ) -> HashMap<String, Arc<ScanTreeIndex>> {
        let mut trees = HashMap::new();
        for vol in volumes {
            let summary_opt = self
                .db
                .with_conn(|conn| scans_repo::get_latest_usable_scan_summary(conn, &vol.volume_id))
                .ok()
                .flatten();
            let Some(summary) = summary_opt else {
                continue;
            };
            if !summary.has_nested_tree {
                continue;
            }
            if let Some(cached) = self
                .scanner
                .tree_cache()
                .get_matching(&vol.volume_id, &summary.scan_id)
            {
                trees.insert(vol.volume_id.clone(), cached);
                continue;
            }
            if let Ok(Some(blob)) = self.db.with_conn(|conn| {
                trees_repo::get_scan_tree_blob(conn, &vol.volume_id, &summary.scan_id)
            }) {
                if let Ok(decoded) = ScanTreeIndex::decode_binary(&blob) {
                    let arc = Arc::new(decoded);
                    self.scanner
                        .tree_cache()
                        .put_if_absent_for_volume(Arc::clone(&arc));
                    trees.insert(vol.volume_id.clone(), arc);
                }
            }
        }
        trees
    }

    fn refresh_catalog_locked(&self) -> AppResult<BuiltCatalog> {
        if !self.provider.is_supported() {
            let empty_raw = crate::platform::RawInstalledInventory::default();
            let env = self.safety_env.snapshot();
            let built = build_installed_apps_catalog(
                &empty_raw,
                self.provider.as_ref(),
                &[],
                &HashMap::new(),
                &env,
                &self.app_local_data_dir,
            );
            return Ok(built);
        }

        let volumes = self.drives.list_volumes().unwrap_or_default();
        let trees = self.load_latest_scan_trees_for_volumes(&volumes);
        let raw = self.provider.collect_raw_inventory(&volumes);
        let env = self.safety_env.snapshot();
        let built = build_installed_apps_catalog(
            &raw,
            self.provider.as_ref(),
            &volumes,
            &trees,
            &env,
            &self.app_local_data_dir,
        );
        if let Ok(mut guard) = self.catalog.lock() {
            *guard = Some(built.clone());
        }
        Ok(built)
    }

    /// Read-only discovery of verified, eligible Windows apps and managed games.
    pub fn list_installed_apps(&self) -> AppResult<InstalledAppsDiscoveryResponse> {
        let built = self.refresh_catalog_locked()?;
        Ok(built.response)
    }

    /// Returns verified install directories of registered Windows apps and managed games so
    /// GRAVITY's file-safety policy keeps managed installations out of raw file/folder deletion.
    pub fn verified_installed_app_dirs(&self) -> Vec<PathBuf> {
        if let Ok(guard) = self.catalog.lock() {
            if let Some(ref cat) = *guard {
                return cat.verified_install_dirs.clone();
            }
        }
        self.refresh_catalog_locked()
            .map(|cat| cat.verified_install_dirs)
            .unwrap_or_default()
    }

    /// Returns the currently active uninstall tracking session (if any).
    pub fn get_active_session(&self) -> Option<UninstallTrackingSession> {
        let guard = self.state.lock().ok()?;
        let active_id = guard.active_session_id.as_deref()?;
        guard.sessions.get(active_id).map(|s| s.session.clone())
    }

    /// Captures a fresh OS-reported volume baseline strictly requiring a stable volume identity
    /// (`is_stable_id == true` and not `MountFallback`). When Windows only supplies a drive-letter
    /// fallback, the handoff remains available while recording that a reliable baseline is unavailable.
    fn capture_fresh_baseline_for_entry(
        &self,
        resolved: &ResolvedCatalogEntry,
    ) -> Option<UninstallBaselineSnapshot> {
        let vol_id = resolved.entry.volume_id.as_deref()?;
        let captured_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        match self.drives.get_volume(vol_id) {
            Ok(vol) => {
                let drive_label = resolved
                    .entry
                    .drive_label
                    .clone()
                    .unwrap_or_else(|| vol.display_name.clone());

                if !has_stable_volume_identity(&vol) {
                    return Some(UninstallBaselineSnapshot {
                        volume_id: vol.volume_id.clone(),
                        is_stable_volume_id: false,
                        mount_point_at_start: vol.mount_point.clone(),
                        drive_label,
                        captured_at,
                        free_bytes_before: None,
                        total_bytes_before: None,
                        baseline_unavailable_reason: Some(UNSTABLE_BASELINE_REASON.to_string()),
                        app_estimated_on_disk_bytes: resolved.entry.estimated_on_disk_bytes,
                    });
                }

                let (free_before, total_before, reason) = match vol.capacity {
                    Some(cap) if vol.status == VolumeStatus::Ready => {
                        (Some(cap.free_bytes), Some(cap.total_bytes), None)
                    }
                    _ => (
                        None,
                        None,
                        Some(format!(
                            "Windows capacity reading for {drive_label} was unavailable before handoff."
                        )),
                    ),
                };

                Some(UninstallBaselineSnapshot {
                    volume_id: vol.volume_id.clone(),
                    is_stable_volume_id: true,
                    mount_point_at_start: vol.mount_point.clone(),
                    drive_label,
                    captured_at,
                    free_bytes_before: free_before,
                    total_bytes_before: total_before,
                    baseline_unavailable_reason: reason,
                    app_estimated_on_disk_bytes: resolved.entry.estimated_on_disk_bytes,
                })
            }
            Err(_) => Some(UninstallBaselineSnapshot {
                volume_id: vol_id.to_string(),
                is_stable_volume_id: false,
                mount_point_at_start: String::new(),
                drive_label: resolved
                    .entry
                    .drive_label
                    .clone()
                    .unwrap_or_else(|| vol_id.to_string()),
                captured_at,
                free_bytes_before: None,
                total_bytes_before: None,
                baseline_unavailable_reason: Some(
                    "Could not verify the target volume before handoff, so a reliable free-space baseline is unavailable."
                        .into(),
                ),
                app_estimated_on_disk_bytes: resolved.entry.estimated_on_disk_bytes,
            }),
        }
    }

    fn execute_verified_uninstall_plan(
        &self,
        plan: &DirectUninstallPlan,
        launcher_display: &str,
        display_name: &str,
    ) -> Result<DirectUninstallExecutionOutcome, String> {
        match self.provider.execute_direct_uninstall(plan) {
            Ok(outcome) => Ok(outcome),
            Err(LauncherHandoffError::LauncherNotInstalled(msg)) => Err(format!(
                "{msg} Verify that {launcher_display} or the uninstaller for \"{display_name}\" is still installed, then retry."
            )),
            Err(err) => Err(format!(
                "{err} You can retry uninstalling \"{display_name}\" once ready."
            )),
        }
    }

    fn verify_post_execution_presence(
        &self,
        app_id: &str,
        display_name: &str,
        route_kind: UninstallRouteKind,
        outcome: &DirectUninstallExecutionOutcome,
    ) -> (
        bool,
        Option<i32>,
        UninstallCompletionVerification,
        Option<String>,
    ) {
        match outcome {
            DirectUninstallExecutionOutcome::LaunchedInteractive => (
                false,
                None,
                UninstallCompletionVerification::Unverified,
                Some(format!(
                    "Complete the {} prompt for \"{display_name}\", then choose Done · Rescan and check space.",
                    route_kind.summary_label()
                )),
            ),
            DirectUninstallExecutionOutcome::Completed { exit_code } => {
                match self.refresh_catalog_locked() {
                    Ok(fresh) if !fresh.by_id.contains_key(app_id) => (
                        true,
                        *exit_code,
                        UninstallCompletionVerification::NoLongerDetected,
                        Some(format!(
                            "\"{display_name}\" is no longer registered in Windows. Rescanning the affected drive to measure free space."
                        )),
                    ),
                    Ok(_) => (
                        true,
                        *exit_code,
                        UninstallCompletionVerification::StillDetected,
                        Some(format!(
                            "The official uninstaller exited, or opened a separate confirmation window, while \"{display_name}\" is still registered. Finish any open uninstall window and then choose Done · Rescan and check space."
                        )),
                    ),
                    Err(_) => (
                        true,
                        *exit_code,
                        UninstallCompletionVerification::Unverified,
                        Some(format!(
                            "The official uninstaller exited for \"{display_name}\". Choose Done · Rescan and check space to verify free space."
                        )),
                    ),
                }
            }
        }
    }

    /// Re-verifies current eligibility and direct route from fresh local Windows records, captures
    /// a fresh OS free-space baseline immediately before starting the official uninstaller,
    /// atomically claims the active session slot, runs the validated plan without a shell, and
    /// verifies post-uninstall presence before returning.
    pub fn start_uninstall_handoff(&self, raw_app_id: &str) -> AppResult<UninstallTrackingSession> {
        self.ensure_supported()?;
        let app_id = raw_app_id.trim();
        if app_id.is_empty() {
            return Err(AppError::Validation(
                "An installed app or game ID is required to start uninstall.".into(),
            ));
        }

        // Always re-verify eligibility and direct uninstall plan on the backend before acting.
        let fresh_catalog = self.refresh_catalog_locked()?;
        let Some(resolved) = fresh_catalog.by_id.get(app_id) else {
            return Err(AppError::Validation(
                "This app or game is no longer eligible or could not be verified in local Windows records."
                    .into(),
            ));
        };
        let Some(plan) = resolved.uninstall_plan.clone() else {
            let reason = resolved
                .entry
                .uninstall_unavailable_reason
                .clone()
                .unwrap_or_else(|| {
                    "No verified direct uninstall route is available for this app or game.".into()
                });
            return Err(AppError::Validation(reason));
        };
        if resolved.entry.kind == InstalledEntryKind::WindowsApp
            && crate::apps::discovery::is_protected_or_system_app_name(
                &resolved.entry.display_name,
                resolved.entry.publisher.as_deref(),
                None,
            )
        {
            return Err(AppError::Validation(
                "Protected Windows drivers, shared runtimes, and system components cannot be uninstalled through GRAVITY."
                    .into(),
            ));
        }
        if !resolved.entry.can_uninstall
            || resolved.entry.route_kind == UninstallRouteKind::UnsupportedRoute
            || matches!(plan, DirectUninstallPlan::AppxPackageRemoval { .. })
        {
            let reason = resolved
                .entry
                .uninstall_unavailable_reason
                .clone()
                .unwrap_or_else(|| {
                    "No verified direct uninstall route is available for this app or game.".into()
                });
            return Err(AppError::Validation(reason));
        }

        // Capture fresh OS-reported volume free space immediately before starting uninstaller.
        let baseline = self.capture_fresh_baseline_for_entry(resolved);

        let started_at = Utc::now();
        let now_iso = started_at.to_rfc3339_opts(SecondsFormat::Millis, true);
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("uninstall-{}-{seq}", started_at.timestamp_millis());

        let initial_session = UninstallTrackingSession {
            session_id: session_id.clone(),
            app_id: resolved.entry.app_id.clone(),
            display_name: resolved.entry.display_name.clone(),
            launcher: resolved.entry.launcher,
            launcher_display_name: resolved.entry.launcher_display_name.clone(),
            action_label: resolved.entry.action_label.clone(),
            route_kind: resolved.entry.route_kind,
            route_summary: resolved.entry.route_summary.clone(),
            handoff_instructions: resolved.entry.handoff_instructions.clone(),
            install_location: resolved.entry.install_location.clone(),
            status: UninstallSessionStatus::RunningUninstaller,
            handoff_launched: false,
            handoff_error: None,
            uninstaller_exited: false,
            uninstaller_exit_code: None,
            verification_state: UninstallCompletionVerification::Unverified,
            verification_message: Some(format!(
                "Running {} for \"{}\"…",
                resolved.entry.route_summary, resolved.entry.display_name
            )),
            baseline,
            measurement: None,
            issue_kind: None,
            issue_message: None,
            retryable: true,
            updated_at: now_iso,
        };

        // Atomically claim the active session slot BEFORE launching so any concurrent retry of an
        // older session sees the new epoch and active ID and aborts before starting an uninstaller.
        let claimed_epoch = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
            if let Some(prev_id) = guard.active_session_id.clone() {
                if let Some(prev) = guard.sessions.get_mut(&prev_id) {
                    prev.tracked_rescan_scan_id = None;
                }
            }
            guard.transition_epoch = guard.transition_epoch.saturating_add(1);
            let epoch = guard.transition_epoch;
            guard.sessions.insert(
                session_id.clone(),
                StoredUninstallSession {
                    session: initial_session.clone(),
                    started_at,
                    tracked_rescan_scan_id: None,
                },
            );
            guard.active_session_id = Some(session_id.clone());
            epoch
        };

        let exec_res = self.execute_verified_uninstall_plan(
            &plan,
            &resolved.entry.launcher_display_name,
            &resolved.entry.display_name,
        );

        let finished_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut final_session = initial_session;
        match exec_res {
            Ok(outcome) => {
                let (exited, exit_code, ver_state, ver_msg) = self.verify_post_execution_presence(
                    &resolved.entry.app_id,
                    &resolved.entry.display_name,
                    resolved.entry.route_kind,
                    &outcome,
                );
                final_session.handoff_launched = true;
                final_session.handoff_error = None;
                final_session.uninstaller_exited = exited;
                final_session.uninstaller_exit_code = exit_code;
                final_session.verification_state = ver_state;
                final_session.verification_message = ver_msg;
                final_session.status = UninstallSessionStatus::AwaitingReturn;
            }
            Err(err_msg) => {
                final_session.handoff_launched = false;
                final_session.handoff_error = Some(err_msg);
                final_session.uninstaller_exited = false;
                final_session.uninstaller_exit_code = None;
                final_session.verification_state = UninstallCompletionVerification::Unverified;
                final_session.verification_message = None;
                final_session.status = UninstallSessionStatus::HandoffFailed;
            }
        }
        final_session.updated_at = finished_iso;

        // Post-launch recheck: if this session was cancelled or superseded during execution, keep
        // tracking stopped or bound to the newer session.
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
            let still_owner = guard.transition_epoch == claimed_epoch
                && guard.active_session_id.as_deref() == Some(session_id.as_str())
                && guard
                    .sessions
                    .get(&session_id)
                    .is_some_and(|s| s.session.status != UninstallSessionStatus::Cancelled);
            if !still_owner {
                return Err(AppError::Validation(
                    "This uninstall tracking session was cancelled or replaced while running the uninstaller."
                        .into(),
                ));
            }
            if let Some(stored) = guard.sessions.get_mut(&session_id) {
                stored.session = final_session.clone();
            }
        }

        self.logger.info(
            "apps.uninstall",
            &format!(
                "Direct uninstall session '{}' for '{}' via {:?} (launched={}, exited={}, verification={:?}).",
                final_session.session_id,
                final_session.app_id,
                final_session.route_kind,
                final_session.handoff_launched,
                final_session.uninstaller_exited,
                final_session.verification_state
            ),
        );

        Ok(final_session)
    }

    /// Retries a direct uninstall ONLY for the currently active, non-cancelled session.
    /// Rechecks session authority and transition epoch both immediately before execution and again
    /// before committing the result so a stale retry can never re-run an uninstaller after cancel
    /// or overwrite a newer session.
    pub fn retry_uninstall_handoff(
        &self,
        raw_session_id: &str,
    ) -> AppResult<UninstallTrackingSession> {
        self.ensure_supported()?;
        let session_id = raw_session_id.trim();

        // 1. Only the active, non-cancelled session is eligible to retry.
        let (expected_epoch, existing) = {
            let guard = self
                .state
                .lock()
                .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
            if guard.active_session_id.as_deref() != Some(session_id) {
                return Err(AppError::Validation(
                    "Only the active uninstall tracking session can be retried.".into(),
                ));
            }
            let stored = guard.sessions.get(session_id).cloned().ok_or_else(|| {
                AppError::Validation("Uninstall tracking session was not found or expired.".into())
            })?;
            if stored.session.status == UninstallSessionStatus::Cancelled {
                return Err(AppError::Validation(
                    "This uninstall tracking session was cancelled. Start a new review to try again."
                        .into(),
                ));
            }
            (guard.transition_epoch, stored)
        };

        // 2. Refresh catalog outside lock so cancel/replacement is never blocked.
        let fresh_catalog = self.refresh_catalog_locked()?;
        let Some(resolved) = fresh_catalog.by_id.get(&existing.session.app_id) else {
            return Err(AppError::Validation(
                "This app or game is no longer eligible or registered on Windows.".into(),
            ));
        };
        let Some(plan) = resolved.uninstall_plan.clone() else {
            let reason = resolved
                .entry
                .uninstall_unavailable_reason
                .clone()
                .unwrap_or_else(|| {
                    "No verified direct uninstall route is available for this app or game.".into()
                });
            return Err(AppError::Validation(reason));
        };
        if resolved.entry.kind == InstalledEntryKind::WindowsApp
            && crate::apps::discovery::is_protected_or_system_app_name(
                &resolved.entry.display_name,
                resolved.entry.publisher.as_deref(),
                None,
            )
        {
            return Err(AppError::Validation(
                "Protected Windows drivers, shared runtimes, and system components cannot be uninstalled through GRAVITY."
                    .into(),
            ));
        }
        if !resolved.entry.can_uninstall
            || resolved.entry.route_kind == UninstallRouteKind::UnsupportedRoute
            || matches!(plan, DirectUninstallPlan::AppxPackageRemoval { .. })
        {
            let reason = resolved
                .entry
                .uninstall_unavailable_reason
                .clone()
                .unwrap_or_else(|| {
                    "No verified direct uninstall route is available for this app or game.".into()
                });
            return Err(AppError::Validation(reason));
        }

        // Preserve any valid stable baseline from the original attempt; capture a fresh baseline
        // before launching only if the session did not yet have a valid stable baseline.
        let next_baseline = if baseline_has_valid_stable_reading(existing.session.baseline.as_ref())
        {
            existing.session.baseline.clone()
        } else {
            self.capture_fresh_baseline_for_entry(resolved)
                .or_else(|| existing.session.baseline.clone())
        };

        // 3. Pre-launch authority recheck & atomic epoch claim: abort BEFORE invoking the uninstaller
        //    if cancelled or replaced, and bump `transition_epoch` to serialize concurrent retries.
        let retry_epoch = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
            let still_active = guard.transition_epoch == expected_epoch
                && guard.active_session_id.as_deref() == Some(session_id)
                && guard
                    .sessions
                    .get(session_id)
                    .is_some_and(|s| s.session.status != UninstallSessionStatus::Cancelled);
            if !still_active {
                return Err(AppError::Validation(
                    "This uninstall tracking session was cancelled or replaced before the uninstaller started."
                        .into(),
                ));
            }
            guard.transition_epoch = guard.transition_epoch.saturating_add(1);
            if let Some(stored) = guard.sessions.get_mut(session_id) {
                stored.session.status = UninstallSessionStatus::RunningUninstaller;
            }
            guard.transition_epoch
        };

        // 4. Execute validated direct uninstall plan outside lock.
        let exec_res = self.execute_verified_uninstall_plan(
            &plan,
            &resolved.entry.launcher_display_name,
            &resolved.entry.display_name,
        );

        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut updated = existing.session;
        updated.route_kind = resolved.entry.route_kind;
        updated.route_summary = resolved.entry.route_summary.clone();
        updated.handoff_instructions = resolved.entry.handoff_instructions.clone();
        match exec_res {
            Ok(outcome) => {
                let (exited, exit_code, ver_state, ver_msg) = self.verify_post_execution_presence(
                    &resolved.entry.app_id,
                    &resolved.entry.display_name,
                    resolved.entry.route_kind,
                    &outcome,
                );
                updated.handoff_launched = true;
                updated.handoff_error = None;
                updated.uninstaller_exited = exited;
                updated.uninstaller_exit_code = exit_code;
                updated.verification_state = ver_state;
                updated.verification_message = ver_msg;
                updated.status = UninstallSessionStatus::AwaitingReturn;
            }
            Err(err_msg) => {
                updated.handoff_launched = false;
                updated.handoff_error = Some(err_msg);
                updated.uninstaller_exited = false;
                updated.uninstaller_exit_code = None;
                updated.verification_state = UninstallCompletionVerification::Unverified;
                updated.verification_message = None;
                updated.status = UninstallSessionStatus::HandoffFailed;
            }
        }
        updated.baseline = next_baseline;
        updated.issue_kind = None;
        updated.issue_message = None;
        updated.retryable = true;
        updated.updated_at = now_iso;

        // 5. Post-launch commit recheck: never restore a cancelled session or replace a newer one!
        {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
            let still_active = guard.transition_epoch == retry_epoch
                && guard.active_session_id.as_deref() == Some(session_id)
                && guard
                    .sessions
                    .get(session_id)
                    .is_some_and(|s| s.session.status != UninstallSessionStatus::Cancelled);
            if !still_active {
                return Err(AppError::Validation(
                    "This uninstall tracking session was cancelled or replaced while running the uninstaller."
                        .into(),
                ));
            }
            if let Some(stored) = guard.sessions.get_mut(session_id) {
                stored.session = updated.clone();
                stored.tracked_rescan_scan_id = None;
            }
        }

        Ok(updated)
    }

    /// Cancels an active tracking session atomically, bumping `transition_epoch` so any in-flight
    /// retry or late measurement cannot restore it or open a launcher after cancellation wins.
    pub fn cancel_uninstall_session(
        &self,
        raw_session_id: &str,
    ) -> AppResult<UninstallTrackingSession> {
        let session_id = raw_session_id.trim();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
        let Some(stored) = guard.sessions.get_mut(session_id) else {
            return Err(AppError::Validation(
                "Uninstall tracking session was not found.".into(),
            ));
        };

        stored.session.status = UninstallSessionStatus::Cancelled;
        stored.session.retryable = false;
        stored.session.updated_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        stored.tracked_rescan_scan_id = None;
        let snapshot = stored.session.clone();

        guard.transition_epoch = guard.transition_epoch.saturating_add(1);
        if guard.active_session_id.as_deref() == Some(session_id) {
            guard.active_session_id = None;
        }
        Ok(snapshot)
    }

    /// Binds a specific live or just-finished scan of the tracked stable volume to the active
    /// uninstall session when the user clicks `Done · Rescan and check space`.
    pub fn bind_uninstall_rescan(
        &self,
        raw_session_id: &str,
        raw_scan_id: &str,
    ) -> AppResult<UninstallTrackingSession> {
        self.ensure_supported()?;
        let session_id = raw_session_id.trim();
        let scan_id = raw_scan_id.trim();
        if session_id.is_empty() || scan_id.is_empty() {
            return Err(AppError::Validation(
                "Both sessionId and scanId are required to bind an uninstall rescan.".into(),
            ));
        }

        let (expected_epoch, stored) = self.load_active_session_for_transition(session_id)?;
        let Some(ref baseline) = stored.session.baseline else {
            return Err(AppError::Validation(
                "No drive baseline was captured for this uninstall session.".into(),
            ));
        };
        if !baseline.is_stable_volume_id {
            return Err(AppError::Validation(UNSTABLE_BASELINE_REASON.into()));
        }

        // Verify scan identity against the active ScanCoordinator OR persisted scan_summaries.
        let active_matches = self
            .scanner
            .active_snapshot()
            .filter(|snap| snap.scan_id == scan_id);

        if let Some(active) = active_matches {
            if active.volume_id != baseline.volume_id {
                return Err(AppError::Validation(
                    "The active scan belongs to a different drive than the tracked uninstall volume."
                        .into(),
                ));
            }
        } else {
            let persisted = self
                .db
                .with_conn(|conn| scans_repo::get_scan_summary_by_id(conn, scan_id))?;
            let Some(summary) = persisted else {
                return Err(AppError::Validation(
                    "The requested scan ID does not match an active or persisted GRAVITY scan."
                        .into(),
                ));
            };
            if summary.volume_id != baseline.volume_id {
                return Err(AppError::Validation(
                    "The supplied scan belongs to a different drive than the tracked uninstall volume."
                        .into(),
                ));
            }
            let Some(finished_at) = parse_rfc3339_utc(&summary.finished_at) else {
                return Err(AppError::Validation(
                    "The supplied scan has an unreadable completion timestamp.".into(),
                ));
            };
            if finished_at < stored.started_at {
                return Err(AppError::Validation(
                    "This scan finished before the uninstall session started. Run a fresh rescan of the tracked drive."
                        .into(),
                ));
            }
        }

        let mut updated = stored.session;
        updated.status = UninstallSessionStatus::Rescanning;
        updated.issue_kind = None;
        updated.issue_message = None;
        updated.updated_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

        let mut guard = self
            .state
            .lock()
            .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
        let still_active = guard.transition_epoch == expected_epoch
            && guard.active_session_id.as_deref() == Some(session_id)
            && guard
                .sessions
                .get(session_id)
                .is_some_and(|s| s.session.status != UninstallSessionStatus::Cancelled);
        if !still_active {
            return Err(AppError::Validation(
                "This uninstall tracking session was cancelled or replaced before binding the rescan."
                    .into(),
            ));
        }
        if let Some(entry) = guard.sessions.get_mut(session_id) {
            entry.tracked_rescan_scan_id = Some(scan_id.to_string());
            entry.session = updated.clone();
        }
        Ok(updated)
    }

    fn load_active_session_for_transition(
        &self,
        session_id: &str,
    ) -> AppResult<(u64, StoredUninstallSession)> {
        let guard = self
            .state
            .lock()
            .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
        if guard.active_session_id.as_deref() != Some(session_id) {
            return Err(AppError::Validation(
                "This uninstall tracking session is no longer active or was superseded.".into(),
            ));
        }
        let stored = guard.sessions.get(session_id).cloned().ok_or_else(|| {
            AppError::Validation("Uninstall tracking session was not found.".into())
        })?;
        if stored.session.status == UninstallSessionStatus::Cancelled {
            return Err(AppError::Validation(
                "This uninstall tracking session was cancelled.".into(),
            ));
        }
        Ok((guard.transition_epoch, stored))
    }

    /// Completes (or records an honest retryable issue for) an uninstall tracking session after
    /// verifying:
    /// 1. The session is still active and uncancelled (`transition_epoch` match),
    /// 2. Both baseline and live measurement use the exact same **stable** volume ID, and
    /// 3. A real post-handoff `Completed` or `Partial` scan of that exact tracked volume actually
    ///    finished in `ScanCoordinator` / SQLite `scan_summaries` (never trusting client outcome claims).
    pub fn complete_uninstall_measurement(
        &self,
        raw_session_id: &str,
        rescan_scan_id: Option<&str>,
        scan_outcome_hint: Option<&str>,
        scan_error_message: Option<&str>,
    ) -> AppResult<UninstallTrackingSession> {
        self.ensure_supported()?;
        let session_id = raw_session_id.trim();

        let (expected_epoch, stored) = self.load_active_session_for_transition(session_id)?;

        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut updated = stored.session.clone();
        updated.updated_at = now_iso.clone();

        let hint = scan_outcome_hint.unwrap_or("").trim().to_ascii_lowercase();
        let req_scan_id = rescan_scan_id
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        // 1. Non-measuring busy/pre-start failure states (never produce a Measured result).
        if hint == "busy" {
            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            updated.issue_kind = Some(MeasurementIssueKind::ScanBusy);
            updated.issue_message = Some(
                "Another scan is currently running. Wait for it to finish, then retry checking space without starting a duplicate scan."
                    .into(),
            );
            updated.retryable = true;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        }

        if hint == "failed" && req_scan_id.is_none() && stored.tracked_rescan_scan_id.is_none() {
            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            updated.issue_kind = Some(MeasurementIssueKind::ScanFailed);
            let detail = scan_error_message
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("The drive rescan could not start.");
            updated.issue_message = Some(format!(
                "{detail} Your original Free before baseline is preserved so you can retry."
            ));
            updated.retryable = true;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        }

        // 2. Verify baseline exists and has a STABLE volume identity + valid Free before reading.
        let Some(ref baseline) = updated.baseline else {
            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            updated.issue_kind = Some(MeasurementIssueKind::NoTrackedVolume);
            updated.issue_message = Some(
                "No drive baseline was captured because this app's install location was unknown. Select a drive in GRAVITY to rescan manually."
                    .into(),
            );
            updated.retryable = false;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        };

        if !baseline.is_stable_volume_id {
            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            updated.issue_kind = Some(MeasurementIssueKind::UnstableVolumeIdentity);
            updated.issue_message = Some(
                baseline
                    .baseline_unavailable_reason
                    .clone()
                    .unwrap_or_else(|| UNSTABLE_BASELINE_REASON.to_string()),
            );
            updated.retryable = false;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        }

        let Some(free_before) = baseline.free_bytes_before else {
            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            updated.issue_kind = Some(MeasurementIssueKind::CapacityUnavailable);
            updated.issue_message = Some(
                "Windows free space was unavailable before the handoff, so GRAVITY cannot compute a truthful before/after change."
                    .into(),
            );
            updated.retryable = false;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        };

        // 3. Authoritatively require the specific rescan bound to this active session via
        //    `bind_uninstall_rescan` (never accepting an unbound client-supplied scan ID), then
        //    verify its volume ownership, freshness, and persisted SQLite outcome!
        let verified_scan_id = match (stored.tracked_rescan_scan_id.as_deref(), req_scan_id) {
            (Some(bound), Some(supplied)) if bound != supplied => {
                return Err(AppError::Validation(
                    "The supplied scan ID does not match the rescan bound to this uninstall session."
                        .into(),
                ));
            }
            (Some(bound), _) => bound.to_string(),
            (None, _) => {
                return Err(AppError::Validation(
                    "No rescan is bound to this uninstall session. Choose Done · Rescan and check space to run and bind a rescan of the tracked drive first."
                        .into(),
                ));
            }
        };

        if let Some(active) = self.scanner.active_snapshot() {
            if active.scan_id == verified_scan_id {
                return Err(AppError::Validation(
                    "The tracked drive rescan is still running. Wait for it to complete before checking space."
                        .into(),
                ));
            }
        }

        let persisted_summary = self
            .db
            .with_conn(|conn| scans_repo::get_scan_summary_by_id(conn, &verified_scan_id))?;

        let Some(scan_summary) = persisted_summary else {
            return Err(AppError::Validation(format!(
                "Rescan '{verified_scan_id}' was not found in GRAVITY's scan history."
            )));
        };

        if scan_summary.volume_id != baseline.volume_id {
            return Err(AppError::Validation(
                "The supplied scan belongs to a different drive than the tracked uninstall volume."
                    .into(),
            ));
        }

        let Some(scan_finished_at) = parse_rfc3339_utc(&scan_summary.finished_at) else {
            return Err(AppError::Validation(
                "The supplied scan does not have a valid completion timestamp.".into(),
            ));
        };
        if scan_finished_at < stored.started_at {
            return Err(AppError::Validation(
                "This scan finished before the uninstall tracking session started. Run a new rescan of the tracked drive."
                    .into(),
            ));
        }

        // Enforce the REAL persisted outcome from SQLite (ignoring any client outcome claim!).
        match scan_summary.outcome {
            ScanOutcome::Cancelled => {
                updated.status = UninstallSessionStatus::MeasurementIncomplete;
                updated.measurement = None;
                updated.issue_kind = Some(MeasurementIssueKind::ScanCancelled);
                updated.issue_message = Some(
                    "The drive rescan was cancelled before space could be rechecked. Your original Free before baseline is preserved so you can retry."
                        .into(),
                );
                updated.retryable = true;
                return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
            }
            ScanOutcome::Failed => {
                updated.status = UninstallSessionStatus::MeasurementIncomplete;
                updated.measurement = None;
                updated.issue_kind = Some(MeasurementIssueKind::ScanFailed);
                let detail = scan_summary
                    .failure_reason
                    .as_deref()
                    .or(scan_error_message)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("The drive rescan could not finish.");
                updated.issue_message = Some(format!(
                    "{detail} Your original Free before baseline is preserved so you can retry."
                ));
                updated.retryable = true;
                return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
            }
            ScanOutcome::Completed | ScanOutcome::Partial => {}
        }

        let rescan_was_partial = scan_summary.outcome == ScanOutcome::Partial;
        let rescan_coverage_note = if rescan_was_partial {
            Some(PARTIAL_SCAN_COVERAGE_NOTE.to_string())
        } else {
            None
        };

        // 4. Query fresh OS volumes requiring the EXACT SAME STABLE volume ID (never fallback or letter!).
        let live_volumes = match self.drives.list_volumes() {
            Ok(v) => v,
            Err(err) => {
                updated.status = UninstallSessionStatus::MeasurementIncomplete;
                updated.measurement = None;
                updated.issue_kind = Some(MeasurementIssueKind::CapacityUnavailable);
                updated.issue_message = Some(format!(
                    "Could not read live Windows drive capacity ({err}). Your original baseline is preserved so you can retry."
                ));
                updated.retryable = true;
                return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
            }
        };

        let stable_match = live_volumes
            .iter()
            .find(|v| has_stable_volume_identity(v) && v.volume_id == baseline.volume_id);

        let Some(vol) = stable_match else {
            // Check if a volume matched only via an unstable fallback ID, or if the original drive
            // letter now points to a different volume vs. disconnected.
            let unstable_same_id = live_volumes
                .iter()
                .any(|v| !has_stable_volume_identity(v) && v.volume_id == baseline.volume_id);

            let start_mount_key = normalize_path_key_for_os(
                std::path::Path::new(&baseline.mount_point_at_start),
                HostOsFamily::Windows,
            );
            let replaced_at_mount = !start_mount_key.is_empty()
                && live_volumes.iter().any(|v| {
                    normalize_path_key_for_os(
                        std::path::Path::new(&v.mount_point),
                        HostOsFamily::Windows,
                    ) == start_mount_key
                });

            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            if unstable_same_id {
                updated.issue_kind = Some(MeasurementIssueKind::UnstableVolumeIdentity);
                updated.issue_message = Some(
                    "Windows did not supply a stable volume identity for this drive after rescan, so GRAVITY cannot safely compare free space."
                        .into(),
                );
            } else if replaced_at_mount {
                updated.issue_kind = Some(MeasurementIssueKind::VolumeIdentityChanged);
                updated.issue_message = Some(format!(
                    "{} now points to a different or unverified volume than when uninstall tracking started. Reconnect the original volume to measure reclaimed space.",
                    baseline.mount_point_at_start
                ));
            } else {
                updated.issue_kind = Some(MeasurementIssueKind::VolumeDisconnected);
                updated.issue_message = Some(format!(
                    "{} is currently disconnected or unavailable. Reconnect the drive and retry.",
                    baseline.drive_label
                ));
            }
            updated.retryable = true;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        };

        let Some(cap) = vol
            .capacity
            .as_ref()
            .filter(|_| vol.status == VolumeStatus::Ready)
        else {
            updated.status = UninstallSessionStatus::MeasurementIncomplete;
            updated.measurement = None;
            updated.issue_kind = Some(MeasurementIssueKind::CapacityUnavailable);
            updated.issue_message = Some(format!(
                "Windows capacity reading for {} is currently unavailable. Your original baseline is preserved so you can retry.",
                baseline.drive_label
            ));
            updated.retryable = true;
            return self.commit_session_if_unchanged(session_id, expected_epoch, updated, None);
        };

        // 5. Re-read local app/game inventory read-only while keeping uninstall outcome verification
        //    strictly separate from the OS free-space measurement.
        let (completion_verification, verification_label, local_presence_note) = match self
            .refresh_catalog_locked()
        {
            Ok(fresh_cat) => {
                if fresh_cat.by_id.contains_key(&updated.app_id) {
                    (
                            UninstallCompletionVerification::StillDetected,
                            "Still registered in Windows".to_string(),
                            format!(
                                "\"{}\" still appears in local Windows/launcher records (the uninstall may have been cancelled or is still finishing).",
                                updated.display_name
                            ),
                        )
                } else if updated.uninstaller_exited {
                    (
                            UninstallCompletionVerification::NoLongerDetected,
                            "Uninstall verified (removed from Windows)".to_string(),
                            format!(
                                "\"{}\" is no longer listed in local Windows/launcher records after its official uninstaller finished.",
                                updated.display_name
                            ),
                        )
                } else {
                    (
                        UninstallCompletionVerification::NoLongerDetected,
                        "No longer registered in Windows/launcher".to_string(),
                        format!(
                            "\"{}\" is no longer listed in local Windows/launcher records.",
                            updated.display_name
                        ),
                    )
                }
            }
            Err(_) => (
                UninstallCompletionVerification::Unverified,
                "Uninstall status unverified".to_string(),
                format!(
                    "{} did not supply a verifiable post-uninstall status.",
                    updated.launcher_display_name
                ),
            ),
        };

        let delta = compute_signed_free_space_delta(free_before, cap.free_bytes);
        updated.status = UninstallSessionStatus::Measured;
        updated.verification_state = completion_verification;
        updated.verification_message = Some(local_presence_note.clone());
        updated.issue_kind = None;
        updated.issue_message = None;
        updated.retryable = true;
        updated.measurement = Some(UninstallSpaceMeasurement {
            measured_at: now_iso,
            rescan_scan_id: Some(verified_scan_id),
            rescan_was_partial,
            rescan_coverage_note,
            volume_id: vol.volume_id.clone(),
            mount_point_at_finish: vol.mount_point.clone(),
            free_bytes_before: free_before,
            free_bytes_after: cap.free_bytes,
            free_space_delta_bytes: delta,
            total_bytes_after: cap.total_bytes,
            completion_verification,
            verification_label,
            local_presence_note,
            other_activity_note: OTHER_DISK_ACTIVITY_NOTE.to_string(),
        });

        self.commit_session_if_unchanged(session_id, expected_epoch, updated, None)
    }

    fn commit_session_if_unchanged(
        &self,
        session_id: &str,
        expected_epoch: u64,
        updated: UninstallTrackingSession,
        next_tracked_scan_id: Option<String>,
    ) -> AppResult<UninstallTrackingSession> {
        let mut guard = self
            .state
            .lock()
            .map_err(|_| AppError::Internal("Uninstall session lock unavailable.".into()))?;
        let still_active = guard.transition_epoch == expected_epoch
            && guard.active_session_id.as_deref() == Some(session_id)
            && guard
                .sessions
                .get(session_id)
                .is_some_and(|s| s.session.status != UninstallSessionStatus::Cancelled);
        if !still_active {
            return Err(AppError::Validation(
                "This uninstall tracking session was cancelled or replaced before measurement finished."
                    .into(),
            ));
        }
        if let Some(stored) = guard.sessions.get_mut(session_id) {
            stored.session = updated.clone();
            stored.tracked_rescan_scan_id = next_tracked_scan_id;
        }
        Ok(updated)
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Barrier, Mutex};
    use std::thread;

    use chrono::{Duration, SecondsFormat, Utc};

    #[cfg(windows)]
    use crate::cleanup::safety_policy::{
        verify_directory_eligible_as_personal_root, SafetyPolicyContext,
    };
    use crate::db::{scans_repo, trees_repo, volumes_repo, Database};
    use crate::domain::drive::{
        DriveType, StableIdKind, UnavailableReason, VolumeCapacity, VolumeInfo, VolumeStatus,
    };
    use crate::domain::error::AppError;
    use crate::domain::installed_apps::{
        build_allowlisted_handoff_uri, is_allowlisted_handoff_uri, AppLauncherKind,
        MeasurementIssueKind, UninstallCompletionVerification, UninstallRouteKind,
        UninstallSessionStatus,
    };
    use crate::domain::platform::{HostOsFamily, PlatformCapabilities};
    use crate::domain::scan::{compare_estimate_with_windows_used, ScanOutcome, ScanSummary};
    use crate::logging::BoundedLogger;
    use crate::platform::installed_apps::mock::MockInstalledAppProvider;
    use crate::platform::{
        DirectUninstallExecutionOutcome, DirectUninstallPlan, DriveProvider, FsEntryReader,
        InstalledAppProvider, LauncherHandoffError, ProtocolHandlerStatus, RawInstalledInventory,
        RawLauncherGameRecord, RawRegistryUninstallRecord, SafetyEnvironmentSnapshot,
        StaticSafetyEnvProvider, UnsupportedInstalledAppProvider,
    };
    use crate::scanner::tree_index::PartialDirRecord;
    use crate::scanner::{ScanCoordinator, ScanTreeIndex};

    use super::AppUninstallCoordinator;

    const GIB: u64 = 1024 * 1024 * 1024;

    struct MutableMockDriveProvider {
        volumes: Mutex<Vec<VolumeInfo>>,
    }

    impl MutableMockDriveProvider {
        fn new(volumes: Vec<VolumeInfo>) -> Self {
            Self {
                volumes: Mutex::new(volumes),
            }
        }

        fn set_volumes(&self, volumes: Vec<VolumeInfo>) {
            *self.volumes.lock().expect("mock volumes lock") = volumes;
        }
    }

    impl DriveProvider for MutableMockDriveProvider {
        fn list_volumes(&self) -> crate::domain::error::AppResult<Vec<VolumeInfo>> {
            Ok(self.volumes.lock().expect("mock volumes lock").clone())
        }
    }

    struct DummyFsReader;
    impl FsEntryReader for DummyFsReader {
        fn query_cluster_bytes(&self, _mount_root: &std::path::Path) -> u64 {
            4096
        }
        fn verify_volume_mounted(
            &self,
            _mount_root: &std::path::Path,
            _expected_volume_id: &str,
        ) -> bool {
            true
        }
        fn read_directory(
            &self,
            _dir: &std::path::Path,
            _on_entry: &mut dyn FnMut(crate::platform::fs_reader::RawDirEntry) -> bool,
        ) -> Result<(), crate::platform::fs_reader::DirReadError> {
            Ok(())
        }
        fn query_allocated_bytes(
            &self,
            _file_path: &std::path::Path,
        ) -> Result<u64, crate::platform::fs_reader::FileAllocError> {
            Ok(4096)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn make_volume_with_id_kind(
        volume_id: &str,
        stable_id_kind: StableIdKind,
        is_stable_id: bool,
        letter: &str,
        label: &str,
        total_gib: u64,
        free_gib: u64,
        status: VolumeStatus,
    ) -> VolumeInfo {
        let total_bytes = total_gib * GIB;
        let free_bytes = free_gib * GIB;
        let used_bytes = total_bytes.saturating_sub(free_bytes);
        let cap = if status == VolumeStatus::Ready {
            Some(VolumeCapacity {
                total_bytes,
                used_bytes,
                free_bytes,
                available_free_bytes: free_bytes,
                percent_used: if total_bytes > 0 {
                    (used_bytes as f64 / total_bytes as f64) * 100.0
                } else {
                    0.0
                },
                has_quota_restriction: false,
            })
        } else {
            None
        };
        VolumeInfo {
            volume_id: volume_id.to_string(),
            stable_id_kind,
            is_stable_id,
            drive_letter: Some(letter.to_string()),
            mount_point: format!("{letter}:\\"),
            label: Some(label.to_string()),
            display_name: format!("{label} ({letter}:)"),
            file_system: Some("NTFS".to_string()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status,
            capacity: cap,
            caller_available_free_bytes: if status == VolumeStatus::Ready {
                Some(free_bytes)
            } else {
                None
            },
            unavailable_reason: if status == VolumeStatus::Ready {
                None
            } else {
                Some(UnavailableReason::AccessDenied)
            },
            status_message: None,
            container_id: None,
            is_case_sensitive: Some(false),
            capacity_note: None,
            observed_at: "2026-12-16T10:00:00Z".to_string(),
        }
    }

    fn make_volume(
        volume_id: &str,
        letter: &str,
        label: &str,
        total_gib: u64,
        free_gib: u64,
        status: VolumeStatus,
    ) -> VolumeInfo {
        make_volume_with_id_kind(
            volume_id,
            StableIdKind::VolumeGuid,
            true,
            letter,
            label,
            total_gib,
            free_gib,
            status,
        )
    }

    fn sample_win_env() -> SafetyEnvironmentSnapshot {
        SafetyEnvironmentSnapshot {
            os_family: HostOsFamily::Windows,
            current_uid: None,
            windows_dir: Some(PathBuf::from(r"C:\Windows")),
            system_dir: Some(PathBuf::from(r"C:\Windows\System32")),
            system_x86_dir: Some(PathBuf::from(r"C:\Windows\SysWOW64")),
            program_files_dirs: vec![
                PathBuf::from(r"C:\Program Files"),
                PathBuf::from(r"C:\Program Files (x86)"),
            ],
            program_data_dir: Some(PathBuf::from(r"C:\ProgramData")),
            users_root_dir: Some(PathBuf::from(r"C:\Users")),
            public_profile_dir: Some(PathBuf::from(r"C:\Users\Public")),
            current_user_profile_dir: Some(PathBuf::from(r"C:\Users\TestUser")),
            current_user_local_appdata_dir: Some(PathBuf::from(r"C:\Users\TestUser\AppData\Local")),
            current_user_locallow_appdata_dir: None,
            current_user_roaming_appdata_dir: Some(PathBuf::from(
                r"C:\Users\TestUser\AppData\Roaming",
            )),
            current_user_approved_known_dirs: vec![PathBuf::from(r"C:\Users\TestUser\Downloads")],
            extra_protected_dirs: Vec::new(),
            system_temp_dir: Some(PathBuf::from(r"C:\Users\TestUser\AppData\Local\Temp")),
            current_exe_path: Some(PathBuf::from(
                r"C:\Users\TestUser\AppData\Local\GRAVITY\gravity.exe",
            )),
            gravity_install_dirs: vec![PathBuf::from(r"C:\Users\TestUser\AppData\Local\GRAVITY")],
        }
    }

    fn record_persisted_scan(
        db: &Database,
        vol: &VolumeInfo,
        scan_id: &str,
        outcome: ScanOutcome,
        finished_at: chrono::DateTime<Utc>,
        failure_reason: Option<&str>,
    ) {
        let started_at = finished_at - Duration::seconds(5);
        let summary = ScanSummary {
            scan_id: scan_id.to_string(),
            volume_id: vol.volume_id.clone(),
            mount_point_at_scan: vol.mount_point.clone(),
            started_at: started_at.to_rfc3339_opts(SecondsFormat::Millis, true),
            finished_at: finished_at.to_rfc3339_opts(SecondsFormat::Millis, true),
            duration_ms: 5_000,
            outcome,
            failure_reason: failure_reason.map(str::to_string),
            has_nested_tree: false,
            snapshot_skipped_reason: None,
            files_count: 10,
            folders_count: 2,
            scanned_logical_bytes: 1024,
            scanned_allocated_bytes: 4096,
            volume_total_bytes_at_scan: vol.capacity.as_ref().map(|c| c.total_bytes),
            volume_used_bytes_at_scan: vol.capacity.as_ref().map(|c| c.used_bytes),
            volume_free_bytes_at_scan: vol.capacity.as_ref().map(|c| c.free_bytes),
            caller_available_free_bytes_at_scan: vol.caller_available_free_bytes,
            windows_comparison: compare_estimate_with_windows_used(
                4096,
                vol.capacity.as_ref().map(|c| c.used_bytes),
            ),
            skipped_access_denied_count: if outcome == ScanOutcome::Partial {
                2
            } else {
                0
            },
            skipped_reparse_count: 0,
            skipped_io_error_count: 0,
            vanished_during_scan_count: 0,
            top_entries: Vec::new(),
            skipped_samples: Vec::new(),
        };
        db.with_conn(|conn| {
            volumes_repo::upsert_volumes(conn, std::slice::from_ref(vol))?;
            scans_repo::insert_scan_summary(conn, &summary)?;
            Ok(())
        })
        .expect("insert persisted scan summary");
    }

    fn seed_scan_tree_for_d(db: &Database, vol_d: &VolumeInfo, cod_bytes: u64) {
        let mut root = PartialDirRecord::new(0, None, 0, "D:\\".into());
        root.direct_files_count = 0;
        let xbox_dir = PartialDirRecord::new(1, Some(0), 1, "XboxGames".into());
        let mut cod_dir = PartialDirRecord::new(2, Some(1), 2, "Call of Duty".into());
        cod_dir.add_regular_file("cod_pack.pak".into(), cod_bytes, cod_bytes);
        let steam_lib = PartialDirRecord::new(3, Some(0), 1, "SteamLibrary".into());
        let steamapps = PartialDirRecord::new(4, Some(3), 2, "steamapps".into());
        let steam_common = PartialDirRecord::new(5, Some(4), 3, "common".into());
        let mut steam_game = PartialDirRecord::new(6, Some(5), 4, "CyberGame".into());
        steam_game.add_regular_file("game_pack.pak".into(), cod_bytes, cod_bytes);

        let tree = ScanTreeIndex::from_partial_records(
            "scan-d-earlier".into(),
            vol_d.volume_id.clone(),
            "D:\\".into(),
            7,
            vec![
                root,
                xbox_dir,
                cod_dir,
                steam_lib,
                steamapps,
                steam_common,
                steam_game,
            ],
        );
        let encoded = tree.encode_binary().expect("encode scan tree");
        let earlier = Utc::now() - Duration::minutes(10);
        let summary = ScanSummary {
            scan_id: "scan-d-earlier".into(),
            volume_id: vol_d.volume_id.clone(),
            mount_point_at_scan: "D:\\".into(),
            started_at: (earlier - Duration::seconds(10))
                .to_rfc3339_opts(SecondsFormat::Millis, true),
            finished_at: earlier.to_rfc3339_opts(SecondsFormat::Millis, true),
            duration_ms: 10_000,
            outcome: ScanOutcome::Completed,
            failure_reason: None,
            has_nested_tree: true,
            snapshot_skipped_reason: None,
            files_count: 1,
            folders_count: 2,
            scanned_logical_bytes: cod_bytes,
            scanned_allocated_bytes: cod_bytes,
            volume_total_bytes_at_scan: Some(1000 * GIB),
            volume_used_bytes_at_scan: Some(960 * GIB),
            volume_free_bytes_at_scan: Some(40 * GIB),
            caller_available_free_bytes_at_scan: Some(40 * GIB),
            windows_comparison: compare_estimate_with_windows_used(cod_bytes, Some(960 * GIB)),
            skipped_access_denied_count: 0,
            skipped_reparse_count: 0,
            skipped_io_error_count: 0,
            vanished_during_scan_count: 0,
            top_entries: Vec::new(),
            skipped_samples: Vec::new(),
        };

        db.with_conn(|conn| {
            volumes_repo::upsert_volumes(conn, std::slice::from_ref(vol_d))?;
            scans_repo::insert_scan_summary(conn, &summary)?;
            trees_repo::upsert_scan_tree(conn, &summary.volume_id, &summary.scan_id, &encoded)?;
            Ok(())
        })
        .expect("seed scan tree");
    }

    #[test]
    fn xbox_game_on_d_with_launcher_on_c_tracks_d_by_stable_volume_id_and_measures_reclaimed_space()
    {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let vol_c = make_volume("vol-c", "C", "Windows", 500, 120, VolumeStatus::Ready);
        let vol_d = make_volume("vol-d", "D", "Games", 1000, 40, VolumeStatus::Ready);
        seed_scan_tree_for_d(&db, &vol_d, 18 * GIB);

        let drives = Arc::new(MutableMockDriveProvider::new(vec![
            vol_c.clone(),
            vol_d.clone(),
        ]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let inv = RawInstalledInventory {
            registry_apps: Vec::new(),
            launcher_games: vec![
                RawLauncherGameRecord {
                    launcher: AppLauncherKind::Xbox,
                    external_id: "38985CA0.COREBase".into(),
                    display_name: "Call of Duty".into(),
                    publisher: Some("Activision".into()),
                    display_version: Some("1.42".into()),
                    install_location: PathBuf::from(r"D:\XboxGames\Call of Duty"),
                    launcher_install_location: Some(PathBuf::from(
                        r"C:\Program Files\WindowsApps\Microsoft.GamingApp_1.0",
                    )),
                    store_id: Some("9P1234567890".into()),
                    appx_package_full_name: Some(
                        "38985CA0.COREBase_1.0.253.0_x64_ww_5bkah9njm3e9g".into(),
                    ),
                    vendor_uninstaller_path: None,
                },
                RawLauncherGameRecord {
                    launcher: AppLauncherKind::Steam,
                    external_id: "1091500".into(),
                    display_name: "CyberGame".into(),
                    publisher: Some("Example Studio".into()),
                    display_version: Some("2.1".into()),
                    install_location: PathBuf::from(r"D:\SteamLibrary\steamapps\common\CyberGame"),
                    launcher_install_location: Some(PathBuf::from(r"C:\Program Files (x86)\Steam")),
                    store_id: None,
                    appx_package_full_name: None,
                    vendor_uninstaller_path: None,
                },
            ],
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: true,
                xbox_app: true,
                epic_games: true,
            },
            warnings: Vec::new(),
        };
        let provider = Arc::new(MockInstalledAppProvider::windows_with(
            inv,
            vec![
                PathBuf::from(r"D:\XboxGames\Call of Duty"),
                PathBuf::from(r"D:\SteamLibrary\steamapps\common\CyberGame"),
            ],
        ));
        provider.set_launch_result(Ok(DirectUninstallExecutionOutcome::LaunchedInteractive));

        let coord = AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            Arc::clone(&drives) as Arc<dyn DriveProvider>,
            scanner,
            Arc::clone(&db),
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        );

        let catalog = coord.list_installed_apps().expect("list apps");
        assert!(catalog.supported);
        assert_eq!(catalog.entries.len(), 2);

        // 1. Xbox Call of Duty on D: stays discovered with D: volume/size attribution & managed-folder
        //    protection, but direct uninstall is DISABLED to protect local saves/AppData because
        //    Windows PackageManager::RemovePackageAsync purges local AppData on retail packages!
        let cod = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Call of Duty")
            .expect("Call of Duty discovered");
        assert_eq!(cod.action_label, "Uninstall unavailable");
        assert_eq!(cod.route_kind, UninstallRouteKind::UnsupportedRoute);
        assert!(!cod.can_uninstall);
        assert!(cod
            .uninstall_unavailable_reason
            .as_deref()
            .unwrap_or("")
            .contains("PreserveApplicationData"));
        assert_eq!(cod.volume_id.as_deref(), Some("vol-d"));
        assert_eq!(cod.drive_label.as_deref(), Some("Games (D:)"));
        assert_eq!(cod.launcher_drive_label.as_deref(), Some("Windows (C:)"));
        assert_eq!(cod.estimated_on_disk_bytes, Some(18 * GIB));
        assert!(
            coord.start_uninstall_handoff(&cod.app_id).is_err(),
            "Direct Xbox PackageManager removal must fail closed to protect local saves"
        );
        assert!(provider.take_executed_plans().is_empty());
        assert!(coord
            .verified_installed_app_dirs()
            .iter()
            .any(|p| p == Path::new(r"D:\XboxGames\Call of Duty")));

        // 2. Steam game on D: with Steam launcher on C: runs verified `steam://uninstall/<appid>`
        //    and measures reclaimed space on D: by stable volume ID (40 GiB -> 58 GiB = +18 GiB)!
        let cyber = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "CyberGame")
            .expect("Steam game discovered");
        assert_eq!(cyber.action_label, "Uninstall through Steam");
        assert_eq!(cyber.route_kind, UninstallRouteKind::SteamUninstall);
        assert!(cyber.can_uninstall);
        assert_eq!(cyber.volume_id.as_deref(), Some("vol-d"));
        assert_eq!(cyber.drive_label.as_deref(), Some("Games (D:)"));
        assert_eq!(cyber.launcher_drive_label.as_deref(), Some("Windows (C:)"));
        assert_eq!(cyber.estimated_on_disk_bytes, Some(18 * GIB));

        let session = coord
            .start_uninstall_handoff(&cyber.app_id)
            .expect("start verified Steam uninstall dialog");
        assert_eq!(session.status, UninstallSessionStatus::AwaitingReturn);
        assert!(session.handoff_launched);
        assert!(!session.uninstaller_exited);
        assert_eq!(
            provider.take_executed_plans(),
            vec![DirectUninstallPlan::SteamUninstallUri {
                uri: "steam://uninstall/1091500".into(),
            }]
        );
        let baseline = session.baseline.as_ref().expect("baseline");
        assert_eq!(baseline.volume_id, "vol-d");
        assert!(baseline.is_stable_volume_id);
        assert_eq!(baseline.free_bytes_before, Some(40 * GIB));
        assert_eq!(baseline.app_estimated_on_disk_bytes, Some(18 * GIB));

        // Simulate uninstall completing on D: (40 GiB -> 58 GiB free) + real persisted post-handoff rescan
        let vol_d_after = make_volume("vol-d", "D", "Games", 1000, 58, VolumeStatus::Ready);
        drives.set_volumes(vec![vol_c, vol_d_after.clone()]);
        record_persisted_scan(
            &db,
            &vol_d_after,
            "scan-d-after",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(2),
            None,
        );
        coord
            .bind_uninstall_rescan(&session.session_id, "scan-d-after")
            .expect("bind real scan");

        provider.set_inventory(RawInstalledInventory {
            registry_apps: Vec::new(),
            launcher_games: Vec::new(),
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: true,
                xbox_app: true,
                epic_games: true,
            },
            warnings: Vec::new(),
        });

        let measured = coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-d-after"),
                Some("completed"),
                None,
            )
            .expect("complete measurement");
        assert_eq!(measured.status, UninstallSessionStatus::Measured);
        let m = measured.measurement.as_ref().expect("measurement");
        assert_eq!(m.volume_id, "vol-d");
        assert_eq!(m.rescan_scan_id.as_deref(), Some("scan-d-after"));
        assert!(!m.rescan_was_partial);
        assert!(m.rescan_coverage_note.is_none());
        assert_eq!(m.free_bytes_before, 40 * GIB);
        assert_eq!(m.free_bytes_after, 58 * GIB);
        assert_eq!(m.free_space_delta_bytes, (18 * GIB) as i64);
        assert_eq!(
            m.completion_verification,
            UninstallCompletionVerification::NoLongerDetected
        );
        assert_eq!(
            m.verification_label,
            "No longer registered in Windows/launcher"
        );
        assert!(m.other_activity_note.contains("Other disk activity"));
    }

    /// Finding 1 regression: two different mocked observations using the same `mount:D:` fallback
    /// with differing free space MUST keep the handoff available but refuse a before-and-after delta.
    #[test]
    fn mount_fallback_volume_allows_handoff_but_refuses_before_and_after_delta() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let fallback_disk_1 = make_volume_with_id_kind(
            "mount:D:",
            StableIdKind::MountFallback,
            false,
            "D",
            "Games",
            1000,
            40,
            VolumeStatus::Ready,
        );
        let drives = Arc::new(MutableMockDriveProvider::new(vec![fallback_disk_1.clone()]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let inv = RawInstalledInventory {
            registry_apps: Vec::new(),
            launcher_games: vec![RawLauncherGameRecord {
                launcher: AppLauncherKind::Steam,
                external_id: "1938090".into(),
                display_name: "Call of Duty".into(),
                publisher: Some("Activision".into()),
                display_version: None,
                install_location: PathBuf::from(r"D:\SteamLibrary\steamapps\common\Call of Duty"),
                launcher_install_location: None,
                store_id: None,
                appx_package_full_name: None,
                vendor_uninstaller_path: None,
            }],
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: true,
                xbox_app: true,
                epic_games: false,
            },
            warnings: Vec::new(),
        };
        let provider = Arc::new(MockInstalledAppProvider::windows_with(
            inv,
            vec![PathBuf::from(
                r"D:\SteamLibrary\steamapps\common\Call of Duty",
            )],
        ));

        let coord = AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            Arc::clone(&drives) as Arc<dyn DriveProvider>,
            scanner,
            Arc::clone(&db),
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        );

        let catalog = coord.list_installed_apps().expect("list apps");
        assert_eq!(catalog.entries.len(), 1);
        let cod = &catalog.entries[0];

        // Handoff remains available even when Windows only reports `mount:D:`!
        let session = coord
            .start_uninstall_handoff(&cod.app_id)
            .expect("handoff remains available");
        assert_eq!(session.status, UninstallSessionStatus::AwaitingReturn);
        assert!(session.handoff_launched);
        let baseline = session.baseline.as_ref().expect("baseline record");
        assert!(!baseline.is_stable_volume_id);
        assert!(baseline.free_bytes_before.is_none());
        assert!(baseline.baseline_unavailable_reason.is_some());

        // Second observation: another disk reusing `mount:D:` with 58 GiB free!
        let fallback_disk_2 = make_volume_with_id_kind(
            "mount:D:",
            StableIdKind::MountFallback,
            false,
            "D",
            "Games",
            1000,
            58,
            VolumeStatus::Ready,
        );
        drives.set_volumes(vec![fallback_disk_2.clone()]);
        record_persisted_scan(
            &db,
            &fallback_disk_2,
            "scan-fallback-after",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(2),
            None,
        );

        // Binding or measuring MUST fail closed / mark unavailable — NEVER report +18 GiB!
        assert!(coord
            .bind_uninstall_rescan(&session.session_id, "scan-fallback-after")
            .is_err());

        let result = coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-fallback-after"),
                Some("completed"),
                None,
            )
            .expect("returns honest MeasurementIncomplete");
        assert_eq!(result.status, UninstallSessionStatus::MeasurementIncomplete);
        assert_eq!(
            result.issue_kind,
            Some(MeasurementIssueKind::UnstableVolumeIdentity)
        );
        assert!(result.measurement.is_none());
        assert!(!result.retryable);
    }

    /// Finding 2 regression: rejects absent, invented, wrong-drive, earlier same-drive, and
    /// cancelled/failed scans; accepts valid completed or partial scans (disclosing partial coverage).
    #[test]
    fn complete_measurement_rejects_absent_invented_wrong_drive_and_stale_scans_and_discloses_partial(
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let vol_c = make_volume("vol-c", "C", "Windows", 500, 120, VolumeStatus::Ready);
        let vol_d = make_volume("vol-d", "D", "Games", 1000, 40, VolumeStatus::Ready);
        // Seed an EARLIER completed scan on D: from 10 minutes before the session starts.
        seed_scan_tree_for_d(&db, &vol_d, 18 * GIB);

        let drives = Arc::new(MutableMockDriveProvider::new(vec![
            vol_c.clone(),
            vol_d.clone(),
        ]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let inv = RawInstalledInventory {
            registry_apps: Vec::new(),
            launcher_games: vec![RawLauncherGameRecord {
                launcher: AppLauncherKind::Steam,
                external_id: "1938090".into(),
                display_name: "Call of Duty".into(),
                publisher: Some("Activision".into()),
                display_version: None,
                install_location: PathBuf::from(r"D:\SteamLibrary\steamapps\common\Call of Duty"),
                launcher_install_location: None,
                store_id: None,
                appx_package_full_name: None,
                vendor_uninstaller_path: None,
            }],
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: true,
                xbox_app: true,
                epic_games: false,
            },
            warnings: Vec::new(),
        };
        let provider = Arc::new(MockInstalledAppProvider::windows_with(
            inv,
            vec![PathBuf::from(
                r"D:\SteamLibrary\steamapps\common\Call of Duty",
            )],
        ));

        let coord = AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            Arc::clone(&drives) as Arc<dyn DriveProvider>,
            scanner,
            Arc::clone(&db),
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        );

        let cod = &coord.list_installed_apps().expect("list").entries[0];
        let session = coord
            .start_uninstall_handoff(&cod.app_id)
            .expect("start handoff");

        // Record a real scan on a DIFFERENT drive (C:) after session start.
        record_persisted_scan(
            &db,
            &vol_c,
            "scan-c-wrong-vol",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(2),
            None,
        );
        // Record a real CANCELLED scan on D: after session start.
        record_persisted_scan(
            &db,
            &vol_d,
            "scan-d-cancelled",
            ScanOutcome::Cancelled,
            Utc::now() + Duration::seconds(3),
            None,
        );

        // 1. Absent scan ID -> rejected!
        assert!(coord
            .complete_uninstall_measurement(&session.session_id, None, Some("completed"), None)
            .is_err());

        // 2. Invented/forged scan ID -> rejected!
        assert!(coord
            .bind_uninstall_rescan(&session.session_id, "scan-invented-999")
            .is_err());
        assert!(coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-invented-999"),
                Some("completed"),
                None,
            )
            .is_err());

        // 3. Real scan from a DIFFERENT drive (C:) -> rejected!
        assert!(coord
            .bind_uninstall_rescan(&session.session_id, "scan-c-wrong-vol")
            .is_err());
        assert!(coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-c-wrong-vol"),
                Some("completed"),
                None,
            )
            .is_err());

        // 4. Earlier scan on the SAME drive (finished before session started) -> rejected!
        assert!(coord
            .bind_uninstall_rescan(&session.session_id, "scan-d-earlier")
            .is_err());
        assert!(coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-d-earlier"),
                Some("completed"),
                None,
            )
            .is_err());

        // 5. Real CANCELLED scan on D: bind succeeds, then even if client passes "completed",
        //    backend enforces the real persisted Cancelled outcome from SQLite!
        coord
            .bind_uninstall_rescan(&session.session_id, "scan-d-cancelled")
            .expect("bind cancelled scan");
        let cancelled_res = coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-d-cancelled"),
                Some("completed"),
                None,
            )
            .expect("returns honest ScanCancelled state");
        assert_eq!(
            cancelled_res.status,
            UninstallSessionStatus::MeasurementIncomplete
        );
        assert_eq!(
            cancelled_res.issue_kind,
            Some(MeasurementIssueKind::ScanCancelled)
        );
        assert!(cancelled_res.measurement.is_none());
        assert!(cancelled_res.retryable);

        // 5b. An UNBOUND real scan on D: (started outside Done) MUST be rejected until bound!
        record_persisted_scan(
            &db,
            &vol_d,
            "scan-d-unbound",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(4),
            None,
        );
        assert!(coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-d-unbound"),
                Some("completed"),
                None,
            )
            .is_err());

        // 6. Real PARTIAL scan on D: after session start -> succeeds AND discloses partial scan view!
        let vol_d_after = make_volume("vol-d", "D", "Games", 1000, 52, VolumeStatus::Ready);
        drives.set_volumes(vec![vol_c, vol_d_after.clone()]);
        record_persisted_scan(
            &db,
            &vol_d_after,
            "scan-d-partial",
            ScanOutcome::Partial,
            Utc::now() + Duration::seconds(5),
            None,
        );
        coord
            .bind_uninstall_rescan(&session.session_id, "scan-d-partial")
            .expect("bind partial scan");
        let measured = coord
            .complete_uninstall_measurement(
                &session.session_id,
                Some("scan-d-partial"),
                Some("partial"),
                None,
            )
            .expect("partial scan measures OS free space");
        assert_eq!(measured.status, UninstallSessionStatus::Measured);
        let m = measured.measurement.as_ref().expect("measurement");
        assert_eq!(m.rescan_scan_id.as_deref(), Some("scan-d-partial"));
        assert!(m.rescan_was_partial);
        assert!(m
            .rescan_coverage_note
            .as_deref()
            .is_some_and(|n| n.contains("partial")));
        assert_eq!(m.free_bytes_before, 40 * GIB);
        assert_eq!(m.free_bytes_after, 52 * GIB);
        assert_eq!(m.free_space_delta_bytes, (12 * GIB) as i64);
        assert_eq!(m.verification_label, "Still registered in Windows");
    }

    /// Blocking mock provider for Finding 3 concurrency tests (Retry -> Cancel during discovery,
    /// Retry A -> Start B during discovery, Retry -> Cancel during launch, and stale completion).
    struct BlockingDiscoveryProvider {
        inner: MockInstalledAppProvider,
        block_next_collect: Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>>,
        block_next_launch: Mutex<Option<(Arc<Barrier>, Arc<Barrier>)>>,
    }

    impl BlockingDiscoveryProvider {
        fn new(inv: RawInstalledInventory, dirs: Vec<PathBuf>, exes: Vec<PathBuf>) -> Self {
            Self {
                inner: MockInstalledAppProvider::windows_with(inv, dirs).with_existing_exes(exes),
                block_next_collect: Mutex::new(None),
                block_next_launch: Mutex::new(None),
            }
        }

        fn arm_blocking_collect(&self) -> (Arc<Barrier>, Arc<Barrier>) {
            let entered = Arc::new(Barrier::new(2));
            let release = Arc::new(Barrier::new(2));
            *self.block_next_collect.lock().expect("block lock") =
                Some((Arc::clone(&entered), Arc::clone(&release)));
            (entered, release)
        }

        fn arm_blocking_launch(&self) -> (Arc<Barrier>, Arc<Barrier>) {
            let entered = Arc::new(Barrier::new(2));
            let release = Arc::new(Barrier::new(2));
            *self.block_next_launch.lock().expect("launch block lock") =
                Some((Arc::clone(&entered), Arc::clone(&release)));
            (entered, release)
        }
    }

    impl InstalledAppProvider for BlockingDiscoveryProvider {
        fn is_supported(&self) -> bool {
            self.inner.is_supported()
        }

        fn collect_raw_inventory(&self, volumes: &[VolumeInfo]) -> RawInstalledInventory {
            let gate = self.block_next_collect.lock().expect("block lock").take();
            if let Some((entered, release)) = gate {
                entered.wait();
                release.wait();
            }
            self.inner.collect_raw_inventory(volumes)
        }

        fn verify_existing_directory(&self, path: &std::path::Path) -> Option<PathBuf> {
            self.inner.verify_existing_directory(path)
        }

        fn verify_existing_regular_exe(&self, path: &std::path::Path) -> Option<PathBuf> {
            self.inner.verify_existing_regular_exe(path)
        }

        fn execute_direct_uninstall(
            &self,
            plan: &DirectUninstallPlan,
        ) -> Result<DirectUninstallExecutionOutcome, LauncherHandoffError> {
            let gate = self
                .block_next_launch
                .lock()
                .expect("launch block lock")
                .take();
            if let Some((entered, release)) = gate {
                entered.wait();
                release.wait();
            }
            self.inner.execute_direct_uninstall(plan)
        }
    }

    /// Finding 3 regression: proves Retry -> Cancel during discovery, Retry A -> Start B during
    /// discovery, and stale completion after cancel never reopen a launcher or overwrite active state.
    #[test]
    fn concurrent_retry_never_restores_cancelled_or_replaced_tracking_session() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let vol_c = make_volume("vol-c", "C", "Windows", 500, 120, VolumeStatus::Ready);
        let vol_d = make_volume("vol-d", "D", "Games", 1000, 40, VolumeStatus::Ready);
        let drives = Arc::new(MutableMockDriveProvider::new(vec![
            vol_c.clone(),
            vol_d.clone(),
        ]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let inv = RawInstalledInventory {
            registry_apps: vec![RawRegistryUninstallRecord {
                hive_tag: "hklm64".into(),
                key_name: "7-Zip".into(),
                display_name: "7-Zip 24.08".into(),
                publisher: Some("Igor Pavlov".into()),
                display_version: Some("24.08".into()),
                install_location: Some(r"C:\Program Files\7-Zip".into()),
                system_component: false,
                no_remove: false,
                has_parent_key: false,
                release_type: None,
                windows_installer: false,
                has_uninstall_command: true,
                raw_uninstall_string: Some(r#""C:\Program Files\7-Zip\Uninstall.exe""#.into()),
            }],
            launcher_games: vec![RawLauncherGameRecord {
                launcher: AppLauncherKind::Steam,
                external_id: "1938090".into(),
                display_name: "Call of Duty".into(),
                publisher: Some("Activision".into()),
                display_version: None,
                install_location: PathBuf::from(r"D:\SteamLibrary\steamapps\common\Call of Duty"),
                launcher_install_location: None,
                store_id: None,
                appx_package_full_name: None,
                vendor_uninstaller_path: None,
            }],
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: true,
                xbox_app: true,
                epic_games: false,
            },
            warnings: Vec::new(),
        };

        let provider = Arc::new(BlockingDiscoveryProvider::new(
            inv,
            vec![
                PathBuf::from(r"D:\SteamLibrary\steamapps\common\Call of Duty"),
                PathBuf::from(r"C:\Program Files\7-Zip"),
            ],
            vec![PathBuf::from(r"C:\Program Files\7-Zip\Uninstall.exe")],
        ));

        let coord = Arc::new(AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            Arc::clone(&drives) as Arc<dyn DriveProvider>,
            scanner,
            Arc::clone(&db),
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        ));

        let catalog = coord.list_installed_apps().expect("list apps");
        let app_a = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Call of Duty")
            .expect("app A")
            .app_id
            .clone();
        let app_b = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "7-Zip 24.08")
            .expect("app B")
            .app_id
            .clone();

        // --- Case 1: Retry A blocked in discovery -> Cancel A wins -> Retry A aborts BEFORE launch! ---
        let sess_a1 = coord.start_uninstall_handoff(&app_a).expect("start A1");
        let _ = provider.inner.take_executed_plans();

        let (entered1, release1) = provider.arm_blocking_collect();
        let coord_t1 = Arc::clone(&coord);
        let sid_a1 = sess_a1.session_id.clone();
        let retry_thread = thread::spawn(move || coord_t1.retry_uninstall_handoff(&sid_a1));

        // Wait until Retry A is paused inside collect_raw_inventory
        entered1.wait();
        coord
            .cancel_uninstall_session(&sess_a1.session_id)
            .expect("cancel A1 while retry blocked");
        release1.wait();

        let retry_res = retry_thread.join().expect("join retry thread");
        assert!(retry_res.is_err(), "stale retry after cancel must fail");
        assert!(
            provider.inner.take_executed_plans().is_empty(),
            "stale retry must NOT invoke uninstaller after cancellation won"
        );
        assert!(
            coord.get_active_session().is_none(),
            "active session must stay cancelled (None)"
        );

        // Stale completion after cancel is also rejected!
        record_persisted_scan(
            &db,
            &vol_d,
            "scan-stale-after-cancel",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(2),
            None,
        );
        assert!(coord
            .complete_uninstall_measurement(
                &sess_a1.session_id,
                Some("scan-stale-after-cancel"),
                Some("completed"),
                None,
            )
            .is_err());

        // --- Case 2: Retry A blocked in discovery -> Start B wins -> Retry A must NOT launch or overwrite B! ---
        let sess_a2 = coord.start_uninstall_handoff(&app_a).expect("start A2");
        let _ = provider.inner.take_executed_plans();

        let (entered2, release2) = provider.arm_blocking_collect();
        let coord_t2 = Arc::clone(&coord);
        let sid_a2 = sess_a2.session_id.clone();
        let retry_thread_2 = thread::spawn(move || coord_t2.retry_uninstall_handoff(&sid_a2));

        entered2.wait();
        let sess_b = coord
            .start_uninstall_handoff(&app_b)
            .expect("start B replaces A2 while A2 retry blocked");
        assert_eq!(
            provider.inner.take_executed_plans(),
            vec![DirectUninstallPlan::VerifiedVendorExe {
                executable_path: PathBuf::from(r"C:\Program Files\7-Zip\Uninstall.exe"),
                args: Vec::new(),
                expected_install_location: Some(PathBuf::from(r"C:\Program Files\7-Zip")),
            }]
        );
        release2.wait();

        let retry_res_2 = retry_thread_2.join().expect("join retry 2");
        assert!(
            retry_res_2.is_err(),
            "stale Retry A must fail after Start B replaced it"
        );
        assert!(
            provider.inner.take_executed_plans().is_empty(),
            "stale Retry A must NOT launch Xbox after Start B took over"
        );
        let active_now = coord
            .get_active_session()
            .expect("active session must belong to B");
        assert_eq!(active_now.session_id, sess_b.session_id);
        assert_eq!(active_now.app_id, app_b);

        // Non-active session A2 can no longer be retried directly either!
        assert!(coord.retry_uninstall_handoff(&sess_a2.session_id).is_err());

        // --- Case 3: Retry B already entered launch -> Cancel B wins -> tracking stays stopped! ---
        let (entered3, release3) = provider.arm_blocking_launch();
        let coord_t3 = Arc::clone(&coord);
        let sid_b = sess_b.session_id.clone();
        let retry_thread_3 = thread::spawn(move || coord_t3.retry_uninstall_handoff(&sid_b));

        entered3.wait();
        coord
            .cancel_uninstall_session(&sess_b.session_id)
            .expect("cancel B while uninstaller is running");
        release3.wait();

        let retry_res_3 = retry_thread_3.join().expect("join retry 3");
        assert!(
            retry_res_3.is_err(),
            "post-launch commit must reject when cancellation won during launch"
        );
        assert!(
            coord.get_active_session().is_none(),
            "tracking must stay cancelled even if uninstaller already started"
        );

        // --- Case 4: Retry captures a missing baseline when drive becomes ready, and keeps original valid baseline! ---
        let vol_d_unavailable =
            make_volume("vol-d", "D", "Games", 1000, 0, VolumeStatus::Unavailable);
        drives.set_volumes(vec![vol_c.clone(), vol_d_unavailable]);
        let sess_missing_base = coord
            .start_uninstall_handoff(&app_a)
            .expect("start with temporarily unavailable D: capacity");
        assert!(sess_missing_base
            .baseline
            .as_ref()
            .and_then(|b| b.free_bytes_before)
            .is_none());

        // Drive becomes Ready with 40 GiB -> retry captures the missing valid baseline!
        drives.set_volumes(vec![
            vol_c.clone(),
            make_volume("vol-d", "D", "Games", 1000, 40, VolumeStatus::Ready),
        ]);
        let retried_captured = coord
            .retry_uninstall_handoff(&sess_missing_base.session_id)
            .expect("retry captures newly available stable baseline");
        assert_eq!(
            retried_captured
                .baseline
                .as_ref()
                .and_then(|b| b.free_bytes_before),
            Some(40 * GIB)
        );

        // Subsequent retry of the same session preserves the original 40 GiB baseline even if live free space drifted to 43 GiB!
        drives.set_volumes(vec![
            vol_c,
            make_volume("vol-d", "D", "Games", 1000, 43, VolumeStatus::Ready),
        ]);
        let retried_preserved = coord
            .retry_uninstall_handoff(&sess_missing_base.session_id)
            .expect("second retry preserves existing valid baseline");
        assert_eq!(
            retried_preserved
                .baseline
                .as_ref()
                .and_then(|b| b.free_bytes_before),
            Some(40 * GIB)
        );
    }

    #[test]
    fn direct_uninstall_validates_msi_vendor_exe_and_rejects_shells_silent_flags_epic_and_windows_settings(
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let vol_c = make_volume("vol-c", "C", "Windows", 500, 120, VolumeStatus::Ready);
        let vol_d = make_volume("vol-d", "D", "Games", 1000, 300, VolumeStatus::Ready);
        let drives = Arc::new(MutableMockDriveProvider::new(vec![vol_c, vol_d]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let reg = |key: &str,
                   name: &str,
                   pub_name: Option<&str>,
                   loc: Option<&str>,
                   cmd: Option<&str>,
                   msi: bool| {
            RawRegistryUninstallRecord {
                hive_tag: "hklm64".into(),
                key_name: key.into(),
                display_name: name.into(),
                publisher: pub_name.map(str::to_string),
                display_version: Some("1.0".into()),
                install_location: loc.map(str::to_string),
                system_component: false,
                no_remove: false,
                has_parent_key: false,
                release_type: None,
                windows_installer: msi,
                has_uninstall_command: cmd.is_some() || msi,
                raw_uninstall_string: cmd.map(str::to_string),
            }
        };

        let mut sys_comp = reg(
            "SysComp",
            "Some Core Service",
            None,
            Some(r"C:\Program Files\SysComp"),
            Some(r#""C:\Program Files\SysComp\uninstall.exe""#),
            false,
        );
        sys_comp.system_component = true;
        let mut no_rem = reg(
            "NoRem",
            "Locked OEM Tool",
            None,
            Some(r"C:\Program Files\Locked"),
            Some(r#""C:\Program Files\Locked\uninstall.exe""#),
            false,
        );
        no_rem.no_remove = true;
        let mut patch = reg(
            "Patch1",
            "Security Update KB5040442",
            Some("Microsoft Corporation"),
            None,
            None,
            true,
        );
        patch.release_type = Some("Security Update".into());

        let msi_guid = "{12345678-1234-5678-9ABC-DEF012345678}";

        let inv = RawInstalledInventory {
            registry_apps: vec![
                // 1. Verified vendor exe inside InstallLocation -> VerifiedVendorUninstaller
                reg(
                    "7-Zip",
                    "7-Zip 24.08",
                    Some("Igor Pavlov"),
                    Some(r"C:\Program Files\7-Zip"),
                    Some(r#""C:\Program Files\7-Zip\Uninstall.exe""#),
                    false,
                ),
                // 2. Official MSI product GUID -> MsiUninstall
                reg(
                    msi_guid,
                    "Sample MSI Utility",
                    Some("Vendor Corp"),
                    Some(r"C:\Program Files\SampleMSI"),
                    Some(r"MsiExec.exe /I{12345678-1234-5678-9ABC-DEF012345678}"),
                    true,
                ),
                // 3. Untrusted shell command (`cmd.exe /c ...`) -> UnsupportedRoute
                reg(
                    "ShellApp",
                    "Unsafe Shell App",
                    Some("Sketchy Co"),
                    Some(r"C:\Program Files\ShellApp"),
                    Some(r#"cmd.exe /c del /s /q C:\Program Files\ShellApp"#),
                    false,
                ),
                // 4. Silent flag (`/S`) -> UnsupportedRoute
                reg(
                    "SilentApp",
                    "Silent Flag App",
                    Some("Silent Co"),
                    Some(r"C:\Program Files\SilentApp"),
                    Some(r#""C:\Program Files\SilentApp\uninst.exe" /S"#),
                    false,
                ),
                // 5. Overbroad root + missing uninstaller exe -> UnsupportedRoute + Location unknown
                reg(
                    "BroadRootApp",
                    "VLC media player",
                    Some("VideoLAN"),
                    Some(r"C:\Program Files"),
                    Some(r#""C:\Program Files\VideoLAN\VLC\uninstall.exe""#),
                    false,
                ),
                sys_comp,
                no_rem,
                patch,
                reg(
                    "VCRedist",
                    "Microsoft Visual C++ 2022 X64 Minimum Runtime",
                    Some("Microsoft Corporation"),
                    None,
                    None,
                    true,
                ),
                reg(
                    "WebView2",
                    "Microsoft Edge WebView2 Runtime",
                    Some("Microsoft Corporation"),
                    None,
                    None,
                    true,
                ),
                reg(
                    "Driver1",
                    "Windows Driver Package - Realtek Audio",
                    Some("Realtek"),
                    None,
                    None,
                    true,
                ),
                reg(
                    "GravitySelf",
                    "GRAVITY",
                    Some("GRAVITY Team"),
                    Some(r"C:\Users\TestUser\AppData\Local\GRAVITY"),
                    Some(r#""C:\Users\TestUser\AppData\Local\GRAVITY\uninstall.exe""#),
                    false,
                ),
                reg(
                    "SysPathApp",
                    "Disguised System Binary",
                    None,
                    Some(r"C:\Windows\System32\HiddenApp"),
                    None,
                    false,
                ),
                reg(
                    "Steam App 999999",
                    "Lookalike Steam Stub",
                    None,
                    Some(r"C:\Games\Fake"),
                    None,
                    false,
                ),
            ],
            launcher_games: vec![RawLauncherGameRecord {
                launcher: AppLauncherKind::EpicGames,
                external_id: "epic-fn-1".into(),
                display_name: "Fortnite".into(),
                publisher: Some("Epic Games".into()),
                display_version: None,
                install_location: PathBuf::from(r"D:\Epic Games\Fortnite"),
                launcher_install_location: None,
                store_id: None,
                appx_package_full_name: None,
                vendor_uninstaller_path: None,
            }],
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: false,
                xbox_app: false,
                epic_games: true,
            },
            warnings: Vec::new(),
        };

        let provider = Arc::new(
            MockInstalledAppProvider::windows_with(
                inv,
                vec![
                    PathBuf::from(r"C:\Program Files\7-Zip"),
                    PathBuf::from(r"C:\Program Files\SampleMSI"),
                    PathBuf::from(r"C:\Program Files\ShellApp"),
                    PathBuf::from(r"C:\Program Files\SilentApp"),
                    PathBuf::from(r"C:\Program Files"),
                    PathBuf::from(r"C:\Windows\System32\HiddenApp"),
                    PathBuf::from(r"C:\Users\TestUser\AppData\Local\GRAVITY"),
                    PathBuf::from(r"C:\Games\Fake"),
                    PathBuf::from(r"D:\Epic Games\Fortnite"),
                ],
            )
            .with_existing_exes(vec![
                PathBuf::from(r"C:\Program Files\7-Zip\Uninstall.exe"),
                PathBuf::from(r"C:\Program Files\SilentApp\uninst.exe"),
            ]),
        );

        let coord = AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            drives,
            scanner,
            db,
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        );

        let catalog = coord.list_installed_apps().expect("list apps");
        assert_eq!(catalog.entries.len(), 6);
        assert_eq!(catalog.protected_or_filtered_count, 9);

        let seven_zip = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "7-Zip 24.08")
            .expect("7-Zip eligible");
        assert_eq!(seven_zip.action_label, "Uninstall");
        assert_eq!(
            seven_zip.route_kind,
            UninstallRouteKind::VerifiedVendorUninstaller
        );
        assert!(seven_zip.can_uninstall);
        assert_eq!(seven_zip.volume_id.as_deref(), Some("vol-c"));

        let msi_app = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Sample MSI Utility")
            .expect("MSI app eligible");
        assert_eq!(msi_app.route_kind, UninstallRouteKind::MsiUninstall);
        assert!(msi_app.can_uninstall);

        let shell_app = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Unsafe Shell App")
            .expect("shell app listed read-only");
        assert_eq!(shell_app.route_kind, UninstallRouteKind::UnsupportedRoute);
        assert!(!shell_app.can_uninstall);
        assert!(shell_app.uninstall_unavailable_reason.is_some());
        assert!(coord.start_uninstall_handoff(&shell_app.app_id).is_err());

        let silent_app = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Silent Flag App")
            .expect("silent app listed read-only");
        assert!(!silent_app.can_uninstall);
        assert!(coord.start_uninstall_handoff(&silent_app.app_id).is_err());

        let epic_game = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Fortnite")
            .expect("Epic game listed");
        assert_eq!(epic_game.route_kind, UninstallRouteKind::UnsupportedRoute);
        assert!(!epic_game.can_uninstall);
        assert!(coord.start_uninstall_handoff(&epic_game.app_id).is_err());

        let vlc = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "VLC media player")
            .expect("VLC listed");
        assert!(vlc.install_location.is_none());
        assert!(vlc.volume_id.is_none());
        assert!(!vlc.can_uninstall);

        // Execute verified vendor exe directly (NEVER Windows Settings!)
        let sess = coord
            .start_uninstall_handoff(&seven_zip.app_id)
            .expect("start direct vendor exe uninstall");
        assert!(sess.handoff_launched);
        assert_eq!(
            provider.take_executed_plans(),
            vec![DirectUninstallPlan::VerifiedVendorExe {
                executable_path: PathBuf::from(r"C:\Program Files\7-Zip\Uninstall.exe"),
                args: Vec::new(),
                expected_install_location: Some(PathBuf::from(r"C:\Program Files\7-Zip")),
            }]
        );

        // Execute verified MSI product GUID directly
        let _ = coord
            .start_uninstall_handoff(&msi_app.app_id)
            .expect("start MSI uninstall");
        assert_eq!(
            provider.take_executed_plans(),
            vec![DirectUninstallPlan::MsiProductGuid {
                product_guid: msi_guid.to_string(),
            }]
        );

        // Protected & forged IDs are rejected with zero execution
        assert!(coord
            .start_uninstall_handoff("winapp:hklm64:vcredist")
            .is_err());
        assert!(coord
            .start_uninstall_handoff("cmd.exe /c msiexec /x foo")
            .is_err());
        assert!(provider.take_executed_plans().is_empty());

        // Strict URI allowlist: ONLY `steam://uninstall/<numeric_appid>`; NO `ms-settings:`!
        assert!(!is_allowlisted_handoff_uri("ms-settings:appsfeatures"));
        assert!(!is_allowlisted_handoff_uri("msxbox:"));
    }

    #[test]
    fn protects_drivers_shared_runtimes_critical_components_and_microsoft_store_packages() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let vol_c = make_volume("vol-c", "C", "Windows", 500, 120, VolumeStatus::Ready);
        let vol_d = make_volume("vol-d", "D", "Games", 1000, 300, VolumeStatus::Ready);
        let drives = Arc::new(MutableMockDriveProvider::new(vec![vol_c, vol_d]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let msi_guid = "{33333333-4444-5555-6666-777777777777}";
        let mk_reg = |key: &str,
                      name: &str,
                      publisher: Option<&str>,
                      loc: Option<&str>,
                      cmd: Option<&str>,
                      msi: bool| RawRegistryUninstallRecord {
            hive_tag: "hklm64".into(),
            key_name: key.into(),
            display_name: name.into(),
            publisher: publisher.map(str::to_string),
            display_version: Some("1.0".into()),
            install_location: loc.map(str::to_string),
            system_component: false,
            no_remove: false,
            has_parent_key: false,
            release_type: None,
            windows_installer: msi,
            has_uninstall_command: cmd.is_some() || msi,
            raw_uninstall_string: cmd.map(str::to_string),
        };

        let inv = RawInstalledInventory {
            registry_apps: vec![
                // Eligible normal user app
                mk_reg(
                    "VLC",
                    "VLC media player",
                    Some("VideoLAN"),
                    Some(r"C:\Program Files\VideoLAN\VLC"),
                    Some(r#""C:\Program Files\VideoLAN\VLC\uninstall.exe""#),
                    false,
                ),
                // Hardware & DB drivers (ALL must be excluded from uninstall!)
                mk_reg(
                    "IntelBT",
                    "Intel(R) Wireless Bluetooth(R)",
                    Some("Intel Corporation"),
                    Some(r"C:\Program Files (x86)\Intel\Bluetooth"),
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "IntelGfx",
                    "Intel® Graphics Software",
                    Some("Intel Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "IntelDSA",
                    "Intel® Driver & Support Assistant",
                    Some("Intel"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "Odbc18",
                    "Microsoft ODBC Driver 18 for SQL Server",
                    Some("Microsoft Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "OleDb19",
                    "Microsoft OLE DB Driver 19 for SQL Server",
                    Some("Microsoft Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "Npcap",
                    "Npcap",
                    Some("Nmap Project"),
                    Some(r"C:\Program Files\Npcap"),
                    Some(r#""C:\Program Files\Npcap\uninstall.exe""#),
                    false,
                ),
                mk_reg(
                    "USBPcap",
                    "USBPcap 1.5.4.0",
                    Some("Tomasz Mon"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                // Disguised driver (generic name, but install folder contains `.sys` driver!)
                mk_reg(
                    "OpaqueFilter",
                    "Acme Helper Pack",
                    Some("Acme"),
                    Some(r"C:\Program Files\AcmeFilter"),
                    Some(r#""C:\Program Files\AcmeFilter\uninstall.exe""#),
                    false,
                ),
                // Shared runtimes & critical system/OEM components
                mk_reg(
                    "LevelZero",
                    "oneAPI Level Zero",
                    Some("Intel"),
                    Some(r"C:\Program Files\LevelZeroSDK\1.24.0"),
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "Java8",
                    "Java 8 Update 441 (64-bit)",
                    Some("Oracle Corporation"),
                    Some(r"C:\Program Files\Java\jre1.8.0_441"),
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "Silverlight",
                    "Microsoft Silverlight",
                    Some("Microsoft Corporation"),
                    Some(r"C:\Program Files\Microsoft Silverlight"),
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "VssWriter",
                    "Microsoft VSS Writer for SQL Server 2025",
                    Some("Microsoft Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "CompatDb",
                    "Microsoft Windows Application Compatibility Fix Database",
                    Some("Microsoft Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "VsFonts",
                    "vs_CoreEditorFonts",
                    Some("Microsoft Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "XboxSvc",
                    "Xbox Service",
                    Some("Microsoft Corporation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "CareSvc",
                    "Care Center Service",
                    Some("Acer Incorporated"),
                    Some(r"C:\Program Files (x86)\Acer\Care Center"),
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                mk_reg(
                    "PyLauncher",
                    "Python Launcher",
                    Some("Python Software Foundation"),
                    None,
                    Some(&format!("msiexec.exe /X {msi_guid}")),
                    true,
                ),
                // Disguised entry trying to invoke `pnputil.exe`
                mk_reg(
                    "PnpWrapper",
                    "Custom Device Utility",
                    Some("Vendor"),
                    Some(r"C:\Program Files\VendorUtil"),
                    Some(r#""C:\Windows\System32\pnputil.exe" /delete-driver oem1.inf"#),
                    false,
                ),
                // Microsoft Store / WindowsApps shadow registry entry -> MUST be disabled!
                mk_reg(
                    "StoreShadow",
                    "Contoso Store Game",
                    Some("Contoso"),
                    Some(r"C:\Program Files\WindowsApps\Contoso.Game_1.0"),
                    Some(r#""C:\Program Files\WindowsApps\Contoso.Game_1.0\uninst.exe""#),
                    false,
                ),
            ],
            launcher_games: Vec::new(),
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: false,
                xbox_app: true,
                epic_games: false,
            },
            warnings: Vec::new(),
        };

        let provider = Arc::new(
            MockInstalledAppProvider::windows_with(
                inv,
                vec![
                    PathBuf::from(r"C:\Program Files\VideoLAN\VLC"),
                    PathBuf::from(r"C:\Program Files (x86)\Intel\Bluetooth"),
                    PathBuf::from(r"C:\Program Files\Npcap"),
                    PathBuf::from(r"C:\Program Files\AcmeFilter"),
                    PathBuf::from(r"C:\Program Files\LevelZeroSDK\1.24.0"),
                    PathBuf::from(r"C:\Program Files\Java\jre1.8.0_441"),
                    PathBuf::from(r"C:\Program Files\Microsoft Silverlight"),
                    PathBuf::from(r"C:\Program Files (x86)\Acer\Care Center"),
                    PathBuf::from(r"C:\Program Files\VendorUtil"),
                    PathBuf::from(r"C:\Program Files\WindowsApps\Contoso.Game_1.0"),
                ],
            )
            .with_existing_exes(vec![
                PathBuf::from(r"C:\Program Files\VideoLAN\VLC\uninstall.exe"),
                PathBuf::from(r"C:\Program Files\Npcap\uninstall.exe"),
                PathBuf::from(r"C:\Program Files\AcmeFilter\uninstall.exe"),
                PathBuf::from(r"C:\Program Files\WindowsApps\Contoso.Game_1.0\uninst.exe"),
            ])
            .with_driver_dirs(vec![PathBuf::from(r"C:\Program Files\AcmeFilter")]),
        );

        let coord = AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            drives,
            scanner,
            db,
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        );

        let catalog = coord.list_installed_apps().expect("list apps");
        let actionable: Vec<&str> = catalog
            .entries
            .iter()
            .filter(|e| e.can_uninstall)
            .map(|e| e.display_name.as_str())
            .collect();
        assert_eq!(
            actionable,
            vec!["VLC media player"],
            "ONLY the ordinary user app may be actionable; all drivers, shared runtimes, services, pnputil wrappers, and WindowsApps entries must be blocked"
        );

        // Store shadow entry is non-actionable with explicit save-protection reason
        let store_shadow = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Contoso Store Game")
            .expect("Store shadow present read-only");
        assert!(!store_shadow.can_uninstall);
        assert_eq!(
            store_shadow.route_kind,
            UninstallRouteKind::UnsupportedRoute
        );
        assert!(coord.start_uninstall_handoff(&store_shadow.app_id).is_err());

        // pnputil wrapper is non-actionable
        let pnp = catalog
            .entries
            .iter()
            .find(|e| e.display_name == "Custom Device Utility")
            .expect("pnputil wrapper listed read-only");
        assert!(!pnp.can_uninstall);
        assert!(coord.start_uninstall_handoff(&pnp.app_id).is_err());

        // Filtered driver/runtime install dirs MUST still be recorded in `verified_installed_app_dirs`
        // so Storage Explorer also protects them from raw file/folder deletion!
        let protected_dirs = coord.verified_installed_app_dirs();
        assert!(protected_dirs
            .iter()
            .any(|p| p == Path::new(r"C:\Program Files\Npcap")));
        assert!(protected_dirs
            .iter()
            .any(|p| p == Path::new(r"C:\Program Files\AcmeFilter")));
        assert!(protected_dirs
            .iter()
            .any(|p| p == Path::new(r"C:\Program Files\Java\jre1.8.0_441")));
        assert!(provider.take_executed_plans().is_empty());
        assert!(is_allowlisted_handoff_uri("steam://uninstall/1938090"));
        assert!(!is_allowlisted_handoff_uri(
            "steam://uninstall/1938090 & calc"
        ));
        assert!(!is_allowlisted_handoff_uri("cmd.exe /c calc"));
        assert!(build_allowlisted_handoff_uri(
            UninstallRouteKind::SteamUninstall,
            Some("1938090;calc")
        )
        .is_none());
    }

    #[test]
    fn handles_missing_launcher_retry_cancel_zero_decrease_disconnect_volume_swap_and_scan_failures(
    ) {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));

        let vol_d = make_volume("vol-d", "D", "Games", 1000, 40, VolumeStatus::Ready);
        let drives = Arc::new(MutableMockDriveProvider::new(vec![vol_d.clone()]));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let inv = RawInstalledInventory {
            registry_apps: Vec::new(),
            launcher_games: vec![RawLauncherGameRecord {
                launcher: AppLauncherKind::Steam,
                external_id: "1938090".into(),
                display_name: "Call of Duty".into(),
                publisher: Some("Activision".into()),
                display_version: None,
                install_location: PathBuf::from(
                    r"D:\SteamLibrary\steamapps\common\Call of Duty HQ",
                ),
                launcher_install_location: None,
                store_id: None,
                appx_package_full_name: None,
                vendor_uninstaller_path: None,
            }],
            protocol_handlers: ProtocolHandlerStatus {
                msiexec_available: true,
                package_manager_available: true,
                steam: true,
                xbox_app: true,
                epic_games: false,
            },
            warnings: Vec::new(),
        };
        let provider = Arc::new(MockInstalledAppProvider::windows_with(
            inv,
            vec![PathBuf::from(
                r"D:\SteamLibrary\steamapps\common\Call of Duty HQ",
            )],
        ));

        // 1. Missing launcher -> HandoffFailed, retryable, preserves 40 GiB stable baseline!
        provider.set_launch_result(Err(LauncherHandoffError::LauncherNotInstalled(
            "Steam handler not found.".into(),
        )));

        let coord = AppUninstallCoordinator::new(
            Arc::clone(&provider) as Arc<dyn InstalledAppProvider>,
            Arc::clone(&drives) as Arc<dyn DriveProvider>,
            scanner,
            Arc::clone(&db),
            Arc::new(StaticSafetyEnvProvider::new(sample_win_env())),
            tmp.path().join("appdata"),
            logger,
        );

        let catalog = coord.list_installed_apps().expect("list apps");
        let steam_game = &catalog.entries[0];
        let failed_handoff = coord
            .start_uninstall_handoff(&steam_game.app_id)
            .expect("start returns retryable HandoffFailed session");
        assert_eq!(failed_handoff.status, UninstallSessionStatus::HandoffFailed);
        assert!(failed_handoff.retryable);
        assert_eq!(
            failed_handoff
                .baseline
                .as_ref()
                .and_then(|b| b.free_bytes_before),
            Some(40 * GIB)
        );

        // Retry after launcher becomes available -> preserves original 40 GiB baseline!
        provider.set_launch_result(Ok(DirectUninstallExecutionOutcome::LaunchedInteractive));
        let retried = coord
            .retry_uninstall_handoff(&failed_handoff.session_id)
            .expect("retry succeeds");
        assert_eq!(retried.status, UninstallSessionStatus::AwaitingReturn);
        assert_eq!(
            provider.take_executed_plans(),
            vec![DirectUninstallPlan::SteamUninstallUri {
                uri: "steam://uninstall/1938090".into(),
            }]
        );
        assert_eq!(
            retried.baseline.as_ref().and_then(|b| b.free_bytes_before),
            Some(40 * GIB)
        );

        // 2. Pre-start scan failure (no scan ID created) -> MeasurementIncomplete, baseline preserved
        let scan_failed = coord
            .complete_uninstall_measurement(
                &retried.session_id,
                None,
                Some("failed"),
                Some("Drive I/O timeout"),
            )
            .expect("scan failed recorded");
        assert_eq!(
            scan_failed.status,
            UninstallSessionStatus::MeasurementIncomplete
        );
        assert_eq!(
            scan_failed.issue_kind,
            Some(MeasurementIssueKind::ScanFailed)
        );
        assert!(scan_failed.retryable);
        assert_eq!(
            scan_failed
                .baseline
                .as_ref()
                .and_then(|b| b.free_bytes_before),
            Some(40 * GIB)
        );

        // Seed real post-handoff completed scan on D: for subsequent drive checks
        record_persisted_scan(
            &db,
            &vol_d,
            "scan-d-valid-1",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(2),
            None,
        );

        // 3. Volume disconnected -> VolumeDisconnected, baseline preserved
        coord
            .bind_uninstall_rescan(&retried.session_id, "scan-d-valid-1")
            .expect("bind valid scan 1");
        drives.set_volumes(Vec::new());
        let disconn = coord
            .complete_uninstall_measurement(
                &retried.session_id,
                Some("scan-d-valid-1"),
                Some("completed"),
                None,
            )
            .expect("disconnect recorded");
        assert_eq!(
            disconn.issue_kind,
            Some(MeasurementIssueKind::VolumeDisconnected)
        );
        assert!(disconn.measurement.is_none());

        // 4. Drive letter D: reassigned to a DIFFERENT physical volume -> VolumeIdentityChanged!
        coord
            .bind_uninstall_rescan(&retried.session_id, "scan-d-valid-1")
            .expect("rebind valid scan 1");
        drives.set_volumes(vec![make_volume(
            "vol-usb-different",
            "D",
            "BackupUSB",
            256,
            200,
            VolumeStatus::Ready,
        )]);
        let swapped = coord
            .complete_uninstall_measurement(
                &retried.session_id,
                Some("scan-d-valid-1"),
                Some("completed"),
                None,
            )
            .expect("volume swap detected");
        assert_eq!(
            swapped.issue_kind,
            Some(MeasurementIssueKind::VolumeIdentityChanged)
        );
        assert!(swapped.measurement.is_none());

        // 5. Original D: reconnected with ZERO change (40 GiB -> 40 GiB)
        coord
            .bind_uninstall_rescan(&retried.session_id, "scan-d-valid-1")
            .expect("rebind valid scan 1 for reconnect");
        drives.set_volumes(vec![vol_d.clone()]);
        let unchanged = coord
            .complete_uninstall_measurement(
                &retried.session_id,
                Some("scan-d-valid-1"),
                Some("completed"),
                None,
            )
            .expect("zero change measured");
        assert_eq!(unchanged.status, UninstallSessionStatus::Measured);
        assert_eq!(
            unchanged
                .measurement
                .as_ref()
                .map(|m| m.free_space_delta_bytes),
            Some(0)
        );
        assert_eq!(
            unchanged
                .measurement
                .as_ref()
                .map(|m| m.completion_verification),
            Some(UninstallCompletionVerification::StillDetected)
        );

        // 6. Free space DECREASES (40 GiB -> 37 GiB) -> honest negative delta (-3 GiB)
        let vol_d_less = make_volume("vol-d", "D", "Games", 1000, 37, VolumeStatus::Ready);
        drives.set_volumes(vec![vol_d_less.clone()]);
        record_persisted_scan(
            &db,
            &vol_d_less,
            "scan-d-valid-2",
            ScanOutcome::Completed,
            Utc::now() + Duration::seconds(4),
            None,
        );
        coord
            .bind_uninstall_rescan(&retried.session_id, "scan-d-valid-2")
            .expect("bind valid scan 2");
        let decreased = coord
            .complete_uninstall_measurement(
                &retried.session_id,
                Some("scan-d-valid-2"),
                Some("completed"),
                None,
            )
            .expect("negative change measured");
        assert_eq!(
            decreased
                .measurement
                .as_ref()
                .map(|m| m.free_space_delta_bytes),
            Some(-((3 * GIB) as i64))
        );

        // 7. Cancel tracking -> subsequent stale measurement call rejected!
        let cancelled = coord
            .cancel_uninstall_session(&retried.session_id)
            .expect("cancel");
        assert_eq!(cancelled.status, UninstallSessionStatus::Cancelled);
        assert!(coord
            .complete_uninstall_measurement(
                &retried.session_id,
                Some("scan-d-valid-2"),
                Some("completed"),
                None,
            )
            .is_err());
    }

    #[test]
    fn linux_and_macos_remain_read_only_and_reject_windows_uninstall_handoffs() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(tmp.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(tmp.path().join("logs")).expect("logger"));
        let drives = Arc::new(MutableMockDriveProvider::new(Vec::new()));
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(DummyFsReader)));

        let coord = AppUninstallCoordinator::new(
            Arc::new(UnsupportedInstalledAppProvider),
            drives,
            scanner,
            db,
            Arc::new(StaticSafetyEnvProvider::new(
                SafetyEnvironmentSnapshot::default(),
            )),
            tmp.path().join("appdata"),
            logger,
        );

        let catalog = coord
            .list_installed_apps()
            .expect("unsupported list returns supported=false");
        assert!(!catalog.supported);
        assert!(catalog.entries.is_empty());

        let err = coord
            .start_uninstall_handoff("game:xbox:activision.callofduty")
            .expect_err("non-Windows handoff must fail closed");
        assert!(matches!(err, AppError::PlatformUnsupported(_)));

        let win_caps = PlatformCapabilities::for_host(HostOsFamily::Windows, "x86_64", true, true);
        let linux_caps = PlatformCapabilities::for_host(HostOsFamily::Linux, "x86_64", true, true);
        let mac_caps = PlatformCapabilities::for_host(HostOsFamily::Macos, "aarch64", true, true);
        assert!(win_caps.supports_windows_app_uninstall);
        assert!(!linux_caps.supports_windows_app_uninstall);
        assert!(!mac_caps.supports_windows_app_uninstall);
    }

    #[cfg(windows)]
    #[test]
    fn verified_game_or_system_folder_cannot_be_approved_as_personal_folder() {
        use crate::platform::WindowsCleanupFs;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mount_root = tmp.path();
        let game_dir = mount_root.join("XboxGames").join("Call of Duty");
        let sys_dir = mount_root.join("Windows").join("System32");
        let personal_dir = mount_root.join("MyArchive");
        std::fs::create_dir_all(&game_dir).expect("create game dir");
        std::fs::create_dir_all(&sys_dir).expect("create sys dir");
        std::fs::create_dir_all(&personal_dir).expect("create personal dir");

        let fs_ops = WindowsCleanupFs::new();
        let env = sample_win_env();
        let app_data = mount_root.join("GravityData");
        let vault = mount_root.join("GravityVault");
        let ctx = SafetyPolicyContext {
            expected_volume_id: "vol-test",
            mount_root,
            app_local_data_dir: &app_data,
            active_quarantine_root: &vault,
            default_quarantine_root: &vault,
            env: &env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: true,
        };

        assert!(verify_directory_eligible_as_personal_root(&game_dir, &ctx, &fs_ops).is_err());
        assert!(verify_directory_eligible_as_personal_root(&sys_dir, &ctx, &fs_ops).is_err());
        assert!(verify_directory_eligible_as_personal_root(&personal_dir, &ctx, &fs_ops).is_ok());
    }
}
