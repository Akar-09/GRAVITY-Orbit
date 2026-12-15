#![forbid(unsafe_code)]

use chrono::{DateTime, Utc};
use serde_json::Value;

use crate::domain::drive::DriveType;
use crate::domain::monitoring::format_bytes_for_unit;
use crate::domain::runway::RunwayStatus;
use crate::domain::settings::UnitSystem;
use crate::domain::summary::{
    SanitizedAiMeasurementPacket, SanitizedAlertMeasurement, SanitizedAnonymizedHotspot,
    SanitizedCategoryDelta, SanitizedDriveMeasurements, SanitizedRunwayMeasurement,
    SanitizedSingleBaselineDrift, SanitizedSnapshotComparison, SanitizedUncertaintyItem,
    SummaryUncertaintyKind, SANITIZED_SUMMARY_SCHEMA_VERSION,
};
use crate::summary::evidence::{build_canonical_question_label, AssembledVolumeEvidence};

/// Generic English words that legitimately appear in GRAVITY's static measurement JSON schema,
/// enum variants, or canonical uncertainty descriptions and must not trigger false-positive matches
/// if a user happens to have a top-level folder named `Windows`, `System`, `Archives`, etc.
const SCHEMA_ALLOWED_WORDS: &[&str] = &[
    "windows",
    "system",
    "drive",
    "local",
    "volume",
    "fixed",
    "removable",
    "ramdisk",
    "other",
    "ntfs",
    "refs",
    "exfat",
    "fat32",
    "apfs",
    "hfs+",
    "ext4",
    "ext3",
    "btrfs",
    "xfs",
    "zfs",
    "f2fs",
    "videos",
    "images",
    "audio",
    "archives",
    "documents",
    "code",
    "data",
    "logs",
    "apps",
    "libraries",
    "baseline",
    "snapshot",
    "snapshots",
    "scanned",
    "folder",
    "folders",
    "files",
    "history",
    "runway",
    "stable",
    "growing",
    "depleting",
    "verified",
    "uncertain",
    "coverage",
    "changed",
    "unreadable",
    "readable",
    "skipped",
    "grouped",
    "measurement",
    "measurements",
    "difference",
    "alert",
    "alerts",
    "free",
    "space",
    "used",
    "total",
    "bytes",
    "hours",
    "days",
    "buckets",
    "insufficient",
    "capacity",
    "partition",
    "binary",
    "decimal",
];

pub fn round_iso_to_utc_minute(iso: &str) -> String {
    if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
        dt.with_timezone(&Utc).format("%Y-%m-%dT%H:%MZ").to_string()
    } else {
        "unknown_utc".to_string()
    }
}

pub fn sanitize_drive_designator(drive_letter: Option<&str>) -> String {
    if let Some(raw) = drive_letter {
        let trimmed = raw.trim().trim_end_matches(':').trim_end_matches('\\');
        if trimmed.len() == 1 {
            if let Some(ch) = trimmed.chars().next() {
                if ch.is_ascii_alphabetic() {
                    return format!("Drive {}:", ch.to_ascii_uppercase());
                }
            }
        }
    }
    "Local Volume".to_string()
}

fn sanitize_drive_type_str(dt: DriveType) -> &'static str {
    match dt {
        DriveType::Fixed => "fixed",
        DriveType::Removable => "removable",
        DriveType::Ramdisk => "ramdisk",
        DriveType::Other => "other",
    }
}

