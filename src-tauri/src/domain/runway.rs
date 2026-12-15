#![forbid(unsafe_code)]

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::{Deserialize, Serialize};

use crate::domain::drive::{VolumeInfo, VolumeObservation, VolumeStatus};

pub const MIN_RUNWAY_HISTORY_SPAN_SECS: i64 = 24 * 3_600; // 24 hours minimum span
pub const BUCKET_WIDTH_SECS: i64 = 6 * 3_600; // 6-hour aggregation buckets
pub const MIN_POPULATED_BUCKETS: usize = 3; // At least 3 distinct 6-hour buckets
pub const LOOKBACK_MAX_DAYS: i64 = 30;
pub const PREFERRED_RECENT_LOOKBACK_DAYS: i64 = 14;
pub const LARGE_GAP_WARNING_SECS: i64 = 72 * 3_600; // 72 hours (3 days)
pub const STALE_READING_WARNING_SECS: i64 = 7 * 24 * 3_600; // 7 days
pub const MAX_PROJECTED_RUNWAY_DAYS: f64 = 365.0;
pub const MIN_DAILY_DRIFT_NOISE_FLOOR_BYTES: u64 = 64 * 1024 * 1024; // 64 MiB/day

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunwayStatus {
    Depleting,
    Stable,
    Growing,
    InsufficientHistory,
    CapacityChangedReset,
    VolumeUnavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunwayConfidence {
    High,
    Moderate,
    Low,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunwayForecast {
    pub volume_id: String,
    pub display_name: String,
    pub status: RunwayStatus,
    pub current_free_bytes: Option<u64>,
    pub current_total_bytes: Option<u64>,
    pub low_space_warning_threshold_bytes: Option<u64>,
    pub already_below_low_space_warning: bool,
    /// Signed median daily free-space change in bytes/day (`negative` = losing free space, `positive` = gaining free space).
    pub net_daily_free_change_bytes: Option<i64>,
    /// Estimated days from `evaluated_at` until free space reaches 10% of volume total (`None` when not depleting or already below 10%).
    pub days_to_low_space_warning: Option<f64>,
    pub estimated_low_space_at: Option<String>,
    /// Estimated days from `evaluated_at` until free space reaches 0 B (`None` when not depleting or > 365 days).
    pub days_to_full_depletion: Option<f64>,
    pub estimated_depletion_at: Option<String>,
    pub confidence: Option<RunwayConfidence>,
    pub observations_in_epoch_count: usize,
    pub populated_buckets_count: usize,
    pub required_buckets_count: usize,
    pub history_span_secs: u64,
    pub min_required_span_secs: u64,
    pub max_gap_secs: u64,
    pub has_large_gap: bool,
    pub latest_observation_age_secs: Option<u64>,
    pub is_latest_observation_stale: bool,
    pub capacity_changed_at: Option<String>,
    pub previous_total_bytes: Option<u64>,
    pub evaluated_at: String,
    pub headline: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Copy)]
struct AggregatedBucket {
    bucket_index: i64,
    median_ts_secs: f64,
    median_free_bytes: f64,
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) * 0.5
    }
}

fn quartile_iqr(sorted: &[f64]) -> f64 {
    let n = sorted.len();
    if n < 4 {
        return 0.0;
    }
    let q1 = sorted[n / 4];
    let q3 = sorted[(3 * n) / 4];
    (q3 - q1).abs()
}

