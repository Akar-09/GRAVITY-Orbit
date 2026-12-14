#![forbid(unsafe_code)]

use crate::domain::monitoring::{StorageDropAlert, TrayMenuState};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayAction {
    OpenMainWindow,
    OpenForAlert {
        volume_id: String,
        alert_id: Option<String>,
    },
    /// Fired if the OS system tray icon loses registration at runtime (e.g. Explorer restarted
    /// and re-registration failed) so any hidden main window can be restored immediately.
    TrayRegistrationLost,
    CheckNow,
    TogglePause,
    QuitApp,
}

/// Safe cross-platform abstraction over the OS system tray icon, popup menu,
/// and non-intrusive sudden-drop desktop notifications.
pub trait TrayBridge: Send + Sync {
    /// Returns true only when an OS system tray icon is actively registered and reachable by the user.
    fn is_tray_available(&self) -> bool;
    fn sync_tray_state(&self, state: &TrayMenuState);
    fn send_drop_notification(&self, alert: &StorageDropAlert, title: &str, body: &str);
    fn shutdown(&self);
}

pub struct NoopTrayBridge;

impl TrayBridge for NoopTrayBridge {
    fn is_tray_available(&self) -> bool {
        false
    }

    fn sync_tray_state(&self, _state: &TrayMenuState) {}
    fn send_drop_notification(&self, _alert: &StorageDropAlert, _title: &str, _body: &str) {}
    fn shutdown(&self) {}
}

#[cfg(test)]
pub mod mock {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    use super::TrayBridge;
    use crate::domain::monitoring::{StorageDropAlert, TrayMenuState};

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct RecordedNotification {
        pub alert_id: String,
        pub volume_id: String,
        pub dropped_bytes: u64,
        pub window_duration_secs: u64,
        pub title: String,
        pub body: String,
    }

    pub struct MockTrayBridge {
        tray_available: AtomicBool,
        last_menu: Mutex<Option<TrayMenuState>>,
        notifications: Mutex<Vec<RecordedNotification>>,
    }

    impl Default for MockTrayBridge {
        fn default() -> Self {
            Self {
                tray_available: AtomicBool::new(true),
                last_menu: Mutex::new(None),
                notifications: Mutex::new(Vec::new()),
            }
        }
    }

    impl MockTrayBridge {
        pub fn new() -> Self {
            Self::default()
        }

        pub fn new_unavailable() -> Self {
            Self {
                tray_available: AtomicBool::new(false),
                last_menu: Mutex::new(None),
                notifications: Mutex::new(Vec::new()),
            }
        }

        pub fn set_tray_available(&self, available: bool) {
            self.tray_available.store(available, Ordering::Release);
        }

        pub fn notifications(&self) -> Vec<RecordedNotification> {
            self.notifications.lock().expect("mock lock").clone()
        }

        pub fn last_menu_state(&self) -> Option<TrayMenuState> {
            self.last_menu.lock().expect("mock lock").clone()
        }
    }

    impl TrayBridge for MockTrayBridge {
        fn is_tray_available(&self) -> bool {
            self.tray_available.load(Ordering::Acquire)
        }

        fn sync_tray_state(&self, state: &TrayMenuState) {
            *self.last_menu.lock().expect("mock lock") = Some(state.clone());
        }

        fn send_drop_notification(&self, alert: &StorageDropAlert, title: &str, body: &str) {
            self.notifications
                .lock()
                .expect("mock lock")
                .push(RecordedNotification {
                    alert_id: alert.alert_id.clone(),
                    volume_id: alert.volume_id.clone(),
                    dropped_bytes: alert.dropped_bytes,
                    window_duration_secs: alert.window_duration_secs,
                    title: title.to_string(),
                    body: body.to_string(),
                });
        }

        fn shutdown(&self) {}
    }
}