fn sanitize_file_system_str(fs_opt: Option<&str>) -> String {
    let Some(raw) = fs_opt else {
        return "unknown".to_string();
    };
    if raw.eq_ignore_ascii_case("ntfs") {
        "NTFS".to_string()
    } else if raw.eq_ignore_ascii_case("refs") {
        "ReFS".to_string()
    } else if raw.eq_ignore_ascii_case("exfat") {
        "exFAT".to_string()
    } else if raw.eq_ignore_ascii_case("fat32")
        || raw.eq_ignore_ascii_case("fat")
        || raw.eq_ignore_ascii_case("vfat")
        || raw.eq_ignore_ascii_case("msdos")
    {
        "FAT32".to_string()
    } else if raw.eq_ignore_ascii_case("apfs") {
        "APFS".to_string()
    } else if raw.eq_ignore_ascii_case("hfs") || raw.eq_ignore_ascii_case("hfs+") {
        "HFS+".to_string()
    } else if raw.eq_ignore_ascii_case("ext4") {
        "ext4".to_string()
    } else if raw.eq_ignore_ascii_case("ext3") {
        "ext3".to_string()
    } else if raw.eq_ignore_ascii_case("btrfs") {
        "btrfs".to_string()
    } else if raw.eq_ignore_ascii_case("xfs") {
        "XFS".to_string()
    } else if raw.eq_ignore_ascii_case("zfs") {
        "ZFS".to_string()
    } else if raw.eq_ignore_ascii_case("f2fs") {
        "F2FS".to_string()
    } else {
        "other".to_string()
    }
}

fn build_sanitized_uncertainties(ev: &AssembledVolumeEvidence) -> Vec<SanitizedUncertaintyItem> {
    let unit = ev.settings.unit_system;
    let mut items = Vec::new();

    if ev.requested_non_read_only_action {
        items.push(SanitizedUncertaintyItem {
            kind: SummaryUncertaintyKind::ReadOnlyScopeNote,
            summary: "Read-only summary mode: file deletion, file moves, and shell execution are disabled."
                .into(),
        });
    }

    if let Some(ref comp) = ev.comparison {
        let cov = &comp.coverage_summary;
        if cov.newly_unreadable_folders_count > 0 {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::CoverageChanged,
                summary: format!(
                    "{} folder(s) ({} in earlier snapshot) became unreadable in the newer scan; coverage loss is uncertainty rather than verified deletion or extra usage outside the scan.",
                    cov.newly_unreadable_folders_count,
                    format_bytes_for_unit(cov.newly_unreadable_baseline_bytes, unit)
                ),
            });
        }
        if cov.newly_readable_folders_count > 0 {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::CoverageChanged,
                summary: format!(
                    "{} folder(s) ({} in newer snapshot) became newly readable after being skipped earlier.",
                    cov.newly_readable_folders_count,
                    format_bytes_for_unit(cov.newly_readable_target_bytes, unit)
                ),
            });
        }
        if cov.from_skipped_total > 0 || cov.to_skipped_total > 0 {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::SkippedPaths,
                summary: format!(
                    "{} skipped path(s) in earlier snapshot and {} skipped path(s) in newer snapshot.",
                    cov.from_skipped_total, cov.to_skipped_total
                ),
            });
        }
        if cov.grouped_remainder_folders_count > 0 {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::GroupedFiles,
                summary: format!(
                    "{} folder(s) exceeded 200 files and grouped smaller tail files without rename guessing.",
                    cov.grouped_remainder_folders_count
                ),
            });
        }
        if comp.partition_total_changed {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::PartitionResized,
                summary: "Total volume capacity changed between the two snapshots.".into(),
            });
        }
    } else if ev.snapshots.len() == 1 {
        items.push(SanitizedUncertaintyItem {
            kind: SummaryUncertaintyKind::SingleBaselineOnly,
            summary: "Only 1 baseline snapshot is saved; Windows drift is measured, while folder-level diffs require a second manual scan snapshot.".into(),
        });
    } else {
        items.push(SanitizedUncertaintyItem {
            kind: SummaryUncertaintyKind::NoBaselineYet,
            summary: "0 snapshots saved; folder-level baseline comparison is not yet available."
                .into(),
        });
    }

    match ev.runway.status {
        RunwayStatus::InsufficientHistory => {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::SparseHistory,
                summary: format!(
                    "Runway prediction requires >= 24h across >= {} six-hour buckets (currently {} of {} buckets over {:.1}h).",
                    ev.runway.required_buckets_count,
                    ev.runway.populated_buckets_count,
                    ev.runway.required_buckets_count,
                    (ev.runway.history_span_secs as f64) / 3600.0
                ),
            });
        }
        RunwayStatus::CapacityChangedReset => {
            items.push(SanitizedUncertaintyItem {
                kind: SummaryUncertaintyKind::PartitionResized,
                summary: "Runway baseline reset after a recent total volume capacity change."
                    .into(),
            });
        }
        _ => {
            if ev.runway.has_large_gap {
                items.push(SanitizedUncertaintyItem {
                    kind: SummaryUncertaintyKind::SparseHistory,
                    summary: format!(
                        "History includes a {:.1}-day gap without measurements (no synthetic points interpolated).",
                        (ev.runway.max_gap_secs as f64) / 86_400.0
                    ),
                });
            }
        }
    }

    items
}

