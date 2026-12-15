#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{DateTime, Duration, SecondsFormat, Utc};

use crate::db::{
    monitoring_repo::{self, MonitoredCheckUpdate, MAX_RECENT_ALERTS_LISTED},
    observations_repo, settings_repo, volumes_repo, Database,
};
use crate::domain::drive::{VolumeInfo, VolumeStatus};
use crate::domain::error::{AppError, AppResult};
use crate::domain::monitoring::{
    compute_drop_window_secs, format_bytes_for_unit, format_period_brief, MonitoredDriveStatus,
    MonitoredVolumeState, MonitoringStatusSnapshot, StorageDropAlert, TrayDriveLine, TrayMenuState,
};
use crate::domain::settings::UserSettings;
use crate::platform::{DriveProvider, TrayBridge};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleSource {
    ScheduledMonitor,
    ManualCheck,
}

impl SampleSource {
    pub const fn as_db_str(self) -> &'static str {
        match self {
            Self::ScheduledMonitor => "scheduled_monitor",
            Self::ManualCheck => "manual_check",
        }
    }
}

#[derive(Debug, Clone)]
pub struct SamplingPassOutcome {
    pub sampled_volume_ids: Vec<String>,
    pub new_alerts: Vec<StorageDropAlert>,
    pub resumed_from_sleep: bool,
    pub status: MonitoringStatusSnapshot,
    pub tray_state: TrayMenuState,
}

fn format_short_checked_label(iso: Option<&str>) -> String {
    let Some(raw) = iso else {
        return "Not checked yet".to_string();
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        let local = dt.with_timezone(&chrono::Local);
        return format!("Checked {}", local.format("%H:%M"));
    }
    "Checked recently".to_string()
}

fn max_iso_bound<'a>(a: &'a str, b: Option<&'a str>, c: Option<&'a str>) -> &'a str {
    let mut best = a;
    if let Some(b_val) = b {
        if b_val > best {
            best = b_val;
        }
    }
    if let Some(c_val) = c {
        if c_val > best {
            best = c_val;
        }
    }
    best
}

pub fn build_status_and_tray_state(
    db: &Database,
    drive_provider: &dyn DriveProvider,
    next_check_at: Option<DateTime<Utc>>,
    tray_available: bool,
) -> AppResult<(MonitoringStatusSnapshot, TrayMenuState)> {
    let discovery_res = drive_provider.list_volumes();
    let discovery_ok = discovery_res.is_ok();
    let discovered = discovery_res.unwrap_or_default();

    db.with_conn(|conn| {
        if !discovered.is_empty() {
            let tx = conn.transaction().map_err(|e| {
                AppError::database("Failed starting volume sync transaction for monitoring.", e)
            })?;
            for vol in &discovered {
                volumes_repo::upsert_single_volume(&tx, vol)?;
            }
            tx.commit().map_err(|e| {
                AppError::database("Failed committing volume sync for monitoring.", e)
            })?;
        }

        build_status_from_conn(
            conn,
            &discovered,
            discovery_ok,
            next_check_at,
            tray_available,
        )
    })
}

fn build_status_from_conn(
    conn: &rusqlite::Connection,
    discovered: &[VolumeInfo],
    discovery_ok: bool,
    next_check_at: Option<DateTime<Utc>>,
    tray_available: bool,
) -> AppResult<(MonitoringStatusSnapshot, TrayMenuState)> {
    let settings = settings_repo::load_settings(conn)?;
    let persisted_rows = monitoring_repo::list_monitored_volume_rows(conn)?;
    let recent_alerts = monitoring_repo::list_recent_alerts(conn, MAX_RECENT_ALERTS_LISTED)?;
    let unacknowledged_alert_count = monitoring_repo::count_unacknowledged_alerts(conn)?;
    let latest_unack = monitoring_repo::get_latest_unacknowledged_alert(conn)?;

    let mut seen_ids = HashSet::new();
    let mut states: Vec<MonitoredVolumeState> = Vec::new();

    for row in &persisted_rows {
        let live_opt = discovered.iter().find(|v| v.volume_id == row.volume_id);
        if !row.enabled && live_opt.is_none() {
            // Do not clutter the drive list with historically disabled & currently unplugged drives.
            continue;
        }
        seen_ids.insert(row.volume_id.clone());

        let (display_name, mount_point, drive_letter, is_removable, is_stable_id) =
            if let Some(live) = live_opt {
                (
                    live.display_name.clone(),
                    live.mount_point.clone(),
                    live.drive_letter.clone(),
                    live.is_removable,
                    live.is_stable_id,
                )
            } else {
                (
                    row.display_name(),
                    row.current_mount_point.clone(),
                    row.current_drive_letter.clone(),
                    row.is_removable,
                    row.is_stable_id(),
                )
            };

        let status = if !row.enabled {
            MonitoredDriveStatus::Disabled
        } else if settings.monitoring_paused {
            MonitoredDriveStatus::Paused
        } else {
            match live_opt {
                None => {
                    if discovery_ok {
                        MonitoredDriveStatus::Disconnected
                    } else {
                        MonitoredDriveStatus::Unavailable
                    }
                }
                Some(live) if live.status != VolumeStatus::Ready || live.capacity.is_none() => {
                    MonitoredDriveStatus::Unavailable
                }
                Some(_) => MonitoredDriveStatus::Active,
            }
        };

        let live_free = live_opt
            .and_then(|v| v.capacity.as_ref().map(|c| c.free_bytes))
            .or(row.last_free_bytes);
        let live_total = live_opt
            .and_then(|v| v.capacity.as_ref().map(|c| c.total_bytes))
            .or(row.last_total_bytes);

        let effective_error = match status {
            MonitoredDriveStatus::Disconnected => row
                .last_error
                .clone()
                .or_else(|| Some("Drive is currently disconnected.".to_string())),
            MonitoredDriveStatus::Unavailable => live_opt
                .and_then(|v| v.status_message.clone())
                .or_else(|| row.last_error.clone())
                .or_else(|| Some("Volume capacity is currently unavailable.".to_string())),
            _ => None,
        };

        states.push(MonitoredVolumeState {
            volume_id: row.volume_id.clone(),
            enabled: row.enabled,
            display_name,
            mount_point,
            drive_letter,
            is_removable,
            is_stable_id,
            status,
            last_checked_at: row.last_checked_at.clone(),
            last_free_bytes: live_free,
            last_total_bytes: live_total,
            last_error: effective_error,
            last_alert_at: row.last_alert_at.clone(),
            cooldown_until: row.cooldown_until.clone(),
        });
    }

    for live in discovered {
        if seen_ids.contains(&live.volume_id) {
            continue;
        }
        states.push(MonitoredVolumeState {
            volume_id: live.volume_id.clone(),
            enabled: false,
            display_name: live.display_name.clone(),
            mount_point: live.mount_point.clone(),
            drive_letter: live.drive_letter.clone(),
            is_removable: live.is_removable,
            is_stable_id: live.is_stable_id,
            status: MonitoredDriveStatus::Disabled,
            last_checked_at: None,
            last_free_bytes: live.capacity.as_ref().map(|c| c.free_bytes),
            last_total_bytes: live.capacity.as_ref().map(|c| c.total_bytes),
            last_error: live.status_message.clone(),
            last_alert_at: None,
            cooldown_until: None,
        });
    }

    // Sort with primary system root (`C:` on Windows or `/` on Linux/macOS) first, then alphabetical.
    states.sort_by(|a, b| {
        let a_is_primary = a
            .drive_letter
            .as_deref()
            .is_some_and(|l| l.eq_ignore_ascii_case("C"))
            || a.mount_point == "/";
        let b_is_primary = b
            .drive_letter
            .as_deref()
            .is_some_and(|l| l.eq_ignore_ascii_case("C"))
            || b.mount_point == "/";
        b_is_primary
            .cmp(&a_is_primary)
            .then_with(|| a.mount_point.cmp(&b.mount_point))
            .then_with(|| a.volume_id.cmp(&b.volume_id))
    });

    let enabled_count = states.iter().filter(|s| s.enabled).count();
    let any_enabled = enabled_count > 0;
    let drop_window_secs = compute_drop_window_secs(settings.monitoring_interval_secs);

    let effective_next_check = if any_enabled && !settings.monitoring_paused {
        next_check_at.map(|dt| dt.to_rfc3339_opts(SecondsFormat::Millis, true))
    } else {
        None
    };

    let tray_state =
        build_tray_menu_state(&settings, &states, enabled_count, latest_unack.as_ref());

    let snapshot = MonitoringStatusSnapshot {
        any_enabled,
        enabled_count,
        monitoring_paused: settings.monitoring_paused,
        tray_available,
        interval_secs: settings.monitoring_interval_secs,
        drop_window_secs,
        sudden_drop_threshold_bytes: settings.sudden_drop_threshold_bytes,
        alert_cooldown_secs: settings.alert_cooldown_secs,
        desktop_notifications_enabled: settings.desktop_notifications_enabled,
        close_to_tray_when_monitoring: settings.close_to_tray_when_monitoring,
        next_check_at: effective_next_check,
        monitored_volumes: states,
        recent_alerts,
        unacknowledged_alert_count,
    };

    Ok((snapshot, tray_state))
}