/// Computes a cleanup-independent free-space depletion forecast strictly from measured Windows
/// `volume_observations` and the current `VolumeInfo`.
pub fn compute_runway_forecast(
    volume: &VolumeInfo,
    observations: &[VolumeObservation],
    now_utc: DateTime<Utc>,
) -> RunwayForecast {
    let evaluated_at = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);

    let Some(ref cap) = volume.capacity else {
        let msg = volume.status_message.clone().unwrap_or_else(|| {
            "Windows volume-wide capacity is currently unavailable for this drive.".to_string()
        });
        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::VolumeUnavailable,
            current_free_bytes: None,
            current_total_bytes: None,
            low_space_warning_threshold_bytes: None,
            already_below_low_space_warning: false,
            net_daily_free_change_bytes: None,
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: None,
            observations_in_epoch_count: 0,
            populated_buckets_count: 0,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs: 0,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs: 0,
            has_large_gap: false,
            latest_observation_age_secs: None,
            is_latest_observation_stale: false,
            capacity_changed_at: None,
            previous_total_bytes: None,
            evaluated_at,
            headline: "Runway unavailable".to_string(),
            explanation: msg,
        };
    };

    if volume.status != VolumeStatus::Ready || cap.total_bytes == 0 {
        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::VolumeUnavailable,
            current_free_bytes: Some(cap.free_bytes),
            current_total_bytes: Some(cap.total_bytes),
            low_space_warning_threshold_bytes: None,
            already_below_low_space_warning: false,
            net_daily_free_change_bytes: None,
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: None,
            observations_in_epoch_count: 0,
            populated_buckets_count: 0,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs: 0,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs: 0,
            has_large_gap: false,
            latest_observation_age_secs: None,
            is_latest_observation_stale: false,
            capacity_changed_at: None,
            previous_total_bytes: None,
            evaluated_at,
            headline: "Runway unavailable".to_string(),
            explanation: "Drive is not ready for volume-wide capacity forecasting.".to_string(),
        };
    }

    let current_total = cap.total_bytes;
    let current_free = cap.free_bytes;
    let low_space_threshold = current_total / 10; // 10% free-space warning milestone
    let already_below_low = current_free <= low_space_threshold;

    // Parse & sort valid observations within trailing 30 days.
    let cutoff_30d = now_utc - Duration::days(LOOKBACK_MAX_DAYS);
    let mut parsed: Vec<(DateTime<Utc>, u64, u64)> = observations
        .iter()
        .filter_map(|obs| {
            let dt = DateTime::parse_from_rfc3339(&obs.observed_at)
                .ok()?
                .with_timezone(&Utc);
            if dt < cutoff_30d || obs.total_bytes == 0 {
                return None;
            }
            Some((dt, obs.total_bytes, obs.free_bytes))
        })
        .collect();

    parsed.sort_by_key(|a| a.0);

    // Isolate the latest contiguous `total_bytes == current_total` epoch walking backwards so
    // partition resizes never masquerade as file growth or shrinkage.
    let mut epoch_start_idx = parsed.len();
    let mut previous_total_bytes: Option<u64> = None;
    let mut capacity_changed_at: Option<String> = None;

    for idx in (0..parsed.len()).rev() {
        if parsed[idx].1 == current_total {
            epoch_start_idx = idx;
        } else {
            previous_total_bytes = Some(parsed[idx].1);
            if idx + 1 < parsed.len() {
                capacity_changed_at = Some(
                    parsed[idx + 1]
                        .0
                        .to_rfc3339_opts(SecondsFormat::Millis, true),
                );
            } else {
                capacity_changed_at = Some(evaluated_at.clone());
            }
            break;
        }
    }

    let epoch_all = if epoch_start_idx < parsed.len() {
        &parsed[epoch_start_idx..]
    } else {
        &[][..]
    };

    // Prefer trailing 14-day window when it already spans >= 3 days and >= 3 buckets so recent pace dominates;
    // otherwise use up to the full 30-day epoch so sparse manual scans still qualify.
    let cutoff_14d = now_utc - Duration::days(PREFERRED_RECENT_LOOKBACK_DAYS);
    let recent_slice_start = epoch_all.partition_point(|(dt, _, _)| *dt < cutoff_14d);
    let candidate_14d = &epoch_all[recent_slice_start..];
    let use_14d = if let (Some(first), Some(last)) = (candidate_14d.first(), candidate_14d.last()) {
        let span = last.0.signed_duration_since(first.0).num_seconds();
        span >= 3 * 86_400 && build_six_hour_buckets(candidate_14d).len() >= MIN_POPULATED_BUCKETS
    } else {
        false
    };

    let active_points = if use_14d { candidate_14d } else { epoch_all };
    let obs_count = active_points.len();

    let (history_span_secs, latest_age_secs) =
        if let (Some(first), Some(last)) = (active_points.first(), active_points.last()) {
            let span = last.0.signed_duration_since(first.0).num_seconds().max(0) as u64;
            let age = now_utc.signed_duration_since(last.0).num_seconds().max(0) as u64;
            (span, Some(age))
        } else {
            (0u64, None)
        };

    let is_stale = latest_age_secs.is_some_and(|age| age > STALE_READING_WARNING_SECS as u64);
    let buckets = build_six_hour_buckets(active_points);
    let bucket_count = buckets.len();

    // Compute maximum gap between consecutive observations in the active epoch.
    let mut max_gap_secs: u64 = 0;
    for win in active_points.windows(2) {
        let gap = win[1]
            .0
            .signed_duration_since(win[0].0)
            .num_seconds()
            .max(0) as u64;
        if gap > max_gap_secs {
            max_gap_secs = gap;
        }
    }
    if let Some(age) = latest_age_secs {
        if age > max_gap_secs {
            max_gap_secs = age;
        }
    }
    let has_large_gap = max_gap_secs > LARGE_GAP_WARNING_SECS as u64;

    // Check minimum evidence requirements (>= 24h span and >= 3 distinct 6-hour buckets).
    if (history_span_secs as i64) < MIN_RUNWAY_HISTORY_SPAN_SECS
        || bucket_count < MIN_POPULATED_BUCKETS
    {
        if previous_total_bytes.is_some() {
            return RunwayForecast {
                volume_id: volume.volume_id.clone(),
                display_name: volume.display_name.clone(),
                status: RunwayStatus::CapacityChangedReset,
                current_free_bytes: Some(current_free),
                current_total_bytes: Some(current_total),
                low_space_warning_threshold_bytes: Some(low_space_threshold),
                already_below_low_space_warning: already_below_low,
                net_daily_free_change_bytes: None,
                days_to_low_space_warning: None,
                estimated_low_space_at: None,
                days_to_full_depletion: None,
                estimated_depletion_at: None,
                confidence: None,
                observations_in_epoch_count: obs_count,
                populated_buckets_count: bucket_count,
                required_buckets_count: MIN_POPULATED_BUCKETS,
                history_span_secs,
                min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
                max_gap_secs,
                has_large_gap,
                latest_observation_age_secs: latest_age_secs,
                is_latest_observation_stale: is_stale,
                capacity_changed_at,
                previous_total_bytes,
                evaluated_at,
                headline: "Volume capacity changed — resetting forecast baseline".to_string(),
                explanation: "Total volume capacity changed recently. GRAVITY ignores pre-resize readings to avoid mistaking a partition resize for storage consumption and will resume forecasting once 24 hours of post-resize history are collected.".to_string(),
            };
        }

        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::InsufficientHistory,
            current_free_bytes: Some(current_free),
            current_total_bytes: Some(current_total),
            low_space_warning_threshold_bytes: Some(low_space_threshold),
            already_below_low_space_warning: already_below_low,
            net_daily_free_change_bytes: None,
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: None,
            observations_in_epoch_count: obs_count,
            populated_buckets_count: bucket_count,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs,
            has_large_gap,
            latest_observation_age_secs: latest_age_secs,
            is_latest_observation_stale: is_stale,
            capacity_changed_at: None,
            previous_total_bytes: None,
            evaluated_at,
            headline: "Collecting free-space history".to_string(),
            explanation: format!(
                "Runway prediction requires at least 24 hours of measured Windows free-space history across {} distinct 6-hour periods (currently {} of {} periods over {:.1}h).",
                MIN_POPULATED_BUCKETS,
                bucket_count,
                MIN_POPULATED_BUCKETS,
                (history_span_secs as f64) / 3600.0
            ),
        };
    }

    // Compute Theil–Sen median pairwise slope (bytes per day) across bucket pairs separated by >= 6h.
    let mut slopes_bytes_per_day: Vec<f64> = Vec::new();
    for i in 0..buckets.len() {
        for j in (i + 1)..buckets.len() {
            let dt_secs = buckets[j].median_ts_secs - buckets[i].median_ts_secs;
            if dt_secs >= (BUCKET_WIDTH_SECS as f64) * 0.5 {
                let df_bytes = buckets[j].median_free_bytes - buckets[i].median_free_bytes;
                let per_day = df_bytes * (86_400.0 / dt_secs);
                if per_day.is_finite() {
                    slopes_bytes_per_day.push(per_day);
                }
            }
        }
    }

    if slopes_bytes_per_day.is_empty() {
        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::InsufficientHistory,
            current_free_bytes: Some(current_free),
            current_total_bytes: Some(current_total),
            low_space_warning_threshold_bytes: Some(low_space_threshold),
            already_below_low_space_warning: already_below_low,
            net_daily_free_change_bytes: None,
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: None,
            observations_in_epoch_count: obs_count,
            populated_buckets_count: bucket_count,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs,
            has_large_gap,
            latest_observation_age_secs: latest_age_secs,
            is_latest_observation_stale: is_stale,
            capacity_changed_at,
            previous_total_bytes,
            evaluated_at,
            headline: "Collecting free-space history".to_string(),
            explanation: "Need wider time separation between free-space measurements before projecting runway.".to_string(),
        };
    }

    let median_slope_per_day = median_f64(&mut slopes_bytes_per_day);
    let slope_iqr = quartile_iqr(&slopes_bytes_per_day);
    let rounded_daily_change = median_slope_per_day
        .round()
        .clamp(i64::MIN as f64, i64::MAX as f64) as i64;

    // Noise floor: max(64 MiB/day, 0.05% of total volume capacity per day)
    let proportional_floor = (current_total as f64) * 0.0005;
    let noise_floor_per_day = (MIN_DAILY_DRIFT_NOISE_FLOOR_BYTES as f64).max(proportional_floor);

    let confidence = classify_confidence(
        history_span_secs,
        bucket_count,
        has_large_gap,
        is_stale,
        median_slope_per_day.abs(),
        slope_iqr,
    );

    let gap_suffix = build_gap_and_staleness_note(has_large_gap, max_gap_secs, is_stale);

    if median_slope_per_day > noise_floor_per_day {
        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::Growing,
            current_free_bytes: Some(current_free),
            current_total_bytes: Some(current_total),
            low_space_warning_threshold_bytes: Some(low_space_threshold),
            already_below_low_space_warning: already_below_low,
            net_daily_free_change_bytes: Some(rounded_daily_change),
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: Some(confidence),
            observations_in_epoch_count: obs_count,
            populated_buckets_count: bucket_count,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs,
            has_large_gap,
            latest_observation_age_secs: latest_age_secs,
            is_latest_observation_stale: is_stale,
            capacity_changed_at,
            previous_total_bytes,
            evaluated_at,
            headline: "Free space increasing — no depletion projected".to_string(),
            explanation: format!(
                "Measured Windows free space is trending upward over {:.1} days ({} 6-hour buckets). Forecast is independent of pending cleanup candidates.{}",
                (history_span_secs as f64) / 86_400.0,
                bucket_count,
                gap_suffix
            ),
        };
    }

    if median_slope_per_day >= -noise_floor_per_day {
        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::Stable,
            current_free_bytes: Some(current_free),
            current_total_bytes: Some(current_total),
            low_space_warning_threshold_bytes: Some(low_space_threshold),
            already_below_low_space_warning: already_below_low,
            net_daily_free_change_bytes: Some(rounded_daily_change),
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: Some(confidence),
            observations_in_epoch_count: obs_count,
            populated_buckets_count: bucket_count,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs,
            has_large_gap,
            latest_observation_age_secs: latest_age_secs,
            is_latest_observation_stale: is_stale,
            capacity_changed_at,
            previous_total_bytes,
            evaluated_at,
            headline: "Free space stable — no depletion projected".to_string(),
            explanation: format!(
                "Net daily drift stays within normal Windows noise over {:.1} days ({} 6-hour buckets). Forecast is independent of pending cleanup candidates.{}",
                (history_span_secs as f64) / 86_400.0,
                bucket_count,
                gap_suffix
            ),
        };
    }

    // Net downward trend (`median_slope_per_day < -noise_floor_per_day`)
    let burn_bytes_per_day = -median_slope_per_day;
    let raw_days_to_zero = (current_free as f64) / burn_bytes_per_day;

    if raw_days_to_zero > MAX_PROJECTED_RUNWAY_DAYS {
        return RunwayForecast {
            volume_id: volume.volume_id.clone(),
            display_name: volume.display_name.clone(),
            status: RunwayStatus::Stable,
            current_free_bytes: Some(current_free),
            current_total_bytes: Some(current_total),
            low_space_warning_threshold_bytes: Some(low_space_threshold),
            already_below_low_space_warning: already_below_low,
            net_daily_free_change_bytes: Some(rounded_daily_change),
            days_to_low_space_warning: None,
            estimated_low_space_at: None,
            days_to_full_depletion: None,
            estimated_depletion_at: None,
            confidence: Some(confidence),
            observations_in_epoch_count: obs_count,
            populated_buckets_count: bucket_count,
            required_buckets_count: MIN_POPULATED_BUCKETS,
            history_span_secs,
            min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
            max_gap_secs,
            has_large_gap,
            latest_observation_age_secs: latest_age_secs,
            is_latest_observation_stale: is_stale,
            capacity_changed_at,
            previous_total_bytes,
            evaluated_at,
            headline: "Stable — more than 1 year of storage runway".to_string(),
            explanation: format!(
                "At the measured pace over {:.1} days ({} 6-hour buckets), projected depletion is well beyond 1 year. Forecast is independent of pending cleanup candidates.{}",
                (history_span_secs as f64) / 86_400.0,
                bucket_count,
                gap_suffix
            ),
        };
    }

    let depletion_secs = (raw_days_to_zero * 86_400.0).round().max(60.0) as i64;
    let estimated_depletion_at =
        (now_utc + Duration::seconds(depletion_secs)).to_rfc3339_opts(SecondsFormat::Millis, true);

    let (days_to_low, estimated_low_at) = if !already_below_low {
        let bytes_above_low = current_free.saturating_sub(low_space_threshold) as f64;
        let d_low = bytes_above_low / burn_bytes_per_day;
        let low_secs = (d_low * 86_400.0).round().max(60.0) as i64;
        (
            Some((d_low * 10.0).round() / 10.0),
            Some(
                (now_utc + Duration::seconds(low_secs))
                    .to_rfc3339_opts(SecondsFormat::Millis, true),
            ),
        )
    } else {
        (None, None)
    };

    let rounded_days_zero = (raw_days_to_zero * 10.0).round() / 10.0;
    let headline = if rounded_days_zero < 1.0 {
        "Estimated depletion in < 1 day at current pace".to_string()
    } else {
        format!("Estimated ~{rounded_days_zero:.0} days until full at current pace")
    };

    RunwayForecast {
        volume_id: volume.volume_id.clone(),
        display_name: volume.display_name.clone(),
        status: RunwayStatus::Depleting,
        current_free_bytes: Some(current_free),
        current_total_bytes: Some(current_total),
        low_space_warning_threshold_bytes: Some(low_space_threshold),
        already_below_low_space_warning: already_below_low,
        net_daily_free_change_bytes: Some(rounded_daily_change),
        days_to_low_space_warning: days_to_low,
        estimated_low_space_at: estimated_low_at,
        days_to_full_depletion: Some(rounded_days_zero),
        estimated_depletion_at: Some(estimated_depletion_at),
        confidence: Some(confidence),
        observations_in_epoch_count: obs_count,
        populated_buckets_count: bucket_count,
        required_buckets_count: MIN_POPULATED_BUCKETS,
        history_span_secs,
        min_required_span_secs: MIN_RUNWAY_HISTORY_SPAN_SECS as u64,
        max_gap_secs,
        has_large_gap,
        latest_observation_age_secs: latest_age_secs,
        is_latest_observation_stale: is_stale,
        capacity_changed_at,
        previous_total_bytes,
        evaluated_at,
        headline,
        explanation: format!(
            "Trend estimated via 6-hour bucketed Theil–Sen regression over {:.1} days ({} buckets) of measured Windows free space. Independent of pending cleanup actions.{}",
            (history_span_secs as f64) / 86_400.0,
            bucket_count,
            gap_suffix
        ),
    }
}

