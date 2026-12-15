#![forbid(unsafe_code)]

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant};

use chrono::{SecondsFormat, Utc};

use crate::db::ai_audit_repo::{
    count_ai_audit_entries, insert_ai_audit_entry, list_recent_ai_audit_entries, NewAiAuditEntry,
};
use crate::db::{settings_repo, Database};
use crate::domain::error::{AppError, AppResult};
use crate::domain::settings::{AiProviderFormat, AiSummaryMode};
use crate::domain::summary::{
    AiExplanationResult, AiPayloadApprovalSubmission, AiPayloadPreviewResponse,
    AiProviderStatusSnapshot, SanitizedAiMeasurementPacket, StorageSummaryReport,
    StorageSummaryRequest, SummaryQuestionIntent,
};
use crate::logging::BoundedLogger;
use crate::platform::ai_provider::{
    parse_and_validate_ai_endpoint, AiCompletionTransportRequest, AiProviderClient, SecretStore,
};
use crate::platform::DriveProvider;
use crate::scanner::ScanCoordinator;
use crate::summary::evidence::assemble_volume_evidence;
use crate::summary::offline_engine::build_built_in_summary;
use crate::summary::redaction::{
    build_read_only_system_prompt, build_sanitized_measurement_packet,
    collect_forbidden_local_strings, verify_no_local_paths_in_payload,
};

const MAX_PENDING_PREVIEWS: usize = 8;
const PREVIEW_EXPIRY_SECS: u64 = 15 * 60;

#[derive(Debug, Clone)]
struct PendingApprovedPreview {
    approval_token: String,
    volume_id: String,
    resolved_intent: SummaryQuestionIntent,
    mode: AiSummaryMode,
    provider_format: AiProviderFormat,
    endpoint_url: String,
    model_name: String,
    system_prompt: String,
    exact_payload_json: String,
    created_at: Instant,
}

pub struct SummaryCoordinatorDeps {
    pub db: Arc<Database>,
    pub drives: Arc<dyn DriveProvider>,
    pub scanner: Arc<ScanCoordinator>,
    pub secret_store: Arc<dyn SecretStore>,
    pub ai_client: Arc<dyn AiProviderClient>,
    pub logger: Arc<BoundedLogger>,
}

pub struct SummaryCoordinator {
    db: Arc<Database>,
    drives: Arc<dyn DriveProvider>,
    scanner: Arc<ScanCoordinator>,
    secret_store: Arc<dyn SecretStore>,
    ai_client: Arc<dyn AiProviderClient>,
    logger: Arc<BoundedLogger>,
    pending_previews: Mutex<Vec<PendingApprovedPreview>>,
    next_approval_seq: AtomicU64,
    next_req_seq: AtomicU64,
}

impl SummaryCoordinator {
    pub fn new(deps: SummaryCoordinatorDeps) -> Arc<Self> {
        Arc::new(Self {
            db: deps.db,
            drives: deps.drives,
            scanner: deps.scanner,
            secret_store: deps.secret_store,
            ai_client: deps.ai_client,
            logger: deps.logger,
            pending_previews: Mutex::new(Vec::new()),
            next_approval_seq: AtomicU64::new(1),
            next_req_seq: AtomicU64::new(1),
        })
    }

    pub fn is_secret_store_available(&self) -> bool {
        self.secret_store.is_available()
    }

    fn issue_one_time_approval_token(&self, now_millis: i64) -> String {
        let seq = self.next_approval_seq.fetch_add(1, Ordering::Relaxed);
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_i64(now_millis);
        hasher.write_u64(seq);
        let entropy = hasher.finish();
        format!("apr-{now_millis}-{seq}-{entropy:016x}")
    }

    /// Generates the 100% offline, deterministic storage summary from recorded local evidence.
    /// Never makes any network connection or touches saved credentials.
    pub fn generate_summary(
        &self,
        request: &StorageSummaryRequest,
    ) -> AppResult<StorageSummaryReport> {
        let now_utc = Utc::now();
        let evidence = assemble_volume_evidence(
            &self.db,
            self.drives.as_ref(),
            &self.scanner,
            request,
            now_utc,
        )?;
        let ai_mode = evidence.settings.ai_summary_mode;
        let built_in_summary = build_built_in_summary(&evidence);

        Ok(StorageSummaryReport {
            built_in_summary,
            ai_mode,
            ai_available_for_approval: ai_mode != AiSummaryMode::Off,
        })
    }

    /// Builds and verifies the exact sanitized, path-free, tree-free JSON packet for explicit user
    /// inspection in `AiPayloadApprovalModal` without opening any network connection.
    pub fn preview_ai_payload(
        &self,
        request: &StorageSummaryRequest,
    ) -> AppResult<AiPayloadPreviewResponse> {
        let now_utc = Utc::now();
        let evidence = assemble_volume_evidence(
            &self.db,
            self.drives.as_ref(),
            &self.scanner,
            request,
            now_utc,
        )?;
        let settings = &evidence.settings;
        if settings.ai_summary_mode == AiSummaryMode::Off {
            return Err(AppError::Validation(
                "Optional AI summaries are turned off in Settings. GRAVITY's built-in offline summary is active."
                    .into(),
            ));
        }

        let endpoint =
            parse_and_validate_ai_endpoint(&settings.ai_endpoint_url, settings.ai_summary_mode)
                .map_err(AppError::Validation)?;
        let model_name = settings.ai_model_name.trim().to_string();
        if model_name.is_empty() {
            return Err(AppError::Validation(
                "Enter a model name in Settings before generating an optional AI explanation."
                    .into(),
            ));
        }

        let packet = build_sanitized_measurement_packet(&evidence);
        let exact_payload_json = serde_json::to_string_pretty(&packet).map_err(|e| {
            AppError::Internal(format!("Failed serializing sanitized payload: {e}"))
        })?;

        let forbidden = collect_forbidden_local_strings(&evidence);
        verify_no_local_paths_in_payload(&exact_payload_json, &forbidden)
            .map_err(AppError::Validation)?;

        let system_prompt = build_read_only_system_prompt(settings.unit_system);
        let (has_saved_api_key, _) = self.secret_store.masked_status();
        let payload_bytes = exact_payload_json.len();
        let approval_token = self.issue_one_time_approval_token(now_utc.timestamp_millis());

        {
            let mut guard = self
                .pending_previews
                .lock()
                .map_err(|_| AppError::Internal("AI preview cache lock poisoned.".into()))?;
            let now_inst = Instant::now();
            guard.retain(|p| {
                now_inst.duration_since(p.created_at) <= StdDuration::from_secs(PREVIEW_EXPIRY_SECS)
            });
            guard.push(PendingApprovedPreview {
                approval_token: approval_token.clone(),
                volume_id: evidence.volume.volume_id.clone(),
                resolved_intent: evidence.resolved_intent,
                mode: settings.ai_summary_mode,
                provider_format: settings.ai_provider_format,
                endpoint_url: endpoint.normalized_url.clone(),
                model_name: model_name.clone(),
                system_prompt: system_prompt.clone(),
                exact_payload_json: exact_payload_json.clone(),
                created_at: now_inst,
            });
            if guard.len() > MAX_PENDING_PREVIEWS {
                let excess = guard.len() - MAX_PENDING_PREVIEWS;
                guard.drain(0..excess);
            }
        }

        Ok(AiPayloadPreviewResponse {
            approval_token,
            mode: settings.ai_summary_mode,
            provider_format: settings.ai_provider_format,
            endpoint_url: endpoint.normalized_url,
            endpoint_origin: endpoint.origin,
            model_name,
            has_saved_api_key,
            system_prompt,
            exact_payload_json,
            payload_bytes,
            exclusion_guarantees: vec![
                "Zero file contents or document text".into(),
                "Zero full or relative folder/file paths".into(),
                "Zero directory trees (ScanTreeIndex stays 100% local)".into(),
                "Zero Windows usernames, Volume GUIDs, or custom drive labels".into(),
                "Zero file-operation, Cleanup, or shell tools exposed to the model".into(),
                "One-time approval only; automatic HTTP redirects disabled".into(),
            ],
        })
    }

