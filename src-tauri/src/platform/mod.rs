pub mod ai_provider;
pub mod cleanup_fs;
pub mod fs_reader;
pub mod installed_apps;
pub mod instance;
pub mod linux_drives;
pub mod macos_drives;
pub mod provider;
pub mod safety_env;
pub mod tray;
pub mod unix_ai_provider;
pub mod unix_cleanup_fs;
pub mod unix_fs;
pub mod unix_instance;
pub mod unix_safety_env;
pub mod unix_tray;
#[cfg(windows)]
pub mod windows_ai_provider;
#[cfg(windows)]
pub mod windows_cleanup_fs;
#[cfg(windows)]
pub mod windows_drives;
#[cfg(windows)]
pub mod windows_fs;
#[cfg(windows)]
pub mod windows_installed_apps;
#[cfg(windows)]
pub mod windows_instance;
#[cfg(windows)]
pub mod windows_safety_env;
#[cfg(windows)]
pub mod windows_tray;

pub use ai_provider::{
    AiCompletionTransportRequest, AiCompletionTransportResponse, AiProviderClient, AiProviderError,
    SecretStore, UnsupportedAiProviderClient, UnsupportedSecretStore,
};
pub use cleanup_fs::{
    CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe, ResolvedCanonicalPaths,
    VerifiedDirectoryTarget, VerifiedMoveEntryKind, VerifiedMoveOutcome, VerifiedMoveTarget,
    VerifiedRecycleTarget, VerifiedRegularFileTarget,
};
pub use fs_reader::FsEntryReader;
pub use installed_apps::{
    DirectUninstallExecutionOutcome, DirectUninstallPlan, InstalledAppProvider,
    LauncherHandoffError, ProtocolHandlerStatus, RawInstalledInventory, RawLauncherGameRecord,
    RawRegistryUninstallRecord, UnsupportedInstalledAppProvider,
};
pub use instance::{
    ActivateExistingCallback, InstanceInitOutcome, NoopSingleInstanceHandle,
    ShutdownExistingCallback, SingleInstanceHandle,
};
#[cfg(target_os = "linux")]
pub use linux_drives::LinuxDriveProvider;
#[cfg(target_os = "macos")]
pub use macos_drives::MacosDriveProvider;
pub use provider::DriveProvider;
pub use safety_env::{
    SafetyEnvironmentProvider, SafetyEnvironmentSnapshot, StaticSafetyEnvProvider,
};
pub use tray::{NoopTrayBridge, TrayAction, TrayBridge};
#[cfg(unix)]
pub use unix_ai_provider::UnixAiHttpClient;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub use unix_ai_provider::UnixSecretStore;
#[cfg(unix)]
pub use unix_cleanup_fs::UnixCleanupFs;
#[cfg(unix)]
pub use unix_fs::UnixFsEntryReader;
#[cfg(unix)]
pub use unix_instance::UnixSingleInstance;
pub use unix_instance::DEFAULT_UNIX_INSTANCE_KEY;
#[cfg(unix)]
pub use unix_safety_env::UnixSafetyEnvProvider;
#[cfg(unix)]
pub use unix_tray::UnixTauriTrayHost;
#[cfg(windows)]
pub use windows_ai_provider::{WindowsDpapiSecretStore, WindowsWinHttpAiClient};
#[cfg(all(test, windows))]
pub use windows_cleanup_fs::PostRenameFault;
#[cfg(windows)]
pub use windows_cleanup_fs::WindowsCleanupFs;
#[cfg(windows)]
pub use windows_drives::WindowsDriveProvider;
#[cfg(windows)]
pub use windows_fs::WindowsFsEntryReader;
#[cfg(windows)]
pub use windows_installed_apps::WindowsInstalledAppProvider;
#[cfg(windows)]
pub use windows_instance::{
    report_fatal_single_instance_failure, WindowsSingleInstance, DEFAULT_INSTANCE_KEY,
    WM_GRAVITY_SHUTDOWN_FOR_INSTALLER,
};
#[cfg(windows)]
pub use windows_safety_env::WindowsSafetyEnvProvider;
#[cfg(windows)]
pub use windows_tray::WindowsTrayHost;