pub fn build_sanitized_measurement_packet(
    ev: &AssembledVolumeEvidence,
) -> SanitizedAiMeasurementPacket {
    let drive_designator = sanitize_drive_designator(ev.volume.drive_letter.as_deref());
    let from_is_baseline = ev
        .comparison
        .as_ref()
        .is_some_and(|c| c.from_snapshot.is_baseline);
    let canonical_question =
        build_canonical_question_label(ev.resolved_intent, &drive_designator, from_is_baseline);

    let snapshot_comparison = ev.comparison.as_ref().map(|comp| {
        let category_deltas = comp
            .category_deltas
            .iter()
            .filter(|c| c.allocated_delta_bytes != 0 || c.files_count_delta != 0)
            .map(|c| SanitizedCategoryDelta {
                category: c.category,
                allocated_delta_bytes: c.allocated_delta_bytes,
                files_count_delta: c.files_count_delta,
            })
            .collect();

        let anonymized_growth_hotspots = comp
            .top_growth_folders
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, h)| SanitizedAnonymizedHotspot {
                rank: idx + 1,
                allocated_delta_bytes: h.allocated_delta_bytes,
                files_count_delta: h.files_count_delta,
                confidence: h.confidence,
            })
            .collect();

        let anonymized_shrinkage_hotspots = comp
            .top_shrinkage_folders
            .iter()
            .take(5)
            .enumerate()
            .map(|(idx, h)| SanitizedAnonymizedHotspot {
                rank: idx + 1,
                allocated_delta_bytes: h.allocated_delta_bytes,
                files_count_delta: h.files_count_delta,
                confidence: h.confidence,
            })
            .collect();

        SanitizedSnapshotComparison {
            from_captured_at_utc: round_iso_to_utc_minute(&comp.from_snapshot.captured_at),
            from_is_baseline: comp.from_snapshot.is_baseline,
            to_captured_at_utc: round_iso_to_utc_minute(&comp.to_snapshot.captured_at),
            windows_free_delta_bytes: comp.windows_free_delta_bytes,
            windows_used_delta_bytes: comp.windows_used_delta_bytes,
            scanned_allocated_delta_bytes: comp.scanned_allocated_delta_bytes,
            measurement_gap_bytes: comp.measurement_gap_bytes,
            measurement_gap_relation: comp.measurement_gap_relation,
            files_count_delta: comp.files_count_delta,
            folders_count_delta: comp.folders_count_delta,
            category_deltas,
            anonymized_growth_hotspots,
            anonymized_shrinkage_hotspots,
        }
    });

    let single_baseline_drift = if ev.comparison.is_none() {
        ev.baseline_snapshot.as_ref().map(|base| {
            let live_free_delta_bytes = match (&ev.volume.capacity, base.volume_free_bytes_at_scan)
            {
                (Some(cap), Some(bf)) => {
                    let d = (cap.free_bytes as i128) - (bf as i128);
                    Some(d.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
                }
                _ => None,
            };
            SanitizedSingleBaselineDrift {
                baseline_captured_at_utc: round_iso_to_utc_minute(&base.captured_at),
                baseline_free_bytes: base.volume_free_bytes_at_scan,
                live_free_delta_bytes,
                baseline_skipped_count: base.skipped_total_count,
            }
        })
    } else {
        None
    };

    let alerts_in_window = ev
        .alerts_for_volume
        .iter()
        .take(5)
        .map(|a| SanitizedAlertMeasurement {
            detected_at_utc: round_iso_to_utc_minute(&a.detected_at),
            dropped_bytes: a.dropped_bytes,
            window_duration_secs: a.window_duration_secs,
        })
        .collect();

    let span_hours_rounded = ((ev.runway.history_span_secs as f64 / 3600.0) * 10.0).round() / 10.0;
    let partition_capacity_changed = ev.runway.previous_total_bytes.is_some()
        || ev
            .comparison
            .as_ref()
            .is_some_and(|c| c.partition_total_changed);

    let runway = SanitizedRunwayMeasurement {
        status: ev.runway.status,
        net_daily_free_change_bytes: ev.runway.net_daily_free_change_bytes,
        days_to_low_space_warning: ev.runway.days_to_low_space_warning,
        days_to_full_depletion: ev.runway.days_to_full_depletion,
        populated_six_hour_buckets: ev.runway.populated_buckets_count,
        required_six_hour_buckets: ev.runway.required_buckets_count,
        history_span_hours: span_hours_rounded,
        has_large_gap_over_72h: ev.runway.has_large_gap,
        partition_capacity_changed,
    };

    SanitizedAiMeasurementPacket {
        schema_version: SANITIZED_SUMMARY_SCHEMA_VERSION.to_string(),
        question_intent: ev.resolved_intent,
        canonical_question,
        unit_system: ev.settings.unit_system,
        drive: SanitizedDriveMeasurements {
            drive_designator,
            drive_type: sanitize_drive_type_str(ev.volume.drive_type).to_string(),
            file_system: sanitize_file_system_str(ev.volume.file_system.as_deref()),
            current_total_bytes: ev.volume.capacity.as_ref().map(|c| c.total_bytes),
            current_free_bytes: ev.volume.capacity.as_ref().map(|c| c.free_bytes),
            measured_at_utc: round_iso_to_utc_minute(&ev.volume.observed_at),
        },
        snapshot_comparison,
        single_baseline_drift,
        alerts_in_window,
        runway,
        uncertainties: build_sanitized_uncertainties(ev),
    }
}