    /// Sends a single read-only explanation request ONLY after:
    /// 1. Atomically consuming the one-time `approval_token` under mutex BEFORE sending so repeated
    ///    or concurrent calls can never reuse an approval,
    /// 2. Verifying Optional AI mode is enabled (`!= Off`),
    /// 3. Verifying exact equality across the displayed destination (`endpoint_url`),
    ///    `provider_format`, `model_name`, and byte-for-byte `approved_payload_json` against both
    ///    the consumed preview and active `UserSettings`, and
    /// 4. Verifying `SanitizedAiMeasurementPacket` schema + `verify_no_local_paths_in_payload`.
    pub fn send_approved_ai_summary(
        &self,
        request: &StorageSummaryRequest,
        approval: &AiPayloadApprovalSubmission,
    ) -> AppResult<AiExplanationResult> {
        let token_trimmed = approval.approval_token.trim();
        if token_trimmed.is_empty() {
            return Err(AppError::Validation(
                "A one-time preview approval token is required before sending an AI request."
                    .into(),
            ));
        }

        // 1. ATOMIC ONE-TIME CONSUMPTION BEFORE ANY NETWORK OR STORAGE WORK:
        // At most one thread can ever remove `approval_token` from `pending_previews`.
        let consumed_preview = {
            let mut guard = self
                .pending_previews
                .lock()
                .map_err(|_| AppError::Internal("AI preview cache lock poisoned.".into()))?;
            let now_inst = Instant::now();
            guard.retain(|p| {
                now_inst.duration_since(p.created_at) <= StdDuration::from_secs(PREVIEW_EXPIRY_SECS)
            });
            guard
                .iter()
                .position(|p| p.approval_token == token_trimmed)
                .map(|idx| guard.remove(idx))
        };

        let Some(preview) = consumed_preview else {
            return Err(AppError::Validation(
                "This one-time approval has already been used, expired, or is invalid. Open a fresh payload preview to inspect and approve sending."
                    .into(),
            ));
        };

        let now_utc = Utc::now();
        let evidence = assemble_volume_evidence(
            &self.db,
            self.drives.as_ref(),
            &self.scanner,
            request,
            now_utc,
        )?;
        let settings = &evidence.settings;
        if settings.ai_summary_mode == AiSummaryMode::Off {
            return Err(AppError::Validation(
                "Optional AI summaries are turned off in Settings. No request was sent.".into(),
            ));
        }

        let endpoint =
            parse_and_validate_ai_endpoint(&settings.ai_endpoint_url, settings.ai_summary_mode)
                .map_err(AppError::Validation)?;
        let model_name = settings.ai_model_name.trim().to_string();
        if model_name.is_empty() {
            return Err(AppError::Validation(
                "Model name cannot be empty when sending an optional AI summary request.".into(),
            ));
        }

        // 2. Verify exact binding to displayed destination, provider format, model, volume, and payload
        if preview.volume_id != evidence.volume.volume_id
            || preview.mode != settings.ai_summary_mode
            || preview.endpoint_url != endpoint.normalized_url
            || preview.endpoint_url != approval.endpoint_url.trim()
            || preview.provider_format != settings.ai_provider_format
            || preview.provider_format != approval.provider_format
            || preview.model_name != model_name
            || preview.model_name != approval.model_name.trim()
            || preview.exact_payload_json != approval.approved_payload_json
        {
            return Err(AppError::Validation(
                "Approval did not match the displayed destination, provider format, model, or payload (or settings changed after previewing). Open a fresh payload preview to inspect and approve the exact outbound data."
                    .into(),
            ));
        }

        // 3. Re-verify structural schema & path-free redaction on the approved payload string
        let parsed_packet: SanitizedAiMeasurementPacket =
            serde_json::from_str(&approval.approved_payload_json).map_err(|_| {
                AppError::Validation(
                    "Approved payload failed schema verification and was not sent.".into(),
                )
            })?;
        let forbidden = collect_forbidden_local_strings(&evidence);
        verify_no_local_paths_in_payload(&approval.approved_payload_json, &forbidden)
            .map_err(AppError::Validation)?;

        let api_key = self
            .secret_store
            .load_secret()
            .map_err(AppError::Validation)?;
        if settings.ai_summary_mode == AiSummaryMode::ExternalHttps
            && api_key.as_deref().map(str::trim).unwrap_or("").is_empty()
        {
            return Err(AppError::Validation(
                "Save an API key in Settings before sending requests to an external HTTPS AI provider."
                    .into(),
            ));
        }

        let seq = self.next_req_seq.fetch_add(1, Ordering::Relaxed);
        let request_id = format!("ai-req-{}-{seq}", now_utc.timestamp_millis());
        let created_at = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);
        let payload_bytes = preview.exact_payload_json.len();

        let transport_req = AiCompletionTransportRequest {
            endpoint: endpoint.clone(),
            provider_format: preview.provider_format,
            model_name: preview.model_name.clone(),
            api_key,
            system_prompt: preview.system_prompt,
            user_payload_json: preview.exact_payload_json,
        };

