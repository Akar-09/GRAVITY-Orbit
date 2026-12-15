use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};

use crate::domain::drive::VolumeCapacity;
use crate::domain::platform::encode_os_name_cow;
use crate::domain::scan::{
    align_to_cluster_bytes, compare_estimate_with_windows_used, ScanOutcome, ScanPhaseStatus,
    ScanProgressEvent, ScanSummary, SkipReason, SkippedEntrySample, MAX_SKIPPED_SAMPLES,
    MAX_TOP_ROOT_ENTRIES,
};
use crate::platform::fs_reader::{
    DirReadError, FileAllocError, FileSizingStrategy, FsEntryReader, ScannedNodeKind,
};
use crate::scanner::tree_index::{PartialDirRecord, ScanTreeIndex};

const CANCEL_CHECK_ENTRY_STRIDE: usize = 256;
const PROGRESS_THROTTLE_MS: u64 = 150;

#[derive(Debug, Clone)]
pub struct ScanJobConfig {
    pub scan_id: String,
    pub volume_id: String,
    pub mount_point: PathBuf,
    pub is_removable: bool,
    pub worker_threads_override: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ScanJobOutput {
    pub summary: ScanSummary,
    pub tree_index: Option<Arc<ScanTreeIndex>>,
    pub terminal_event: ScanProgressEvent,
}

#[derive(Debug, Clone)]
struct QueuedDir {
    dir_id: u32,
    parent_id: Option<u32>,
    name: String,
    path: PathBuf,
    depth: u32,
}

struct WorkQueueState {
    deque: VecDeque<QueuedDir>,
    in_flight: usize,
    closed: bool,
}

struct SharedWorkQueue {
    state: Mutex<WorkQueueState>,
    cv: Condvar,
    next_dir_id: AtomicU32,
}

impl SharedWorkQueue {
    fn new(root: PathBuf) -> Self {
        let root_name = root.to_string_lossy().into_owned();
        let mut deque = VecDeque::new();
        deque.push_back(QueuedDir {
            dir_id: 0,
            parent_id: None,
            name: root_name,
            path: root,
            depth: 0,
        });
        Self {
            state: Mutex::new(WorkQueueState {
                deque,
                in_flight: 0,
                closed: false,
            }),
            cv: Condvar::new(),
            next_dir_id: AtomicU32::new(1),
        }
    }

    fn alloc_dir_id(&self) -> u32 {
        self.next_dir_id.fetch_add(1, Ordering::Relaxed)
    }

    fn total_allocated_ids(&self) -> usize {
        self.next_dir_id.load(Ordering::Relaxed) as usize
    }

    fn close_all(&self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.closed = true;
            self.cv.notify_all();
        }
    }

    fn pop_next(
        &self,
        cancel_token: &AtomicBool,
        abort_disconnected: &AtomicBool,
    ) -> Option<QueuedDir> {
        let mut guard = self.state.lock().ok()?;
        loop {
            if cancel_token.load(Ordering::Relaxed)
                || abort_disconnected.load(Ordering::Relaxed)
                || guard.closed
            {
                guard.closed = true;
                self.cv.notify_all();
                return None;
            }

            if let Some(item) = guard.deque.pop_front() {
                guard.in_flight += 1;
                return Some(item);
            }

            if guard.in_flight == 0 {
                guard.closed = true;
                self.cv.notify_all();
                return None;
            }

            let (next_guard, _) = self
                .cv
                .wait_timeout(guard, Duration::from_millis(40))
                .ok()?;
            guard = next_guard;
        }
    }

    fn finish_dir_and_enqueue(&self, children: Vec<QueuedDir>) {
        if let Ok(mut guard) = self.state.lock() {
            if !guard.closed {
                for child in children {
                    guard.deque.push_back(child);
                }
            }
            guard.in_flight = guard.in_flight.saturating_sub(1);
            self.cv.notify_all();
        }
    }
}

struct InFlightDirGuard<'a> {
    queue: &'a SharedWorkQueue,
    pending_children: Vec<QueuedDir>,
}

impl<'a> InFlightDirGuard<'a> {
    fn new(queue: &'a SharedWorkQueue) -> Self {
        Self {
            queue,
            pending_children: Vec::new(),
        }
    }

    fn push_child(&mut self, child: QueuedDir) {
        self.pending_children.push(child);
    }
}

impl Drop for InFlightDirGuard<'_> {
    fn drop(&mut self) {
        let children = std::mem::take(&mut self.pending_children);
        self.queue.finish_dir_and_enqueue(children);
    }
}

struct SharedScanMetrics {
    started_at_iso: String,
    started_instant: Instant,
    files_count: AtomicU64,
    folders_count: AtomicU64,
    scanned_logical_bytes: AtomicU64,
    scanned_allocated_bytes: AtomicU64,
    skipped_access_denied: AtomicU64,
    skipped_reparse: AtomicU64,
    skipped_io_error: AtomicU64,
    vanished_count: AtomicU64,
    last_emit_ms: AtomicU64,
    current_path: Mutex<Option<String>>,
    skipped_samples: Mutex<Vec<SkippedEntrySample>>,
    disconnect_reason: Mutex<Option<String>>,
}

