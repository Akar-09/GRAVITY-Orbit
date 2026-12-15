#![forbid(unsafe_code)]

use std::sync::Arc;

pub type ActivateExistingCallback = Arc<dyn Fn() + Send + Sync>;
pub type ShutdownExistingCallback = Arc<dyn Fn() + Send + Sync>;

/// Safe cross-platform handle representing ownership of the single running GRAVITY instance.
pub trait SingleInstanceHandle: Send + Sync {
    /// Returns true ONLY while this process actively holds the OS single-instance lock.
    /// Mutating operations (such as Phase 06 Quarantine moves and restores) must refuse to run
    /// whenever this returns false.
    fn is_exclusive_owner(&self) -> bool;

    /// Registers the callback invoked when a subsequent `gravity.exe` launch requests
    /// restoring and focusing the existing application window.
    fn set_activate_callback(&self, cb: ActivateExistingCallback);

    /// Registers the callback invoked when an installer, uninstaller, or OS session shutdown
    /// signals the running (including tray-hidden) GRAVITY instance to exit cleanly.
    fn set_shutdown_callback(&self, cb: ShutdownExistingCallback);

    /// Tears down the single-instance IPC listener and releases the OS instance lock.
    fn shutdown(&self);
}

pub enum InstanceInitOutcome {
    /// This process is the sole active GRAVITY instance and owns the OS lock.
    Primary(Arc<dyn SingleInstanceHandle>),
    /// An existing GRAVITY instance is already running and was signaled to restore its window.
    SecondaryActivated,
}

pub struct NoopSingleInstanceHandle;

impl SingleInstanceHandle for NoopSingleInstanceHandle {
    fn is_exclusive_owner(&self) -> bool {
        false
    }

    fn set_activate_callback(&self, _cb: ActivateExistingCallback) {}
    fn set_shutdown_callback(&self, _cb: ShutdownExistingCallback) {}
    fn shutdown(&self) {}
}

#[cfg(test)]
pub mod mock {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    use super::{ActivateExistingCallback, ShutdownExistingCallback, SingleInstanceHandle};

    pub struct MockInstanceHandle {
        exclusive: AtomicBool,
    }

    impl MockInstanceHandle {
        pub fn new_exclusive() -> Arc<Self> {
            Arc::new(Self {
                exclusive: AtomicBool::new(true),
            })
        }

        pub fn new_unowned() -> Arc<Self> {
            Arc::new(Self {
                exclusive: AtomicBool::new(false),
            })
        }

        pub fn set_exclusive(&self, val: bool) {
            self.exclusive.store(val, Ordering::Release);
        }
    }

    impl SingleInstanceHandle for MockInstanceHandle {
        fn is_exclusive_owner(&self) -> bool {
            self.exclusive.load(Ordering::Acquire)
        }

        fn set_activate_callback(&self, _cb: ActivateExistingCallback) {}

        fn set_shutdown_callback(&self, _cb: ShutdownExistingCallback) {}

        fn shutdown(&self) {
            self.exclusive.store(false, Ordering::Release);
        }
    }
}
