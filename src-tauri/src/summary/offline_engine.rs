#![forbid(unsafe_code)]

use chrono::{DateTime, SecondsFormat, Utc};

use crate::domain::detective::{
    DiffConfidence, FolderHotspotItem, MeasurementGapRelation, SnapshotComparisonOverview,
    SnapshotSummary,
};
use crate::domain::monitoring::{format_bytes_for_unit, format_period_brief};
use crate::domain::runway::RunwayStatus;
use crate::domain::settings::UnitSystem;
use crate::domain::summary::{
    BuiltInStorageSummary, SummaryEvidenceFact, SummaryLocalHotspotRef, SummaryQuestionIntent,
    SummaryUncertaintyKind, SummaryUncertaintyNotice,
};
use crate::summary::evidence::AssembledVolumeEvidence;

pub fn format_utc_human(iso: &str) -> String {
    if let Ok(dt) = DateTime::parse_from_rfc3339(iso) {
        dt.with_timezone(&Utc)
            .format("%Y-%m-%d %H:%M UTC")
            .to_string()
    } else {
        iso.to_string()
    }
}

pub fn format_signed_bytes(delta: i64, unit: UnitSystem) -> String {
    if delta == 0 {
        return "0 B".to_string();
    }
    let mag = delta.unsigned_abs();
    let formatted = format_bytes_for_unit(mag, unit);
    if delta > 0 {
        format!("+{formatted}")
    } else {
        format!("-{formatted}")
    }
}

fn snapshot_short_title(snap: &SnapshotSummary) -> String {
    if let Some(ref lbl) = snap.label {
        if snap.is_baseline {
            format!("Baseline ({lbl})")
        } else {
            lbl.clone()
        }
    } else if snap.is_baseline {
        "Pinned Baseline".to_string()
    } else {
        "Saved Snapshot".to_string()
    }
}

fn map_hotspot_local(item: &FolderHotspotItem) -> SummaryLocalHotspotRef {
    SummaryLocalHotspotRef {
        display_path: item.display_path.clone(),
        relative_path: item.relative_path.clone(),
        allocated_delta_bytes: item.allocated_delta_bytes,
        files_count_delta: item.files_count_delta,
        confidence: item.confidence,
    }
}

fn collect_local_hotspots(comp: &SnapshotComparisonOverview) -> Vec<SummaryLocalHotspotRef> {
    let mut out: Vec<SummaryLocalHotspotRef> = Vec::new();
    for item in comp.top_growth_folders.iter().take(4) {
        out.push(map_hotspot_local(item));
    }
    for item in comp.top_shrinkage_folders.iter().take(2) {
        if !out.iter().any(|h| h.relative_path == item.relative_path) {
            out.push(map_hotspot_local(item));
        }
    }
    for item in comp.coverage_changed_folders.iter().take(2) {
        if !out.iter().any(|h| h.relative_path == item.relative_path) {
            out.push(map_hotspot_local(item));
        }
    }
    out
}

fn describe_measurement_gap(comp: &SnapshotComparisonOverview, unit: UnitSystem) -> String {
    match (comp.measurement_gap_bytes, comp.measurement_gap_relation) {
        (_, MeasurementGapRelation::WindowsUnavailable) | (None, _) => {
            "Windows volume-wide usage at scan time was unavailable for arithmetic comparison."
                .to_string()
        }
        (Some(0), _) | (_, MeasurementGapRelation::ExactMatch) => {
            "0 B difference between measured Windows usage change and scanned folder allocation change."
                .to_string()
        }
        (Some(gap), MeasurementGapRelation::WindowsHigherThanScanned) => {
            let gap_str = format_signed_bytes(gap, unit);
            if comp.has_coverage_uncertainty {
                format!(
                    "{gap_str} difference between measurements (Windows usage delta minus scanned folder delta; scan coverage changed across snapshots, so this gap is reported neutrally without attributing extra usage outside the scan)."
                )
            } else {
                format!(
                    "{gap_str} difference between measurements (Windows volume-wide usage delta minus user-readable scanned folder delta)."
                )
            }
        }
        (Some(gap), MeasurementGapRelation::ScannedHigherThanWindows) => {
            let gap_str = format_signed_bytes(gap, unit);
            format!(
                "{gap_str} difference between measurements (scanned folder delta exceeded net Windows volume-wide usage delta)."
            )
        }
    }
}