impl SharedScanMetrics {
    fn new(started_at_iso: String) -> Self {
        Self {
            started_at_iso,
            started_instant: Instant::now(),
            files_count: AtomicU64::new(0),
            folders_count: AtomicU64::new(0),
            scanned_logical_bytes: AtomicU64::new(0),
            scanned_allocated_bytes: AtomicU64::new(0),
            skipped_access_denied: AtomicU64::new(0),
            skipped_reparse: AtomicU64::new(0),
            skipped_io_error: AtomicU64::new(0),
            vanished_count: AtomicU64::new(0),
            last_emit_ms: AtomicU64::new(0),
            current_path: Mutex::new(None),
            skipped_samples: Mutex::new(Vec::new()),
            disconnect_reason: Mutex::new(None),
        }
    }

    fn skipped_total(&self) -> u64 {
        self.skipped_access_denied
            .load(Ordering::Relaxed)
            .saturating_add(self.skipped_reparse.load(Ordering::Relaxed))
            .saturating_add(self.skipped_io_error.load(Ordering::Relaxed))
    }

    fn record_skip(&self, path: &Path, reason: SkipReason, detail: Option<String>) {
        self.record_skip_lazy(|| path.to_string_lossy().into_owned(), reason, detail);
    }

    fn record_skip_lazy(
        &self,
        make_path: impl FnOnce() -> String,
        reason: SkipReason,
        detail: Option<String>,
    ) {
        match reason {
            SkipReason::AccessDenied => {
                self.skipped_access_denied.fetch_add(1, Ordering::Relaxed);
            }
            SkipReason::JunctionOrMountPoint | SkipReason::Symlink | SkipReason::OtherReparse => {
                self.skipped_reparse.fetch_add(1, Ordering::Relaxed);
            }
            SkipReason::IoError => {
                self.skipped_io_error.fetch_add(1, Ordering::Relaxed);
            }
        }

        if let Ok(mut samples) = self.skipped_samples.lock() {
            if samples.len() < MAX_SKIPPED_SAMPLES {
                samples.push(SkippedEntrySample {
                    path: make_path(),
                    reason,
                    detail,
                });
            }
        }
    }

    fn build_progress_snapshot(
        &self,
        cfg: &ScanJobConfig,
        status: ScanPhaseStatus,
        finished_summary: Option<ScanSummary>,
    ) -> ScanProgressEvent {
        let elapsed_ms =
            u64::try_from(self.started_instant.elapsed().as_millis()).unwrap_or(u64::MAX);
        let current_path_sample = self
            .current_path
            .lock()
            .ok()
            .and_then(|guard| guard.clone());

        ScanProgressEvent {
            scan_id: cfg.scan_id.clone(),
            volume_id: cfg.volume_id.clone(),
            mount_point: cfg.mount_point.to_string_lossy().into_owned(),
            status,
            started_at: self.started_at_iso.clone(),
            elapsed_ms,
            files_count: self.files_count.load(Ordering::Relaxed),
            folders_count: self.folders_count.load(Ordering::Relaxed),
            scanned_logical_bytes: self.scanned_logical_bytes.load(Ordering::Relaxed),
            scanned_allocated_bytes: self.scanned_allocated_bytes.load(Ordering::Relaxed),
            skipped_total_count: self.skipped_total(),
            current_path_sample,
            finished_summary,
        }
    }

    fn maybe_emit_throttled(
        &self,
        cfg: &ScanJobConfig,
        current_dir: &Path,
        cancel_token: &AtomicBool,
        on_progress: &(dyn Fn(ScanProgressEvent) + Send + Sync),
    ) {
        let elapsed_ms = u64::try_from(self.started_instant.elapsed().as_millis()).unwrap_or(0);
        let prev = self.last_emit_ms.load(Ordering::Relaxed);
        if elapsed_ms.saturating_sub(prev) >= PROGRESS_THROTTLE_MS
            && self
                .last_emit_ms
                .compare_exchange(prev, elapsed_ms, Ordering::Relaxed, Ordering::Relaxed)
                .is_ok()
        {
            if let Ok(mut sample) = self.current_path.lock() {
                *sample = Some(current_dir.to_string_lossy().into_owned());
            }
            let status = if cancel_token.load(Ordering::Relaxed) {
                ScanPhaseStatus::Cancelling
            } else {
                ScanPhaseStatus::Running
            };
            on_progress(self.build_progress_snapshot(cfg, status, None));
        }
    }
}

pub fn choose_worker_count(is_removable: bool, override_count: Option<usize>) -> usize {
    if let Some(n) = override_count {
        return n.clamp(1, 8);
    }
    if is_removable {
        return 2;
    }
    let cores = thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    cores.clamp(2, 4)
}