fn build_six_hour_buckets(points: &[(DateTime<Utc>, u64, u64)]) -> Vec<AggregatedBucket> {
    let mut buckets: Vec<AggregatedBucket> = Vec::new();
    let mut idx = 0usize;

    while idx < points.len() {
        let bucket_idx = points[idx].0.timestamp().div_euclid(BUCKET_WIDTH_SECS);
        let mut ts_vals = Vec::new();
        let mut free_vals = Vec::new();

        while idx < points.len()
            && points[idx].0.timestamp().div_euclid(BUCKET_WIDTH_SECS) == bucket_idx
        {
            ts_vals.push(points[idx].0.timestamp() as f64);
            free_vals.push(points[idx].2 as f64);
            idx += 1;
        }

        buckets.push(AggregatedBucket {
            bucket_index: bucket_idx,
            median_ts_secs: median_f64(&mut ts_vals),
            median_free_bytes: median_f64(&mut free_vals),
        });
    }

    // Keep bucket_index referenced so clippy stays clean and ordering stays verifiable.
    buckets.sort_by_key(|b| b.bucket_index);
    buckets
}

fn classify_confidence(
    span_secs: u64,
    bucket_count: usize,
    has_large_gap: bool,
    is_stale: bool,
    abs_median_slope: f64,
    slope_iqr: f64,
) -> RunwayConfidence {
    if is_stale || has_large_gap || span_secs < 3 * 86_400 || bucket_count < 4 {
        return RunwayConfidence::Low;
    }
    let high_volatility = abs_median_slope > 0.0 && slope_iqr > abs_median_slope * 1.25;
    if high_volatility || span_secs < 7 * 86_400 || bucket_count < 8 {
        return RunwayConfidence::Moderate;
    }
    RunwayConfidence::High
}

