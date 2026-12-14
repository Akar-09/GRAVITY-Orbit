use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use chrono::{SecondsFormat, Utc};

use crate::db::{
    observations_repo, scans_repo, snapshots_repo, trees_repo, volumes_repo, Database,
};
use crate::domain::detective::{SnapshotCaptureMode, SnapshotSaveOutcome};
use crate::domain::drive::{compute_volume_wide_capacity, UnavailableReason, VolumeStatus};
use crate::domain::error::{AppError, AppResult};
use crate::domain::scan::{ScanOutcome, ScanPhaseStatus, ScanProgressEvent};
use crate::logging::BoundedLogger;
use crate::platform::{DriveProvider, FsEntryReader};
use crate::scanner::tree_index::ScanTreeCache;
use crate::scanner::worker::{execute_volume_scan, ScanJobConfig};

struct ActiveScanSlot {
    scan_id: String,
    cancel_token: Arc<AtomicBool>,
    latest_event: Arc<Mutex<ScanProgressEvent>>,
}

struct ActiveSlotClearGuard {
    coordinator: Arc<ScanCoordinator>,
    scan_id: String,
}

impl Drop for ActiveSlotClearGuard {
    fn drop(&mut self) {
        self.coordinator.clear_active_slot(&self.scan_id);
    }
}

pub struct ScanCoordinator {
    seq: AtomicU64,
    active: Mutex<Option<ActiveScanSlot>>,
    fs_reader: Arc<dyn FsEntryReader>,
    tree_cache: ScanTreeCache,
}

impl ScanCoordinator {
    pub fn new(fs_reader: Arc<dyn FsEntryReader>) -> Self {
        Self {
            seq: AtomicU64::new(1),
            active: Mutex::new(None),
            fs_reader,
            tree_cache: ScanTreeCache::new(),
        }
    }

    pub fn tree_cache(&self) -> &ScanTreeCache {
        &self.tree_cache
    }

    pub fn active_snapshot(&self) -> Option<ScanProgressEvent> {
        let guard = self.active.lock().ok()?;
        let slot = guard.as_ref()?;
        slot.latest_event.lock().ok().map(|ev| ev.clone())
    }

    pub fn cancel_scan(&self, scan_id: &str) -> AppResult<ScanProgressEvent> {
        let guard = self
            .active
            .lock()
            .map_err(|_| AppError::Internal("Scan coordinator lock poisoned.".into()))?;

        let Some(slot) = guard.as_ref() else {
            return Err(AppError::ScanNotFound(scan_id.to_string()));
        };

        if slot.scan_id != scan_id {
            return Err(AppError::ScanNotFound(scan_id.to_string()));
        }

        slot.cancel_token.store(true, Ordering::Relaxed);
        let mut latest = slot
            .latest_event
            .lock()
            .map_err(|_| AppError::Internal("Active scan progress lock poisoned.".into()))?;

        if latest.status == ScanPhaseStatus::Running {
            latest.status = ScanPhaseStatus::Cancelling;
        }
        Ok(latest.clone())
    }

