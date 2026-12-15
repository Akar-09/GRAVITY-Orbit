#![forbid(unsafe_code)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, SecondsFormat, Utc};

use crate::db::{monitoring_repo, settings_repo, Database};
use crate::domain::error::AppResult;
use crate::domain::monitoring::{MonitoringStatusSnapshot, WindowCloseAction};
use crate::logging::BoundedLogger;
use crate::monitor::engine::{
    build_status_and_tray_state, run_sampling_pass, SampleSource, SamplingPassContext,
    SamplingPassOutcome,
};
use crate::platform::{DriveProvider, NoopTrayBridge, TrayBridge};

type EventEmitterFn = Arc<dyn Fn(&str, serde_json::Value) + Send + Sync>;

#[derive(Default)]
struct SchedulerState {
    shutdown: bool,
    config_generation: u64,
    last_sample_utc: Option<DateTime<Utc>>,
    next_check_at: Option<DateTime<Utc>>,
}

pub struct MonitorCoordinator {
    db: Arc<Database>,
    drives: Arc<dyn DriveProvider>,
    tray: Mutex<Arc<dyn TrayBridge>>,
    logger: Arc<BoundedLogger>,
    event_emitter: Mutex<Option<EventEmitterFn>>,
    sched: Arc<(Mutex<SchedulerState>, Condvar)>,
    explicit_quit_requested: AtomicBool,
    alert_seq: Arc<AtomicU64>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl MonitorCoordinator {
    pub fn new(
        db: Arc<Database>,
        drives: Arc<dyn DriveProvider>,
        logger: Arc<BoundedLogger>,
    ) -> Arc<Self> {
        Arc::new(Self {
            db,
            drives,
            tray: Mutex::new(Arc::new(NoopTrayBridge)),
            logger,
            event_emitter: Mutex::new(None),
            sched: Arc::new((Mutex::new(SchedulerState::default()), Condvar::new())),
            explicit_quit_requested: AtomicBool::new(false),
            alert_seq: Arc::new(AtomicU64::new(0)),
            worker: Mutex::new(None),
        })
    }

    pub fn set_tray_bridge(&self, bridge: Arc<dyn TrayBridge>) {
        if let Ok(mut guard) = self.tray.lock() {
            *guard = bridge;
        }
        let _ = self.refresh_status_and_emit(false);
    }

    pub fn set_event_emitter(&self, emitter: EventEmitterFn) {
        if let Ok(mut guard) = self.event_emitter.lock() {
            *guard = Some(emitter);
        }
    }

    fn tray_bridge(&self) -> Arc<dyn TrayBridge> {
        self.tray
            .lock()
            .map(|g| Arc::clone(&g))
            .unwrap_or_else(|_| Arc::new(NoopTrayBridge))
    }

    pub fn is_tray_available(&self) -> bool {
        self.tray_bridge().is_tray_available()
    }

    fn emit_json(&self, event_name: &str, payload: serde_json::Value) {
        let emitter = self.event_emitter.lock().ok().and_then(|g| g.clone());
        if let Some(cb) = emitter {
            cb(event_name, payload);
        }
    }

    fn next_check_at(&self) -> Option<DateTime<Utc>> {
        self.sched.0.lock().ok().and_then(|s| s.next_check_at)
    }

    fn wake_scheduler(&self) {
        let (lock, cvar) = &*self.sched;
        if let Ok(mut guard) = lock.lock() {
            guard.config_generation = guard.config_generation.wrapping_add(1);
            cvar.notify_all();
        }
    }

    pub fn start_background_loop(self: &Arc<Self>) {
        let mut worker_guard = match self.worker.lock() {
            Ok(g) => g,
            Err(_) => return,
        };
        if worker_guard.is_some() {
            return;
        }

        let coord = Arc::clone(self);
        let handle = thread::Builder::new()
            .name("gravity-monitor-sched".into())
            .spawn(move || coord.scheduler_thread_main())
            .ok();
        *worker_guard = handle;
    }

    fn scheduler_thread_main(&self) {
        let (lock, cvar) = &*self.sched;
        let mut prev_tick_utc: Option<DateTime<Utc>> = None;

        loop {
            let (enabled_count, settings) = match self.db.with_conn(|conn| {
                let cnt = monitoring_repo::count_enabled_monitored_volumes(conn)?;
                let st = settings_repo::load_settings(conn)?;
                Ok((cnt, st))
            }) {
                Ok(pair) => pair,
                Err(err) => {
                    self.logger.error(
                        "monitor.loop",
                        &format!("Failed reading monitor config: {err}"),
                    );
                    (0, Default::default())
                }
            };

            let active = enabled_count > 0 && !settings.monitoring_paused;

            if !active {
                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if guard.shutdown {
                    return;
                }
                guard.last_sample_utc = None;
                guard.next_check_at = None;
                let observed_gen = guard.config_generation;
                drop(guard);

                let _ = self.refresh_status_and_emit(true);

                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                while !guard.shutdown && guard.config_generation == observed_gen {
                    guard = match cvar.wait(guard) {
                        Ok(g) => g,
                        Err(_) => return,
                    };
                }
                if guard.shutdown {
                    return;
                }
                prev_tick_utc = None;
                continue;
            }

            let interval_secs = settings.monitoring_interval_secs.max(60);
            let interval_dur = Duration::seconds(i64::try_from(interval_secs).unwrap_or(900));

            let (observed_gen, target_utc) = {
                let mut guard = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if guard.shutdown {
                    return;
                }
                let base_utc = guard.last_sample_utc.unwrap_or_else(|| {
                    let now = Utc::now();
                    guard.last_sample_utc = Some(now);
                    now
                });
                let computed_target = base_utc + interval_dur;
                guard.next_check_at = Some(computed_target);
                (guard.config_generation, computed_target)
            };

            let _ = self.refresh_status_and_emit(true);

            // Wait until target_utc in bounded 15-second slices so wall-clock sleep jumps and
            // config updates wake promptly without busy-polling.
            let mut config_changed = false;
            loop {
                let now = Utc::now();
                let remaining_ms = target_utc.signed_duration_since(now).num_milliseconds();
                if remaining_ms <= 0 {
                    break;
                }
                let wait_ms = (remaining_ms as u64).min(15_000);
                let guard = match lock.lock() {
                    Ok(g) => g,
                    Err(_) => return,
                };
                if guard.shutdown {
                    return;
                }
                if guard.config_generation != observed_gen {
                    config_changed = true;
                    break;
                }
                let (post_guard, _) =
                    match cvar.wait_timeout(guard, StdDuration::from_millis(wait_ms)) {
                        Ok(res) => res,
                        Err(_) => return,
                    };
                if post_guard.shutdown {
                    return;
                }
                if post_guard.config_generation != observed_gen {
                    config_changed = true;
                    break;
                }
            }

            if config_changed {
                continue;
            }

            let now_tick = Utc::now();
            let upcoming = now_tick + interval_dur;
            if let Ok(mut guard) = lock.lock() {
                if guard.shutdown {
                    return;
                }
                guard.last_sample_utc = Some(now_tick);
                guard.next_check_at = Some(upcoming);
            }

            match run_sampling_pass(&SamplingPassContext {
                db: &self.db,
                drive_provider: self.drives.as_ref(),
                tray: self.tray_bridge().as_ref(),
                prev_tick_utc,
                now_utc: now_tick,
                next_check_at: Some(upcoming),
                source: SampleSource::ScheduledMonitor,
                alert_seq: &self.alert_seq,
            }) {
                Ok(outcome) => {
                    prev_tick_utc = Some(now_tick);
                    self.emit_outcome(&outcome);
                }
                Err(err) => {
                    self.logger
                        .error("monitor.sample", &format!("Scheduled sample failed: {err}"));
                }
            }
        }
    }

    fn emit_outcome(&self, outcome: &SamplingPassOutcome) {
        if let Ok(val) = serde_json::to_value(&outcome.status) {
            self.emit_json("monitor://updated", val);
        }
        for alert in &outcome.new_alerts {
            self.logger.info(
                "monitor.alert",
                &format!(
                    "Sudden free-space drop detected on {} ({}): lost {} B over {}s.",
                    alert.drive_display_name,
                    alert.volume_id,
                    alert.dropped_bytes,
                    alert.window_duration_secs
                ),
            );
            if let Ok(val) = serde_json::to_value(alert) {
                self.emit_json("monitor://alert", val);
            }
        }
    }

    pub fn refresh_status_and_emit(&self, emit_event: bool) -> AppResult<MonitoringStatusSnapshot> {
        let bridge = self.tray_bridge();
        let (status, tray_state) = build_status_and_tray_state(
            &self.db,
            self.drives.as_ref(),
            self.next_check_at(),
            bridge.is_tray_available(),
        )?;
        bridge.sync_tray_state(&tray_state);
        if emit_event {
            if let Ok(val) = serde_json::to_value(&status) {
                self.emit_json("monitor://updated", val);
            }
        }
        Ok(status)
    }

    pub fn get_status(&self) -> AppResult<MonitoringStatusSnapshot> {
        self.refresh_status_and_emit(false)
    }

    pub fn set_volume_enabled(
        &self,
        volume_id: &str,
        enabled: bool,
    ) -> AppResult<MonitoringStatusSnapshot> {
        // Ensure latest volumes are persisted first so newly discovered drives exist in `volumes`.
        let _ = build_status_and_tray_state(
            &self.db,
            self.drives.as_ref(),
            self.next_check_at(),
            self.tray_bridge().is_tray_available(),
        )?;

        let now = Utc::now();
        let now_iso = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        let (paused, interval_secs, enabled_count) = self.db.with_conn(|conn| {
            monitoring_repo::set_volume_monitoring_enabled(conn, volume_id, enabled, &now_iso)?;
            let st = settings_repo::load_settings(conn)?;
            let cnt = monitoring_repo::count_enabled_monitored_volumes(conn)?;
            Ok((st.monitoring_paused, st.monitoring_interval_secs, cnt))
        })?;

        self.logger.info(
            "monitor.toggle_volume",
            &format!("Set background monitoring enabled={enabled} for volume {volume_id}."),
        );

        let status = if enabled && !paused {
            let upcoming =
                now + Duration::seconds(i64::try_from(interval_secs.max(60)).unwrap_or(900));
            if let Ok(mut guard) = self.sched.0.lock() {
                guard.last_sample_utc = Some(now);
                guard.next_check_at = Some(upcoming);
            }
            // Take an immediate lightweight anchor reading (<1ms) so `last_checked_at` and
            // initial chart observation populate right away without waiting 15 minutes.
            let outcome = run_sampling_pass(&SamplingPassContext {
                db: &self.db,
                drive_provider: self.drives.as_ref(),
                tray: self.tray_bridge().as_ref(),
                prev_tick_utc: None,
                now_utc: now,
                next_check_at: Some(upcoming),
                source: SampleSource::ManualCheck,
                alert_seq: &self.alert_seq,
            })?;
            self.emit_outcome(&outcome);
            outcome.status
        } else {
            if enabled_count == 0 {
                if let Ok(mut guard) = self.sched.0.lock() {
                    guard.last_sample_utc = None;
                    guard.next_check_at = None;
                }
            }
            self.refresh_status_and_emit(true)?
        };

        self.wake_scheduler();
        Ok(status)
    }

    pub fn set_paused(&self, paused: bool) -> AppResult<MonitoringStatusSnapshot> {
        let now = Utc::now();
        let (enabled_count, interval_secs) = self.db.with_conn(|conn| {
            let mut settings = settings_repo::load_settings(conn)?;
            if settings.monitoring_paused != paused {
                monitoring_repo::clear_all_epoch_anchors(conn)?;
            }
            settings.monitoring_paused = paused;
            let saved = settings_repo::save_settings(&mut *conn, &settings)?;
            let cnt = monitoring_repo::count_enabled_monitored_volumes(conn)?;
            Ok((cnt, saved.monitoring_interval_secs))
        })?;
        self.logger.info(
            "monitor.pause",
            &format!("Set background monitoring paused={paused}."),
        );

        if paused || enabled_count == 0 {
            if let Ok(mut guard) = self.sched.0.lock() {
                guard.last_sample_utc = None;
                guard.next_check_at = None;
            }
            self.wake_scheduler();
            return self.refresh_status_and_emit(true);
        }

        // Resuming with >= 1 monitored drive: establish a fresh anchor sample immediately so
        // disk changes made while paused never trigger a false sudden-drop alert.
        let upcoming = now + Duration::seconds(i64::try_from(interval_secs.max(60)).unwrap_or(900));
        if let Ok(mut guard) = self.sched.0.lock() {
            guard.last_sample_utc = Some(now);
            guard.next_check_at = Some(upcoming);
        }
        let outcome = run_sampling_pass(&SamplingPassContext {
            db: &self.db,
            drive_provider: self.drives.as_ref(),
            tray: self.tray_bridge().as_ref(),
            prev_tick_utc: None,
            now_utc: now,
            next_check_at: Some(upcoming),
            source: SampleSource::ManualCheck,
            alert_seq: &self.alert_seq,
        })?;
        self.emit_outcome(&outcome);
        self.wake_scheduler();
        Ok(outcome.status)
    }

    pub fn toggle_paused(&self) -> AppResult<MonitoringStatusSnapshot> {
        let current = self
            .db
            .with_conn(|conn| Ok(settings_repo::load_settings(conn)?.monitoring_paused))?;
        self.set_paused(!current)
    }

    pub fn sample_now(&self) -> AppResult<MonitoringStatusSnapshot> {
        let now = Utc::now();
        let outcome = run_sampling_pass(&SamplingPassContext {
            db: &self.db,
            drive_provider: self.drives.as_ref(),
            tray: self.tray_bridge().as_ref(),
            prev_tick_utc: None,
            now_utc: now,
            next_check_at: self.next_check_at(),
            source: SampleSource::ManualCheck,
            alert_seq: &self.alert_seq,
        })?;
        self.emit_outcome(&outcome);
        Ok(outcome.status)
    }

    pub fn acknowledge_alert(
        &self,
        alert_id: Option<&str>,
        volume_id: Option<&str>,
    ) -> AppResult<MonitoringStatusSnapshot> {
        self.db
            .with_conn(|conn| monitoring_repo::acknowledge_alerts(conn, alert_id, volume_id))?;
        self.refresh_status_and_emit(true)
    }

    pub fn notify_config_changed(&self) {
        self.wake_scheduler();
        let _ = self.refresh_status_and_emit(true);
    }

    /// Determines how the main window `CloseRequested` event should be handled.
    /// - `HideToTray`: monitoring is opted in, Close-to-Tray is enabled, and the system tray icon
    ///   is actively registered.
    /// - `MinimizeToTaskbar`: monitoring is opted in and Close-to-Tray is enabled, but the system
    ///   tray icon failed to register and the window is not already minimized — keep the window
    ///   accessible on the Windows taskbar instead of hiding it off-screen.
    /// - `ExitApplication`: explicit Quit requested, `0` drives monitored, Close-to-Tray disabled,
    ///   or user closed an already-minimized taskbar window while tray is unavailable.
    pub fn resolve_close_action(&self, window_already_minimized: bool) -> WindowCloseAction {
        if self.explicit_quit_requested.load(Ordering::Acquire) {
            return WindowCloseAction::ExitApplication;
        }
        let wants_background = self
            .db
            .with_conn(|conn| {
                let settings = settings_repo::load_settings(conn)?;
                if !settings.close_to_tray_when_monitoring {
                    return Ok(false);
                }
                let enabled = monitoring_repo::count_enabled_monitored_volumes(conn)?;
                Ok(enabled > 0)
            })
            .unwrap_or(false);

        if !wants_background {
            return WindowCloseAction::ExitApplication;
        }

        if self.tray_bridge().is_tray_available() {
            WindowCloseAction::HideToTray
        } else if window_already_minimized {
            WindowCloseAction::ExitApplication
        } else {
            WindowCloseAction::MinimizeToTaskbar
        }
    }

    /// Returns true only when closing the main window (`X`) can safely hide GRAVITY to a
    /// registered system tray icon.
    pub fn should_hide_on_close(&self) -> bool {
        self.resolve_close_action(false) == WindowCloseAction::HideToTray
    }

    pub fn request_explicit_quit(&self) {
        self.explicit_quit_requested.store(true, Ordering::Release);
    }

    pub fn shutdown(&self) {
        self.explicit_quit_requested.store(true, Ordering::Release);
        let (lock, cvar) = &*self.sched;
        if let Ok(mut guard) = lock.lock() {
            guard.shutdown = true;
            cvar.notify_all();
        }
        if let Ok(mut worker_guard) = self.worker.lock() {
            if let Some(handle) = worker_guard.take() {
                let _ = handle.join();
            }
        }
        self.tray_bridge().shutdown();
    }
}