fn build_gap_and_staleness_note(has_large_gap: bool, max_gap_secs: u64, is_stale: bool) -> String {
    let mut notes = Vec::new();
    if has_large_gap {
        notes.push(format!(
            " Includes a {:.1}-day gap without measurements (no synthetic points interpolated).",
            (max_gap_secs as f64) / 86_400.0
        ));
    }
    if is_stale {
        notes.push(" Latest recorded capacity sample is more than 7 days old.".to_string());
    }
    notes.join("")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind,
    };

    const GIB: u64 = 1024 * 1024 * 1024;

    fn make_vol(total_bytes: u64, free_bytes: u64) -> VolumeInfo {
        let cap =
            compute_volume_wide_capacity(total_bytes, free_bytes, free_bytes, Some(total_bytes))
                .expect("cap");
        VolumeInfo {
            volume_id: "vol:{runway-c}".into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("C".into()),
            mount_point: "C:\\".into(),
            label: Some("System".into()),
            display_name: format_display_name(Some("System"), Some("C"), DriveType::Fixed),
            file_system: Some("NTFS".into()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            status: VolumeStatus::Ready,
            capacity: Some(cap),
            caller_available_free_bytes: Some(free_bytes),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-15T12:00:00.000Z".into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        }
    }

    fn make_obs(id: i64, dt: DateTime<Utc>, total: u64, free: u64) -> VolumeObservation {
        VolumeObservation {
            id,
            volume_id: "vol:{runway-c}".into(),
            observed_at: dt.to_rfc3339_opts(SecondsFormat::Millis, true),
            total_bytes: total,
            used_bytes: total.saturating_sub(free),
            free_bytes: free,
            available_free_bytes: free,
            source: "scheduled_monitor".into(),
        }
    }

    #[test]
    fn rejects_insufficient_history_including_same_hour_refresh_bursts() {
        let now = DateTime::parse_from_rfc3339("2026-12-15T12:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        let vol = make_vol(200 * GIB, 50 * GIB);

        // 15 rapid refreshes within 30 minutes losing 2 GiB must NOT extrapolate -96 GiB/day!
        let burst: Vec<VolumeObservation> = (0..15)
            .map(|i| {
                make_obs(
                    i + 1,
                    now - Duration::minutes(30 - i * 2),
                    200 * GIB,
                    52 * GIB - (i as u64) * 140 * 1024 * 1024,
                )
            })
            .collect();

        let fc = compute_runway_forecast(&vol, &burst, now);
        assert_eq!(fc.status, RunwayStatus::InsufficientHistory);
        assert!(fc.days_to_full_depletion.is_none());
        assert!(fc.net_daily_free_change_bytes.is_none());
    }

    #[test]
    fn forecasts_depletion_accurately_across_multi_day_offline_gap_and_flags_confidence() {
        let now = DateTime::parse_from_rfc3339("2026-12-15T12:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);
        // 200 GiB total, currently 40 GiB free (10% threshold = 20 GiB).
        // Steady burn of 2 GiB/day over 10 days, with a 4-day PC-off gap on days -7..-3!
        let vol = make_vol(200 * GIB, 40 * GIB);
        let mut obs = Vec::new();
        let day_offsets_hours = [-240i64, -228, -216, -192, -72, -48, -24, -12, 0];
        for (idx, h) in day_offsets_hours.iter().enumerate() {
            let dt = now + Duration::hours(*h);
            let days_from_now = (*h as f64) / 24.0; // negative in past
            let free = ((40.0 - days_from_now * 2.0) * (GIB as f64)) as u64;
            obs.push(make_obs(idx as i64 + 1, dt, 200 * GIB, free));
        }

        let fc = compute_runway_forecast(&vol, &obs, now);
        assert_eq!(fc.status, RunwayStatus::Depleting);
        assert!(fc.has_large_gap);
        assert_eq!(fc.confidence, Some(RunwayConfidence::Low));
        let daily = fc.net_daily_free_change_bytes.expect("daily drift");
        let two_gib = -(2 * GIB as i64);
        assert!(
            (daily - two_gib).abs() < 64 * 1024 * 1024,
            "expected ~-2 GiB/day, got {daily}"
        );
        // 40 GiB free at 2 GiB/day => ~10 days to 20 GiB (10% threshold) and ~20 days to 0 B!
        let d_low = fc.days_to_low_space_warning.expect("days to 10%");
        let d_zero = fc.days_to_full_depletion.expect("days to 0 B");
        assert!((d_low - 10.0).abs() <= 0.5, "got d_low={d_low}");
        assert!((d_zero - 20.0).abs() <= 0.5, "got d_zero={d_zero}");
    }

    #[test]
    fn isolates_partition_capacity_resize_and_handles_stable_or_growing_free_space() {
        let now = DateTime::parse_from_rfc3339("2026-12-15T12:00:00.000Z")
            .unwrap()
            .with_timezone(&Utc);

        // Case A: Partition shrank from 500 GiB -> 400 GiB 6 hours ago (free dropped 150 -> 50 GiB)
        let vol_resized = make_vol(400 * GIB, 50 * GIB);
        let obs_resized = vec![
            make_obs(1, now - Duration::days(5), 500 * GIB, 150 * GIB),
            make_obs(2, now - Duration::days(3), 500 * GIB, 150 * GIB),
            make_obs(3, now - Duration::days(1), 500 * GIB, 150 * GIB),
            make_obs(4, now - Duration::hours(6), 400 * GIB, 50 * GIB),
            make_obs(5, now, 400 * GIB, 50 * GIB),
        ];
        let fc_reset = compute_runway_forecast(&vol_resized, &obs_resized, now);
        assert_eq!(fc_reset.status, RunwayStatus::CapacityChangedReset);
        assert_eq!(fc_reset.previous_total_bytes, Some(500 * GIB));
        assert!(fc_reset.days_to_full_depletion.is_none());

        // Case B: Stable free space (~5 MiB jitter over 8 days on 400 GiB drive)
        let mut obs_stable = Vec::new();
        for step in 0..=16 {
            let dt = now - Duration::hours((16 - step) * 12);
            let jitter = if step % 2 == 0 { 5 * 1024 * 1024 } else { 0 };
            obs_stable.push(make_obs(step + 1, dt, 400 * GIB, 80 * GIB + jitter));
        }
        let vol_stable = make_vol(400 * GIB, 80 * GIB);
        let fc_stable = compute_runway_forecast(&vol_stable, &obs_stable, now);
        assert_eq!(fc_stable.status, RunwayStatus::Stable);
        assert!(fc_stable.days_to_full_depletion.is_none());

        // Case C: Growing free space (+1 GiB/day over 6 days)
        let mut obs_growing = Vec::new();
        for day in 0..=6 {
            let dt = now - Duration::days(6 - day);
            obs_growing.push(make_obs(day + 1, dt, 400 * GIB, (70 + day as u64) * GIB));
        }
        let vol_growing = make_vol(400 * GIB, 76 * GIB);
        let fc_growing = compute_runway_forecast(&vol_growing, &obs_growing, now);
        assert_eq!(fc_growing.status, RunwayStatus::Growing);
        assert!(fc_growing.days_to_full_depletion.is_none());
    }
}
