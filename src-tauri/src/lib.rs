pub mod apps;
pub mod cleanup;
pub mod commands;
pub mod db;
pub mod detective;
pub mod domain;
pub mod logging;
pub mod monitor;
pub mod platform;
pub mod scanner;
pub mod state;
pub mod summary;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use tauri::{Emitter, Manager};

use crate::apps::AppUninstallCoordinator;
use crate::cleanup::{CleanupCoordinator, CleanupCoordinatorDeps};
use crate::db::Database;
use crate::domain::monitoring::OpenVolumeEventPayload;
use crate::logging::BoundedLogger;
use crate::monitor::{build_status_and_tray_state, MonitorCoordinator, WindowCloseAction};
#[cfg(target_os = "linux")]
use crate::platform::LinuxDriveProvider;
#[cfg(target_os = "macos")]
use crate::platform::MacosDriveProvider;
#[cfg(any(target_os = "linux", target_os = "macos"))]
use crate::platform::UnixSecretStore;
#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
use crate::platform::UnsupportedSecretStore;
#[cfg(windows)]
use crate::platform::{
    report_fatal_single_instance_failure, InstanceInitOutcome, WindowsCleanupFs,
    WindowsDpapiSecretStore, WindowsDriveProvider, WindowsFsEntryReader,
    WindowsInstalledAppProvider, WindowsSafetyEnvProvider, WindowsSingleInstance, WindowsTrayHost,
    WindowsWinHttpAiClient, DEFAULT_INSTANCE_KEY,
};
#[cfg(unix)]
use crate::platform::{
    InstanceInitOutcome, UnixAiHttpClient, UnixCleanupFs, UnixFsEntryReader, UnixSafetyEnvProvider,
    UnixSingleInstance, UnixTauriTrayHost, UnsupportedInstalledAppProvider,
    DEFAULT_UNIX_INSTANCE_KEY,
};
#[cfg(not(any(windows, unix)))]
use crate::platform::{
    NoopSingleInstanceHandle, StaticSafetyEnvProvider, UnsupportedAiProviderClient,
    UnsupportedInstalledAppProvider, UnsupportedSecretStore,
};
use crate::platform::{SingleInstanceHandle, TrayAction, TrayBridge};
use crate::scanner::ScanCoordinator;
use crate::state::AppState;
use crate::summary::{SummaryCoordinator, SummaryCoordinatorDeps};

fn restore_and_focus_main_window(app_handle: &tauri::AppHandle) {
    let handle = app_handle.clone();
    let _ = app_handle.run_on_main_thread(move || {
        if let Some(win) = handle.get_webview_window("main") {
            let _ = win.show();
            let _ = win.unminimize();
            #[cfg(windows)]
            if let Ok(native_hwnd) = win.hwnd() {
                crate::platform::windows_instance::force_show_and_focus_hwnd(
                    native_hwnd.0 as isize,
                );
            }
            let _ = win.set_focus();
        }
    });
}

static EXIT_IN_PROGRESS: AtomicBool = AtomicBool::new(false);

pub(crate) fn perform_graceful_exit(
    app_handle: &tauri::AppHandle,
    state: &AppState,
    reason_tag: &str,
    reason_msg: &str,
) {
    if EXIT_IN_PROGRESS
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    state.logger.info(reason_tag, reason_msg);
    state.monitor.request_explicit_quit();
    let _ = state.cleanup.cancel_active_operation();
    if let Some(active) = state.scanner.active_snapshot() {
        let _ = state.scanner.cancel_scan(&active.scan_id);
    }
    state.monitor.shutdown();
    if let Err(err) = state.db.checkpoint_wal_truncate() {
        state.logger.warn(
            "shutdown.wal",
            &format!("SQLite WAL truncate checkpoint returned warning: {err}"),
        );
    }
    state.logger.info(
        "shutdown",
        "Graceful shutdown complete; releasing single-instance lock.",
    );
    state.instance_guard.shutdown();
    app_handle.exit(0);
}