fn build_tray_menu_state(
    settings: &UserSettings,
    states: &[MonitoredVolumeState],
    enabled_count: usize,
    latest_unack: Option<&StorageDropAlert>,
) -> TrayMenuState {
    let any_enabled = enabled_count > 0;
    let drive_word = if enabled_count == 1 {
        "drive"
    } else {
        "drives"
    };
    let interval_brief = format_period_brief(settings.monitoring_interval_secs);

    let (tooltip, header_line) = if !any_enabled {
        (
            "GRAVITY — Background Monitoring Off".to_string(),
            "GRAVITY — Background Monitoring Off".to_string(),
        )
    } else if settings.monitoring_paused {
        (
            format!("GRAVITY — Monitoring Paused ({enabled_count} {drive_word})"),
            format!("GRAVITY — Monitoring Paused ({enabled_count} {drive_word})"),
        )
    } else {
        (
            format!("GRAVITY — Monitoring {enabled_count} {drive_word} (Every {interval_brief})"),
            format!("GRAVITY — Monitoring {enabled_count} {drive_word} (Every {interval_brief})"),
        )
    };

    let mut drive_lines = Vec::new();
    for st in states.iter().filter(|s| s.enabled) {
        let short_mount = st
            .drive_letter
            .as_deref()
            .map(|l| format!("{l}:"))
            .unwrap_or_else(|| st.mount_point.clone());
        let checked = format_short_checked_label(st.last_checked_at.as_deref());
        let status_part = match st.status {
            MonitoredDriveStatus::Active => st
                .last_free_bytes
                .map(|b| format!("{} free", format_bytes_for_unit(b, settings.unit_system)))
                .unwrap_or_else(|| "Ready".to_string()),
            MonitoredDriveStatus::Paused => st
                .last_free_bytes
                .map(|b| {
                    format!(
                        "{} free (Paused)",
                        format_bytes_for_unit(b, settings.unit_system)
                    )
                })
                .unwrap_or_else(|| "Paused".to_string()),
            MonitoredDriveStatus::Disconnected => "Disconnected".to_string(),
            MonitoredDriveStatus::Unavailable => "Capacity unavailable".to_string(),
            MonitoredDriveStatus::Disabled => "Off".to_string(),
        };

        drive_lines.push(TrayDriveLine {
            volume_id: st.volume_id.clone(),
            text: format!("• {short_mount} · {status_part} · {checked}"),
        });
    }

    let latest_unacknowledged_alert = latest_unack.map(|alert| {
        let lost_str = format_bytes_for_unit(alert.dropped_bytes, settings.unit_system);
        let period_str = format_period_brief(alert.window_duration_secs);
        let label = format!(
            "! Alert: {} lost {} over {} — Open to Scan",
            alert.drive_display_name, lost_str, period_str
        );
        (alert.volume_id.clone(), alert.alert_id.clone(), label)
    });

    TrayMenuState {
        tooltip,
        header_line,
        drive_lines,
        any_enabled,
        is_paused: settings.monitoring_paused,
        latest_unacknowledged_alert,
    }
}

pub struct SamplingPassContext<'a> {
    pub db: &'a Database,
    pub drive_provider: &'a dyn DriveProvider,
    pub tray: &'a dyn TrayBridge,
    pub prev_tick_utc: Option<DateTime<Utc>>,
    pub now_utc: DateTime<Utc>,
    pub next_check_at: Option<DateTime<Utc>>,
    pub source: SampleSource,
    pub alert_seq: &'a AtomicU64,
}