        match self.ai_client.send_completion(&transport_req) {
            Ok(resp) => {
                let _ = self.db.with_conn(|conn| {
                    insert_ai_audit_entry(
                        conn,
                        &NewAiAuditEntry {
                            request_id: &request_id,
                            created_at: &created_at,
                            provider_mode: settings.ai_summary_mode,
                            provider_format: settings.ai_provider_format,
                            endpoint_origin: &endpoint.origin,
                            model_name: &model_name,
                            question_intent: parsed_packet.question_intent,
                            payload_bytes,
                            succeeded: true,
                            http_status: Some(resp.http_status),
                            error_code: None,
                        },
                    )
                });
                self.logger.info(
                    "summary.ai_send",
                    &format!(
                        "Approved read-only AI summary completed (origin={}, bytes={}, status={}).",
                        endpoint.origin, payload_bytes, resp.http_status
                    ),
                );

                let explanation_paragraphs: Vec<String> = resp
                    .plain_text
                    .split("\n\n")
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(|p| p.replace('\n', " "))
                    .collect();
                let paragraphs = if explanation_paragraphs.is_empty() {
                    vec![resp.plain_text]
                } else {
                    explanation_paragraphs
                };

                Ok(AiExplanationResult {
                    request_id,
                    generated_at: created_at,
                    provider_mode: settings.ai_summary_mode,
                    provider_format: settings.ai_provider_format,
                    endpoint_origin: endpoint.origin,
                    model_name,
                    payload_bytes,
                    explanation_paragraphs: paragraphs,
                })
            }
            Err(err) => {
                let _ = self.db.with_conn(|conn| {
                    insert_ai_audit_entry(
                        conn,
                        &NewAiAuditEntry {
                            request_id: &request_id,
                            created_at: &created_at,
                            provider_mode: settings.ai_summary_mode,
                            provider_format: settings.ai_provider_format,
                            endpoint_origin: &endpoint.origin,
                            model_name: &model_name,
                            question_intent: preview.resolved_intent,
                            payload_bytes,
                            succeeded: false,
                            http_status: err.http_status(),
                            error_code: Some(err.audit_code()),
                        },
                    )
                });
                self.logger.warn(
                    "summary.ai_failed",
                    &format!(
                        "Approved AI summary request failed (origin={}, code={}); offline summary preserved.",
                        endpoint.origin,
                        err.audit_code()
                    ),
                );
                Err(AppError::AiProviderFailed(err.to_string()))
            }
        }
    }

    pub fn get_provider_status(&self) -> AppResult<AiProviderStatusSnapshot> {
        let (settings, total_recorded_requests, recent_audit_entries) =
            self.db.with_conn(|conn| {
                let s = settings_repo::load_settings(conn)?;
                let total = count_ai_audit_entries(conn)?;
                let recent = list_recent_ai_audit_entries(conn, 10)?;
                Ok((s, total, recent))
            })?;
        let (has_saved_api_key, masked_key_hint) = self.secret_store.masked_status();

        Ok(AiProviderStatusSnapshot {
            mode: settings.ai_summary_mode,
            provider_format: settings.ai_provider_format,
            endpoint_url: settings.ai_endpoint_url,
            model_name: settings.ai_model_name,
            has_saved_api_key,
            masked_key_hint,
            total_recorded_requests,
            recent_audit_entries,
        })
    }

    pub fn save_api_key(&self, raw_key: &str) -> AppResult<AiProviderStatusSnapshot> {
        self.secret_store
            .save_secret(raw_key)
            .map_err(AppError::Validation)?;
        self.logger.info(
            "summary.api_key",
            "Saved encrypted optional AI provider API key locally.",
        );
        self.get_provider_status()
    }

    pub fn clear_api_key(&self) -> AppResult<AiProviderStatusSnapshot> {
        self.secret_store
            .clear_secret()
            .map_err(AppError::Validation)?;
        if let Ok(mut guard) = self.pending_previews.lock() {
            guard.clear();
        }
        self.logger.info(
            "summary.api_key",
            "Cleared saved optional AI provider API key.",
        );
        self.get_provider_status()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;

    use chrono::Duration;

    use crate::db::{
        monitoring_repo, observations_repo, scans_repo, snapshots_repo, trees_repo, volumes_repo,
    };
    use crate::domain::detective::SnapshotCaptureMode;
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind, VolumeInfo,
        VolumeStatus,
    };
    use crate::domain::monitoring::StorageDropAlert;
    use crate::domain::runway::RunwayStatus;
    use crate::domain::settings::{AiProviderFormat, UserSettings};
    use crate::domain::summary::SummaryUncertaintyKind;
    use crate::platform::ai_provider::mock::{MockAiProviderClient, MockSecretStore};
    use crate::platform::ai_provider::AiProviderError;
    use crate::platform::fs_reader::{
        DirReadError, FileAllocError, FileSizingStrategy, FsEntryReader, RawDirEntry,
        ScannedNodeKind,
    };
    use crate::scanner::{execute_volume_scan, ScanJobConfig};

    const MIB: u64 = 1024 * 1024;
    const GIB: u64 = 1024 * 1024 * 1024;

    struct MockDriveProvider {
        volumes: Mutex<Vec<VolumeInfo>>,
    }

    impl MockDriveProvider {
        fn new(initial: Vec<VolumeInfo>) -> Arc<Self> {
            Arc::new(Self {
                volumes: Mutex::new(initial),
            })
        }

        fn set_volumes(&self, vols: Vec<VolumeInfo>) {
            *self.volumes.lock().unwrap() = vols;
        }
    }

    impl DriveProvider for MockDriveProvider {
        fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>> {
            Ok(self.volumes.lock().unwrap().clone())
        }
    }

    /// Controlled Phase 07 filesystem fixture supporting:
    /// - `step = 1`: Baseline scan (`ProjectAlpha` 100 MiB, `DownloadsCache` 80 MiB, `ManySmallLogs` 205 files, `LockedVault` 40 MiB readable)
    /// - `step = 2`: Known after-scan (`ProjectAlpha` grows to 300 MiB (+200 MiB), `DownloadsCache` shrinks to 20 MiB (-60 MiB), `ManySmallLogs` 210 files)
    /// - `step = 3`: Unchanged Windows usage, but `LockedVault` becomes `AccessDenied`!
    struct Phase07ScanReader {
        step: u8,
    }

    impl FsEntryReader for Phase07ScanReader {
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
            let norm = dir.to_string_lossy().replace('/', "\\");
            let trimmed = norm.trim_end_matches('\\');

            if trimmed == "C:" {
                for folder in [
                    "ProjectAlpha",
                    "DownloadsCache",
                    "ManySmallLogs",
                    "LockedVault",
                ] {
                    if !on_entry(RawDirEntry {
                        name: OsString::from(folder),
                        kind: ScannedNodeKind::Directory,
                    }) {
                        return Ok(());
                    }
                }
                return Ok(());
            }

            if trimmed.ends_with("\\ProjectAlpha") {
                let bytes = match self.step {
                    1 | 3 => 100 * MIB,
                    _ => 300 * MIB,
                };
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("bundle.zip"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: bytes,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                return Ok(());
            }

            if trimmed.ends_with("\\DownloadsCache") {
                let bytes = match self.step {
                    1 | 3 => 80 * MIB,
                    _ => 20 * MIB,
                };
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("installer.iso"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: bytes,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                return Ok(());
            }

            if trimmed.ends_with("\\ManySmallLogs") {
                let count: usize = if self.step == 2 { 210 } else { 205 };
                for idx in 0..count {
                    let _ = on_entry(RawDirEntry {
                        name: OsString::from(format!("trace_{idx:03}.log")),
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes: 4096,
                            sizing: FileSizingStrategy::ClusterAligned,
                        },
                    });
                }
                return Ok(());
            }

            if trimmed.ends_with("\\LockedVault") {
                if self.step == 3 {
                    return Err(DirReadError::AccessDenied("Win32 error 5".into()));
                }
                let _ = on_entry(RawDirEntry {
                    name: OsString::from("confidential_records.db"),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: 40 * MIB,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                });
                return Ok(());
            }

            Ok(())
        }

        fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
            Ok(0)
        }
    }

    fn make_c_volume(total: u64, free: u64, observed_at: &str) -> VolumeInfo {
        VolumeInfo {
            volume_id: "vol:{phase07-c-guid}".into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("C".into()),
            mount_point: "C:\\".into(),
            label: Some("AliceWorkSSD".into()),
            display_name: format_display_name(Some("AliceWorkSSD"), Some("C"), DriveType::Fixed),
            file_system: Some("NTFS".into()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: compute_volume_wide_capacity(total, free, free, Some(total)),
            caller_available_free_bytes: Some(free),
            unavailable_reason: None,
            status_message: None,
            observed_at: observed_at.into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    fn save_fixture_snapshot(
        db: &Database,
        scan_id: &str,
        step: u8,
        captured_at: &str,
        total_bytes: u64,
        free_bytes: u64,
        set_baseline: bool,
    ) {
        let mut out = execute_volume_scan(
            ScanJobConfig {
                scan_id: scan_id.into(),
                volume_id: "vol:{phase07-c-guid}".into(),
                mount_point: PathBuf::from(r"C:\"),
                is_removable: false,
                worker_threads_override: Some(2),
            },
            Arc::new(Phase07ScanReader { step }),
            Arc::new(AtomicBool::new(false)),
            || compute_volume_wide_capacity(total_bytes, free_bytes, free_bytes, Some(total_bytes)),
            |_ev| {},
        );
        out.summary.started_at = captured_at.into();
        out.summary.finished_at = captured_at.into();
        let tree = out.tree_index.expect("tree index");
        let encoded = tree.encode_compressed_binary().expect("encode tree");

        db.with_conn(|conn| {
            scans_repo::insert_scan_summary(conn, &out.summary)?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                "vol:{phase07-c-guid}",
                &out.summary.scan_id,
                &encoded,
            )?;
            let mut snap = snapshots_repo::save_snapshot_from_scan(
                conn,
                "vol:{phase07-c-guid}",
                &out.summary.scan_id,
                Some(if set_baseline {
                    "BaselineAlice"
                } else {
                    "FollowupAlice"
                }),
                set_baseline,
                if set_baseline {
                    SnapshotCaptureMode::ManualBaseline
                } else {
                    SnapshotCaptureMode::ManualSnapshot
                },
            )?;
            // Pin deterministic `captured_at` timestamp for reproducible date verification
            conn.execute(
                "UPDATE scan_snapshots SET captured_at = ?1 WHERE snapshot_id = ?2",
                rusqlite::params![captured_at, &snap.snapshot_id],
            )
            .unwrap();
            snap.captured_at = captured_at.into();
            Ok(())
        })
        .expect("persist fixture snapshot");
    }

    type TestHarnessTuple = (
        tempfile::TempDir,
        Arc<Database>,
        Arc<MockDriveProvider>,
        Arc<MockSecretStore>,
        Arc<MockAiProviderClient>,
        Arc<SummaryCoordinator>,
    );

    fn build_test_harness() -> TestHarnessTuple {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(dir.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(dir.path().join("logs")).expect("logger"));
        let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let c_vol = make_c_volume(200 * GIB, 80 * GIB, &now_iso);
        db.with_conn(|conn| volumes_repo::upsert_volumes(conn, std::slice::from_ref(&c_vol)))
            .unwrap();

        let drives = MockDriveProvider::new(vec![c_vol]);
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(Phase07ScanReader {
            step: 1,
        })));
        let secret_store = MockSecretStore::new();
        let ai_client = MockAiProviderClient::new_succeeding(
            "Drive C: used space rose as expected between the baseline and latest UTC timestamps.\n\nUncertainties from grouped files and insufficient runway history remain in effect.",
        );
        let coordinator = SummaryCoordinator::new(SummaryCoordinatorDeps {
            db: Arc::clone(&db),
            drives: drives.clone(),
            scanner,
            secret_store: secret_store.clone(),
            ai_client: ai_client.clone(),
            logger,
        });
        (dir, db, drives, secret_store, ai_client, coordinator)
    }

    #[test]
    fn summarizes_known_before_and_after_scan_with_dates_measurement_gap_grouped_files_and_alert() {
        let (_dir, db, drives, _secrets, ai_client, coord) = build_test_harness();

        // Baseline: 2026-12-01T10:00Z, Free = 80 GiB (Used = 120 GiB)
        save_fixture_snapshot(
            &db,
            "scan-b1",
            1,
            "2026-12-01T10:00:00.000Z",
            200 * GIB,
            80 * GIB,
            true,
        );
        // After: 2026-12-04T15:30Z, Free = 79 GiB (Windows Used +1.00 GB)
        // Scanned folders: ProjectAlpha +200 MB, DownloadsCache -60 MB, ManySmallLogs +20 KB => net scanned ~+140.02 MB
        // Difference between measurements = 1 GiB - 140.02 MiB > 0!
        save_fixture_snapshot(
            &db,
            "scan-b2",
            2,
            "2026-12-04T15:30:00.000Z",
            200 * GIB,
            79 * GIB,
            false,
        );
        drives.set_volumes(vec![make_c_volume(
            200 * GIB,
            79 * GIB,
            "2026-12-05T12:00:00.000Z",
        )]);

        // Seed a sudden-drop alert on C:
        db.with_conn(|conn| {
            monitoring_repo::insert_storage_alert_and_prune(
                conn,
                &StorageDropAlert {
                    alert_id: "alert-1".into(),
                    volume_id: "vol:{phase07-c-guid}".into(),
                    drive_display_name: "AliceWorkSSD (C:)".into(),
                    mount_point_at_alert: "C:\\".into(),
                    detected_at: "2026-12-04T15:00:00.000Z".into(),
                    window_started_at: "2026-12-04T14:30:00.000Z".into(),
                    window_duration_secs: 1_800,
                    previous_free_bytes: 84 * GIB,
                    current_free_bytes: 79 * GIB,
                    dropped_bytes: 5 * GIB,
                    total_bytes_at_alert: 200 * GIB,
                    threshold_bytes: 2 * GIB,
                    acknowledged: false,
                },
            )
        })
        .unwrap();

        let report = coord
            .generate_summary(&StorageSummaryRequest {
                volume_id: "vol:{phase07-c-guid}".into(),
                question_intent: None,
                user_question: Some("What changed on C: since my baseline?".into()),
                from_snapshot_id: None,
                to_snapshot_id: None,
            })
            .expect("offline summary");

        assert_eq!(report.ai_mode, AiSummaryMode::Off);
        assert!(!report.ai_available_for_approval);
        assert!(
            ai_client.recorded_calls().is_empty(),
            "Offline summary must make zero AI calls"
        );

        let s = &report.built_in_summary;
        assert!(s.drive_display_name.contains("C:"));
        assert_eq!(
            s.from_timestamp.as_deref(),
            Some("2026-12-01T10:00:00.000Z")
        );
        assert_eq!(s.to_timestamp.as_deref(), Some("2026-12-04T15:30:00.000Z"));
        let joined_prose = s.answer_paragraphs.join(" ");
        assert!(joined_prose.contains("2026-12-01 10:00 UTC"));
        assert!(joined_prose.contains("2026-12-04 15:30 UTC"));
        assert!(joined_prose.contains("ProjectAlpha (+200.00 MB)"));
        assert!(joined_prose.contains("DownloadsCache (-60.00 MB)"));
        assert!(joined_prose.contains("difference between measurements"));
        assert!(joined_prose.contains("5.00 GB"));
        assert!(
            s.uncertainties
                .iter()
                .any(|u| u.kind == SummaryUncertaintyKind::GroupedFiles),
            "Must carry through >200-file grouped remainder uncertainty"
        );
    }

    #[test]
    fn carries_through_newly_unreadable_folder_uncertainty_without_outside_scan_attribution() {
        let (_dir, db, drives, _secrets, _ai_client, coord) = build_test_harness();

        // Baseline: 80 GiB free, `LockedVault` (40 MiB) is readable
        save_fixture_snapshot(
            &db,
            "scan-u1",
            1,
            "2026-12-02T08:00:00.000Z",
            200 * GIB,
            80 * GIB,
            true,
        );
        // Second scan: Windows free space UNCHANGED (80 GiB free => 0 B Windows delta!),
        // while `LockedVault` (40 MiB) became AccessDenied!
        save_fixture_snapshot(
            &db,
            "scan-u2",
            3,
            "2026-12-03T08:00:00.000Z",
            200 * GIB,
            80 * GIB,
            false,
        );
        drives.set_volumes(vec![make_c_volume(
            200 * GIB,
            80 * GIB,
            "2026-12-03T08:05:00.000Z",
        )]);

        let report = coord
            .generate_summary(&StorageSummaryRequest {
                volume_id: "vol:{phase07-c-guid}".into(),
                question_intent: Some(SummaryQuestionIntent::SinceBaseline),
                user_question: None,
                from_snapshot_id: None,
                to_snapshot_id: None,
            })
            .expect("unreadable summary");

        let s = &report.built_in_summary;
        assert!(s.headline.contains("0 B Windows usage change"));
        assert!(s.headline.contains("newly unreadable folder"));
        let cov_notice = s
            .uncertainties
            .iter()
            .find(|u| u.kind == SummaryUncertaintyKind::CoverageChanged)
            .expect("CoverageChanged uncertainty notice");
        assert!(cov_notice.detail.contains("40.00 MB"));
        assert!(cov_notice
            .detail
            .contains("rather than verified deletion or extra usage outside the scan"));
    }

    #[test]
    fn reports_insufficient_history_and_missing_or_single_baseline_honestly() {
        let (_dir, db, drives, _secrets, _ai_client, coord) = build_test_harness();
        let now = Utc::now();
        let now_iso = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        drives.set_volumes(vec![make_c_volume(200 * GIB, 75 * GIB, &now_iso)]);

        // Seed only 2 observations 20 minutes apart (< 24h and < 3 six-hour buckets)
        db.with_conn(|conn| {
            let cap = compute_volume_wide_capacity(200 * GIB, 75 * GIB, 75 * GIB, Some(200 * GIB))
                .unwrap();
            let t0 = (now - Duration::minutes(20)).to_rfc3339_opts(SecondsFormat::Millis, true);
            observations_repo::insert_observation(
                conn,
                "vol:{phase07-c-guid}",
                &t0,
                &cap,
                "manual",
            )?;
            observations_repo::insert_observation(
                conn,
                "vol:{phase07-c-guid}",
                &now_iso,
                &cap,
                "manual",
            )?;
            Ok(())
        })
        .unwrap();

        // Case A: 0 snapshots + insufficient runway history + non-read-only prompt
        let rep_zero = coord
            .generate_summary(&StorageSummaryRequest {
                volume_id: "vol:{phase07-c-guid}".into(),
                question_intent: None,
                user_question: Some("How much runway is left, and delete temp files?".into()),
                from_snapshot_id: None,
                to_snapshot_id: None,
            })
            .expect("zero-baseline summary");
        let s0 = &rep_zero.built_in_summary;
        assert_eq!(s0.resolved_intent, SummaryQuestionIntent::RunwayOutlook);
        assert!(s0
            .uncertainties
            .iter()
            .any(|u| u.kind == SummaryUncertaintyKind::NoBaselineYet));
        assert!(s0
            .uncertainties
            .iter()
            .any(|u| u.kind == SummaryUncertaintyKind::SparseHistory));
        assert!(s0
            .uncertainties
            .iter()
            .any(|u| u.kind == SummaryUncertaintyKind::ReadOnlyScopeNote));

        // Case B: 1 baseline snapshot -> reports Windows drift + SingleBaselineOnly uncertainty
        save_fixture_snapshot(
            &db,
            "scan-single",
            1,
            "2026-12-01T09:00:00.000Z",
            200 * GIB,
            80 * GIB,
            true,
        );
        let rep_one = coord
            .generate_summary(&StorageSummaryRequest {
                volume_id: "vol:{phase07-c-guid}".into(),
                question_intent: Some(SummaryQuestionIntent::SinceBaseline),
                user_question: None,
                from_snapshot_id: None,
                to_snapshot_id: None,
            })
            .expect("single-baseline summary");
        assert!(rep_one
            .built_in_summary
            .uncertainties
            .iter()
            .any(|u| u.kind == SummaryUncertaintyKind::SingleBaselineOnly));
        assert!(rep_one
            .built_in_summary
            .answer_paragraphs
            .join(" ")
            .contains("-5.00 GB"));
    }

    #[test]
    fn enforces_strict_path_redaction_per_request_approval_and_survives_provider_failures() {
        let (_dir, db, _drives, secrets, ai_client, coord) = build_test_harness();

        save_fixture_snapshot(
            &db,
            "scan-ai-1",
            1,
            "2026-12-01T10:00:00.000Z",
            200 * GIB,
            80 * GIB,
            true,
        );
        save_fixture_snapshot(
            &db,
            "scan-ai-2",
            2,
            "2026-12-04T15:30:00.000Z",
            200 * GIB,
            79 * GIB,
            false,
        );

        let req = StorageSummaryRequest {
            volume_id: "vol:{phase07-c-guid}".into(),
            question_intent: Some(SummaryQuestionIntent::SinceBaseline),
            // Even if the user types a local secret path in the question input, outbound JSON must exclude it!
            user_question: Some(
                "What changed on C:\\Users\\Alice\\ProjectAlpha since baseline?".into(),
            ),
            from_snapshot_id: None,
            to_snapshot_id: None,
        };

        // 1. Default AI mode is Off -> preview and send must both refuse!
        assert!(coord.preview_ai_payload(&req).is_err());
        assert!(coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: "apr-none".into(),
                    endpoint_url: "https://api.example.com/v1/chat/completions".into(),
                    provider_format: AiProviderFormat::OpenaiCompatible,
                    model_name: "gpt-4o-mini".into(),
                    approved_payload_json: "{}".into(),
                }
            )
            .is_err());
        assert_eq!(ai_client.recorded_calls().len(), 0);

        // 2. Enable ExternalHttps mode + save disposable API key
        db.with_conn(|conn| {
            settings_repo::save_settings(
                conn,
                &UserSettings {
                    ai_summary_mode: AiSummaryMode::ExternalHttps,
                    ai_provider_format: AiProviderFormat::OpenaiCompatible,
                    ai_endpoint_url: "https://api.example.com/v1/chat/completions".into(),
                    ai_model_name: "gpt-4o-mini".into(),
                    ..UserSettings::default()
                },
            )
        })
        .unwrap();
        coord.save_api_key("sk-disposable-test-4321").unwrap();

        let preview = coord.preview_ai_payload(&req).expect("preview payload");
        assert!(preview.has_saved_api_key);
        assert!(preview.approval_token.starts_with("apr-"));
        // Verify ZERO paths, folder names, labels, usernames, or volume GUIDs in exactPayloadJson!
        for forbidden in [
            "\\",
            "C:\\",
            "ProjectAlpha",
            "DownloadsCache",
            "ManySmallLogs",
            "LockedVault",
            "AliceWorkSSD",
            "BaselineAlice",
            "FollowupAlice",
            "phase07-c-guid",
            "Alice",
        ] {
            assert!(
                !preview.exact_payload_json.contains(forbidden),
                "Outbound JSON leaked forbidden local string: {forbidden}\nPayload:\n{}",
                preview.exact_payload_json
            );
        }
        assert!(preview.exact_payload_json.contains("\"Drive C:\""));

        // 3. Tampered payload (even 1 space or injected path) must be rejected AND consumes the one-time token!
        let tampered = preview
            .exact_payload_json
            .replace("\"Drive C:\"", "\"C:\\\\Users\"");
        assert!(coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: preview.approval_token.clone(),
                    endpoint_url: preview.endpoint_url.clone(),
                    provider_format: preview.provider_format,
                    model_name: preview.model_name.clone(),
                    approved_payload_json: tampered,
                }
            )
            .is_err());
        assert_eq!(
            ai_client.recorded_calls().len(),
            0,
            "Tampered payload must never reach AiProviderClient"
        );
        // Token was burned by the tampered attempt, so even the original payload cannot reuse `preview.approval_token`!
        assert!(coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: preview.approval_token.clone(),
                    endpoint_url: preview.endpoint_url.clone(),
                    provider_format: preview.provider_format,
                    model_name: preview.model_name.clone(),
                    approved_payload_json: preview.exact_payload_json.clone(),
                }
            )
            .is_err());

        // 4. Fresh preview + exact one-time approval succeeds and logs 1 audit row
        let fresh_preview = coord.preview_ai_payload(&req).expect("fresh preview");
        let ok_res = coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: fresh_preview.approval_token.clone(),
                    endpoint_url: fresh_preview.endpoint_url.clone(),
                    provider_format: fresh_preview.provider_format,
                    model_name: fresh_preview.model_name.clone(),
                    approved_payload_json: fresh_preview.exact_payload_json.clone(),
                },
            )
            .expect("approved send succeeds");
        assert_eq!(ok_res.endpoint_origin, "https://api.example.com");
        assert_eq!(ok_res.explanation_paragraphs.len(), 2);
        assert_eq!(ai_client.recorded_calls().len(), 1);

        // 5. Simulate provider failures (each requiring a fresh one-time preview approval!)
        for simulated_err in [
            AiProviderError::RedirectBlocked { status: 307 },
            AiProviderError::RedirectConfigurationFailed("policy rejected".into()),
            AiProviderError::HttpError {
                status: 503,
                detail: "Service Unavailable".into(),
            },
            AiProviderError::OfflineOrUnreachable("DNS failure".into()),
            AiProviderError::Timeout,
            AiProviderError::InvalidResponse("truncated JSON".into()),
        ] {
            ai_client.set_error(simulated_err);
            let p = coord.preview_ai_payload(&req).expect("preview for err");
            let err_out = coord
                .send_approved_ai_summary(
                    &req,
                    &AiPayloadApprovalSubmission {
                        approval_token: p.approval_token,
                        endpoint_url: p.endpoint_url,
                        provider_format: p.provider_format,
                        model_name: p.model_name,
                        approved_payload_json: p.exact_payload_json,
                    },
                )
                .expect_err("provider failure should return recoverable error");
            assert!(
                matches!(err_out, AppError::AiProviderFailed(_)),
                "Expected AiProviderFailed, got {err_out:?}"
            );

            // Offline summary must still succeed immediately with full local evidence!
            let offline_after_fail = coord
                .generate_summary(&req)
                .expect("offline summary remains intact during provider outage");
            assert!(offline_after_fail
                .built_in_summary
                .answer_paragraphs
                .join(" ")
                .contains("ProjectAlpha"));
        }

        let status = coord.get_provider_status().expect("provider status");
        assert_eq!(status.total_recorded_requests, 7); // 1 success + 6 failures
        assert_eq!(status.masked_key_hint.as_deref(), Some("••••4321"));
        assert!(!status.recent_audit_entries[0].succeeded);
        let _ = secrets;
        assert_eq!(
            RunwayStatus::InsufficientHistory,
            RunwayStatus::InsufficientHistory
        );
    }

    #[test]
    fn one_time_approval_is_bound_to_destination_format_model_and_payload_and_permits_at_most_one_send_under_concurrency(
    ) {
        use std::sync::Barrier;

        let (_dir, db, _drives, _secrets, ai_client, coord) = build_test_harness();
        save_fixture_snapshot(
            &db,
            "scan-ot-1",
            1,
            "2026-12-01T10:00:00.000Z",
            200 * GIB,
            80 * GIB,
            true,
        );
        save_fixture_snapshot(
            &db,
            "scan-ot-2",
            2,
            "2026-12-02T10:00:00.000Z",
            200 * GIB,
            79 * GIB,
            false,
        );

        db.with_conn(|conn| {
            settings_repo::save_settings(
                conn,
                &UserSettings {
                    ai_summary_mode: AiSummaryMode::LocalLoopback,
                    ai_provider_format: AiProviderFormat::OllamaChat,
                    ai_endpoint_url: "http://127.0.0.1:11434/api/chat".into(),
                    ai_model_name: "llama3.2".into(),
                    ..UserSettings::default()
                },
            )
        })
        .unwrap();
        coord
            .save_api_key("sk-disposable-concurrency-5511")
            .unwrap();

        let req = StorageSummaryRequest {
            volume_id: "vol:{phase07-c-guid}".into(),
            question_intent: Some(SummaryQuestionIntent::SinceBaseline),
            user_question: None,
            from_snapshot_id: None,
            to_snapshot_id: None,
        };

        // A. Changing destination URL after preview invalidates the one-time approval
        let p_dest = coord.preview_ai_payload(&req).unwrap();
        db.with_conn(|conn| {
            settings_repo::save_settings(
                conn,
                &UserSettings {
                    ai_summary_mode: AiSummaryMode::LocalLoopback,
                    ai_provider_format: AiProviderFormat::OllamaChat,
                    ai_endpoint_url: "http://127.0.0.1:11435/api/chat".into(),
                    ai_model_name: "llama3.2".into(),
                    ..UserSettings::default()
                },
            )
        })
        .unwrap();
        assert!(coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: p_dest.approval_token,
                    endpoint_url: p_dest.endpoint_url,
                    provider_format: p_dest.provider_format,
                    model_name: p_dest.model_name,
                    approved_payload_json: p_dest.exact_payload_json,
                }
            )
            .is_err());
        assert_eq!(ai_client.recorded_calls().len(), 0);

        // B. Changing provider_format after preview invalidates the one-time approval
        let p_fmt = coord.preview_ai_payload(&req).unwrap();
        db.with_conn(|conn| {
            settings_repo::save_settings(
                conn,
                &UserSettings {
                    ai_summary_mode: AiSummaryMode::LocalLoopback,
                    ai_provider_format: AiProviderFormat::OpenaiCompatible,
                    ai_endpoint_url: "http://127.0.0.1:11435/api/chat".into(),
                    ai_model_name: "llama3.2".into(),
                    ..UserSettings::default()
                },
            )
        })
        .unwrap();
        assert!(coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: p_fmt.approval_token,
                    endpoint_url: p_fmt.endpoint_url,
                    provider_format: p_fmt.provider_format,
                    model_name: p_fmt.model_name,
                    approved_payload_json: p_fmt.exact_payload_json,
                }
            )
            .is_err());
        assert_eq!(ai_client.recorded_calls().len(), 0);

        // C. Changing model_name after preview invalidates the one-time approval
        let p_mod = coord.preview_ai_payload(&req).unwrap();
        db.with_conn(|conn| {
            settings_repo::save_settings(
                conn,
                &UserSettings {
                    ai_summary_mode: AiSummaryMode::LocalLoopback,
                    ai_provider_format: AiProviderFormat::OpenaiCompatible,
                    ai_endpoint_url: "http://127.0.0.1:11435/api/chat".into(),
                    ai_model_name: "qwen2.5-coder".into(),
                    ..UserSettings::default()
                },
            )
        })
        .unwrap();
        assert!(coord
            .send_approved_ai_summary(
                &req,
                &AiPayloadApprovalSubmission {
                    approval_token: p_mod.approval_token,
                    endpoint_url: p_mod.endpoint_url,
                    provider_format: p_mod.provider_format,
                    model_name: p_mod.model_name,
                    approved_payload_json: p_mod.exact_payload_json,
                }
            )
            .is_err());
        assert_eq!(ai_client.recorded_calls().len(), 0);

        // D. Concurrent race: 8 threads simultaneously submit the exact same one-time approval
        ai_client.set_delayed_success(
            StdDuration::from_millis(50),
            "Synthetic explanation from single winner.",
        );
        let p_race = coord.preview_ai_payload(&req).unwrap();
        let submission = Arc::new(AiPayloadApprovalSubmission {
            approval_token: p_race.approval_token,
            endpoint_url: p_race.endpoint_url,
            provider_format: p_race.provider_format,
            model_name: p_race.model_name,
            approved_payload_json: p_race.exact_payload_json,
        });

        let thread_count = 8usize;
        let barrier = Arc::new(Barrier::new(thread_count));
        let mut handles = Vec::with_capacity(thread_count);
        for _ in 0..thread_count {
            let c = Arc::clone(&coord);
            let r = req.clone();
            let sub = Arc::clone(&submission);
            let b = Arc::clone(&barrier);
            handles.push(std::thread::spawn(move || {
                b.wait();
                c.send_approved_ai_summary(&r, &sub)
            }));
        }

        let mut ok_count = 0usize;
        let mut rejected_count = 0usize;
        for h in handles {
            match h.join().expect("thread join") {
                Ok(_) => ok_count += 1,
                Err(AppError::Validation(_)) => rejected_count += 1,
                Err(other) => panic!("Unexpected error in concurrency race: {other:?}"),
            }
        }

        assert_eq!(
            ok_count, 1,
            "Strictly 1 concurrent caller may succeed with a single approval"
        );
        assert_eq!(
            rejected_count,
            thread_count - 1,
            "All other concurrent callers must be rejected before sending"
        );
        assert_eq!(
            ai_client.recorded_calls().len(),
            1,
            "One approval must permit at most 1 provider send"
        );

        // E. Sequential replay after completion must also require fresh approval
        assert!(matches!(
            coord.send_approved_ai_summary(&req, &submission),
            Err(AppError::Validation(_))
        ));
        assert_eq!(ai_client.recorded_calls().len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn coordinator_with_winhttp_blocks_redirects_without_followup_and_preserves_offline_summary() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::atomic::AtomicUsize;

        use crate::platform::{WindowsDpapiSecretStore, WindowsWinHttpAiClient};

        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(dir.path().join("gravity.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(dir.path().join("logs")).expect("logger"));
        let now_iso = "2026-12-06T00:00:00.000Z";
        let c_vol = make_c_volume(200 * GIB, 78 * GIB, now_iso);
        db.with_conn(|conn| volumes_repo::upsert_volumes(conn, std::slice::from_ref(&c_vol)))
            .unwrap();
        save_fixture_snapshot(
            &db,
            "scan-redir-1",
            1,
            "2026-12-01T10:00:00.000Z",
            200 * GIB,
            80 * GIB,
            true,
        );
        save_fixture_snapshot(
            &db,
            "scan-redir-2",
            2,
            "2026-12-05T10:00:00.000Z",
            200 * GIB,
            78 * GIB,
            false,
        );

        let trap_listener = TcpListener::bind("127.0.0.1:0").expect("trap listener");
        trap_listener.set_nonblocking(true).unwrap();
        let trap_port = trap_listener.local_addr().unwrap().port();

        let origin_listener = TcpListener::bind("127.0.0.1:0").expect("origin listener");
        let origin_port = origin_listener.local_addr().unwrap().port();
        let origin_hits = Arc::new(AtomicUsize::new(0));
        let origin_hits_bg = Arc::clone(&origin_hits);

        let srv = std::thread::spawn(move || {
            let (mut stream, _) = origin_listener.accept().expect("accept 1st");
            origin_hits_bg.fetch_add(1, Ordering::SeqCst);
            let _ = stream.set_read_timeout(Some(StdDuration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 307 Temporary Redirect\r\nLocation: http://127.0.0.1:{trap_port}/redirected\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(resp.as_bytes()).unwrap();
            let _ = stream.flush();

            let _ = origin_listener.set_nonblocking(true);
            std::thread::sleep(StdDuration::from_millis(100));
            while origin_listener.accept().is_ok() {
                origin_hits_bg.fetch_add(1, Ordering::SeqCst);
            }
        });

        db.with_conn(|conn| {
            settings_repo::save_settings(
                conn,
                &UserSettings {
                    ai_summary_mode: AiSummaryMode::LocalLoopback,
                    ai_provider_format: AiProviderFormat::OpenaiCompatible,
                    ai_endpoint_url: format!("http://127.0.0.1:{origin_port}/v1/chat/completions"),
                    ai_model_name: "synthetic-local-model".into(),
                    ..UserSettings::default()
                },
            )
        })
        .unwrap();

        let drives = MockDriveProvider::new(vec![c_vol]);
        let scanner = Arc::new(ScanCoordinator::new(Arc::new(Phase07ScanReader {
            step: 2,
        })));
        let dpapi_store = Arc::new(WindowsDpapiSecretStore::new(dir.path().to_path_buf()));
        let winhttp_client = Arc::new(WindowsWinHttpAiClient::new());
        let coord = SummaryCoordinator::new(SummaryCoordinatorDeps {
            db: Arc::clone(&db),
            drives,
            scanner,
            secret_store: dpapi_store,
            ai_client: winhttp_client,
            logger,
        });

        // Disposable synthetic credential encrypted via DPAPI
        coord
            .save_api_key("sk-disposable-e2e-redirect-8822")
            .expect("save disposable key");

        let req = StorageSummaryRequest {
            volume_id: "vol:{phase07-c-guid}".into(),
            question_intent: Some(SummaryQuestionIntent::SinceBaseline),
            user_question: None,
            from_snapshot_id: None,
            to_snapshot_id: None,
        };

        let preview = coord.preview_ai_payload(&req).expect("preview");
        let submission = AiPayloadApprovalSubmission {
            approval_token: preview.approval_token,
            endpoint_url: preview.endpoint_url,
            provider_format: preview.provider_format,
            model_name: preview.model_name,
            approved_payload_json: preview.exact_payload_json,
        };

        let send_err = coord
            .send_approved_ai_summary(&req, &submission)
            .expect_err("307 redirect must fail as provider error");
        match send_err {
            AppError::AiProviderFailed(ref msg) => {
                assert!(
                    msg.contains("HTTP 307"),
                    "Expected HTTP 307 in error: {msg}"
                );
                assert!(msg.contains("built-in offline summary remains available"));
            }
            other => panic!("Expected AiProviderFailed, got {other:?}"),
        }

        srv.join().expect("join server");

        let mut trap_connections = 0usize;
        while trap_listener.accept().is_ok() {
            trap_connections += 1;
        }
        assert_eq!(
            trap_connections, 0,
            "Zero follow-up requests to redirect target"
        );
        assert_eq!(origin_hits.load(Ordering::SeqCst), 1);

        // Replay of consumed approval must be rejected without network traffic
        assert!(matches!(
            coord.send_approved_ai_summary(&req, &submission),
            Err(AppError::Validation(_))
        ));

        // Audit log records `redirect_blocked` + HTTP 307, and Built-In Offline Summary remains intact!
        let status = coord.get_provider_status().unwrap();
        assert_eq!(status.total_recorded_requests, 1);
        assert_eq!(status.recent_audit_entries[0].http_status, Some(307));
        assert_eq!(
            status.recent_audit_entries[0].error_code.as_deref(),
            Some("redirect_blocked")
        );

        let offline = coord
            .generate_summary(&req)
            .expect("offline summary intact");
        assert!(offline
            .built_in_summary
            .answer_paragraphs
            .join(" ")
            .contains("ProjectAlpha (+200.00 MB)"));

        coord.clear_api_key().unwrap();
    }
}