    pub fn start_scan<E>(
        self: &Arc<Self>,
        volume_id: &str,
        drives: Arc<dyn DriveProvider>,
        db: Arc<Database>,
        logger: Arc<BoundedLogger>,
        emit_event: E,
    ) -> AppResult<ScanProgressEvent>
    where
        E: Fn(&ScanProgressEvent) + Send + Sync + 'static,
    {
        let trimmed = volume_id.trim();
        if trimmed.is_empty() {
            return Err(AppError::Validation("volumeId must not be empty.".into()));
        }

        if let Some(existing_id) = self
            .active
            .lock()
            .map_err(|_| AppError::Internal("Scan coordinator lock poisoned.".into()))?
            .as_ref()
            .map(|s| s.scan_id.clone())
        {
            return Err(AppError::ScanAlreadyRunning(existing_id));
        }

        let target_volume = drives.get_volume(trimmed)?;
        let is_readable_for_scan = target_volume.status == VolumeStatus::Ready
            || target_volume.unavailable_reason == Some(UnavailableReason::UnreliableVolumeTotal);
        if !is_readable_for_scan {
            return Err(AppError::Validation(format!(
                "Cannot scan '{}' because the volume is currently unavailable.",
                target_volume.display_name
            )));
        }

        db.with_conn(|conn| {
            volumes_repo::upsert_volumes(conn, std::slice::from_ref(&target_volume))
        })?;

        let mut active_guard = self
            .active
            .lock()
            .map_err(|_| AppError::Internal("Scan coordinator lock poisoned.".into()))?;

        if let Some(existing) = active_guard.as_ref() {
            return Err(AppError::ScanAlreadyRunning(existing.scan_id.clone()));
        }

        let seq_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let now = Utc::now();
        let now_ms = now.timestamp_millis();
        let started_at_iso = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let scan_id = format!("scan-{now_ms}-{seq_num}");

        let initial_event = ScanProgressEvent {
            scan_id: scan_id.clone(),
            volume_id: target_volume.volume_id.clone(),
            mount_point: target_volume.mount_point.clone(),
            status: ScanPhaseStatus::Running,
            started_at: started_at_iso,
            elapsed_ms: 0,
            files_count: 0,
            folders_count: 0,
            scanned_logical_bytes: 0,
            scanned_allocated_bytes: 0,
            skipped_total_count: 0,
            current_path_sample: Some(target_volume.mount_point.clone()),
            finished_summary: None,
        };

        let cancel_token = Arc::new(AtomicBool::new(false));
        let latest_event = Arc::new(Mutex::new(initial_event.clone()));

        *active_guard = Some(ActiveScanSlot {
            scan_id: scan_id.clone(),
            cancel_token: Arc::clone(&cancel_token),
            latest_event: Arc::clone(&latest_event),
        });
        drop(active_guard);

        logger.info(
            "scanner.start",
            &format!(
                "Starting read-only scan {scan_id} for volume {} ({}).",
                target_volume.volume_id, target_volume.mount_point
            ),
        );

        let coordinator = Arc::clone(self);
        let reader = Arc::clone(&self.fs_reader);
        let job_cfg = ScanJobConfig {
            scan_id: scan_id.clone(),
            volume_id: target_volume.volume_id.clone(),
            mount_point: PathBuf::from(&target_volume.mount_point),
            is_removable: target_volume.is_removable,
            worker_threads_override: None,
        };
        let emit_arc: Arc<dyn Fn(&ScanProgressEvent) + Send + Sync> = Arc::new(emit_event);

        let spawn_result = thread::Builder::new()
            .name(format!("gravity-scan-coord-{seq_num}"))
            .spawn(move || {
                let _slot_guard = ActiveSlotClearGuard {
                    coordinator: Arc::clone(&coordinator),
                    scan_id: job_cfg.scan_id.clone(),
                };

                let vol_id_for_cap = job_cfg.volume_id.clone();
                let drives_for_cap = Arc::clone(&drives);
                let latest_for_cb = Arc::clone(&latest_event);
                let emit_for_cb = Arc::clone(&emit_arc);

                let mut output = execute_volume_scan(
                    job_cfg,
                    reader,
                    cancel_token,
                    move || {
                        drives_for_cap
                            .get_volume(&vol_id_for_cap)
                            .ok()
                            .and_then(|v| v.capacity)
                    },
                    move |progress_ev| {
                        if let Ok(mut guard) = latest_for_cb.lock() {
                            *guard = progress_ev.clone();
                        }
                        emit_for_cb(&progress_ev);
                    },
                );

                // Compress binary blob BEFORE locking SQLite so serialization never blocks DB access.
                let encoded_blob = output
                    .tree_index
                    .as_ref()
                    .and_then(|t| t.encode_compressed_binary());
                if encoded_blob.is_none() && output.summary.has_nested_tree {
                    output.summary.has_nested_tree = false;
                    output.terminal_event.finished_summary = Some(output.summary.clone());
                }
                if let Some(tree) = &output.tree_index {
                    if encoded_blob.is_some() {
                        coordinator.tree_cache.put(Arc::clone(tree));
                    }
                }

                let persist_res: AppResult<Option<String>> = db.with_conn(|conn| {
                    let tx = conn.transaction().map_err(|e| {
                        AppError::database("Failed starting scan persistence transaction.", e)
                    })?;
                    scans_repo::insert_scan_summary(&tx, &output.summary)?;

                    let is_usable = matches!(
                        output.summary.outcome,
                        ScanOutcome::Completed | ScanOutcome::Partial
                    );

                    let mut handled_cleanup = false;
                    let mut skipped_notice: Option<String> = None;
                    if is_usable {
                        if let (Some(total), Some(free)) = (
                            output.summary.volume_total_bytes_at_scan,
                            output.summary.volume_free_bytes_at_scan,
                        ) {
                            let avail = output
                                .summary
                                .caller_available_free_bytes_at_scan
                                .unwrap_or(free);
                            if let Some(cap) =
                                compute_volume_wide_capacity(total, free, avail, Some(total))
                            {
                                let _ = observations_repo::insert_observation(
                                    &tx,
                                    &output.summary.volume_id,
                                    &output.summary.finished_at,
                                    &cap,
                                    "manual_scan",
                                );
                            }
                        }

                        if let Some(ref encoded) = encoded_blob {
                            trees_repo::upsert_encoded_latest_scan_tree(
                                &tx,
                                &output.summary.volume_id,
                                &output.summary.scan_id,
                                encoded,
                            )?;

                            // Once a drive has a saved baseline, automatically capture subsequent
                            // usable manual scans as dated snapshots if they fit within the 64 MiB
                            // per-drive and 192 MiB global budgets while preserving pinned baselines.
                            if snapshots_repo::has_baseline_snapshot(
                                &tx,
                                &output.summary.volume_id,
                            )? {
                                let save_outcome = snapshots_repo::try_save_snapshot_from_scan(
                                    &tx,
                                    &output.summary.volume_id,
                                    &output.summary.scan_id,
                                    None,
                                    false,
                                    SnapshotCaptureMode::AutoAfterBaseline,
                                )?;
                                handled_cleanup = true;
                                if let SnapshotSaveOutcome::SkippedBudgetExceeded {
                                    message, ..
                                } = save_outcome
                                {
                                    skipped_notice = Some(message);
                                }
                            }
                        }
                    }

                    // Never run snapshot eviction on cancelled/failed scans.
                    if !handled_cleanup {
                        snapshots_repo::cleanup_orphaned_blobs_and_history(
                            &tx,
                            &output.summary.volume_id,
                        )?;
                    }

                    tx.commit().map_err(|e| {
                        AppError::database("Failed committing scan persistence transaction.", e)
                    })?;
                    Ok(skipped_notice)
                });

                match persist_res {
                    Ok(Some(skipped_msg)) => {
                        output.summary.snapshot_skipped_reason = Some(skipped_msg.clone());
                        output.terminal_event.finished_summary = Some(output.summary.clone());
                        logger.info(
                            "scanner.snapshot_skipped",
                            &format!(
                                "Scan {} kept in Storage Explorer; historical snapshot skipped: {}",
                                output.summary.scan_id, skipped_msg
                            ),
                        );
                    }
                    Ok(None) => {}
                    Err(err) => {
                        logger.warn(
                            "scanner.persist",
                            &format!(
                                "Failed persisting scan {} to SQLite: {err}",
                                output.summary.scan_id
                            ),
                        );
                    }
                }

                coordinator.clear_active_slot(&output.summary.scan_id);
                emit_arc(&output.terminal_event);

                logger.info(
                    "scanner.finish",
                    &format!(
                        "Finished scan {} with outcome {:?} in {}ms ({} files, {} folders, nested_tree={}).",
                        output.summary.scan_id,
                        output.summary.outcome,
                        output.summary.duration_ms,
                        output.summary.files_count,
                        output.summary.folders_count,
                        output.summary.has_nested_tree
                    ),
                );
            });

        if let Err(err) = spawn_result {
            self.clear_active_slot(&scan_id);
            return Err(AppError::Internal(format!(
                "Failed spawning background scan coordinator thread: {err}"
            )));
        }

        Ok(initial_event)
    }

    fn clear_active_slot(&self, expected_scan_id: &str) {
        if let Ok(mut guard) = self.active.lock() {
            if guard
                .as_ref()
                .map(|s| s.scan_id == expected_scan_id)
                .unwrap_or(false)
            {
                *guard = None;
            }
        }
    }
}
