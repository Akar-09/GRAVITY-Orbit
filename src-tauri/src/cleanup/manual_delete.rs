#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};

use crate::cleanup::safety_policy::{
    evaluate_live_entry_safety, map_reason_code_to_manual_block_reason, SafetyPolicyContext,
    MAX_FOLDER_EXEC_VERIFY_ENTRIES,
};
use crate::domain::cleanup::{
    CleanupEntryKind, ManualDeleteInspectionSummary, ManualDeleteTargetInspection,
    ManualRemovalMode,
};
use crate::domain::platform::{is_same_or_descendant_key, normalize_path_key_for_os, FileObjectId};
use crate::platform::CleanupFsOps;

pub const MAX_MANUAL_DELETE_TARGETS: usize = 200;
pub const MAX_STORED_MANUAL_SESSIONS: usize = 16;
pub const MANUAL_DELETE_SESSION_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
pub struct ManualVerifiedIdentity {
    pub entry_kind: CleanupEntryKind,
    pub canonical_mount_path: PathBuf,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub item_count: u64,
    pub files_count: u64,
    pub dirs_count: u64,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
    pub file_id: FileObjectId,
}

#[derive(Debug, Clone)]
pub struct VerifiedManualTargetEntry {
    pub inspection: ManualDeleteTargetInspection,
    pub verified_identity: ManualVerifiedIdentity,
}

#[derive(Debug, Clone)]
pub struct StoredManualDeleteSession {
    pub session_id: String,
    pub created_at: Instant,
    pub volume_id: String,
    pub mount_root: PathBuf,
    pub removal_mode: ManualRemovalMode,
    /// Strictly contains ONLY verified eligible files or folders (`can_remove == true`, single
    /// hard link, unlocked, non-protected, zero descendant junctions/protected items).
    /// Blocked/protected/unknown items from a mixed selection are stripped before session creation.
    pub entries: Vec<VerifiedManualTargetEntry>,
}

pub struct InspectManualBatchParams<'a> {
    pub session_id: String,
    pub volume_id: &'a str,
    pub drive_display_name: &'a str,
    pub mount_point: &'a str,
    pub mount_root: &'a Path,
    pub cluster_bytes: u64,
    pub raw_paths: &'a [String],
    pub removal_mode: ManualRemovalMode,
    pub fs_ops: &'a dyn CleanupFsOps,
    pub policy_ctx: SafetyPolicyContext<'a>,
    pub now_utc: DateTime<Utc>,
}