#[cfg(any(windows, unix))]
fn resolve_instance_key() -> String {
    if let Ok(raw) = std::env::var("GRAVITY_INSTANCE_KEY") {
        let trimmed = raw.trim();
        if !trimmed.is_empty()
            && trimmed.len() <= 96
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
        {
            return trimmed.to_string();
        }
    }
    #[cfg(windows)]
    {
        DEFAULT_INSTANCE_KEY.to_string()
    }
    #[cfg(unix)]
    {
        DEFAULT_UNIX_INSTANCE_KEY.to_string()
    }
}

fn resolve_local_data_dir(app: &tauri::App) -> std::io::Result<PathBuf> {
    if let Ok(override_raw) = std::env::var("GRAVITY_APP_DATA_DIR") {
        let trimmed = override_raw.trim();
        if !trimmed.is_empty() {
            let candidate = PathBuf::from(trimmed);
            if !candidate.is_absolute() || candidate.parent().and_then(|p| p.parent()).is_none() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "GRAVITY_APP_DATA_DIR must be an absolute non-root local directory path.",
                ));
            }
            std::fs::create_dir_all(&candidate)?;
            return Ok(candidate);
        }
    }

    app.path()
        .app_local_data_dir()
        .map_err(|e| std::io::Error::other(format!("Failed resolving app_local_data_dir: {e}")))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
struct UnsupportedDriveProvider;

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
impl crate::platform::DriveProvider for UnsupportedDriveProvider {
    fn list_volumes(
        &self,
    ) -> crate::domain::error::AppResult<Vec<crate::domain::drive::VolumeInfo>> {
        Err(crate::domain::error::AppError::drive_query(
            "GRAVITY supports Windows, Linux, and macOS local volumes.",
            None,
        ))
    }
}

#[cfg(not(any(windows, unix)))]
struct UnsupportedFsEntryReader;

#[cfg(not(any(windows, unix)))]
impl crate::platform::FsEntryReader for UnsupportedFsEntryReader {
    fn query_cluster_bytes(&self, _mount_root: &std::path::Path) -> u64 {
        4096
    }

    fn verify_volume_mounted(
        &self,
        _mount_root: &std::path::Path,
        _expected_volume_id: &str,
    ) -> bool {
        false
    }

    fn read_directory(
        &self,
        _dir: &std::path::Path,
        _on_entry: &mut dyn FnMut(crate::platform::fs_reader::RawDirEntry) -> bool,
    ) -> Result<(), crate::platform::fs_reader::DirReadError> {
        Err(
            crate::platform::fs_reader::DirReadError::VolumeDisconnected(
                "Unsupported platform".into(),
            ),
        )
    }

    fn query_allocated_bytes(
        &self,
        _file_path: &std::path::Path,
    ) -> Result<u64, crate::platform::fs_reader::FileAllocError> {
        Err(crate::platform::fs_reader::FileAllocError::VolumeDisconnected)
    }
}

#[cfg(not(any(windows, unix)))]
struct UnsupportedCleanupFs;

#[cfg(not(any(windows, unix)))]
impl crate::platform::CleanupFsOps for UnsupportedCleanupFs {
    fn resolve_volume_for_path(
        &self,
        _path: &std::path::Path,
    ) -> Result<(String, std::path::PathBuf), crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn verify_no_reparse_ancestors(
        &self,
        _path: &std::path::Path,
        _stop_at_mount: &std::path::Path,
    ) -> Result<(), crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn resolve_canonical_path_within_mount(
        &self,
        _path: &std::path::Path,
        _mount_root: &std::path::Path,
    ) -> Result<crate::platform::ResolvedCanonicalPaths, crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn probe_entry(
        &self,
        _path: &std::path::Path,
        _cluster_bytes: u64,
        _check_exclusive: bool,
    ) -> Result<crate::platform::CleanupNodeProbe, crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn probe_delete_permission(
        &self,
        _path: &std::path::Path,
    ) -> Result<(), crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn list_dir_entries(
        &self,
        _dir: &std::path::Path,
        _on_entry: &mut dyn FnMut(crate::platform::CleanupChildEntry) -> bool,
    ) -> Result<(), crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn query_compressed_file_bytes(&self, _file_path: &std::path::Path) -> Option<u64> {
        None
    }