pub fn collect_uncertainties(ev: &AssembledVolumeEvidence) -> Vec<SummaryUncertaintyNotice> {
    let unit = ev.settings.unit_system;
    let mut notices: Vec<SummaryUncertaintyNotice> = Vec::new();

    if ev.requested_non_read_only_action {
        notices.push(SummaryUncertaintyNotice {
            kind: SummaryUncertaintyKind::ReadOnlyScopeNote,
            title: "Read-Only Storage Summary".into(),
            detail: "Storage summaries and optional AI explanations are strictly read-only: they have zero file-system, shell, or Cleanup execution access. To review or quarantine temporary files manually, open Cleanup.".into(),
        });
    }

    if let Some(ref comp) = ev.comparison {
        let cov = &comp.coverage_summary;
        if cov.newly_unreadable_folders_count > 0 {
            let lost_bytes = format_bytes_for_unit(cov.newly_unreadable_baseline_bytes, unit);
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::CoverageChanged,
                title: format!(
                    "Uncertain · {} Newly Unreadable Folder{}",
                    cov.newly_unreadable_folders_count,
                    if cov.newly_unreadable_folders_count == 1 { "" } else { "s" }
                ),
                detail: format!(
                    "{} folder{} ({} in the earlier snapshot) could not be read in the newer scan (for example due to AccessDenied permissions). GRAVITY treats lost scan coverage as measurement uncertainty rather than verified deletion or extra usage outside the scan.",
                    cov.newly_unreadable_folders_count,
                    if cov.newly_unreadable_folders_count == 1 { "" } else { "s" },
                    lost_bytes
                ),
            });
        }

        if cov.newly_readable_folders_count > 0 {
            let gained_bytes = format_bytes_for_unit(cov.newly_readable_target_bytes, unit);
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::CoverageChanged,
                title: format!(
                    "Coverage Changed · {} Newly Readable Folder{}",
                    cov.newly_readable_folders_count,
                    if cov.newly_readable_folders_count == 1 { "" } else { "s" }
                ),
                detail: format!(
                    "{} folder{} ({} in the newer snapshot) was skipped in the earlier scan and became readable later, so part of the scanned change reflects expanded scan visibility rather than newly written data.",
                    cov.newly_readable_folders_count,
                    if cov.newly_readable_folders_count == 1 { "" } else { "s" },
                    gained_bytes
                ),
            });
        }

        if cov.from_skipped_total > 0 || cov.to_skipped_total > 0 {
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::SkippedPaths,
                title: "Skipped Protected or Reparse Paths".into(),
                detail: format!(
                    "Comparison snapshots recorded {} skipped path(s) in the earlier scan and {} skipped path(s) in the newer scan (permission-restricted directories or non-traversed NTFS junctions/reparse points).",
                    cov.from_skipped_total, cov.to_skipped_total
                ),
            });
        }

        if cov.grouped_remainder_folders_count > 0 {
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::GroupedFiles,
                title: format!(
                    "Grouped Smaller Files in {} Folder{}",
                    cov.grouped_remainder_folders_count,
                    if cov.grouped_remainder_folders_count == 1 { "" } else { "s" }
                ),
                detail: format!(
                    "{} changed folder{} contained more than 200 files, so tail files beyond the top 200 are aggregated as a grouped remainder. GRAVITY compares exact relative paths and does not guess file renames or moves across folders.",
                    cov.grouped_remainder_folders_count,
                    if cov.grouped_remainder_folders_count == 1 { "" } else { "s" }
                ),
            });
        }

        if comp.partition_total_changed {
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::PartitionResized,
                title: "Partition Capacity Changed Between Snapshots".into(),
                detail: "Total Windows volume capacity changed between the two snapshots, so net free-space change reflects both partition resizing and file-system activity.".into(),
            });
        }
    } else if ev.snapshots.len() == 1 {
        if let Some(ref base) = ev.baseline_snapshot {
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::SingleBaselineOnly,
                title: "Single Saved Baseline Snapshot (No Second Snapshot Yet)".into(),
                detail: format!(
                    "One baseline snapshot is saved ({}), so GRAVITY can measure exact volume-wide Windows free/used space drift since that timestamp, but needs a second manual scan snapshot to rank specific folders or file categories.",
                    format_utc_human(&base.captured_at)
                ),
            });
            if base.skipped_total_count > 0 {
                notices.push(SummaryUncertaintyNotice {
                    kind: SummaryUncertaintyKind::SkippedPaths,
                    title: "Skipped Paths in Baseline Scan".into(),
                    detail: format!(
                        "The saved baseline recorded {} skipped path(s) ({} access denied, {} reparse/junctions skipped, {} I/O errors).",
                        base.skipped_total_count,
                        base.skipped_access_denied_count,
                        base.skipped_reparse_count,
                        base.skipped_io_error_count
                    ),
                });
            }
        }
    } else {
        notices.push(SummaryUncertaintyNotice {
            kind: SummaryUncertaintyKind::NoBaselineYet,
            title: "No Saved Baseline Snapshot Yet".into(),
            detail: "No historical scan snapshot has been saved for this drive yet, so folder-by-folder change attribution since a baseline is unavailable until a manual scan is completed and saved.".into(),
        });
        if let Some(ref scan) = ev.latest_scan_summary {
            let skipped_total = scan
                .skipped_access_denied_count
                .saturating_add(scan.skipped_reparse_count)
                .saturating_add(scan.skipped_io_error_count);
            if skipped_total > 0 {
                notices.push(SummaryUncertaintyNotice {
                    kind: SummaryUncertaintyKind::SkippedPaths,
                    title: "Skipped Paths in Latest Unsaved Scan".into(),
                    detail: format!(
                        "The latest scan ({}) skipped {} protected or reparse path(s).",
                        format_utc_human(&scan.finished_at),
                        skipped_total
                    ),
                });
            }
        }
    }

    match ev.runway.status {
        RunwayStatus::InsufficientHistory => {
            notices.push(SummaryUncertaintyNotice {
                kind: SummaryUncertaintyKind::SparseHistory,
                title: "Insufficient Free-Space History for Runway Projection".into(),
                detail: format!(
                    "Runway forecasting requires >= 24h of measured Windows free-space history across >= {} distinct 6-hour buckets (currently {} of {} buckets spanning {:.1}h).",
                    ev.runway.required_buckets_count,
                    ev.runway.populated_buckets_count,
                    ev.runway.required_buckets_count,
                    (ev.runway.history_span_secs as f64) / 3600.0
                ),
            });
        }
        RunwayStatus::CapacityChangedReset => {
            if !notices
                .iter()
                .any(|n| n.kind == SummaryUncertaintyKind::PartitionResized)
            {
                notices.push(SummaryUncertaintyNotice {
                    kind: SummaryUncertaintyKind::PartitionResized,
                    title: "Runway Baseline Reset After Capacity Change".into(),
                    detail: ev.runway.explanation.clone(),
                });
            }
        }
        _ => {
            if ev.runway.has_large_gap || ev.runway.is_latest_observation_stale {
                notices.push(SummaryUncertaintyNotice {
                    kind: SummaryUncertaintyKind::SparseHistory,
                    title: "Gaps or Stale Readings in Free-Space History".into(),
                    detail: format!(
                        "Recorded capacity history includes {} without synthetic interpolation.",
                        if ev.runway.has_large_gap {
                            format!(
                                "an offline gap of {:.1} days",
                                (ev.runway.max_gap_secs as f64) / 86_400.0
                            )
                        } else {
                            "a latest reading older than 7 days".to_string()
                        }
                    ),
                });
            }
        }
    }

    notices
}