pub fn build_read_only_system_prompt(unit_system: UnitSystem) -> String {
    let unit_desc = match unit_system {
        UnitSystem::WindowsBinary => "Windows binary units (KB, MB, GB, TB based on 1024)",
        UnitSystem::IecBinary => "IEC binary units (KiB, MiB, GiB, TiB based on 1024)",
        UnitSystem::SiDecimal => "SI decimal units (kB, MB, GB, TB based on 1000)",
    };
    format!(
        "You are GRAVITY's read-only storage measurement explainer. Explain ONLY the recorded numeric measurements and uncertainty disclosures in the user's JSON packet in 2 to 4 concise paragraphs using {unit_desc}. Cite the drive designator and UTC dates accurately. Distinguish Windows volume-wide capacity deltas from scanned folder deltas, label any measurementGapBytes neutrally as a difference between measurements, and carry through every uncertainty item (unreadable folders, skipped paths, >200-file grouped remainders, or insufficient runway history) without inventing folder names, file paths, outside-scan attributions, shell commands, or deletion actions."
    )
}

fn push_forbidden_candidate(out: &mut Vec<String>, candidate: &str) {
    let trimmed = candidate.trim();
    if trimmed.len() < 3 {
        return;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !trimmed.contains('\\')
        && !trimmed.contains('/')
        && !trimmed.contains(':')
        && SCHEMA_ALLOWED_WORDS.contains(&lower.as_str())
    {
        return;
    }
    if !out
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(trimmed))
    {
        out.push(trimmed.to_string());
    }
}