    fn read_small_text_prefix(
        &self,
        _file_path: &std::path::Path,
        _max_bytes: usize,
    ) -> Option<String> {
        None
    }

    fn ensure_plain_dir_all(
        &self,
        _dir: &std::path::Path,
        _stop_at_mount: &std::path::Path,
    ) -> Result<(), crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn move_verified_entry_same_volume(
        &self,
        _src: &std::path::Path,
        _dst: &std::path::Path,
        _expected: &crate::platform::VerifiedMoveTarget,
    ) -> Result<crate::platform::VerifiedMoveOutcome, crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn delete_verified_regular_file(
        &self,
        _path: &std::path::Path,
        _expected: &crate::platform::VerifiedRegularFileTarget,
    ) -> Result<(), crate::platform::CleanupFsError> {
        Err(crate::platform::CleanupFsError::Io(
            "Unsupported platform".into(),
        ))
    }

    fn pick_folder_dialog(&self, _title: &str) -> Option<std::path::PathBuf> {
        None
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(any(windows, unix))]
    let instance_key = resolve_instance_key();

    #[cfg(windows)]
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--shutdown-existing")
    {
        match WindowsSingleInstance::signal_existing_instance_shutdown(
            &instance_key,
            std::time::Duration::from_secs(6),
        ) {
            Ok(_) => return,
            Err(err) => {
                eprintln!("GRAVITY failed to stop existing instance: {err}");
                std::process::exit(1);
            }
        }
    }

    #[cfg(unix)]
    if std::env::args()
        .skip(1)
        .any(|arg| arg == "--shutdown-existing")
    {
        match UnixSingleInstance::signal_existing_instance_shutdown(
            &instance_key,
            std::time::Duration::from_secs(6),
        ) {
            Ok(_) => return,
            Err(err) => {
                eprintln!("GRAVITY failed to stop existing instance: {err}");
                std::process::exit(1);
            }
        }
    }

    #[cfg(windows)]
    let instance_guard: Arc<dyn SingleInstanceHandle> =
        match WindowsSingleInstance::acquire_or_activate(&instance_key) {
            Ok(InstanceInitOutcome::SecondaryActivated) => {
                return;
            }
            Ok(InstanceInitOutcome::Primary(guard)) => guard,
            Err(err) => {
                report_fatal_single_instance_failure(&err);
                std::process::exit(1);
            }
        };

    #[cfg(unix)]
    let instance_guard: Arc<dyn SingleInstanceHandle> =
        match UnixSingleInstance::acquire_or_activate(&instance_key) {
            Ok(InstanceInitOutcome::SecondaryActivated) => {
                return;
            }
            Ok(InstanceInitOutcome::Primary(guard)) => guard,
            Err(err) => {
                eprintln!("GRAVITY fatal single-instance lock error: {err}");
                std::process::exit(1);
            }
        };

    #[cfg(not(any(windows, unix)))]
    let instance_guard: Arc<dyn SingleInstanceHandle> = Arc::new(NoopSingleInstanceHandle);

    let guard_for_setup = Arc::clone(&instance_guard);

