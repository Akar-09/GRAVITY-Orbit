#![forbid(unsafe_code)]

use std::sync::Arc;

use chrono::{DateTime, Utc};

use crate::db::{
    monitoring_repo, observations_repo, scans_repo, settings_repo, snapshots_repo, trees_repo,
    volumes_repo, Database,
};
use crate::detective::compare_snapshot_trees;
use crate::domain::detective::{SnapshotComparisonOverview, SnapshotSummary};
use crate::domain::drive::{HistoryRange, VolumeInfo, VolumeObservation};
use crate::domain::error::{AppError, AppResult};
use crate::domain::monitoring::StorageDropAlert;
use crate::domain::runway::{compute_runway_forecast, RunwayForecast};
use crate::domain::scan::ScanSummary;
use crate::domain::settings::UserSettings;
use crate::domain::summary::{StorageSummaryRequest, SummaryQuestionIntent};
use crate::platform::DriveProvider;
use crate::scanner::{ScanCoordinator, ScanTreeIndex};

pub struct AssembledVolumeEvidence {
    pub volume: VolumeInfo,
    pub settings: UserSettings,
    pub resolved_intent: SummaryQuestionIntent,
    pub interpreted_question: String,
    pub requested_non_read_only_action: bool,
    pub evaluated_at: DateTime<Utc>,
    pub snapshots: Vec<SnapshotSummary>,
    pub baseline_snapshot: Option<SnapshotSummary>,
    pub latest_snapshot: Option<SnapshotSummary>,
    pub comparison: Option<SnapshotComparisonOverview>,
    pub latest_scan_summary: Option<ScanSummary>,
    pub observations_30d: Vec<VolumeObservation>,
    pub alerts_for_volume: Vec<StorageDropAlert>,
    pub monitoring_enabled_for_volume: bool,
    pub runway: RunwayForecast,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuestionClassification {
    pub intent: SummaryQuestionIntent,
    pub mentioned_drive_letter: Option<String>,
    pub requested_non_read_only_action: bool,
}

/// Extracts an explicit drive letter (e.g. `"C:"` or `"drive D"`) from a free-text question
/// using strict token boundaries so words like `"since"` or `"mode:"` never false-match.
fn detect_drive_letter_in_question(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    for idx in 0..bytes.len() {
        let ch = bytes[idx];
        if ch.is_ascii_alphabetic() && idx + 1 < bytes.len() && bytes[idx + 1] == b':' {
            let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
            let next_ok = idx + 2 >= bytes.len()
                || matches!(
                    bytes[idx + 2],
                    b' ' | b'?' | b'.' | b',' | b'\\' | b'/' | b')' | b'\'' | b'"'
                );
            if prev_ok && next_ok {
                return Some((ch as char).to_ascii_uppercase().to_string());
            }
        }
    }

    let lower = raw.to_ascii_lowercase();
    for token_pair in lower
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .windows(2)
    {
        if token_pair[0] == "drive" && token_pair[1].len() == 1 {
            let ch = token_pair[1].chars().next()?;
            if ch.is_ascii_alphabetic() {
                return Some(ch.to_ascii_uppercase().to_string());
            }
        }
    }
    None
}

fn contains_non_read_only_request(lower_q: &str) -> bool {
    const ACTION_KEYWORDS: &[&str] = &[
        "delete",
        "remove",
        "erase",
        "wipe",
        "format",
        "quarantine",
        "clean up",
        "cleanup",
        "move files",
        "clear temp",
        "purge",
        "run command",
        "powershell",
    ];
    ACTION_KEYWORDS.iter().any(|kw| lower_q.contains(kw))
}

pub fn classify_user_question(request: &StorageSummaryRequest) -> QuestionClassification {
    let trimmed_q = request
        .user_question
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let Some(q) = trimmed_q else {
        let default_intent = request.question_intent.unwrap_or_else(|| {
            if request.from_snapshot_id.is_some() && request.to_snapshot_id.is_some() {
                SummaryQuestionIntent::SelectedComparison
            } else {
                SummaryQuestionIntent::SinceBaseline
            }
        });
        return QuestionClassification {
            intent: default_intent,
            mentioned_drive_letter: None,
            requested_non_read_only_action: false,
        };
    };

    let lower = q.to_ascii_lowercase();
    let mentioned_drive_letter = detect_drive_letter_in_question(q);
    let requested_non_read_only_action = contains_non_read_only_request(&lower);

    let intent = if lower.contains("runway")
        || lower.contains("fill up")
        || lower.contains("until full")
        || lower.contains("days left")
        || lower.contains("how long")
        || lower.contains("deplet")
        || lower.contains("forecast")
        || lower.contains("predict")
    {
        SummaryQuestionIntent::RunwayOutlook
    } else if lower.contains("alert")
        || lower.contains("sudden")
        || lower.contains("spike")
        || lower.contains("why did") && lower.contains("drop")
        || lower.contains("recent drop")
        || lower.contains("lost space")
    {
        SummaryQuestionIntent::RecentDrops
    } else if lower.contains("selected")
        || lower.contains("active comparison")
        || lower.contains("these two")
        || lower.contains("this comparison")
    {
        SummaryQuestionIntent::SelectedComparison
    } else if lower.contains("baseline") || lower.contains("what changed") {
        SummaryQuestionIntent::SinceBaseline
    } else {
        request
            .question_intent
            .unwrap_or(SummaryQuestionIntent::SinceBaseline)
    };

    QuestionClassification {
        intent,
        mentioned_drive_letter,
        requested_non_read_only_action,
    }
}

pub fn build_canonical_question_label(
    intent: SummaryQuestionIntent,
    drive_label: &str,
    from_is_baseline: bool,
) -> String {
    match intent {
        SummaryQuestionIntent::SinceBaseline => {
            format!("What changed on {drive_label} since my baseline?")
        }
        SummaryQuestionIntent::SelectedComparison => {
            if from_is_baseline {
                format!("Explain the selected baseline comparison on {drive_label}.")
            } else {
                format!("Explain the selected snapshot comparison on {drive_label}.")
            }
        }
        SummaryQuestionIntent::RecentDrops => {
            format!("What recent free-space drops or alerts were recorded on {drive_label}?")
        }
        SummaryQuestionIntent::RunwayOutlook => {
            format!("How much storage runway does {drive_label} have based on recorded history?")
        }
    }
}

fn load_snapshot_and_tree(
    db: &Database,
    scanner: &ScanCoordinator,
    volume_id: &str,
    snapshot_id: &str,
) -> AppResult<(SnapshotSummary, Arc<ScanTreeIndex>)> {
    let summary =
        db.with_conn(|conn| snapshots_repo::get_snapshot_summary(conn, volume_id, snapshot_id))?;

    if let Some(cached) = scanner
        .tree_cache()
        .get_matching(volume_id, &summary.scan_id)
    {
        return Ok((summary, cached));
    }

    let maybe_blob =
        db.with_conn(|conn| trees_repo::get_scan_tree_blob(conn, volume_id, &summary.scan_id))?;
    let Some(blob) = maybe_blob else {
        return Err(AppError::TreeUnavailableForScan(summary.scan_id));
    };

    let decoded = Arc::new(ScanTreeIndex::decode_binary(&blob)?);
    scanner
        .tree_cache()
        .put_if_absent_for_volume(Arc::clone(&decoded));
    Ok((summary, decoded))
}

fn select_snapshot_pair_ids(
    intent: SummaryQuestionIntent,
    snapshots: &[SnapshotSummary],
    explicit_from: Option<&str>,
    explicit_to: Option<&str>,
) -> Option<(String, String)> {
    let clean_from = explicit_from.map(str::trim).filter(|s| !s.is_empty());
    let clean_to = explicit_to.map(str::trim).filter(|s| !s.is_empty());

    if intent == SummaryQuestionIntent::SelectedComparison {
        if let (Some(f), Some(t)) = (clean_from, clean_to) {
            if f != t
                && snapshots.iter().any(|s| s.snapshot_id == f)
                && snapshots.iter().any(|s| s.snapshot_id == t)
            {
                return Some((f.to_string(), t.to_string()));
            }
        }
    }

    if snapshots.len() < 2 {
        return None;
    }

    // `snapshots` is ordered newest `captured_at` first (`snapshots[0]` is latest).
    let latest = &snapshots[0];
    if let Some(baseline) = snapshots.iter().find(|s| s.is_baseline) {
        if baseline.snapshot_id != latest.snapshot_id {
            return Some((baseline.snapshot_id.clone(), latest.snapshot_id.clone()));
        }
    }

    // Fallback when the newest snapshot itself is the baseline or no baseline flag is set:
    // compare explicit pair if valid, otherwise oldest -> newest.
    if let (Some(f), Some(t)) = (clean_from, clean_to) {
        if f != t
            && snapshots.iter().any(|s| s.snapshot_id == f)
            && snapshots.iter().any(|s| s.snapshot_id == t)
        {
            return Some((f.to_string(), t.to_string()));
        }
    }

    let oldest = &snapshots[snapshots.len() - 1];
    if oldest.snapshot_id != latest.snapshot_id {
        Some((oldest.snapshot_id.clone(), latest.snapshot_id.clone()))
    } else {
        None
    }
}

pub fn assemble_volume_evidence(
    db: &Database,
    drives: &dyn DriveProvider,
    scanner: &ScanCoordinator,
    request: &StorageSummaryRequest,
    now_utc: DateTime<Utc>,
) -> AppResult<AssembledVolumeEvidence> {
    let requested_vol_id = request.volume_id.trim();
    if requested_vol_id.is_empty() {
        return Err(AppError::Validation(
            "volumeId is required to generate a storage summary.".into(),
        ));
    }

    let classification = classify_user_question(request);

    // If the user explicitly asked about a drive letter (e.g. "What changed on C:?"), resolve that
    // volume when present; otherwise use `request.volume_id`.
    let volume = if let Some(ref letter) = classification.mentioned_drive_letter {
        let all_vols = drives.list_volumes()?;
        if let Some(matched) = all_vols.into_iter().find(|v| {
            v.drive_letter
                .as_deref()
                .is_some_and(|dl| dl.eq_ignore_ascii_case(letter))
        }) {
            matched
        } else {
            drives.get_volume(requested_vol_id)?
        }
    } else {
        drives.get_volume(requested_vol_id)?
    };

    let vol_id = volume.volume_id.clone();

    let (
        settings,
        snapshots,
        latest_scan_summary,
        observations_30d,
        alerts_for_volume,
        monitoring_enabled_for_volume,
    ) = db.with_conn(|conn| {
        let _ = volumes_repo::upsert_volumes(conn, std::slice::from_ref(&volume));
        let settings = settings_repo::load_settings(conn)?;
        let snapshots = snapshots_repo::list_volume_snapshots(conn, &vol_id)?;
        let latest_scan = scans_repo::get_latest_usable_scan_summary(conn, &vol_id)?;
        let obs =
            observations_repo::list_observations(conn, &vol_id, HistoryRange::Days30, now_utc)?;
        let alerts = monitoring_repo::list_alerts_for_volume(conn, &vol_id, 10)?;
        let monitored_rows = monitoring_repo::list_monitored_volume_rows(conn)?;
        let mon_enabled = monitored_rows
            .iter()
            .any(|row| row.volume_id == vol_id && row.enabled);
        Ok((settings, snapshots, latest_scan, obs, alerts, mon_enabled))
    })?;

    let baseline_snapshot = snapshots
        .iter()
        .find(|s| s.is_baseline)
        .cloned()
        .or_else(|| snapshots.last().cloned());
    let latest_snapshot = snapshots.first().cloned();

    let pair_ids = select_snapshot_pair_ids(
        classification.intent,
        &snapshots,
        request.from_snapshot_id.as_deref(),
        request.to_snapshot_id.as_deref(),
    );

    let comparison = if let Some((from_id, to_id)) = pair_ids {
        let (from_snap, from_tree) = load_snapshot_and_tree(db, scanner, &vol_id, &from_id)?;
        let (to_snap, to_tree) = load_snapshot_and_tree(db, scanner, &vol_id, &to_id)?;
        Some(compare_snapshot_trees(
            from_snap, &from_tree, to_snap, &to_tree,
        )?)
    } else {
        None
    };

    let runway = compute_runway_forecast(&volume, &observations_30d, now_utc);
    let from_is_baseline = comparison
        .as_ref()
        .is_some_and(|c| c.from_snapshot.is_baseline);
    let interpreted_question = build_canonical_question_label(
        classification.intent,
        &volume.display_name,
        from_is_baseline,
    );

    Ok(AssembledVolumeEvidence {
        volume,
        settings,
        resolved_intent: classification.intent,
        interpreted_question,
        requested_non_read_only_action: classification.requested_non_read_only_action,
        evaluated_at: now_utc,
        snapshots,
        baseline_snapshot,
        latest_snapshot,
        comparison,
        latest_scan_summary,
        observations_30d,
        alerts_for_volume,
        monitoring_enabled_for_volume,
        runway,
    })
}