fn build_runway_fact_value(ev: &AssembledVolumeEvidence) -> String {
    let unit = ev.settings.unit_system;
    match ev.runway.status {
        RunwayStatus::Depleting => {
            let pace = ev
                .runway
                .net_daily_free_change_bytes
                .map(|b| format!("{}/day", format_signed_bytes(b, unit)))
                .unwrap_or_else(|| "downward pace".into());
            let zero_days = ev
                .runway
                .days_to_full_depletion
                .map(|d| format!("~{d:.1} days to 0 B"))
                .unwrap_or_else(|| "depleting".into());
            let low_note = ev
                .runway
                .days_to_low_space_warning
                .map(|d| format!(" (~{d:.1} days to 10% free warning)"))
                .unwrap_or_default();
            format!("Depleting at {pace}: {zero_days}{low_note}")
        }
        RunwayStatus::Stable => {
            let pace = ev
                .runway
                .net_daily_free_change_bytes
                .map(|b| format!(" ({}/day median drift)", format_signed_bytes(b, unit)))
                .unwrap_or_default();
            format!("Stable — no depletion projected{pace}")
        }
        RunwayStatus::Growing => {
            let pace = ev
                .runway
                .net_daily_free_change_bytes
                .map(|b| format!(" ({}/day)", format_signed_bytes(b, unit)))
                .unwrap_or_default();
            format!("Free space increasing{pace}")
        }
        RunwayStatus::InsufficientHistory => format!(
            "Insufficient history ({} of {} six-hour buckets over {:.1}h; requires >= 24h)",
            ev.runway.populated_buckets_count,
            ev.runway.required_buckets_count,
            (ev.runway.history_span_secs as f64) / 3600.0
        ),
        RunwayStatus::CapacityChangedReset => {
            "Reset after volume capacity change (collecting 24h post-resize history)".into()
        }
        RunwayStatus::VolumeUnavailable => "Volume capacity currently unavailable".into(),
    }
}