pub fn inspect_manual_delete_batch(
    params: InspectManualBatchParams<'_>,
) -> (
    ManualDeleteInspectionSummary,
    Option<StoredManualDeleteSession>,
) {
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut accepted_dir_keys: Vec<String> = Vec::new();
    let mut targets: Vec<ManualDeleteTargetInspection> = Vec::new();
    let mut eligible_targets: Vec<ManualDeleteTargetInspection> = Vec::new();
    let mut excluded_targets: Vec<ManualDeleteTargetInspection> = Vec::new();
    let mut eligible_entries: Vec<VerifiedManualTargetEntry> = Vec::new();
    let mut total_estimated_bytes = 0u64;
    let mut affected_games_seen: HashSet<String> = HashSet::new();
    let mut affected_games: Vec<String> = Vec::new();

    for (idx, raw) in params.raw_paths.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }

        let os_family = params.policy_ctx.env.os_family;
        let raw_key = normalize_path_key_for_os(Path::new(trimmed), os_family);
        let dedup_token = if raw_key.is_empty() {
            if os_family.default_case_sensitive_paths() {
                trimmed.to_string()
            } else {
                trimmed.to_ascii_lowercase()
            }
        } else {
            raw_key
        };
        if !seen_keys.insert(dedup_token) {
            continue;
        }

        let verdict = evaluate_live_entry_safety(
            trimmed,
            &params.policy_ctx,
            params.fs_ops,
            params.cluster_bytes,
            params.now_utc,
            true,
            MAX_FOLDER_EXEC_VERIFY_ENTRIES,
        );

        let canon_key = verdict
            .item
            .canonical_path
            .as_deref()
            .map(|c| normalize_path_key_for_os(Path::new(c), os_family))
            .unwrap_or_default();
        if !canon_key.is_empty() {
            if canon_key != verdict.item.normalized_path_key && !seen_keys.insert(canon_key.clone())
            {
                continue;
            }
            if accepted_dir_keys
                .iter()
                .any(|dir_key| is_same_or_descendant_key(&canon_key, dir_key))
            {
                continue;
            }
        }

        let target_id = format!("mtarget-{}", idx + 1);
        let effective_path = verdict
            .item
            .canonical_path
            .clone()
            .unwrap_or_else(|| trimmed.to_string());
        let file_name = Path::new(&effective_path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| trimmed.to_string());

        if let Some(ref game_title) = verdict.item.installed_game {
            if affected_games_seen.insert(game_title.to_ascii_lowercase()) {
                affected_games.push(game_title.clone());
            }
        }

        let allowed_for_mode = match params.removal_mode {
            ManualRemovalMode::RecycleBin => verdict.item.can_recycle,
            ManualRemovalMode::PermanentDelete => verdict.item.can_manual_delete,
        };

        if allowed_for_mode {
            if let Some(verified) = verdict.verified_identity {
                if verified.entry_kind == CleanupEntryKind::Directory && !canon_key.is_empty() {
                    accepted_dir_keys.push(canon_key);
                }
                total_estimated_bytes =
                    total_estimated_bytes.saturating_add(verified.allocated_bytes);
                let insp = ManualDeleteTargetInspection {
                    target_id,
                    name: file_name,
                    path: effective_path,
                    entry_kind: verified.entry_kind,
                    item_count: verified.item_count,
                    logical_bytes: verified.logical_bytes,
                    allocated_bytes: verified.allocated_bytes,
                    can_remove: true,
                    safety_class: verdict.item.safety_class,
                    reason_code: verdict.item.reason_code,
                    badge_label: verdict.item.badge_label,
                    is_currently_in_use: false,
                    has_multiple_hardlinks: false,
                    block_reason: None,
                    block_message: None,
                    uninstall_guidance: None,
                    installed_game: None,
                };
                targets.push(insp.clone());
                eligible_targets.push(insp.clone());
                eligible_entries.push(VerifiedManualTargetEntry {
                    inspection: insp,
                    verified_identity: ManualVerifiedIdentity {
                        entry_kind: verified.entry_kind,
                        canonical_mount_path: verified.canonical_mount_path,
                        logical_bytes: verified.logical_bytes,
                        allocated_bytes: verified.allocated_bytes,
                        item_count: verified.item_count,
                        files_count: verified.files_count,
                        dirs_count: verified.dirs_count,
                        modified_time_100ns: verified.modified_time_100ns,
                        creation_time_100ns: verified.creation_time_100ns,
                        file_id: verified.file_id,
                    },
                });
                continue;
            }
        }

        let block_reason = map_reason_code_to_manual_block_reason(verdict.item.reason_code);
        let block_msg = match &verdict.item.uninstall_guidance {
            Some(guidance) => format!("{} {}", verdict.item.detail_reason, guidance),
            None => verdict.item.detail_reason.clone(),
        };
        let insp = ManualDeleteTargetInspection {
            target_id,
            name: file_name,
            path: effective_path,
            entry_kind: verdict.item.entry_kind,
            item_count: 1,
            logical_bytes: verdict.item.logical_bytes,
            allocated_bytes: verdict.item.allocated_bytes,
            can_remove: false,
            safety_class: verdict.item.safety_class,
            reason_code: verdict.item.reason_code,
            badge_label: verdict.item.badge_label,
            is_currently_in_use: verdict.item.is_in_use,
            has_multiple_hardlinks: verdict.item.hardlink_count > 1,
            block_reason: Some(block_reason),
            block_message: Some(block_msg),
            uninstall_guidance: verdict.item.uninstall_guidance,
            installed_game: verdict.item.installed_game,
        };
        targets.push(insp.clone());
        excluded_targets.push(insp);
    }

    let removable_count = eligible_targets.len();
    let blocked_count = excluded_targets.len();

    let stored = if eligible_entries.is_empty() {
        None
    } else {
        Some(StoredManualDeleteSession {
            session_id: params.session_id.clone(),
            created_at: Instant::now(),
            volume_id: params.volume_id.to_string(),
            mount_root: params.mount_root.to_path_buf(),
            removal_mode: params.removal_mode,
            entries: eligible_entries,
        })
    };

    let summary = ManualDeleteInspectionSummary {
        session_id: if removable_count > 0 {
            params.session_id
        } else {
            String::new()
        },
        volume_id: params.volume_id.to_string(),
        drive_display_name: params.drive_display_name.to_string(),
        mount_point: params.mount_point.to_string(),
        removal_mode: params.removal_mode,
        targets,
        eligible_targets,
        excluded_targets,
        removable_count,
        blocked_count,
        total_estimated_bytes,
        has_installed_game_files: !affected_games.is_empty(),
        affected_games,
    };

    (summary, stored)
}
