pub mod ai_provider;
pub mod cleanup_fs;
pub mod fs_reader;
pub mod instance;
pub mod provider;
pub mod tray;
#[cfg(windows)]
pub mod windows_ai_provider;
#[cfg(windows)]
pub mod windows_cleanup_fs;
#[cfg(windows)]
pub mod windows_drives;
#[cfg(windows)]
pub mod windows_fs;
#[cfg(windows)]
pub mod windows_instance;
#[cfg(windows)]
pub mod windows_tray;

pub use ai_provider::{
    AiCompletionTransportRequest, AiCompletionTransportResponse, AiProviderClient, AiProviderError,
    SecretStore, UnsupportedAiProviderClient, UnsupportedSecretStore,
};
pub use cleanup_fs::{
    CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe, VerifiedRegularFileTarget,
};
pub use fs_reader::FsEntryReader;
pub use instance::{
    ActivateExistingCallback, InstanceInitOutcome, NoopSingleInstanceHandle,
    ShutdownExistingCallback, SingleInstanceHandle,
};
pub use provider::DriveProvider;
pub use tray::{NoopTrayBridge, TrayAction, TrayBridge};
#[cfg(windows)]
pub use windows_ai_provider::{WindowsDpapiSecretStore, WindowsWinHttpAiClient};
#[cfg(windows)]
pub use windows_cleanup_fs::WindowsCleanupFs;
#[cfg(windows)]
pub use windows_drives::WindowsDriveProvider;
#[cfg(windows)]
pub use windows_fs::WindowsFsEntryReader;
#[cfg(windows)]
pub use windows_instance::{
    report_fatal_single_instance_failure, WindowsSingleInstance, DEFAULT_INSTANCE_KEY,
    WM_GRAVITY_SHUTDOWN_FOR_INSTALLER,
};
#[cfg(windows)]
pub use windows_tray::WindowsTrayHost;