pub fn build_built_in_summary(ev: &AssembledVolumeEvidence) -> BuiltInStorageSummary {
    let unit = ev.settings.unit_system;
    let drive_name = &ev.volume.display_name;
    let mount = &ev.volume.mount_point;
    let live_iso = ev.volume.observed_at.clone();
    let live_human = format_utc_human(&live_iso);
    let generated_at = ev.evaluated_at.to_rfc3339_opts(SecondsFormat::Millis, true);

    let uncertainties = collect_uncertainties(ev);
    let mut evidence_facts: Vec<SummaryEvidenceFact> = Vec::new();

    if let Some(ref cap) = ev.volume.capacity {
        evidence_facts.push(SummaryEvidenceFact {
            label: format!("Live Windows Capacity ({drive_name})"),
            value: format!(
                "{} free · {} used of {} ({:.1}% used)",
                format_bytes_for_unit(cap.free_bytes, unit),
                format_bytes_for_unit(cap.used_bytes, unit),
                format_bytes_for_unit(cap.total_bytes, unit),
                cap.percent_used
            ),
            source_note: format!("Measured via Windows GetDiskSpaceInformationW at {live_human}"),
        });
    } else {
        evidence_facts.push(SummaryEvidenceFact {
            label: format!("Live Windows Capacity ({drive_name})"),
            value: "Unavailable".into(),
            source_note: ev
                .volume
                .status_message
                .clone()
                .unwrap_or_else(|| format!("Drive status {:?} at {live_human}", ev.volume.status)),
        });
    }

    let mut from_timestamp: Option<String> = None;
    let mut from_label: Option<String> = None;
    let to_timestamp: Option<String>;
    let to_label: Option<String>;
    let mut local_hotspots: Vec<SummaryLocalHotspotRef> = Vec::new();
    let mut answer_paragraphs: Vec<String> = Vec::new();
    let mut suggested_next_steps: Vec<String> = Vec::new();

    let headline = if let Some(ref comp) = ev.comparison {
        from_timestamp = Some(comp.from_snapshot.captured_at.clone());
        from_label = Some(snapshot_short_title(&comp.from_snapshot));
        to_timestamp = Some(comp.to_snapshot.captured_at.clone());
        to_label = Some(snapshot_short_title(&comp.to_snapshot));
        local_hotspots = collect_local_hotspots(comp);

        let from_dt_str = format_utc_human(&comp.from_snapshot.captured_at);
        let to_dt_str = format_utc_human(&comp.to_snapshot.captured_at);
        let scanned_delta_str = format_signed_bytes(comp.scanned_allocated_delta_bytes, unit);
        let win_used_str = comp
            .windows_used_delta_bytes
            .map(|d| format_signed_bytes(d, unit))
            .unwrap_or_else(|| "unavailable".into());
        let win_free_str = comp
            .windows_free_delta_bytes
            .map(|d| format_signed_bytes(d, unit))
            .unwrap_or_else(|| "unavailable".into());

        evidence_facts.push(SummaryEvidenceFact {
            label: "Measured Windows Change Across Snapshots".into(),
            value: format!("Used {win_used_str} · Free {win_free_str}"),
            source_note: format!(
                "{} ({from_dt_str}) → {} ({to_dt_str})",
                snapshot_short_title(&comp.from_snapshot),
                snapshot_short_title(&comp.to_snapshot)
            ),
        });

        evidence_facts.push(SummaryEvidenceFact {
            label: "Scanned Folder Allocation Change".into(),
            value: format!(
                "{scanned_delta_str} ({:+} files, {:+} folders)",
                comp.files_count_delta, comp.folders_count_delta
            ),
            source_note: "Exact relative-path tree diff across user-readable scanned directories"
                .into(),
        });

        evidence_facts.push(SummaryEvidenceFact {
            label: "Difference Between Measurements".into(),
            value: comp
                .measurement_gap_bytes
                .map(|g| format_signed_bytes(g, unit))
                .unwrap_or_else(|| "Unavailable".into()),
            source_note: describe_measurement_gap(comp, unit),
        });

        let top_cats: Vec<String> = comp
            .category_deltas
            .iter()
            .filter(|c| c.allocated_delta_bytes != 0)
            .take(3)
            .map(|c| {
                format!(
                    "{} ({})",
                    c.category.label(),
                    format_signed_bytes(c.allocated_delta_bytes, unit)
                )
            })
            .collect();
        if !top_cats.is_empty() {
            evidence_facts.push(SummaryEvidenceFact {
                label: "Top File-Category Shifts".into(),
                value: top_cats.join(" · "),
                source_note: "Aggregated from scanned file extensions across both snapshots".into(),
            });
        }

        // Paragraph 1: Core Windows vs. scanned comparison with exact dates
        let p1 = if let (Some(win_used), Some(win_free)) =
            (comp.windows_used_delta_bytes, comp.windows_free_delta_bytes)
        {
            let gap_clause = match comp.measurement_gap_bytes {
                Some(0) => {
                    "matching the scanned folder change with a 0 B difference between measurements"
                        .to_string()
                }
                Some(gap) => format!(
                    "leaving a {} difference between measurements",
                    format_signed_bytes(gap, unit)
                ),
                None => String::new(),
            };
            format!(
                "Between {from_dt_str} ({}) and {to_dt_str} ({}) on {drive_name} ({mount}), Windows volume-wide used space changed by {} (free space {}) while user-readable scanned folders changed by {}{}{}.",
                snapshot_short_title(&comp.from_snapshot),
                snapshot_short_title(&comp.to_snapshot),
                format_signed_bytes(win_used, unit),
                format_signed_bytes(win_free, unit),
                scanned_delta_str,
                if gap_clause.is_empty() { "" } else { ", " },
                gap_clause
            )
        } else {
            format!(
                "Between {from_dt_str} and {to_dt_str} on {drive_name} ({mount}), user-readable scanned folders changed by {scanned_delta_str} ({:+} files).",
                comp.files_count_delta
            )
        };
        answer_paragraphs.push(p1);

        // Paragraph 2: Hotspot drivers & coverage uncertainty
        let mut driver_parts: Vec<String> = Vec::new();
        if !comp.top_growth_folders.is_empty() {
            let growth_list: Vec<String> = comp
                .top_growth_folders
                .iter()
                .take(3)
                .map(|f| {
                    let unc_tag = if f.confidence != DiffConfidence::Verified {
                        " [uncertain]"
                    } else {
                        ""
                    };
                    format!(
                        "{} ({}{})",
                        f.display_path,
                        format_signed_bytes(f.allocated_delta_bytes, unit),
                        unc_tag
                    )
                })
                .collect();
            driver_parts.push(format!(
                "Largest recorded folder growth: {}.",
                growth_list.join(", ")
            ));
        }
        if !comp.top_shrinkage_folders.is_empty() {
            let shrink_list: Vec<String> = comp
                .top_shrinkage_folders
                .iter()
                .take(2)
                .map(|f| {
                    format!(
                        "{} ({})",
                        f.display_path,
                        format_signed_bytes(f.allocated_delta_bytes, unit)
                    )
                })
                .collect();
            driver_parts.push(format!(
                "Largest recorded reductions: {}.",
                shrink_list.join(", ")
            ));
        }
        if comp.coverage_summary.newly_unreadable_folders_count > 0 {
            driver_parts.push(format!(
                "{} folder(s) totaling {} in the earlier snapshot became unreadable in the newer scan; GRAVITY reports this visibility loss as uncertainty without attributing extra usage to locations outside the scan.",
                comp.coverage_summary.newly_unreadable_folders_count,
                format_bytes_for_unit(comp.coverage_summary.newly_unreadable_baseline_bytes, unit)
            ));
        }
        if !driver_parts.is_empty() {
            answer_paragraphs.push(driver_parts.join(" "));
        }

        // Post-snapshot live drift if `live` differs materially from `to_snapshot`
        if let (Some(ref live_cap), Some(snap_free)) = (
            &ev.volume.capacity,
            comp.to_snapshot.volume_free_bytes_at_scan,
        ) {
            let post_snap_free_delta = (live_cap.free_bytes as i128) - (snap_free as i128);
            let post_i64 = post_snap_free_delta.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
            if post_i64.unsigned_abs() >= 64 * 1024 * 1024 {
                answer_paragraphs.push(format!(
                    "Since the newer snapshot ({to_dt_str}), live Windows free space at {live_human} shifted by an additional {} (currently {} free). Run a new manual scan and save a snapshot to see which folders changed after {to_dt_str}.",
                    format_signed_bytes(post_i64, unit),
                    format_bytes_for_unit(live_cap.free_bytes, unit)
                ));
                suggested_next_steps.push(format!(
                    "Run a manual scan on {drive_name} if you want to attribute free-space changes after {to_dt_str}."
                ));
            }
        }

        match ev.resolved_intent {
            SummaryQuestionIntent::RunwayOutlook => {
                format!("{drive_name}: {}", ev.runway.headline)
            }
            SummaryQuestionIntent::RecentDrops if !ev.alerts_for_volume.is_empty() => {
                let latest_alert = &ev.alerts_for_volume[0];
                format!(
                    "{drive_name} recorded {} sudden free-space alert(s); latest lost {} over {}",
                    ev.alerts_for_volume.len(),
                    format_bytes_for_unit(latest_alert.dropped_bytes, unit),
                    format_period_brief(latest_alert.window_duration_secs)
                )
            }
            _ => {
                if let Some(win_used) = comp.windows_used_delta_bytes {
                    if win_used == 0 && comp.coverage_summary.newly_unreadable_folders_count > 0 {
                        format!(
                            "{drive_name}: 0 B Windows usage change ({from_dt_str} → {to_dt_str}), with {} newly unreadable folder(s)",
                            comp.coverage_summary.newly_unreadable_folders_count
                        )
                    } else {
                        format!(
                            "{drive_name}: Windows used space {} · Scanned folders {} ({from_dt_str} → {to_dt_str})",
                            format_signed_bytes(win_used, unit),
                            scanned_delta_str
                        )
                    }
                } else {
                    format!(
                        "{drive_name}: Scanned folders {scanned_delta_str} ({from_dt_str} → {to_dt_str})"
                    )
                }
            }
        }
    } else if let Some(ref base) = ev.baseline_snapshot {
        // Exactly 1 saved baseline snapshot
        from_timestamp = Some(base.captured_at.clone());
        from_label = Some(snapshot_short_title(base));
        to_timestamp = Some(live_iso.clone());
        to_label = Some("Live Windows Reading".into());

        let base_dt_str = format_utc_human(&base.captured_at);
        let live_free_delta_opt = match (&ev.volume.capacity, base.volume_free_bytes_at_scan) {
            (Some(cap), Some(base_free)) => {
                let diff = (cap.free_bytes as i128) - (base_free as i128);
                Some(diff.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
            }
            _ => None,
        };

        if let Some(free_delta) = live_free_delta_opt {
            let used_delta = -free_delta;
            evidence_facts.push(SummaryEvidenceFact {
                label: "Windows Drift Since Saved Baseline".into(),
                value: format!(
                    "Free {} · Used {}",
                    format_signed_bytes(free_delta, unit),
                    format_signed_bytes(used_delta, unit)
                ),
                source_note: format!(
                    "Baseline ({base_dt_str}) → Live Windows reading ({live_human})"
                ),
            });
            answer_paragraphs.push(format!(
                "Since your saved baseline on {base_dt_str}, {drive_name} ({mount}) Windows free space changed by {} (used space {}) as of {live_human}. Because only one snapshot is saved on {drive_name}, folder-by-folder attribution requires running a second manual scan and saving a comparison snapshot.",
                format_signed_bytes(free_delta, unit),
                format_signed_bytes(used_delta, unit)
            ));
        } else {
            answer_paragraphs.push(format!(
                "One baseline snapshot is saved for {drive_name} ({mount}) at {base_dt_str} ({} scanned across {} files). Run a second manual scan and save a snapshot to compare folder-level changes.",
                format_bytes_for_unit(base.scanned_allocated_bytes, unit),
                base.files_count
            ));
        }

        suggested_next_steps.push(format!(
            "Run a manual scan on {drive_name} and save a second snapshot to rank which folders grew or shrank since {base_dt_str}."
        ));

        match ev.resolved_intent {
            SummaryQuestionIntent::RunwayOutlook => format!("{drive_name}: {}", ev.runway.headline),
            _ => match live_free_delta_opt {
                Some(fd) => format!(
                    "{drive_name}: Windows free space {} since baseline ({base_dt_str} → {live_human})",
                    format_signed_bytes(fd, unit)
                ),
                None => format!("{drive_name}: Single baseline saved at {base_dt_str}"),
            },
        }
    } else {
        // 0 saved snapshots
        to_timestamp = Some(live_iso.clone());
        to_label = Some("Live Windows Reading".into());

        if let Some(ref scan) = ev.latest_scan_summary {
            let scan_dt = format_utc_human(&scan.finished_at);
            evidence_facts.push(SummaryEvidenceFact {
                label: "Latest Unsaved Manual Scan".into(),
                value: format!(
                    "{} allocated across {} files ({} folders)",
                    format_bytes_for_unit(scan.scanned_allocated_bytes, unit),
                    scan.files_count,
                    scan.folders_count
                ),
                source_note: format!(
                    "Completed at {scan_dt} (not yet saved as a baseline snapshot)"
                ),
            });
            answer_paragraphs.push(format!(
                "{drive_name} ({mount}) has no saved baseline snapshot yet. Its latest manual scan at {scan_dt} measured {} across {} files, and live Windows capacity at {live_human} reports {}.",
                format_bytes_for_unit(scan.scanned_allocated_bytes, unit),
                scan.files_count,
                ev.volume
                    .capacity
                    .as_ref()
                    .map(|c| format!("{} free of {}", format_bytes_for_unit(c.free_bytes, unit), format_bytes_for_unit(c.total_bytes, unit)))
                    .unwrap_or_else(|| "unavailable capacity".into())
            ));
            suggested_next_steps.push(format!(
                "Save the latest scan on {drive_name} as a Baseline Snapshot in Storage Detective to track future changes."
            ));
        } else {
            answer_paragraphs.push(format!(
                "No manual folder scan or baseline snapshot has been saved for {drive_name} ({mount}) yet. Live Windows capacity at {live_human} reports {}.",
                ev.volume
                    .capacity
                    .as_ref()
                    .map(|c| format!(
                        "{} free ({} used of {})",
                        format_bytes_for_unit(c.free_bytes, unit),
                        format_bytes_for_unit(c.used_bytes, unit),
                        format_bytes_for_unit(c.total_bytes, unit)
                    ))
                    .unwrap_or_else(|| "capacity currently unavailable".into())
            ));
            suggested_next_steps.push(format!(
                "Run a manual scan on {drive_name} to establish your pinned baseline snapshot."
            ));
        }

        match ev.resolved_intent {
            SummaryQuestionIntent::RunwayOutlook => format!("{drive_name}: {}", ev.runway.headline),
            _ => format!("{drive_name}: Live Windows capacity measured at {live_human} (no baseline saved yet)"),
        }
    };

    // Alerts & Recent Drops evidence + narrative
    if !ev.alerts_for_volume.is_empty() {
        let latest = &ev.alerts_for_volume[0];
        let alert_dt = format_utc_human(&latest.detected_at);
        let drop_str = format_bytes_for_unit(latest.dropped_bytes, unit);
        let dur_str = format_period_brief(latest.window_duration_secs);
        evidence_facts.push(SummaryEvidenceFact {
            label: "Recorded Sudden-Drop Alerts".into(),
            value: format!(
                "{} alert(s) · Latest: -{} over {} at {alert_dt}",
                ev.alerts_for_volume.len(),
                drop_str,
                dur_str
            ),
            source_note:
                "Lightweight background capacity check (folder attribution requires manual scan)"
                    .into(),
        });
        if ev.resolved_intent == SummaryQuestionIntent::RecentDrops || !latest.acknowledged {
            answer_paragraphs.push(format!(
                "Background monitoring recorded {} sudden free-space drop alert(s) on {drive_name}; the most recent detected a {} loss over {} at {alert_dt}. Because background checks sample volume-wide capacity without scanning directories, compare snapshots spanning that timestamp to pinpoint folder changes.",
                ev.alerts_for_volume.len(),
                drop_str,
                dur_str
            ));
        }
    } else {
        evidence_facts.push(SummaryEvidenceFact {
            label: "Recorded Sudden-Drop Alerts".into(),
            value: if ev.monitoring_enabled_for_volume {
                "0 alerts recorded (monitoring active)".into()
            } else {
                "0 alerts recorded (background monitoring off for this drive)".into()
            },
            source_note: "Checked against local storage_alerts history".into(),
        });
        if ev.resolved_intent == SummaryQuestionIntent::RecentDrops {
            answer_paragraphs.push(format!(
                "No sudden-drop alerts have been recorded for {drive_name} ({}). Across {} recorded capacity observation(s) in the trailing 30 days, use History & Trends or manual snapshots to inspect gradual changes.",
                if ev.monitoring_enabled_for_volume {
                    "background monitoring is enabled"
                } else {
                    "background monitoring is currently off for this drive"
                },
                ev.observations_30d.len()
            ));
        }
    }

    // Runway evidence + narrative
    evidence_facts.push(SummaryEvidenceFact {
        label: "Storage Runway Forecast".into(),
        value: build_runway_fact_value(ev),
        source_note: format!(
            "{} observation(s) across {} six-hour bucket(s) (cleanup-independent)",
            ev.runway.observations_in_epoch_count, ev.runway.populated_buckets_count
        ),
    });

    answer_paragraphs.push(format!(
        "Runway outlook ({live_human}): {} {}",
        ev.runway.headline, ev.runway.explanation
    ));

    if !local_hotspots.is_empty() {
        suggested_next_steps.push(
            "Select any local hotspot folder below to inspect its exact file-level diff in Storage Detective."
                .into(),
        );
    }
    if !ev.monitoring_enabled_for_volume && ev.runway.status == RunwayStatus::InsufficientHistory {
        suggested_next_steps.push(format!(
            "Optional: enable lightweight background monitoring for {drive_name} in History & Trends to build >= 24h of automatic capacity readings."
        ));
    }

    BuiltInStorageSummary {
        volume_id: ev.volume.volume_id.clone(),
        drive_display_name: drive_name.clone(),
        mount_point: mount.clone(),
        resolved_intent: ev.resolved_intent,
        interpreted_question: ev.interpreted_question.clone(),
        generated_at,
        from_timestamp,
        from_label,
        to_timestamp,
        to_label,
        live_measured_at: live_iso,
        headline,
        answer_paragraphs,
        evidence_facts,
        local_hotspots,
        uncertainties,
        suggested_next_steps,
    }
}