pub fn collect_forbidden_local_strings(ev: &AssembledVolumeEvidence) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    push_forbidden_candidate(&mut out, &ev.volume.volume_id);
    push_forbidden_candidate(&mut out, &ev.volume.mount_point);
    if let Some(ref lbl) = ev.volume.label {
        push_forbidden_candidate(&mut out, lbl);
    }
    for env_var in ["USERNAME", "USER", "LOGNAME"] {
        if let Ok(username) = std::env::var(env_var) {
            push_forbidden_candidate(&mut out, &username);
        }
    }

    if let Some(ref comp) = ev.comparison {
        if let Some(ref lbl) = comp.from_snapshot.label {
            push_forbidden_candidate(&mut out, lbl);
        }
        if let Some(ref lbl) = comp.to_snapshot.label {
            push_forbidden_candidate(&mut out, lbl);
        }
        for h in comp
            .top_growth_folders
            .iter()
            .chain(comp.top_shrinkage_folders.iter())
            .chain(comp.coverage_changed_folders.iter())
        {
            push_forbidden_candidate(&mut out, &h.display_path);
            push_forbidden_candidate(&mut out, &h.relative_path);
            push_forbidden_candidate(&mut out, &h.name);
        }
    }

    if let Some(ref scan) = ev.latest_scan_summary {
        for entry in &scan.top_entries {
            push_forbidden_candidate(&mut out, &entry.relative_path);
            push_forbidden_candidate(&mut out, &entry.name);
        }
        for skip in &scan.skipped_samples {
            push_forbidden_candidate(&mut out, &skip.path);
        }
    }

    out
}

fn inspect_json_value_for_paths(val: &Value, forbidden_lower: &[String]) -> Result<(), String> {
    match val {
        Value::String(s) => {
            if s.contains('\\') {
                return Err(
                    "Redaction check failed: Windows path separator ('\\') detected in outbound payload."
                        .into(),
                );
            }
            if s.contains(":/") {
                return Err(
                    "Redaction check failed: drive-rooted path detected in outbound payload."
                        .into(),
                );
            }
            let lower = s.to_ascii_lowercase();
            if lower.contains("vol:{")
                || lower.contains("serial:")
                || lower.contains("mount:")
                || lower.contains("\\\\?\\")
            {
                return Err(
                    "Redaction check failed: local volume identifier detected in outbound payload."
                        .into(),
                );
            }
            if s.matches('/').count() >= 2 {
                return Err(
                    "Redaction check failed: multi-segment directory path detected in outbound payload."
                        .into(),
                );
            }
            for forbidden in forbidden_lower {
                if lower.contains(forbidden) {
                    return Err(
                        "Redaction check failed: local folder, label, or user token detected in outbound payload."
                            .into(),
                    );
                }
            }
            Ok(())
        }
        Value::Array(arr) => {
            for item in arr {
                inspect_json_value_for_paths(item, forbidden_lower)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for (k, v) in map {
                if k.contains('\\') || k.contains('/') {
                    return Err(
                        "Redaction check failed: path character detected in JSON key.".into(),
                    );
                }
                inspect_json_value_for_paths(v, forbidden_lower)?;
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

pub fn verify_no_local_paths_in_payload(
    json_str: &str,
    forbidden_local_strings: &[String],
) -> Result<(), String> {
    if json_str.len() > 32 * 1024 {
        return Err("Outbound AI payload exceeds maximum allowed 32 KiB measurement cap.".into());
    }
    let parsed: Value = serde_json::from_str(json_str)
        .map_err(|e| format!("Outbound AI payload is not valid JSON: {e}"))?;

    let forbidden_lower: Vec<String> = forbidden_local_strings
        .iter()
        .map(|s| s.to_ascii_lowercase())
        .collect();

    inspect_json_value_for_paths(&parsed, &forbidden_lower)
}