pub fn execute_volume_scan<F>(
    config: ScanJobConfig,
    fs_reader: Arc<dyn FsEntryReader>,
    cancel_token: Arc<AtomicBool>,
    post_scan_volume_capacity: impl FnOnce() -> Option<VolumeCapacity>,
    on_progress: F,
) -> ScanJobOutput
where
    F: Fn(ScanProgressEvent) + Send + Sync + 'static,
{
    let started_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
    let metrics = Arc::new(SharedScanMetrics::new(started_at));
    let on_progress: Arc<dyn Fn(ScanProgressEvent) + Send + Sync> = Arc::new(on_progress);

    if !fs_reader.verify_volume_mounted(&config.mount_point, &config.volume_id) {
        let finished_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let summary = ScanSummary {
            scan_id: config.scan_id.clone(),
            volume_id: config.volume_id.clone(),
            mount_point_at_scan: config.mount_point.to_string_lossy().into_owned(),
            started_at: metrics.started_at_iso.clone(),
            finished_at,
            duration_ms: 0,
            outcome: ScanOutcome::Failed,
            failure_reason: Some(
                "volume_disconnected: Target volume was unmounted or changed before scanning began."
                    .to_string(),
            ),
            has_nested_tree: false,
            snapshot_skipped_reason: None,
            files_count: 0,
            folders_count: 0,
            scanned_logical_bytes: 0,
            scanned_allocated_bytes: 0,
            volume_total_bytes_at_scan: None,
            volume_used_bytes_at_scan: None,
            volume_free_bytes_at_scan: None,
            caller_available_free_bytes_at_scan: None,
            windows_comparison: compare_estimate_with_windows_used(0, None),
            skipped_access_denied_count: 0,
            skipped_reparse_count: 0,
            skipped_io_error_count: 0,
            vanished_during_scan_count: 0,
            top_entries: Vec::new(),
            skipped_samples: Vec::new(),
        };
        let terminal_event = metrics.build_progress_snapshot(
            &config,
            ScanPhaseStatus::Failed,
            Some(summary.clone()),
        );
        return ScanJobOutput {
            summary,
            tree_index: None,
            terminal_event,
        };
    }

    let cluster_bytes = fs_reader.query_cluster_bytes(&config.mount_point);
    let session_reader = fs_reader
        .begin_scan_session(&config.mount_point)
        .unwrap_or_else(|| Arc::clone(&fs_reader));
    let queue = Arc::new(SharedWorkQueue::new(config.mount_point.clone()));
    let abort_disconnected = Arc::new(AtomicBool::new(false));
    let worker_count = choose_worker_count(config.is_removable, config.worker_threads_override);

    on_progress(metrics.build_progress_snapshot(&config, ScanPhaseStatus::Running, None));

    let mut handles = Vec::with_capacity(worker_count);
    for idx in 0..worker_count {
        let q = Arc::clone(&queue);
        let reader = Arc::clone(&session_reader);
        let cancel = Arc::clone(&cancel_token);
        let disconnected = Arc::clone(&abort_disconnected);
        let m = Arc::clone(&metrics);
        let cfg = config.clone();
        let progress_cb = Arc::clone(&on_progress);

        let spawn_res = thread::Builder::new()
            .name(format!("gravity-scan-{idx}"))
            .spawn(move || {
                run_worker_loop(
                    &cfg,
                    cluster_bytes,
                    &q,
                    reader.as_ref(),
                    &cancel,
                    &disconnected,
                    &m,
                    progress_cb.as_ref(),
                )
            });

        if let Ok(handle) = spawn_res {
            handles.push(handle);
        }
    }

    let mut worker_fault = handles.is_empty();
    let mut merged_dir_records: Vec<PartialDirRecord> = Vec::new();
    for handle in handles {
        match handle.join() {
            Ok(mut worker_records) => {
                merged_dir_records.append(&mut worker_records);
            }
            Err(_) => {
                worker_fault = true;
                queue.close_all();
            }
        }
    }

    if !worker_fault
        && !cancel_token.load(Ordering::Relaxed)
        && !abort_disconnected.load(Ordering::Relaxed)
        && !fs_reader.verify_volume_mounted(&config.mount_point, &config.volume_id)
    {
        abort_disconnected.store(true, Ordering::Relaxed);
        if let Ok(mut reason) = metrics.disconnect_reason.lock() {
            *reason = Some(
                "volume_disconnected: Target volume became unavailable before the scan completed."
                    .to_string(),
            );
        }
    }

    let duration_ms =
        u64::try_from(metrics.started_instant.elapsed().as_millis()).unwrap_or(u64::MAX);
    let finished_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

    let skipped_access_denied_count = metrics.skipped_access_denied.load(Ordering::Relaxed);
    let skipped_reparse_count = metrics.skipped_reparse.load(Ordering::Relaxed);
    let skipped_io_error_count = metrics.skipped_io_error.load(Ordering::Relaxed);
    let vanished_during_scan_count = metrics.vanished_count.load(Ordering::Relaxed);

    let (outcome, failure_reason) = if worker_fault {
        (
            ScanOutcome::Failed,
            Some(
                "worker_error: One or more scanner worker threads terminated unexpectedly."
                    .to_string(),
            ),
        )
    } else if abort_disconnected.load(Ordering::Relaxed) {
        let msg = metrics
            .disconnect_reason
            .lock()
            .ok()
            .and_then(|g| g.clone())
            .unwrap_or_else(|| "volume_disconnected: Volume disconnected during scan.".to_string());
        (ScanOutcome::Failed, Some(msg))
    } else if cancel_token.load(Ordering::Relaxed) {
        (ScanOutcome::Cancelled, None)
    } else if skipped_access_denied_count > 0 || skipped_io_error_count > 0 {
        (ScanOutcome::Partial, None)
    } else {
        (ScanOutcome::Completed, None)
    };

    let is_usable = matches!(outcome, ScanOutcome::Completed | ScanOutcome::Partial);

    let mount_point_str = config.mount_point.to_string_lossy().into_owned();
    let tree_index = if is_usable {
        Some(Arc::new(ScanTreeIndex::from_partial_records(
            config.scan_id.clone(),
            config.volume_id.clone(),
            mount_point_str.clone(),
            queue.total_allocated_ids(),
            merged_dir_records,
        )))
    } else {
        None
    };

    // Derive final usable totals directly from `tree_index.dirs[0]` so `ScanSummary` and
    // the Storage Explorer root (`dir_id = 0`) are guaranteed identical even when transient
    // folders vanished mid-walk or mid-directory errors occurred.
    let (files_count, folders_count, scanned_logical_bytes, scanned_allocated_bytes) =
        if let Some(root_dir) = tree_index.as_ref().and_then(|t| t.dirs.first()) {
            (
                root_dir.subtree_files_count,
                root_dir.subtree_folders_count,
                root_dir.subtree_logical_bytes,
                root_dir.subtree_allocated_bytes,
            )
        } else {
            (
                metrics.files_count.load(Ordering::Relaxed),
                metrics.folders_count.load(Ordering::Relaxed),
                metrics.scanned_logical_bytes.load(Ordering::Relaxed),
                metrics.scanned_allocated_bytes.load(Ordering::Relaxed),
            )
        };

    let (
        volume_total_bytes_at_scan,
        volume_used_bytes_at_scan,
        volume_free_bytes_at_scan,
        caller_available_free_bytes_at_scan,
    ) = if is_usable {
        if let Some(cap) = post_scan_volume_capacity() {
            (
                Some(cap.total_bytes),
                Some(cap.used_bytes),
                Some(cap.free_bytes),
                Some(cap.available_free_bytes),
            )
        } else {
            (None, None, None, None)
        }
    } else {
        (None, None, None, None)
    };

    let windows_comparison =
        compare_estimate_with_windows_used(scanned_allocated_bytes, volume_used_bytes_at_scan);

    let top_entries = tree_index
        .as_ref()
        .map(|tree| tree.top_root_entries(MAX_TOP_ROOT_ENTRIES))
        .unwrap_or_default();

    let has_nested_tree = tree_index
        .as_ref()
        .map(|t| t.can_encode_binary())
        .unwrap_or(false);

    let skipped_samples = metrics
        .skipped_samples
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default();

    let summary = ScanSummary {
        scan_id: config.scan_id.clone(),
        volume_id: config.volume_id.clone(),
        mount_point_at_scan: mount_point_str,
        started_at: metrics.started_at_iso.clone(),
        finished_at,
        duration_ms,
        outcome,
        failure_reason,
        has_nested_tree,
        snapshot_skipped_reason: None,
        files_count,
        folders_count,
        scanned_logical_bytes,
        scanned_allocated_bytes,
        volume_total_bytes_at_scan,
        volume_used_bytes_at_scan,
        volume_free_bytes_at_scan,
        caller_available_free_bytes_at_scan,
        windows_comparison,
        skipped_access_denied_count,
        skipped_reparse_count,
        skipped_io_error_count,
        vanished_during_scan_count,
        top_entries,
        skipped_samples,
    };

    let terminal_event =
        metrics.build_progress_snapshot(&config, outcome.to_phase_status(), Some(summary.clone()));

    ScanJobOutput {
        summary,
        tree_index,
        terminal_event,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_worker_loop(
    cfg: &ScanJobConfig,
    cluster_bytes: u64,
    queue: &SharedWorkQueue,
    fs_reader: &dyn FsEntryReader,
    cancel_token: &AtomicBool,
    abort_disconnected: &AtomicBool,
    metrics: &SharedScanMetrics,
    on_progress: &(dyn Fn(ScanProgressEvent) + Send + Sync),
) -> Vec<PartialDirRecord> {
    let mut local_records: Vec<PartialDirRecord> = Vec::new();

    while let Some(dir_item) = queue.pop_next(cancel_token, abort_disconnected) {
        let mut dir_guard = InFlightDirGuard::new(queue);

        metrics.maybe_emit_throttled(cfg, &dir_item.path, cancel_token, on_progress);

        let mut partial_dir = PartialDirRecord::new(
            dir_item.dir_id,
            dir_item.parent_id,
            dir_item.depth,
            dir_item.name.clone(),
        );

        let mut local_files: u64 = 0;
        let mut local_folders: u64 = 0;
        let mut local_logical: u64 = 0;
        let mut local_allocated: u64 = 0;
        let mut entry_counter: usize = 0;

        let read_res = fs_reader.read_directory(&dir_item.path, &mut |entry| {
            entry_counter += 1;
            if entry_counter % CANCEL_CHECK_ENTRY_STRIDE == 0 {
                if cancel_token.load(Ordering::Relaxed)
                    || abort_disconnected.load(Ordering::Relaxed)
                {
                    return false;
                }
                metrics.maybe_emit_throttled(cfg, &dir_item.path, cancel_token, on_progress);
            }

            let (display_name, _is_non_utf8) = encode_os_name_cow(&entry.name);

            match entry.kind {
                ScannedNodeKind::Directory => {
                    local_folders += 1;
                    let child_dir_id = queue.alloc_dir_id();
                    let child_path = dir_item.path.join(&entry.name);
                    dir_guard.push_child(QueuedDir {
                        dir_id: child_dir_id,
                        parent_id: Some(dir_item.dir_id),
                        name: display_name.into_owned(),
                        path: child_path,
                        depth: dir_item.depth.saturating_add(1),
                    });
                }

                ScannedNodeKind::SkippedReparse { reason, .. } => {
                    metrics.record_skip_lazy(
                        || dir_item.path.join(&entry.name).to_string_lossy().into_owned(),
                        reason,
                        None,
                    );
                    partial_dir.add_skipped_child_cow(display_name, reason);
                }

                ScannedNodeKind::RegularFile {
                    logical_bytes,
                    sizing,
                } => {
                    let allocated = match sizing {
                        FileSizingStrategy::ClusterAligned => {
                            align_to_cluster_bytes(logical_bytes, cluster_bytes)
                        }
                        FileSizingStrategy::ZeroLocalRecallOnOpen => 0,
                        FileSizingStrategy::PrecomputedAllocated { allocated_bytes } => {
                            allocated_bytes
                        }
                        FileSizingStrategy::ProbeCompressedSize => {
                            let child_path = dir_item.path.join(&entry.name);
                            match fs_reader.query_allocated_bytes(&child_path) {
                                Ok(actual) => actual,
                                Err(FileAllocError::Vanished) => {
                                    metrics.vanished_count.fetch_add(1, Ordering::Relaxed);
                                    return true;
                                }
                                Err(FileAllocError::AccessDenied) => {
                                    metrics.record_skip(
                                        &child_path,
                                        SkipReason::AccessDenied,
                                        None,
                                    );
                                    partial_dir.add_skipped_child_cow(
                                        display_name,
                                        SkipReason::AccessDenied,
                                    );
                                    return true;
                                }
                                Err(FileAllocError::VolumeDisconnected) => {
                                    trigger_disconnect(
                                        queue,
                                        abort_disconnected,
                                        metrics,
                                        "volume_disconnected: Device disconnected while reading file allocation.",
                                    );
                                    return false;
                                }
                                Err(FileAllocError::IoError) => {
                                    metrics.record_skip(&child_path, SkipReason::IoError, None);
                                    partial_dir
                                        .add_skipped_child_cow(display_name, SkipReason::IoError);
                                    return true;
                                }
                            }
                        }
                    };

                    local_files += 1;
                    local_logical = local_logical.saturating_add(logical_bytes);
                    local_allocated = local_allocated.saturating_add(allocated);
                    partial_dir.add_regular_file_cow(display_name, allocated, logical_bytes);
                }
            }

            true
        });

        if local_files > 0 {
            metrics
                .files_count
                .fetch_add(local_files, Ordering::Relaxed);
        }
        if local_folders > 0 {
            metrics
                .folders_count
                .fetch_add(local_folders, Ordering::Relaxed);
        }
        if local_logical > 0 {
            metrics
                .scanned_logical_bytes
                .fetch_add(local_logical, Ordering::Relaxed);
        }
        if local_allocated > 0 {
            metrics
                .scanned_allocated_bytes
                .fetch_add(local_allocated, Ordering::Relaxed);
        }

        match read_res {
            Ok(()) => {}
            Err(DirReadError::AccessDenied(detail)) => {
                if entry_counter == 0 {
                    partial_dir.unreadable_reason = Some(SkipReason::AccessDenied);
                } else {
                    partial_dir.add_skipped_child(
                        "<unreadable directory entries>".into(),
                        SkipReason::AccessDenied,
                    );
                }
                metrics.record_skip(&dir_item.path, SkipReason::AccessDenied, Some(detail));
            }
            Err(DirReadError::Vanished) => {
                if dir_item.depth == 0
                    || !fs_reader.verify_volume_mounted(&cfg.mount_point, &cfg.volume_id)
                {
                    trigger_disconnect(
                        queue,
                        abort_disconnected,
                        metrics,
                        "volume_disconnected: Target volume root disappeared during scan.",
                    );
                    break;
                }
                if entry_counter == 0 {
                    partial_dir.vanished = true;
                }
                metrics.vanished_count.fetch_add(1, Ordering::Relaxed);
            }
            Err(DirReadError::VolumeDisconnected(detail)) => {
                trigger_disconnect(
                    queue,
                    abort_disconnected,
                    metrics,
                    &format!("volume_disconnected: {detail}"),
                );
                break;
            }
            Err(DirReadError::IoError(detail)) => {
                if !fs_reader.verify_volume_mounted(&cfg.mount_point, &cfg.volume_id) {
                    trigger_disconnect(
                        queue,
                        abort_disconnected,
                        metrics,
                        &format!("volume_disconnected: {detail}"),
                    );
                    break;
                }
                if entry_counter == 0 {
                    partial_dir.unreadable_reason = Some(SkipReason::IoError);
                } else {
                    partial_dir.add_skipped_child(
                        "<unreadable directory entries>".into(),
                        SkipReason::IoError,
                    );
                }
                metrics.record_skip(&dir_item.path, SkipReason::IoError, Some(detail));
            }
        }

        local_records.push(partial_dir);
        metrics.maybe_emit_throttled(cfg, &dir_item.path, cancel_token, on_progress);
    }

    local_records
}

fn trigger_disconnect(
    queue: &SharedWorkQueue,
    abort_disconnected: &AtomicBool,
    metrics: &SharedScanMetrics,
    message: &str,
) {
    if !abort_disconnected.swap(true, Ordering::Relaxed) {
        if let Ok(mut guard) = metrics.disconnect_reason.lock() {
            *guard = Some(message.to_string());
        }
    }
    queue.close_all();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::drive::compute_volume_wide_capacity;
    #[cfg(windows)]
    use crate::domain::explorer::{ExplorerListingRequest, ExplorerSortField, SortDirection};
    use crate::platform::fs_reader::RawDirEntry;
    #[cfg(windows)]
    use crate::platform::WindowsFsEntryReader;
    use std::ffi::OsString;
    #[cfg(windows)]
    use std::fs;
    #[cfg(windows)]
    use std::process::Command;

    #[cfg(windows)]
    #[test]
    fn scans_real_temp_fixture_with_exact_sizes_and_skips_ntfs_junction_loops() {
        let temp = tempfile::tempdir().expect("create temp fixture");
        let root = temp.path();

        let alpha = root.join("alpha");
        let alpha_nested = alpha.join("nested");
        let beta = root.join("beta");
        fs::create_dir_all(&alpha_nested).expect("mkdir alpha/nested");
        fs::create_dir_all(&beta).expect("mkdir beta");

        fs::write(root.join("root_empty.txt"), []).expect("write 0B");
        fs::write(alpha.join("exact_cluster.bin"), vec![0xABu8; 4096]).expect("write 4096B");
        fs::write(alpha_nested.join("ten_k.bin"), vec![0xCDu8; 10_000]).expect("write 10000B");
        fs::write(beta.join("small.txt"), vec![0xEFu8; 1500]).expect("write 1500B");

        let loop_to_root = alpha.join("loop_to_root");
        let loop_to_alpha = beta.join("loop_to_alpha");
        let j1 = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "New-Item -ItemType Junction -Path '{}' -Target '{}' | Out-Null",
                    loop_to_root.display(),
                    root.display()
                ),
            ])
            .status();
        let j2 = Command::new("powershell")
            .args([
                "-NoProfile",
                "-Command",
                &format!(
                    "New-Item -ItemType Junction -Path '{}' -Target '{}' | Out-Null",
                    loop_to_alpha.display(),
                    alpha.display()
                ),
            ])
            .status();
        let junctions_created =
            j1.map(|s| s.success()).unwrap_or(false) && j2.map(|s| s.success()).unwrap_or(false);

        struct FixtureReader(WindowsFsEntryReader);
        impl FsEntryReader for FixtureReader {
            fn query_cluster_bytes(&self, mount_root: &Path) -> u64 {
                self.0.query_cluster_bytes(mount_root)
            }
            fn verify_volume_mounted(&self, mount_root: &Path, _expected_volume_id: &str) -> bool {
                mount_root.exists()
            }
            fn read_directory(
                &self,
                dir: &Path,
                on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
            ) -> Result<(), DirReadError> {
                self.0.read_directory(dir, on_entry)
            }
            fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError> {
                self.0.query_allocated_bytes(file_path)
            }
        }

        let cfg = ScanJobConfig {
            scan_id: "scan-fixture-1".to_string(),
            volume_id: "vol:{fixture-guid}".to_string(),
            mount_point: root.to_path_buf(),
            is_removable: false,
            worker_threads_override: Some(3),
        };

        let output = execute_volume_scan(
            cfg,
            Arc::new(FixtureReader(WindowsFsEntryReader::new())),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(200_000, 100_000, 100_000, Some(200_000)),
            |_ev| {},
        );
        let summary = output.summary;
        let tree = output.tree_index.expect("nested tree built");

        assert_eq!(summary.outcome, ScanOutcome::Completed);
        assert!(summary.has_nested_tree);
        assert_eq!(summary.files_count, 4);
        assert_eq!(summary.folders_count, 3);
        assert_eq!(summary.scanned_logical_bytes, 15_596);
        if junctions_created {
            assert_eq!(summary.skipped_reparse_count, 2);
        }
        assert_eq!(summary.skipped_access_denied_count, 0);
        assert_eq!(summary.volume_used_bytes_at_scan, Some(100_000));
        assert!(summary.windows_comparison.difference_bytes.is_some());

        assert_eq!(summary.top_entries[0].name, "alpha");
        assert_eq!(summary.top_entries[0].logical_bytes, 14_096);

        // Verify nested drill-down into alpha -> nested via ScanTreeIndex
        let alpha_listing = tree
            .query_listing(&ExplorerListingRequest {
                volume_id: "vol:{fixture-guid}".into(),
                scan_id: "scan-fixture-1".into(),
                dir_id: None,
                focus_root_entry_name: Some("alpha".into()),
                reveal_key: None,
                category_filter: None,
                sort_field: ExplorerSortField::EstimatedBytes,
                sort_direction: SortDirection::Desc,
                offset: 0,
                limit: 50,
            })
            .expect("query alpha");
        assert_eq!(alpha_listing.dir_total_logical_bytes, 14_096);
        assert_eq!(alpha_listing.items[0].name, "nested");
        assert_eq!(alpha_listing.items[1].name, "exact_cluster.bin");
    }

    struct SimulatedFsReader {
        cancel_after_root: Option<Arc<AtomicBool>>,
        disconnect_on_subdir: bool,
    }

    impl FsEntryReader for SimulatedFsReader {
        fn query_cluster_bytes(&self, _mount_root: &Path) -> u64 {
            4096
        }

        fn verify_volume_mounted(&self, _mount_root: &Path, _expected_volume_id: &str) -> bool {
            true
        }

        fn read_directory(
            &self,
            dir: &Path,
            on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
        ) -> Result<(), DirReadError> {
            let s = dir.to_string_lossy();
            if s.ends_with("System Volume Information") {
                return Err(DirReadError::AccessDenied("Win32 error 5".into()));
            }
            if s.ends_with("TransientTemp") {
                return Err(DirReadError::Vanished);
            }
            if s.ends_with("Users") {
                if self.disconnect_on_subdir {
                    return Err(DirReadError::VolumeDisconnected("Win32 error 1167".into()));
                }
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("report.pdf"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: 8192,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                return Ok(());
            }

            for item in [
                RawDirEntry {
                    name: OsString::from("System Volume Information"),
                    kind: ScannedNodeKind::Directory,
                },
                RawDirEntry {
                    name: OsString::from("TransientTemp"),
                    kind: ScannedNodeKind::Directory,
                },
                RawDirEntry {
                    name: OsString::from("Users"),
                    kind: ScannedNodeKind::Directory,
                },
                RawDirEntry {
                    name: OsString::from("Documents and Settings"),
                    kind: ScannedNodeKind::SkippedReparse {
                        reason: SkipReason::JunctionOrMountPoint,
                        is_directory: true,
                    },
                },
            ] {
                if !on_entry(item) {
                    return Ok(());
                }
            }

            if let Some(cancel) = &self.cancel_after_root {
                cancel.store(true, Ordering::Relaxed);
            }
            Ok(())
        }

        fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
            Ok(0)
        }
    }

    #[test]
    fn handles_access_denied_and_vanished_paths_without_phantom_root_junction_buckets() {
        let cfg = ScanJobConfig {
            scan_id: "scan-partial".into(),
            volume_id: "vol:{sim-1}".into(),
            mount_point: PathBuf::from(r"C:\"),
            is_removable: false,
            worker_threads_override: Some(2),
        };

        let output = execute_volume_scan(
            cfg,
            Arc::new(SimulatedFsReader {
                cancel_after_root: None,
                disconnect_on_subdir: false,
            }),
            Arc::new(AtomicBool::new(false)),
            || None,
            |_ev| {},
        );
        let summary = output.summary;

        assert_eq!(summary.outcome, ScanOutcome::Partial);
        assert!(summary.has_nested_tree);
        assert_eq!(summary.skipped_access_denied_count, 1);
        assert_eq!(summary.skipped_reparse_count, 1);
        assert_eq!(summary.vanished_during_scan_count, 1);
        assert_eq!(summary.files_count, 1);
        assert_eq!(summary.scanned_allocated_bytes, 8192);
        assert_eq!(summary.volume_used_bytes_at_scan, None);
        assert_eq!(
            summary.windows_comparison.relation,
            crate::domain::scan::EstimateComparisonRelation::WindowsUnavailable
        );
        assert_eq!(summary.windows_comparison.difference_bytes, None);
        assert_eq!(summary.skipped_samples.len(), 2);
        assert!(summary
            .top_entries
            .iter()
            .all(|e| e.name != "Documents and Settings" && e.name != "System Volume Information"));
    }

    #[test]
    fn computes_comparison_when_estimate_is_below_or_above_windows_used_space() {
        let reader: Arc<dyn FsEntryReader> = Arc::new(SimulatedFsReader {
            cancel_after_root: None,
            disconnect_on_subdir: false,
        });

        let below_summary = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-below".into(),
                volume_id: "vol:{sim-below}".into(),
                mount_point: PathBuf::from(r"C:\"),
                is_removable: false,
                worker_threads_override: Some(1),
            },
            Arc::clone(&reader),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(102_400, 81_920, 81_920, Some(102_400)),
            |_ev| {},
        )
        .summary;
        assert_eq!(below_summary.volume_used_bytes_at_scan, Some(20_480));
        assert_eq!(
            below_summary.windows_comparison.relation,
            crate::domain::scan::EstimateComparisonRelation::LowerThanWindows
        );
        assert_eq!(
            below_summary.windows_comparison.difference_bytes,
            Some(12_288)
        );

        let above_summary = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-above".into(),
                volume_id: "vol:{sim-above}".into(),
                mount_point: PathBuf::from(r"C:\"),
                is_removable: false,
                worker_threads_override: Some(1),
            },
            reader,
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(102_400, 98_304, 98_304, Some(102_400)),
            |_ev| {},
        )
        .summary;
        assert_eq!(above_summary.volume_used_bytes_at_scan, Some(4_096));
        assert_eq!(
            above_summary.windows_comparison.relation,
            crate::domain::scan::EstimateComparisonRelation::HigherThanWindows
        );
        assert_eq!(
            above_summary.windows_comparison.difference_bytes,
            Some(4_096)
        );
    }

    #[test]
    fn cancels_promptly_and_aborts_cleanly_on_disconnect() {
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cfg_cancel = ScanJobConfig {
            scan_id: "scan-cancel".into(),
            volume_id: "vol:{sim-2}".into(),
            mount_point: PathBuf::from(r"C:\"),
            is_removable: false,
            worker_threads_override: Some(1),
        };

        let cancelled = execute_volume_scan(
            cfg_cancel,
            Arc::new(SimulatedFsReader {
                cancel_after_root: Some(Arc::clone(&cancel_flag)),
                disconnect_on_subdir: false,
            }),
            cancel_flag,
            || None,
            |_ev| {},
        );
        assert_eq!(cancelled.summary.outcome, ScanOutcome::Cancelled);
        assert!(cancelled.tree_index.is_none());

        let cfg_disc = ScanJobConfig {
            scan_id: "scan-disc".into(),
            volume_id: "vol:{sim-3}".into(),
            mount_point: PathBuf::from(r"E:\"),
            is_removable: true,
            worker_threads_override: Some(2),
        };
        let disconnected = execute_volume_scan(
            cfg_disc,
            Arc::new(SimulatedFsReader {
                cancel_after_root: None,
                disconnect_on_subdir: true,
            }),
            Arc::new(AtomicBool::new(false)),
            || None,
            |_ev| {},
        );
        assert_eq!(disconnected.summary.outcome, ScanOutcome::Failed);
        assert!(disconnected.tree_index.is_none());
        assert!(disconnected
            .summary
            .failure_reason
            .as_deref()
            .unwrap_or("")
            .starts_with("volume_disconnected"));
    }

    #[test]
    fn preserves_exact_top_200_tie_breaking_and_omitted_stats_with_borrowed_hot_path() {
        let test_mount = if cfg!(windows) {
            PathBuf::from(r"C:\")
        } else {
            PathBuf::from("/mnt/wide_test")
        };
        let expected_mount_clone = test_mount.clone();
        struct WideDirReader {
            root: PathBuf,
        }
        impl FsEntryReader for WideDirReader {
            fn query_cluster_bytes(&self, _mount_root: &Path) -> u64 {
                4096
            }
            fn verify_volume_mounted(&self, _mount_root: &Path, _expected_volume_id: &str) -> bool {
                true
            }
            fn read_directory(
                &self,
                dir: &Path,
                on_entry: &mut dyn FnMut(crate::platform::fs_reader::RawDirEntry) -> bool,
            ) -> Result<(), DirReadError> {
                if dir == self.root {
                    for idx in 0..320u64 {
                        // First 210 share identical size (8192 bytes) to exercise lexicographic tie-breaking;
                        // remaining 110 are smaller (4096 bytes) and omitted without heap string allocation.
                        let logical_bytes = if idx < 210 { 8_192 } else { 2_048 };
                        let ext = if idx % 2 == 0 { "log" } else { "rs" };
                        let _ = on_entry(crate::platform::fs_reader::RawDirEntry {
                            name: std::ffi::OsString::from(format!("item_{idx:04}.{ext}")),
                            kind: ScannedNodeKind::RegularFile {
                                logical_bytes,
                                sizing: FileSizingStrategy::ClusterAligned,
                            },
                        });
                    }
                    let _ = on_entry(crate::platform::fs_reader::RawDirEntry {
                        name: std::ffi::OsString::from("Documents and Settings"),
                        kind: ScannedNodeKind::SkippedReparse {
                            reason: SkipReason::JunctionOrMountPoint,
                            is_directory: true,
                        },
                    });
                }
                Ok(())
            }
            fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
                Ok(4096)
            }
        }

        let out = execute_volume_scan(
            ScanJobConfig {
                scan_id: "scan-wide".into(),
                volume_id: "vol:{wide}".into(),
                mount_point: test_mount.clone(),
                is_removable: false,
                worker_threads_override: Some(2),
            },
            Arc::new(WideDirReader {
                root: expected_mount_clone,
            }),
            Arc::new(AtomicBool::new(false)),
            || None,
            |_| {},
        );

        assert_eq!(out.summary.outcome, ScanOutcome::Completed);
        assert_eq!(out.summary.files_count, 320);
        assert_eq!(out.summary.skipped_reparse_count, 1);
        assert_eq!(out.summary.skipped_samples.len(), 1);
        assert_eq!(
            out.summary.skipped_samples[0].path,
            test_mount
                .join("Documents and Settings")
                .to_string_lossy()
                .into_owned()
        );

        let tree = out.tree_index.expect("tree index");
        let root = &tree.dirs[0];
        assert_eq!(root.direct_files.len(), 200);
        assert_eq!(root.omitted_files_count, 120);
        // Lexicographically smallest 200 names among the 210 8192-byte files (`item_0000`..`item_0199`) must win
        assert_eq!(root.direct_files[0].name, "item_0000.log");
        assert_eq!(root.direct_files[199].name, "item_0199.rs");
        // Omitted allocated bytes = 10 * 8192 + 110 * 4096 = 81_920 + 450_560 = 532_480
        assert_eq!(root.omitted_allocated_bytes, 532_480);
    }
}