    tauri::Builder::default()
        .setup(move |app| {
            let local_data_dir = resolve_local_data_dir(app)?;

            let log_dir = local_data_dir.join("logs");
            let logger = Arc::new(BoundedLogger::new(log_dir)?);
            logger.info(
                "startup",
                &format!(
                    "Initializing GRAVITY v{} backend (os={}, data_dir={}).",
                    env!("CARGO_PKG_VERSION"),
                    std::env::consts::OS,
                    local_data_dir.display()
                ),
            );

            let db_path = local_data_dir.join("gravity.db");
            let db = Arc::new(Database::open(db_path).map_err(|e| {
                logger.error("startup", &format!("Database initialization failed: {e}"));
                std::io::Error::other(e.to_string())
            })?);

            #[cfg(windows)]
            let drive_provider: Arc<dyn crate::platform::DriveProvider> =
                Arc::new(WindowsDriveProvider::new());
            #[cfg(target_os = "linux")]
            let drive_provider: Arc<dyn crate::platform::DriveProvider> =
                Arc::new(LinuxDriveProvider::new());
            #[cfg(target_os = "macos")]
            let drive_provider: Arc<dyn crate::platform::DriveProvider> =
                Arc::new(MacosDriveProvider::new());
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let drive_provider: Arc<dyn crate::platform::DriveProvider> =
                Arc::new(UnsupportedDriveProvider);

            #[cfg(windows)]
            let fs_reader: Arc<dyn crate::platform::FsEntryReader> =
                Arc::new(WindowsFsEntryReader::new());
            #[cfg(unix)]
            let fs_reader: Arc<dyn crate::platform::FsEntryReader> =
                Arc::new(UnixFsEntryReader::new(Arc::clone(&drive_provider)));
            #[cfg(not(any(windows, unix)))]
            let fs_reader: Arc<dyn crate::platform::FsEntryReader> =
                Arc::new(UnsupportedFsEntryReader);

            #[cfg(windows)]
            let cleanup_fs: Arc<dyn crate::platform::CleanupFsOps> =
                Arc::new(WindowsCleanupFs::new());
            #[cfg(unix)]
            let cleanup_fs: Arc<dyn crate::platform::CleanupFsOps> =
                Arc::new(UnixCleanupFs::new(Arc::clone(&drive_provider)));
            #[cfg(not(any(windows, unix)))]
            let cleanup_fs: Arc<dyn crate::platform::CleanupFsOps> =
                Arc::new(UnsupportedCleanupFs);

            let scanner = Arc::new(ScanCoordinator::new(Arc::clone(&fs_reader)));
            let monitor = MonitorCoordinator::new(
                Arc::clone(&db),
                Arc::clone(&drive_provider),
                Arc::clone(&logger),
            );
            let cleanup = CleanupCoordinator::new(CleanupCoordinatorDeps {
                db: Arc::clone(&db),
                drives: Arc::clone(&drive_provider),
                fs_reader,
                fs_ops: cleanup_fs,
                scanner: Arc::clone(&scanner),
                instance_guard: Arc::clone(&guard_for_setup),
                app_local_data_dir: local_data_dir.clone(),
                logger: Arc::clone(&logger),
            });

            #[cfg(windows)]
            let installed_app_provider: Arc<dyn crate::platform::InstalledAppProvider> =
                Arc::new(WindowsInstalledAppProvider::new());
            #[cfg(not(windows))]
            let installed_app_provider: Arc<dyn crate::platform::InstalledAppProvider> =
                Arc::new(UnsupportedInstalledAppProvider);

            #[cfg(windows)]
            let app_safety_env: Arc<dyn crate::platform::SafetyEnvironmentProvider> =
                Arc::new(WindowsSafetyEnvProvider::new());
            #[cfg(unix)]
            let app_safety_env: Arc<dyn crate::platform::SafetyEnvironmentProvider> =
                Arc::new(UnixSafetyEnvProvider::new());
            #[cfg(not(any(windows, unix)))]
            let app_safety_env: Arc<dyn crate::platform::SafetyEnvironmentProvider> =
                Arc::new(StaticSafetyEnvProvider::new(Default::default()));

            let apps = Arc::new(AppUninstallCoordinator::new(
                installed_app_provider,
                Arc::clone(&drive_provider),
                Arc::clone(&scanner),
                Arc::clone(&db),
                app_safety_env,
                local_data_dir.clone(),
                Arc::clone(&logger),
            ));

            let apps_for_cleanup = Arc::clone(&apps);
            cleanup.set_registered_app_dirs_provider(Arc::new(move || {
                apps_for_cleanup.verified_installed_app_dirs()
            }));

            #[cfg(windows)]
            let secret_store: Arc<dyn crate::platform::SecretStore> =
                Arc::new(WindowsDpapiSecretStore::new(local_data_dir));
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            let secret_store: Arc<dyn crate::platform::SecretStore> =
                Arc::new(UnixSecretStore::new());
            #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
            let secret_store: Arc<dyn crate::platform::SecretStore> =
                Arc::new(UnsupportedSecretStore);

            #[cfg(windows)]
            let ai_client: Arc<dyn crate::platform::AiProviderClient> =
                Arc::new(WindowsWinHttpAiClient::new());
            #[cfg(unix)]
            let ai_client: Arc<dyn crate::platform::AiProviderClient> =
                Arc::new(UnixAiHttpClient::new());
            #[cfg(not(any(windows, unix)))]
            let ai_client: Arc<dyn crate::platform::AiProviderClient> =
                Arc::new(UnsupportedAiProviderClient);

            let summary = SummaryCoordinator::new(SummaryCoordinatorDeps {
                db: Arc::clone(&db),
                drives: Arc::clone(&drive_provider),
                scanner: Arc::clone(&scanner),
                secret_store,
                ai_client,
                logger: Arc::clone(&logger),
            });

            if guard_for_setup.is_exclusive_owner() {
                if let Err(err) = cleanup.recover_interrupted_items_on_startup() {
                    logger.error(
                        "cleanup.recovery",
                        &format!("Startup quarantine recovery encountered an error: {err}"),
                    );
                }
            }

            let app_handle_for_events = app.handle().clone();
            monitor.set_event_emitter(Arc::new(move |event_name, payload| {
                let _ = app_handle_for_events.emit(event_name, payload);
            }));

            let handle_for_instance = app.handle().clone();
            let monitor_for_instance = Arc::clone(&monitor);
            let logger_for_instance = Arc::clone(&logger);
            guard_for_setup.set_activate_callback(Arc::new(move || {
                logger_for_instance.info(
                    "instance.activate",
                    "Restoring existing main window in response to secondary launch.",
                );
                restore_and_focus_main_window(&handle_for_instance);
                let mon = Arc::clone(&monitor_for_instance);
                let _ = std::thread::spawn(move || {
                    let _ = mon.refresh_status_and_emit(true);
                });
            }));

            let handle_for_shutdown = app.handle().clone();
            let guard_for_early_shutdown = Arc::clone(&guard_for_setup);
            guard_for_setup.set_shutdown_callback(Arc::new(move || {
                let app_h = handle_for_shutdown.clone();
                let early_guard = Arc::clone(&guard_for_early_shutdown);
                let _ = std::thread::Builder::new()
                    .name("gravity-installer-shutdown".into())
                    .spawn(move || {
                        if let Some(state) = app_h.try_state::<AppState>() {
                            perform_graceful_exit(
                                &app_h,
                                &state,
                                "instance.shutdown",
                                "Graceful shutdown requested by installer, uninstaller, or OS session.",
                            );
                        } else {
                            early_guard.shutdown();
                            app_h.exit(0);
                        }
                    });
            }));

            #[cfg(any(windows, unix))]
            {
                let initial_tray =
                    build_status_and_tray_state(&db, drive_provider.as_ref(), None, false)
                        .map(|(_, tray)| tray)
                        .unwrap_or_else(|_| crate::domain::monitoring::TrayMenuState {
                            tooltip: "GRAVITY — Background Monitoring Off".into(),
                            header_line: "GRAVITY — Background Monitoring Off".into(),
                            drive_lines: Vec::new(),
                            any_enabled: false,
                            is_paused: false,
                            latest_unacknowledged_alert: None,
                        });

                let handle_for_tray = app.handle().clone();
                let monitor_for_tray = Arc::clone(&monitor);
                let tray_action_cb: Arc<dyn Fn(TrayAction) + Send + Sync> =
                    Arc::new(move |action| match action {
                        TrayAction::OpenMainWindow => {
                            restore_and_focus_main_window(&handle_for_tray);
                        }
                        TrayAction::OpenForAlert {
                            volume_id,
                            alert_id,
                        } => {
                            restore_and_focus_main_window(&handle_for_tray);
                            let _ = handle_for_tray.emit(
                                "monitor://open-volume",
                                OpenVolumeEventPayload {
                                    volume_id,
                                    alert_id,
                                },
                            );
                        }
                        TrayAction::TrayRegistrationLost => {
                            restore_and_focus_main_window(&handle_for_tray);
                            let mon = Arc::clone(&monitor_for_tray);
                            let _ = std::thread::spawn(move || {
                                let _ = mon.refresh_status_and_emit(true);
                            });
                        }
                        TrayAction::CheckNow => {
                            let mon = Arc::clone(&monitor_for_tray);
                            let _ = std::thread::spawn(move || {
                                let _ = mon.sample_now();
                            });
                        }
                        TrayAction::TogglePause => {
                            let mon = Arc::clone(&monitor_for_tray);
                            let _ = std::thread::spawn(move || {
                                let _ = mon.toggle_paused();
                            });
                        }
                        TrayAction::QuitApp => {
                            let app_h = handle_for_tray.clone();
                            let _ = std::thread::spawn(move || {
                                if let Some(state) = app_h.try_state::<AppState>() {
                                    perform_graceful_exit(
                                        &app_h,
                                        &state,
                                        "tray.quit",
                                        "Quit GRAVITY selected from system tray.",
                                    );
                                } else {
                                    app_h.exit(0);
                                }
                            });
                        }
                    });

                #[cfg(windows)]
                let tray_host: Arc<dyn TrayBridge> =
                    WindowsTrayHost::spawn(initial_tray, Arc::clone(&logger), tray_action_cb);
                #[cfg(unix)]
                let tray_host: Arc<dyn TrayBridge> = UnixTauriTrayHost::spawn(
                    app.handle().clone(),
                    initial_tray,
                    Arc::clone(&logger),
                    tray_action_cb,
                );

                if !tray_host.is_tray_available() {
                    restore_and_focus_main_window(app.handle());
                }

                monitor.set_tray_bridge(tray_host);
            }

            monitor.start_background_loop();

            let startup_logger = Arc::clone(&logger);
            app.manage(AppState::new(
                db,
                drive_provider,
                scanner,
                monitor,
                cleanup,
                apps,
                summary,
                Arc::clone(&guard_for_setup),
                logger,
            ));
            startup_logger.info(
                "startup.ready",
                "GRAVITY backend initialization complete; window ready.",
            );
            Ok(())
        })
        .on_window_event(|window, event| {
            if window.label() != "main" {
                return;
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<AppState>();
                let is_visible = window.is_visible().unwrap_or(true);
                if !is_visible {
                    // An external caller (such as an installer or Task Manager) sent WM_CLOSE
                    // while GRAVITY was already hidden in the system tray. Perform full graceful exit.
                    api.prevent_close();
                    let app_h = window.app_handle().clone();
                    let state_cloned = state.inner().clone();
                    let _ = std::thread::spawn(move || {
                        perform_graceful_exit(
                            &app_h,
                            &state_cloned,
                            "window.hidden_close",
                            "External close requested while hidden in tray; exiting gracefully.",
                        );
                    });
                    return;
                }

                let already_minimized = window.is_minimized().unwrap_or(false);
                match state.monitor.resolve_close_action(already_minimized) {
                    WindowCloseAction::HideToTray => {
                        api.prevent_close();
                        let _ = window.hide();
                        state.logger.info(
                            "window.close_to_tray",
                            "Main window hidden to system tray while background monitoring is enabled.",
                        );
                    }
                    WindowCloseAction::MinimizeToTaskbar => {
                        api.prevent_close();
                        let _ = window.show();
                        let _ = window.minimize();
                        state.logger.warn(
                            "window.tray_fallback",
                            "System tray icon unavailable; minimized main window to taskbar instead of hiding so it stays accessible.",
                        );
                    }
                    WindowCloseAction::ExitApplication => {
                        let _ = state.cleanup.cancel_active_operation();
                        if let Some(active) = state.scanner.active_snapshot() {
                            let _ = state.scanner.cancel_scan(&active.scan_id);
                        }
                        state.monitor.shutdown();
                        let _ = state.db.checkpoint_wal_truncate();
                        state.instance_guard.shutdown();
                    }
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::drives::list_volumes,
            commands::drives::get_volume_detail,
            commands::drives::get_volume_observations,
            commands::scans::start_volume_scan,
            commands::scans::cancel_volume_scan,
            commands::scans::get_active_scan,
            commands::scans::get_latest_scan_summary,
            commands::explorer::get_explorer_listing,
            commands::explorer::get_largest_files,
            commands::explorer::show_in_explorer,
            commands::installed_apps::list_installed_apps,
            commands::installed_apps::get_active_uninstall_session,
            commands::installed_apps::start_uninstall_handoff,
            commands::installed_apps::retry_uninstall_handoff,
            commands::installed_apps::bind_uninstall_rescan,
            commands::installed_apps::complete_uninstall_measurement,
            commands::installed_apps::cancel_uninstall_session,
            commands::detective::list_volume_snapshots,
            commands::detective::save_scan_snapshot,
            commands::detective::set_baseline_snapshot,
            commands::detective::delete_scan_snapshot,
            commands::detective::compare_volume_snapshots,
            commands::detective::inspect_snapshot_diff_folder,
            commands::monitoring::get_monitoring_status,
            commands::monitoring::set_volume_monitoring,
            commands::monitoring::set_monitoring_paused,
            commands::monitoring::run_monitoring_sample_now,
            commands::monitoring::acknowledge_storage_alert,
            commands::monitoring::quit_application,
            commands::cleanup::get_cleanup_overview,
            commands::cleanup::get_volume_runway,
            commands::cleanup::pick_cleanup_folder,
            commands::cleanup::add_cleanup_scope,
            commands::cleanup::set_cleanup_scope_enabled,
            commands::cleanup::remove_cleanup_scope,
            commands::cleanup::set_cleanup_quarantine_location,
            commands::cleanup::set_cleanup_stale_build_days,
            commands::cleanup::preview_cleanup_candidates,
            commands::cleanup::scan_drive_cleanup_candidates,
            commands::cleanup::cancel_cleanup_operation,
            commands::cleanup::prepare_cleanup_confirmation,
            commands::cleanup::revoke_cleanup_confirmations,
            commands::cleanup::execute_cleanup_move,
            commands::cleanup::execute_cleanup_delete,
            commands::cleanup::restore_quarantine_item,
            commands::cleanup::inspect_files_safety,
            commands::cleanup::inspect_manual_delete_targets,
            commands::cleanup::execute_manual_delete,
            commands::cleanup::revoke_manual_delete_sessions,
            commands::cleanup::revoke_cleanup_preview_session,
            commands::cleanup::add_verified_personal_root,
            commands::cleanup::remove_verified_personal_root,
            commands::summary::generate_storage_summary,
            commands::summary::preview_ai_summary_payload,
            commands::summary::send_approved_ai_summary,
            commands::summary::get_ai_provider_status,
            commands::summary::save_ai_api_key,
            commands::summary::clear_ai_api_key,
            commands::settings::get_settings,
            commands::settings::update_settings,
            commands::settings::reset_settings,
            commands::system::get_app_info,
        ])
        .build(tauri::generate_context!())
        .expect("error while building GRAVITY desktop application")
        .run(|app_handle, event| {
            if let tauri::RunEvent::Exit = event {
                if let Some(state) = app_handle.try_state::<AppState>() {
                    let _ = state.cleanup.cancel_active_operation();
                    if let Some(active) = state.scanner.active_snapshot() {
                        let _ = state.scanner.cancel_scan(&active.scan_id);
                    }
                    state.monitor.shutdown();
                    let _ = state.db.checkpoint_wal_truncate();
                    state.instance_guard.shutdown();
                }
            }
        });

    instance_guard.shutdown();
}