/// Runs a single lightweight background or on-demand capacity sampling pass.
/// Never walks directories (`FindFirstFileExW` is untouched); only queries volume-level capacity.
pub fn run_sampling_pass(ctx: &SamplingPassContext<'_>) -> AppResult<SamplingPassOutcome> {
    let SamplingPassContext {
        db,
        drive_provider,
        tray,
        prev_tick_utc,
        now_utc,
        next_check_at,
        source,
        alert_seq,
    } = *ctx;
    let discovered_res = drive_provider.list_volumes();
    let now_iso = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);

    let (outcome, pending_notifications) = db.with_conn(|conn| {
        let settings = settings_repo::load_settings(conn)?;
        let drop_window_secs = compute_drop_window_secs(settings.monitoring_interval_secs);
        let sleep_gap_limit_secs = settings
            .monitoring_interval_secs
            .saturating_mul(2)
            .saturating_add(120)
            .max(drop_window_secs);

        let resumed_from_sleep = prev_tick_utc.is_some_and(|prev| {
            now_utc.signed_duration_since(prev).num_seconds()
                > i64::try_from(sleep_gap_limit_secs).unwrap_or(i64::MAX)
        });

        let rows = monitoring_repo::list_monitored_volume_rows(conn)?;
        let enabled_rows: Vec<_> = rows.into_iter().filter(|r| r.enabled).collect();

        // If no drives are enabled, or a scheduled tick runs while paused, skip probing observations.
        if enabled_rows.is_empty()
            || (source == SampleSource::ScheduledMonitor && settings.monitoring_paused)
        {
            let discovered_slice = discovered_res.as_deref().unwrap_or(&[]);
            if !discovered_slice.is_empty() {
                let tx = conn.transaction().map_err(|e| {
                    AppError::database("Failed starting idle volume sync transaction.", e)
                })?;
                for v in discovered_slice {
                    volumes_repo::upsert_single_volume(&tx, v)?;
                }
                tx.commit().map_err(|e| {
                    AppError::database("Failed committing idle volume sync.", e)
                })?;
            }
            let (status, tray_state) = build_status_from_conn(
                conn,
                discovered_slice,
                discovered_res.is_ok(),
                next_check_at,
                tray.is_tray_available(),
            )?;
            return Ok((
                SamplingPassOutcome {
                    sampled_volume_ids: Vec::new(),
                    new_alerts: Vec::new(),
                    resumed_from_sleep,
                    status,
                    tray_state,
                },
                Vec::new(),
            ));
        }

        let tx = conn.transaction().map_err(|e| {
            AppError::database("Failed starting monitoring sampling transaction.", e)
        })?;

        let mut sampled_volume_ids = Vec::new();
        let mut new_alerts = Vec::new();
        let mut notifications: Vec<(StorageDropAlert, String, String)> = Vec::new();

        match &discovered_res {
            Err(provider_err) => {
                let err_msg = provider_err.to_string();
                for row in &enabled_rows {
                    monitoring_repo::update_monitored_volume_check(
                        &tx,
                        &MonitoredCheckUpdate {
                            volume_id: &row.volume_id,
                            checked_at: &now_iso,
                            last_status: "unavailable",
                            last_total_bytes: row.last_total_bytes,
                            last_free_bytes: row.last_free_bytes,
                            last_error: Some(&err_msg),
                            epoch_anchor_at: None,
                            alert_anchor_at: row.alert_anchor_at.as_deref(),
                            last_alert_at: row.last_alert_at.as_deref(),
                            cooldown_until: row.cooldown_until.as_deref(),
                        },
                    )?;
                }
            }
            Ok(discovered) => {
                for v in discovered {
                    volumes_repo::upsert_single_volume(&tx, v)?;
                }

                for row in &enabled_rows {
                    let live_opt = discovered.iter().find(|v| v.volume_id == row.volume_id);

                    let Some(live_vol) = live_opt else {
                        // Missing / disconnected drive: record status & reset epoch_anchor_at so
                        // reconnecting later will NOT false-alert on offline changes.
                        monitoring_repo::update_monitored_volume_check(
                            &tx,
                            &MonitoredCheckUpdate {
                                volume_id: &row.volume_id,
                                checked_at: &now_iso,
                                last_status: "disconnected",
                                last_total_bytes: row.last_total_bytes,
                                last_free_bytes: row.last_free_bytes,
                                last_error: Some("Drive is currently disconnected or not mounted."),
                                epoch_anchor_at: None,
                                alert_anchor_at: row.alert_anchor_at.as_deref(),
                                last_alert_at: row.last_alert_at.as_deref(),
                                cooldown_until: row.cooldown_until.as_deref(),
                            },
                        )?;
                        continue;
                    };

                    let Some(cap) = live_vol
                        .capacity
                        .as_ref()
                        .filter(|_| live_vol.status == VolumeStatus::Ready)
                    else {
                        // Unavailable / locked / quota-unreliable total: zero observations, zero false alerts.
                        let msg = live_vol
                            .status_message
                            .as_deref()
                            .unwrap_or("Volume capacity is currently unavailable.");
                        monitoring_repo::update_monitored_volume_check(
                            &tx,
                            &MonitoredCheckUpdate {
                                volume_id: &row.volume_id,
                                checked_at: &now_iso,
                                last_status: "unavailable",
                                last_total_bytes: row.last_total_bytes,
                                last_free_bytes: row.last_free_bytes,
                                last_error: Some(msg),
                                epoch_anchor_at: None,
                                alert_anchor_at: row.alert_anchor_at.as_deref(),
                                last_alert_at: row.last_alert_at.as_deref(),
                                cooldown_until: row.cooldown_until.as_deref(),
                            },
                        )?;
                        continue;
                    };

                    // Valid Ready reading: record observation & prune bounded 30-day-safe history.
                    let inserted_obs_id = observations_repo::insert_observation(
                        &tx,
                        &live_vol.volume_id,
                        &now_iso,
                        cap,
                        source.as_db_str(),
                    )?;
                    observations_repo::prune_observations_for_volume(
                        &tx,
                        &live_vol.volume_id,
                        now_utc,
                    )?;
                    sampled_volume_ids.push(live_vol.volume_id.clone());

                    if settings.monitoring_paused {
                        // Manual check while monitoring is paused: record the capacity observation
                        // for the chart, keep `epoch_anchor_at = None`, and never fire alerts while paused.
                        monitoring_repo::update_monitored_volume_check(
                            &tx,
                            &MonitoredCheckUpdate {
                                volume_id: &live_vol.volume_id,
                                checked_at: &now_iso,
                                last_status: "ready",
                                last_total_bytes: Some(cap.total_bytes),
                                last_free_bytes: Some(cap.free_bytes),
                                last_error: None,
                                epoch_anchor_at: None,
                                alert_anchor_at: row.alert_anchor_at.as_deref(),
                                last_alert_at: row.last_alert_at.as_deref(),
                                cooldown_until: row.cooldown_until.as_deref(),
                            },
                        )?;
                        continue;
                    }

                    let total_capacity_changed = row
                        .last_total_bytes
                        .is_some_and(|prev_total| prev_total != cap.total_bytes);
                    let first_in_epoch = row.epoch_anchor_at.is_none();

                    if first_in_epoch || total_capacity_changed || resumed_from_sleep {
                        // Establish fresh active epoch anchor without firing false alerts across
                        // initial opt-in, reconnects, partition resizes, or PC sleep jumps.
                        let next_alert_anchor = if total_capacity_changed {
                            None
                        } else {
                            row.alert_anchor_at.as_deref()
                        };
                        monitoring_repo::update_monitored_volume_check(
                            &tx,
                            &MonitoredCheckUpdate {
                                volume_id: &live_vol.volume_id,
                                checked_at: &now_iso,
                                last_status: "ready",
                                last_total_bytes: Some(cap.total_bytes),
                                last_free_bytes: Some(cap.free_bytes),
                                last_error: None,
                                epoch_anchor_at: Some(&now_iso),
                                alert_anchor_at: next_alert_anchor,
                                last_alert_at: row.last_alert_at.as_deref(),
                                cooldown_until: row.cooldown_until.as_deref(),
                            },
                        )?;
                        continue;
                    }

                    let epoch_iso = row.epoch_anchor_at.as_deref().unwrap_or(&now_iso);
                    let window_start_iso = (now_utc
                        - Duration::seconds(i64::try_from(drop_window_secs).unwrap_or(3_600)))
                    .to_rfc3339_opts(SecondsFormat::Millis, true);
                    let effective_floor = max_iso_bound(
                        &window_start_iso,
                        Some(epoch_iso),
                        row.alert_anchor_at.as_deref(),
                    );

                    let candidates = observations_repo::list_observations_between(
                        &tx,
                        &live_vol.volume_id,
                        effective_floor,
                        &now_iso,
                    )?;

                    // Select the highest-free-space prior observation in the active epoch window
                    // with identical total_bytes.
                    let peak_ref = candidates
                        .iter()
                        .filter(|obs| {
                            obs.id != inserted_obs_id
                                && obs.observed_at.as_str() <= now_iso.as_str()
                                && obs.total_bytes == cap.total_bytes
                        })
                        .max_by(|a, b| {
                            a.free_bytes
                                .cmp(&b.free_bytes)
                                .then_with(|| b.observed_at.cmp(&a.observed_at))
                        });

                    let mut next_alert_anchor = row.alert_anchor_at.clone();
                    let mut next_last_alert = row.last_alert_at.clone();
                    let mut next_cooldown_until = row.cooldown_until.clone();

                    if let Some(ref_obs) = peak_ref {
                        let dropped_bytes = ref_obs.free_bytes.saturating_sub(cap.free_bytes);
                        let cooldown_active = row
                            .cooldown_until
                            .as_deref()
                            .is_some_and(|until_iso| until_iso > now_iso.as_str());

                        if dropped_bytes >= settings.sudden_drop_threshold_bytes && !cooldown_active
                        {
                            let duration_secs = DateTime::parse_from_rfc3339(&ref_obs.observed_at)
                                .ok()
                                .map(|dt| {
                                    now_utc
                                        .signed_duration_since(dt.with_timezone(&Utc))
                                        .num_seconds()
                                        .max(0) as u64
                                })
                                .unwrap_or(0);

                            let seq = alert_seq.fetch_add(1, Ordering::Relaxed) + 1;
                            let alert = StorageDropAlert {
                                alert_id: format!("alert-{}-{seq}", now_utc.timestamp_millis()),
                                volume_id: live_vol.volume_id.clone(),
                                drive_display_name: live_vol.display_name.clone(),
                                mount_point_at_alert: live_vol.mount_point.clone(),
                                detected_at: now_iso.clone(),
                                window_started_at: ref_obs.observed_at.clone(),
                                window_duration_secs: duration_secs,
                                previous_free_bytes: ref_obs.free_bytes,
                                current_free_bytes: cap.free_bytes,
                                dropped_bytes,
                                total_bytes_at_alert: cap.total_bytes,
                                threshold_bytes: settings.sudden_drop_threshold_bytes,
                                acknowledged: false,
                            };

                            monitoring_repo::insert_storage_alert_and_prune(&tx, &alert)?;

                            let cooldown_iso = (now_utc
                                + Duration::seconds(
                                    i64::try_from(settings.alert_cooldown_secs).unwrap_or(3_600),
                                ))
                            .to_rfc3339_opts(SecondsFormat::Millis, true);

                            next_alert_anchor = Some(now_iso.clone());
                            next_last_alert = Some(now_iso.clone());
                            next_cooldown_until = Some(cooldown_iso);

                            if settings.desktop_notifications_enabled {
                                let short_mount = if live_vol.mount_point == "/" {
                                    "/"
                                } else {
                                    live_vol.mount_point.trim_end_matches(['\\', '/'])
                                };
                                let title = format!("GRAVITY — Free Space Drop on {short_mount}");
                                let body = format!(
                                    "{} lost {} over {} ({} → {} free). Click to open GRAVITY for a manual scan.",
                                    alert.drive_display_name,
                                    format_bytes_for_unit(alert.dropped_bytes, settings.unit_system),
                                    format_period_brief(alert.window_duration_secs),
                                    format_bytes_for_unit(
                                        alert.previous_free_bytes,
                                        settings.unit_system
                                    ),
                                    format_bytes_for_unit(
                                        alert.current_free_bytes,
                                        settings.unit_system
                                    ),
                                );
                                notifications.push((alert.clone(), title, body));
                            }

                            new_alerts.push(alert);
                        }
                    }

                    monitoring_repo::update_monitored_volume_check(
                        &tx,
                        &MonitoredCheckUpdate {
                            volume_id: &live_vol.volume_id,
                            checked_at: &now_iso,
                            last_status: "ready",
                            last_total_bytes: Some(cap.total_bytes),
                            last_free_bytes: Some(cap.free_bytes),
                            last_error: None,
                            epoch_anchor_at: Some(epoch_iso),
                            alert_anchor_at: next_alert_anchor.as_deref(),
                            last_alert_at: next_last_alert.as_deref(),
                            cooldown_until: next_cooldown_until.as_deref(),
                        },
                    )?;
                }
            }
        }

        tx.commit().map_err(|e| {
            AppError::database("Failed committing monitoring sampling transaction.", e)
        })?;

        let discovered_slice = discovered_res.as_deref().unwrap_or(&[]);
        let (status, tray_state) = build_status_from_conn(
            conn,
            discovered_slice,
            discovered_res.is_ok(),
            next_check_at,
            tray.is_tray_available(),
        )?;

        Ok((
            SamplingPassOutcome {
                sampled_volume_ids,
                new_alerts,
                resumed_from_sleep,
                status,
                tray_state,
            },
            notifications,
        ))
    })?;

    tray.sync_tray_state(&outcome.tray_state);
    for (alert, title, body) in pending_notifications {
        tray.send_drop_notification(&alert, &title, &body);
    }

    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{scans_repo, snapshots_repo, trees_repo, Database, LATEST_SCHEMA_VERSION};
    use crate::domain::detective::SnapshotCaptureMode;
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, HistoryRange, StableIdKind,
        UnavailableReason, VolumeInfo, VolumeStatus,
    };
    use crate::domain::scan::{compare_estimate_with_windows_used, ScanOutcome, ScanSummary};
    use crate::logging::BoundedLogger;
    use crate::monitor::MonitorCoordinator;
    use crate::platform::provider::mock::MockDriveProvider;
    use crate::platform::tray::mock::MockTrayBridge;
    use crate::scanner::tree_index::{PartialDirRecord, ScanTreeIndex};
    use std::sync::Arc;

    const GIB: u64 = 1024 * 1024 * 1024;

    fn make_ready_volume(
        volume_id: &str,
        letter: &str,
        label: &str,
        drive_type: DriveType,
        total_bytes: u64,
        free_bytes: u64,
        observed_at: &str,
    ) -> VolumeInfo {
        let cap =
            compute_volume_wide_capacity(total_bytes, free_bytes, free_bytes, Some(total_bytes))
                .expect("valid capacity");
        VolumeInfo {
            volume_id: volume_id.to_string(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some(letter.to_string()),
            mount_point: format!("{letter}:\\"),
            label: Some(label.to_string()),
            display_name: format_display_name(Some(label), Some(letter), drive_type),
            file_system: Some("NTFS".to_string()),
            drive_type,
            is_removable: drive_type == DriveType::Removable,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(free_bytes),
            unavailable_reason: None,
            status_message: None,
            observed_at: observed_at.to_string(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    #[test]
    fn controlled_drop_triggers_single_alert_and_repeated_samples_stay_quiet() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("monitor_drop.db")).expect("open db");
        assert_eq!(db.schema_version().expect("v6"), LATEST_SCHEMA_VERSION);

        let vol_c = "vol:{cccc1111-2222-3333-4444-555566667777}";
        let vol_d = "vol:{dddd1111-2222-3333-4444-555566667777}";
        let t0 = DateTime::parse_from_rfc3339("2026-12-05T10:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);

        let provider = MockDriveProvider::new(vec![
            make_ready_volume(
                vol_c,
                "C",
                "Local Disk",
                DriveType::Fixed,
                500 * GIB,
                100 * GIB,
                "2026-12-05T10:00:00.000Z",
            ),
            make_ready_volume(
                vol_d,
                "D",
                "Data",
                DriveType::Fixed,
                500 * GIB,
                200 * GIB,
                "2026-12-05T10:00:00.000Z",
            ),
        ]);
        let tray = MockTrayBridge::new();
        let seq = AtomicU64::new(0);

        // 0. Before opting in: sampling pass records 0 observations and 0 alerts
        let idle_pass = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: None,
            now_utc: t0,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("idle pass");
        assert!(idle_pass.sampled_volume_ids.is_empty());
        assert!(idle_pass.new_alerts.is_empty());

        // Opt in ONLY C: (leaving D: unmonitored)
        db.with_conn(|conn| {
            monitoring_repo::set_volume_monitoring_enabled(
                conn,
                vol_c,
                true,
                "2026-12-05T10:00:00.000Z",
            )
        })
        .expect("enable C:");

        // 1. Tick 1 (10:00): establishes baseline anchor at 100 GiB free -> 0 alerts
        let pass_1 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: None,
            now_utc: t0,
            next_check_at: Some(t0 + Duration::minutes(15)),
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("pass 1");
        assert_eq!(pass_1.sampled_volume_ids, vec![vol_c.to_string()]);
        assert!(pass_1.new_alerts.is_empty());
        assert!(tray.notifications().is_empty());

        // 2. Tick 2 (10:15): controlled -8 GiB drop on C: (100 GiB -> 92 GiB >= 5 GiB threshold)
        //    -> triggers EXACTLY ONE alert with drive, bytes lost, and 900s (15m) period!
        let t1 = t0 + Duration::minutes(15);
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "Local Disk",
                DriveType::Fixed,
                500 * GIB,
                92 * GIB,
                &t1.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
            make_ready_volume(
                vol_d,
                "D",
                "Data",
                DriveType::Fixed,
                500 * GIB,
                150 * GIB, // D: lost 50 GiB, but is NOT opted in -> must be ignored!
                &t1.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
        ]);

        let pass_2 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t0),
            now_utc: t1,
            next_check_at: Some(t1 + Duration::minutes(15)),
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("pass 2");
        assert_eq!(pass_2.new_alerts.len(), 1);
        let first_alert = &pass_2.new_alerts[0];
        assert_eq!(first_alert.volume_id, vol_c);
        assert_eq!(first_alert.drive_display_name, "Local Disk (C:)");
        assert_eq!(first_alert.dropped_bytes, 8 * GIB);
        assert_eq!(first_alert.window_duration_secs, 900);
        assert_eq!(tray.notifications().len(), 1);
        assert!(tray.notifications()[0].title.contains("C:"));
        assert!(tray.notifications()[0].body.contains("8.00 GB"));
        assert!(tray.notifications()[0].body.contains("15m"));

        // 3. Repeated samples at 10:30, 10:45 (inside cooldown) AND 11:20, 11:35 (AFTER 60m cooldown!)
        //    with C: steady at 92 GiB (or minor -1 GiB drift to 91 GiB) -> MUST STAY 100% QUIET!
        let mut prev = t1;
        for (mins_after_t0, free_gib) in [(30, 92), (45, 92), (80, 92), (95, 91)] {
            let tick = t0 + Duration::minutes(mins_after_t0);
            provider.set_volumes(vec![make_ready_volume(
                vol_c,
                "C",
                "Local Disk",
                DriveType::Fixed,
                500 * GIB,
                free_gib * GIB,
                &tick.to_rfc3339_opts(SecondsFormat::Millis, true),
            )]);
            let pass = run_sampling_pass(&SamplingPassContext {
                db: &db,
                drive_provider: &provider,
                tray: &tray,
                prev_tick_utc: Some(prev),
                now_utc: tick,
                next_check_at: Some(tick + Duration::minutes(15)),
                source: SampleSource::ScheduledMonitor,
                alert_seq: &seq,
            })
            .expect("repeated pass");
            assert!(
                pass.new_alerts.is_empty(),
                "expected quiet sample at +{mins_after_t0}m, got {:?}",
                pass.new_alerts
            );
            assert_eq!(tray.notifications().len(), 1);
            prev = tick;
        }

        // 4. Also verify cooldown suppresses a second large drop DURING cooldown, while a fresh
        //    drop AFTER cooldown triggers one new alert:
        let t_new_drop = t0 + Duration::minutes(110); // 95m after first alert (> 60m cooldown)
        provider.set_volumes(vec![make_ready_volume(
            vol_c,
            "C",
            "Local Disk",
            DriveType::Fixed,
            500 * GIB,
            84 * GIB, // -8 GiB from 92 GiB within active 60m window!
            &t_new_drop.to_rfc3339_opts(SecondsFormat::Millis, true),
        )]);
        let pass_new = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(prev),
            now_utc: t_new_drop,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("post-cooldown fresh drop");
        assert_eq!(pass_new.new_alerts.len(), 1);
        assert_eq!(tray.notifications().len(), 2);

        // Immediately drop another -6 GiB 10 minutes later (INSIDE new 60m cooldown) -> stays quiet!
        let t_in_cd = t_new_drop + Duration::minutes(10);
        provider.set_volumes(vec![make_ready_volume(
            vol_c,
            "C",
            "Local Disk",
            DriveType::Fixed,
            500 * GIB,
            78 * GIB,
            &t_in_cd.to_rfc3339_opts(SecondsFormat::Millis, true),
        )]);
        let pass_in_cd = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t_new_drop),
            now_utc: t_in_cd,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("in-cooldown drop");
        assert!(pass_in_cd.new_alerts.is_empty());
        assert_eq!(tray.notifications().len(), 2);
    }

    #[test]
    fn missing_readings_capacity_changes_and_sleep_gaps_avoid_false_alerts() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Database::open(dir.path().join("monitor_edge_cases.db")).expect("open db");

        let vol_c = "vol:{cccc9999-0000-0000-0000-000000000001}";
        let vol_usb = "vol:{eeee9999-0000-0000-0000-000000000002}";
        let t0 = DateTime::parse_from_rfc3339("2026-12-05T08:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);

        let provider = MockDriveProvider::new(vec![
            make_ready_volume(
                vol_c,
                "C",
                "System",
                DriveType::Fixed,
                500 * GIB,
                100 * GIB,
                "2026-12-05T08:00:00.000Z",
            ),
            make_ready_volume(
                vol_usb,
                "E",
                "PortableSSD",
                DriveType::Removable,
                100 * GIB,
                80 * GIB,
                "2026-12-05T08:00:00.000Z",
            ),
        ]);
        let tray = MockTrayBridge::new();
        let seq = AtomicU64::new(0);

        // Seed volumes & opt in both C: and PortableSSD (E:)
        let _ = build_status_and_tray_state(&db, &provider, None, true).expect("seed");
        db.with_conn(|conn| {
            monitoring_repo::set_volume_monitoring_enabled(
                conn,
                vol_c,
                true,
                "2026-12-05T08:00:00.000Z",
            )?;
            monitoring_repo::set_volume_monitoring_enabled(
                conn,
                vol_usb,
                true,
                "2026-12-05T08:00:00.000Z",
            )
        })
        .expect("opt in both");

        // Tick 1 (08:00): initial anchor
        let _ = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: None,
            now_utc: t0,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("tick 1");

        // Tick 2 (08:15):
        // - C: shrinks partition total capacity from 500 GiB -> 440 GiB (free drops 100 -> 40 GiB!)
        // - PortableSSD (E:) is unplugged (absent from list_volumes)!
        let t1 = t0 + Duration::minutes(15);
        provider.set_volumes(vec![make_ready_volume(
            vol_c,
            "C",
            "System",
            DriveType::Fixed,
            440 * GIB,
            40 * GIB,
            &t1.to_rfc3339_opts(SecondsFormat::Millis, true),
        )]);
        let out_2 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t0),
            now_utc: t1,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("tick 2");
        assert!(out_2.new_alerts.is_empty());
        assert!(tray.notifications().is_empty());
        let usb_st = out_2
            .status
            .monitored_volumes
            .iter()
            .find(|v| v.volume_id == vol_usb)
            .expect("disconnected usb retained in status");
        assert_eq!(usb_st.status, MonitoredDriveStatus::Disconnected);

        // Tick 3 (08:30): E: appears as Unavailable (MediaNotPresent / capacity == None) -> 0 alerts, 0 fake observations
        let t2 = t0 + Duration::minutes(30);
        let unavail_usb = VolumeInfo {
            volume_id: vol_usb.into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("E".into()),
            mount_point: "E:\\".into(),
            label: Some("PortableSSD".into()),
            display_name: "PortableSSD (E:)".into(),
            file_system: None,
            drive_type: DriveType::Removable,
            is_removable: true,
            status: VolumeStatus::Unavailable,
            capacity: None,
            caller_available_free_bytes: None,
            unavailable_reason: Some(UnavailableReason::MediaNotPresent),
            status_message: Some("Media not present".into()),
            observed_at: t2.to_rfc3339_opts(SecondsFormat::Millis, true),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        };
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "System",
                DriveType::Fixed,
                440 * GIB,
                40 * GIB,
                &t2.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
            unavail_usb,
        ]);
        let out_3 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t1),
            now_utc: t2,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("tick 3");
        assert!(out_3.new_alerts.is_empty());

        // Tick 4 (08:45): PortableSSD reconnects on F:\ with 50 GiB free (-30 GiB lost while unplugged)
        // -> must update mount_point to F:\ and re-anchor without a false alert!
        let t3 = t0 + Duration::minutes(45);
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "System",
                DriveType::Fixed,
                440 * GIB,
                40 * GIB,
                &t3.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
            make_ready_volume(
                vol_usb,
                "F",
                "PortableSSD",
                DriveType::Removable,
                100 * GIB,
                50 * GIB,
                &t3.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
        ]);
        let out_4 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t2),
            now_utc: t3,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("tick 4 reconnect");
        assert!(out_4.new_alerts.is_empty());
        let usb_reconn = out_4
            .status
            .monitored_volumes
            .iter()
            .find(|v| v.volume_id == vol_usb)
            .unwrap();
        assert_eq!(usb_reconn.mount_point, "F:\\");
        assert_eq!(usb_reconn.status, MonitoredDriveStatus::Active);

        // Tick 5 (16:45 — 8 hours later, PC slept!): C: went from 40 GiB -> 30 GiB while asleep
        // -> records observation, detects sleep jump, and avoids false sudden-drop alert!
        let t4 = t3 + Duration::hours(8);
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "System",
                DriveType::Fixed,
                440 * GIB,
                30 * GIB,
                &t4.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
            make_ready_volume(
                vol_usb,
                "F",
                "PortableSSD",
                DriveType::Removable,
                100 * GIB,
                50 * GIB,
                &t4.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
        ]);
        let out_5 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t3),
            now_utc: t4,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("tick 5 wake from sleep");
        assert!(out_5.resumed_from_sleep);
        assert!(out_5.new_alerts.is_empty());

        // Tick 6 (17:00 — 15m active window after wake): PortableSSD (F:) loses 6 GiB (50 -> 44 GiB)
        // -> triggers 1 genuine alert on F:\!
        let t5 = t4 + Duration::minutes(15);
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "System",
                DriveType::Fixed,
                440 * GIB,
                30 * GIB,
                &t5.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
            make_ready_volume(
                vol_usb,
                "F",
                "PortableSSD",
                DriveType::Removable,
                100 * GIB,
                44 * GIB,
                &t5.to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
        ]);
        let out_6 = run_sampling_pass(&SamplingPassContext {
            db: &db,
            drive_provider: &provider,
            tray: &tray,
            prev_tick_utc: Some(t4),
            now_utc: t5,
            next_check_at: None,
            source: SampleSource::ScheduledMonitor,
            alert_seq: &seq,
        })
        .expect("tick 6 post-wake active drop");
        assert_eq!(out_6.new_alerts.len(), 1);
        assert_eq!(out_6.new_alerts[0].volume_id, vol_usb);
        assert_eq!(out_6.new_alerts[0].mount_point_at_alert, "F:\\");
        assert_eq!(out_6.new_alerts[0].dropped_bytes, 6 * GIB);
    }

    #[test]
    fn retains_full_30_day_observations_at_5m_interval_and_enforces_close_to_tray_policy() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(dir.path().join("monitor_retention.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(dir.path().join("logs")).expect("logger"));
        let vol_c = "vol:{cccc3030-0000-0000-0000-000000000030}";
        let now = DateTime::parse_from_rfc3339("2026-12-05T18:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);

        let provider = Arc::new(MockDriveProvider::new(vec![make_ready_volume(
            vol_c,
            "C",
            "Local Disk",
            DriveType::Fixed,
            500 * GIB,
            120 * GIB,
            "2026-12-05T18:00:00.000Z",
        )]));

        let coord = MonitorCoordinator::new(Arc::clone(&db), provider, logger);

        // Without a registered tray icon (default NoopTrayBridge), should_hide_on_close() is false
        // and once monitoring is enabled it falls back to MinimizeToTaskbar rather than hiding!
        assert!(!coord.should_hide_on_close());

        let status_no_tray = coord.set_volume_enabled(vol_c, true).expect("enable C:");
        assert!(status_no_tray.any_enabled);
        assert!(!status_no_tray.tray_available);
        assert!(!coord.should_hide_on_close());
        assert_eq!(
            coord.resolve_close_action(false),
            crate::domain::monitoring::WindowCloseAction::MinimizeToTaskbar
        );
        assert_eq!(
            coord.resolve_close_action(true),
            crate::domain::monitoring::WindowCloseAction::ExitApplication
        );

        // Once a live system tray icon is registered, closing the window hides to tray
        let mock_tray = Arc::new(MockTrayBridge::new());
        coord.set_tray_bridge(Arc::clone(&mock_tray) as Arc<dyn TrayBridge>);
        assert!(coord.get_status().expect("status").tray_available);
        assert!(coord.should_hide_on_close());
        assert_eq!(
            coord.resolve_close_action(false),
            crate::domain::monitoring::WindowCloseAction::HideToTray
        );

        // Explicit Quit from tray overrides close-to-tray immediately
        coord.request_explicit_quit();
        assert!(!coord.should_hide_on_close());
        assert_eq!(
            coord.resolve_close_action(false),
            crate::domain::monitoring::WindowCloseAction::ExitApplication
        );

        // Seed a 120-day-old snapshot-linked observation + a 120-day-old unreferenced observation
        // + 35 days of 5-minute observations (10,080 rows) inside one SQLite transaction.
        let old_snap_ts = (now - Duration::days(120)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let old_unref_ts = (now - Duration::days(119)).to_rfc3339_opts(SecondsFormat::Millis, true);
        let cap =
            compute_volume_wide_capacity(500 * GIB, 120 * GIB, 120 * GIB, Some(500 * GIB)).unwrap();

        db.with_conn(|conn| {
            // Create a saved baseline snapshot at `old_snap_ts`
            let summary = ScanSummary {
                scan_id: "scan-old-base".into(),
                volume_id: vol_c.into(),
                mount_point_at_scan: "C:\\".into(),
                started_at: old_snap_ts.clone(),
                finished_at: old_snap_ts.clone(),
                duration_ms: 500,
                outcome: ScanOutcome::Completed,
                failure_reason: None,
                has_nested_tree: true,
                snapshot_skipped_reason: None,
                files_count: 1,
                folders_count: 0,
                scanned_logical_bytes: 4096,
                scanned_allocated_bytes: 4096,
                volume_total_bytes_at_scan: Some(500 * GIB),
                volume_used_bytes_at_scan: Some(380 * GIB),
                volume_free_bytes_at_scan: Some(120 * GIB),
                caller_available_free_bytes_at_scan: Some(120 * GIB),
                windows_comparison: compare_estimate_with_windows_used(4096, Some(380 * GIB)),
                skipped_access_denied_count: 0,
                skipped_reparse_count: 0,
                skipped_io_error_count: 0,
                vanished_during_scan_count: 0,
                top_entries: Vec::new(),
                skipped_samples: Vec::new(),
            };
            scans_repo::insert_scan_summary(conn, &summary)?;
            let mut root = PartialDirRecord::new(0, None, 0, "C:\\".into());
            root.add_regular_file("seed.bin".into(), 4096, 4096);
            let tree = ScanTreeIndex::from_partial_records(
                "scan-old-base".into(),
                vol_c.into(),
                "C:\\".into(),
                1,
                vec![root],
            );
            let enc = tree.encode_compressed_binary().unwrap();
            trees_repo::upsert_encoded_latest_scan_tree(conn, vol_c, "scan-old-base", &enc)?;
            snapshots_repo::save_snapshot_from_scan(
                conn,
                vol_c,
                "scan-old-base",
                Some("Old Baseline"),
                true,
                SnapshotCaptureMode::ManualBaseline,
            )?;

            observations_repo::insert_observation(conn, vol_c, &old_snap_ts, &cap, "manual_scan")?;
            observations_repo::insert_observation(
                conn,
                vol_c,
                &old_unref_ts,
                &cap,
                "scheduled_monitor",
            )?;

            let tx = conn.transaction().unwrap();
            let start = now - Duration::days(35);
            for step in 1..=(35 * 288) {
                let ts = (start + Duration::minutes(step * 5))
                    .to_rfc3339_opts(SecondsFormat::Millis, true);
                observations_repo::insert_observation(&tx, vol_c, &ts, &cap, "scheduled_monitor")?;
            }
            observations_repo::prune_observations_for_volume(&tx, vol_c, now)?;
            tx.commit().unwrap();

            let last_30d =
                observations_repo::list_observations(conn, vol_c, HistoryRange::Days30, now)?;
            // 30 days * 288 (5m intervals) = 8,640 (+ initial opt-in check) -> 100% of 30d retained!
            assert!(
                last_30d.len() >= 8_640,
                "expected >= 8,640 30d observations, got {}",
                last_30d.len()
            );

            let all_obs =
                observations_repo::list_observations(conn, vol_c, HistoryRange::All, now)?;
            assert!(all_obs.len() <= observations_repo::MAX_OBSERVATIONS_PER_VOLUME + 1);
            assert!(
                all_obs.iter().any(|o| o.observed_at == old_snap_ts),
                "snapshot-linked baseline observation must be preserved"
            );
            assert!(
                !all_obs.iter().any(|o| o.observed_at == old_unref_ts),
                "119-day-old unreferenced observation must be pruned"
            );

            Ok(())
        })
        .expect("verify 30-day retention");
    }

    #[test]
    fn pause_resume_and_reconnect_status_avoid_false_alerts_and_stale_disconnected_badges() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = Arc::new(Database::open(dir.path().join("monitor_pause_reconn.db")).expect("db"));
        let logger = Arc::new(BoundedLogger::new(dir.path().join("logs")).expect("logger"));
        let vol_c = "vol:{cccc7777-0000-0000-0000-000000000001}";
        let vol_e = "vol:{eeee7777-0000-0000-0000-000000000002}";

        let provider = Arc::new(MockDriveProvider::new(vec![
            make_ready_volume(
                vol_c,
                "C",
                "Local Disk",
                DriveType::Fixed,
                500 * GIB,
                100 * GIB,
                "2026-12-05T10:00:00.000Z",
            ),
            make_ready_volume(
                vol_e,
                "E",
                "ExternalSSD",
                DriveType::Removable,
                200 * GIB,
                150 * GIB,
                "2026-12-05T10:00:00.000Z",
            ),
        ]));
        let tray = Arc::new(MockTrayBridge::new());
        let coord = MonitorCoordinator::new(
            Arc::clone(&db),
            Arc::clone(&provider) as Arc<dyn DriveProvider>,
            logger,
        );
        coord.set_tray_bridge(Arc::clone(&tray) as Arc<dyn TrayBridge>);

        // Opt in both C: and E: -> immediate nextCheckAt is populated
        let st_enabled = coord.set_volume_enabled(vol_c, true).expect("enable C:");
        assert!(st_enabled.next_check_at.is_some());
        let _ = coord.set_volume_enabled(vol_e, true).expect("enable E:");

        // Unplug E: and run sample -> E: shows Disconnected
        provider.set_volumes(vec![make_ready_volume(
            vol_c,
            "C",
            "Local Disk",
            DriveType::Fixed,
            500 * GIB,
            100 * GIB,
            "2026-12-05T10:05:00.000Z",
        )]);
        let st_unplugged = coord.sample_now().expect("sample unplugged");
        assert_eq!(
            st_unplugged
                .monitored_volumes
                .iter()
                .find(|v| v.volume_id == vol_e)
                .unwrap()
                .status,
            MonitoredDriveStatus::Disconnected
        );

        // Reconnect E: BEFORE the next scheduled tick -> get_status() immediately reports Active!
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "Local Disk",
                DriveType::Fixed,
                500 * GIB,
                100 * GIB,
                "2026-12-05T10:06:00.000Z",
            ),
            make_ready_volume(
                vol_e,
                "E",
                "ExternalSSD",
                DriveType::Removable,
                200 * GIB,
                150 * GIB,
                "2026-12-05T10:06:00.000Z",
            ),
        ]);
        let st_reconnected = coord.get_status().expect("status right after reconnect");
        assert_eq!(
            st_reconnected
                .monitored_volumes
                .iter()
                .find(|v| v.volume_id == vol_e)
                .unwrap()
                .status,
            MonitoredDriveStatus::Active
        );

        // Pause monitoring, drop C: by -25 GiB (100 -> 75 GiB) while paused, click Check Now while paused,
        // and then Resume -> ZERO alerts may fire for space intentionally used while paused!
        let _ = coord.set_paused(true).expect("pause");
        provider.set_volumes(vec![
            make_ready_volume(
                vol_c,
                "C",
                "Local Disk",
                DriveType::Fixed,
                500 * GIB,
                75 * GIB,
                "2026-12-05T10:15:00.000Z",
            ),
            make_ready_volume(
                vol_e,
                "E",
                "ExternalSSD",
                DriveType::Removable,
                200 * GIB,
                150 * GIB,
                "2026-12-05T10:15:00.000Z",
            ),
        ]);
        let st_manual_while_paused = coord.sample_now().expect("manual check while paused");
        assert_eq!(st_manual_while_paused.unacknowledged_alert_count, 0);
        assert!(tray.notifications().is_empty());

        let st_resumed = coord.set_paused(false).expect("resume");
        assert_eq!(st_resumed.unacknowledged_alert_count, 0);
        assert!(tray.notifications().is_empty());

        // Subsequent sample at steady 75 GiB also stays quiet
        let st_after_resume = coord.sample_now().expect("sample after resume");
        assert_eq!(st_after_resume.unacknowledged_alert_count, 0);
        assert!(tray.notifications().is_empty());
    }
}
