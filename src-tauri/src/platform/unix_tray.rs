#![forbid(unsafe_code)]

#[cfg(unix)]
mod imp {
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use tauri::image::Image;
    use tauri::menu::{Menu, MenuBuilder, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
    use tauri::AppHandle;

    use crate::domain::monitoring::{StorageDropAlert, TrayMenuState};
    use crate::logging::BoundedLogger;
    use crate::platform::tray::{TrayAction, TrayBridge};

    const MENU_ID_OPEN: &str = "gravity_tray_open";
    const MENU_ID_ALERT: &str = "gravity_tray_alert";
    const MENU_ID_CHECK_NOW: &str = "gravity_tray_check_now";
    const MENU_ID_TOGGLE_PAUSE: &str = "gravity_tray_toggle_pause";
    const MENU_ID_QUIT: &str = "gravity_tray_quit";

    pub struct UnixTauriTrayHost {
        app_handle: AppHandle,
        tray_icon: Mutex<Option<TrayIcon>>,
        available: AtomicBool,
        latest_alert: Mutex<Option<(String, String)>>,
        logger: Arc<BoundedLogger>,
    }

    impl UnixTauriTrayHost {
        pub fn spawn(
            app_handle: AppHandle,
            initial_state: TrayMenuState,
            logger: Arc<BoundedLogger>,
            on_action: Arc<dyn Fn(TrayAction) + Send + Sync>,
        ) -> Arc<Self> {
            let initial_alert = initial_state
                .latest_unacknowledged_alert
                .as_ref()
                .map(|(vid, aid, _)| (vid.clone(), aid.clone()));

            let host = Arc::new(Self {
                app_handle: app_handle.clone(),
                tray_icon: Mutex::new(None),
                available: AtomicBool::new(false),
                latest_alert: Mutex::new(initial_alert),
                logger: Arc::clone(&logger),
            });

            // On Linux without a graphical DISPLAY / WAYLAND_DISPLAY, skip attempting GTK tray creation.
            #[cfg(target_os = "linux")]
            if std::env::var_os("DISPLAY").is_none()
                && std::env::var_os("WAYLAND_DISPLAY").is_none()
            {
                logger.warn(
                    "tray.unix",
                    "No active X11/Wayland display detected; system tray disabled cleanly.",
                );
                return host;
            }

            let menu_res = Self::build_menu(&app_handle, &initial_state);
            let Ok(menu) = menu_res else {
                logger.warn(
                    "tray.unix",
                    "Failed constructing initial native tray menu; running without system tray.",
                );
                return host;
            };

            let icon: Image<'static> = app_handle
                .default_window_icon()
                .map(|img| Image::new_owned(img.rgba().to_vec(), img.width(), img.height()))
                .unwrap_or_else(Self::fallback_orbit_rgba_icon);

            let action_for_menu = Arc::clone(&on_action);
            let host_for_menu = Arc::clone(&host);
            let action_for_click = Arc::clone(&on_action);

            let builder = TrayIconBuilder::with_id("com.gravity.storagedetective.tray")
                .icon(icon)
                .menu(&menu)
                .tooltip(&initial_state.tooltip)
                .show_menu_on_left_click(cfg!(target_os = "macos"))
                .on_menu_event(move |_app, event| {
                    let id = event.id().as_ref();
                    match id {
                        MENU_ID_OPEN => action_for_menu(TrayAction::OpenMainWindow),
                        MENU_ID_ALERT => {
                            let alert_pair = host_for_menu
                                .latest_alert
                                .lock()
                                .ok()
                                .and_then(|g| g.clone());
                            if let Some((volume_id, alert_id)) = alert_pair {
                                action_for_menu(TrayAction::OpenForAlert {
                                    volume_id,
                                    alert_id: Some(alert_id),
                                });
                            } else {
                                action_for_menu(TrayAction::OpenMainWindow);
                            }
                        }
                        MENU_ID_CHECK_NOW => action_for_menu(TrayAction::CheckNow),
                        MENU_ID_TOGGLE_PAUSE => action_for_menu(TrayAction::TogglePause),
                        MENU_ID_QUIT => action_for_menu(TrayAction::QuitApp),
                        other => {
                            if let Some(vol_id) = other.strip_prefix("gravity_drive:") {
                                action_for_menu(TrayAction::OpenForAlert {
                                    volume_id: vol_id.to_string(),
                                    alert_id: None,
                                });
                            }
                        }
                    }
                })
                .on_tray_icon_event(move |_tray, event| match event {
                    TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } if !cfg!(target_os = "macos") => {
                        action_for_click(TrayAction::OpenMainWindow);
                    }
                    _ => {}
                });

            match builder.build(&app_handle) {
                Ok(tray) => {
                    if let Ok(mut g) = host.tray_icon.lock() {
                        *g = Some(tray);
                    }
                    host.available.store(true, Ordering::Release);
                    logger.info(
                        "tray.unix",
                        "Registered native system tray / menu-bar icon.",
                    );
                }
                Err(err) => {
                    host.available.store(false, Ordering::Release);
                    logger.warn(
                        "tray.unix",
                        &format!(
                            "System tray unavailable in current desktop session ({err}); falling back to visible window mode."
                        ),
                    );
                }
            }

            host
        }

        fn build_menu(
            app_handle: &AppHandle,
            state: &TrayMenuState,
        ) -> tauri::Result<Menu<tauri::Wry>> {
            let mut builder = MenuBuilder::new(app_handle);

            let header = MenuItem::with_id(
                app_handle,
                "gravity_tray_header",
                &state.header_line,
                false,
                None::<&str>,
            )?;
            builder = builder.item(&header);

            if let Some((_, _, ref alert_label)) = state.latest_unacknowledged_alert {
                let alert_item =
                    MenuItem::with_id(app_handle, MENU_ID_ALERT, alert_label, true, None::<&str>)?;
                builder = builder.item(&alert_item);
            }

            if !state.drive_lines.is_empty() {
                builder = builder.separator();
                for line in &state.drive_lines {
                    let id = format!("gravity_drive:{}", line.volume_id);
                    let item = MenuItem::with_id(app_handle, id, &line.text, true, None::<&str>)?;
                    builder = builder.item(&item);
                }
            }

            builder = builder.separator();
            let open_item =
                MenuItem::with_id(app_handle, MENU_ID_OPEN, "Open GRAVITY", true, None::<&str>)?;
            let check_item = MenuItem::with_id(
                app_handle,
                MENU_ID_CHECK_NOW,
                "Check Drives Now",
                state.any_enabled,
                None::<&str>,
            )?;
            let pause_label = if state.is_paused {
                "Resume Background Monitoring"
            } else {
                "Pause Background Monitoring"
            };
            let pause_item = MenuItem::with_id(
                app_handle,
                MENU_ID_TOGGLE_PAUSE,
                pause_label,
                state.any_enabled,
                None::<&str>,
            )?;
            let quit_item =
                MenuItem::with_id(app_handle, MENU_ID_QUIT, "Quit GRAVITY", true, None::<&str>)?;

            builder
                .item(&open_item)
                .item(&check_item)
                .item(&pause_item)
                .separator()
                .item(&quit_item)
                .build()
        }

        fn fallback_orbit_rgba_icon() -> Image<'static> {
            let size = 16u32;
            let mut rgba = vec![0u8; (size * size * 4) as usize];
            for y in 0..size {
                for x in 0..size {
                    let dx = (x as f32) - 7.5;
                    let dy = (y as f32) - 7.5;
                    let dist = (dx * dx + dy * dy).sqrt();
                    let idx = ((y * size + x) * 4) as usize;
                    if dist <= 6.2 {
                        rgba[idx] = 169;
                        rgba[idx + 1] = 150;
                        rgba[idx + 2] = 255;
                        rgba[idx + 3] = 255;
                    }
                }
            }
            Image::new_owned(rgba, size, size)
        }
    }

    impl TrayBridge for UnixTauriTrayHost {
        fn is_tray_available(&self) -> bool {
            self.available.load(Ordering::Acquire)
        }

        fn sync_tray_state(&self, state: &TrayMenuState) {
            if !self.is_tray_available() {
                return;
            }
            if let Ok(mut alert_guard) = self.latest_alert.lock() {
                *alert_guard = state
                    .latest_unacknowledged_alert
                    .as_ref()
                    .map(|(vid, aid, _)| (vid.clone(), aid.clone()));
            }
            let Ok(guard) = self.tray_icon.lock() else {
                return;
            };
            let Some(ref tray) = *guard else {
                return;
            };
            let _ = tray.set_tooltip(Some(&state.tooltip));
            if let Ok(menu) = Self::build_menu(&self.app_handle, state) {
                let _ = tray.set_menu(Some(menu));
            }
        }

        fn send_drop_notification(&self, _alert: &StorageDropAlert, title: &str, body: &str) {
            #[cfg(target_os = "macos")]
            {
                // Pass title & body via environment variables so zero user/volume text is interpolated into AppleScript.
                let res = Command::new("/usr/bin/osascript")
                    .env("GRAVITY_NOTIFY_TITLE", title)
                    .env("GRAVITY_NOTIFY_BODY", body)
                    .arg("-e")
                    .arg("display notification (system attribute \"GRAVITY_NOTIFY_BODY\") with title (system attribute \"GRAVITY_NOTIFY_TITLE\")")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                if let Err(err) = res {
                    self.logger.warn(
                        "tray.notify",
                        &format!("macOS notification dispatch warning: {err}"),
                    );
                }
            }

            #[cfg(not(target_os = "macos"))]
            {
                let res = Command::new("notify-send")
                    .arg("--app-name=GRAVITY")
                    .arg(title)
                    .arg(body)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn();
                if let Err(err) = res {
                    self.logger.warn(
                        "tray.notify",
                        &format!("Linux notify-send dispatch warning: {err}"),
                    );
                }
            }
        }

        fn shutdown(&self) {
            self.available.store(false, Ordering::Release);
            if let Ok(mut guard) = self.tray_icon.lock() {
                if let Some(tray) = guard.take() {
                    let _ = tray.set_visible(false);
                }
            }
        }
    }
}

#[cfg(unix)]
pub use imp::UnixTauriTrayHost;
