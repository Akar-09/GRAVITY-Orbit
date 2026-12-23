#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use crate::domain::drive::VolumeInfo;
use crate::domain::installed_apps::AppLauncherKind;

/// Untrusted raw record read from a Windows Uninstall registry subkey.
/// `raw_uninstall_string` is treated strictly as untrusted input by Rust parsers and is NEVER
/// passed to a shell, interpolated, or sent to the frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawRegistryUninstallRecord {
    pub hive_tag: String,
    pub key_name: String,
    pub display_name: String,
    pub publisher: Option<String>,
    pub display_version: Option<String>,
    pub install_location: Option<String>,
    pub system_component: bool,
    pub no_remove: bool,
    pub has_parent_key: bool,
    pub release_type: Option<String>,
    pub windows_installer: bool,
    pub has_uninstall_command: bool,
    pub raw_uninstall_string: Option<String>,
}

/// Untrusted raw record read from trusted local game launcher metadata (Xbox `MicrosoftGame.config` +
/// AppModel Repository packages, Steam `appmanifest_*.acf`, Epic `*.item`, GOG/Ubisoft registry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawLauncherGameRecord {
    pub launcher: AppLauncherKind,
    /// Stable launcher-scoped game identifier (Steam numeric appid, Xbox Identity/StoreId, Epic AppName, etc.).
    pub external_id: String,
    pub display_name: String,
    pub publisher: Option<String>,
    pub display_version: Option<String>,
    /// Verified install folder path from trusted launcher metadata.
    pub install_location: PathBuf,
    /// Optional path to the launcher's own installation directory (may live on a different drive, e.g. `C:`).
    pub launcher_install_location: Option<PathBuf>,
    /// Optional Microsoft Store Product ID (12-char alphanumeric) when present in Xbox metadata.
    pub store_id: Option<String>,
    /// Optional verified current-user removable Windows AppX `PackageFullName` matched for Xbox/Store games.
    pub appx_package_full_name: Option<String>,
    /// Optional verified vendor uninstaller executable strictly inside `install_location` (e.g. GOG `unins000.exe`).
    pub vendor_uninstaller_path: Option<PathBuf>,
}

/// Read-only snapshot of verified local launcher / OS installer route availability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProtocolHandlerStatus {
    pub msiexec_available: bool,
    pub package_manager_available: bool,
    pub steam: bool,
    pub xbox_app: bool,
    pub epic_games: bool,
}

/// Complete read-only raw inventory snapshot supplied by the platform adapter.
#[derive(Debug, Clone, Default)]
pub struct RawInstalledInventory {
    pub registry_apps: Vec<RawRegistryUninstallRecord>,
    pub launcher_games: Vec<RawLauncherGameRecord>,
    pub protocol_handlers: ProtocolHandlerStatus,
    pub warnings: Vec<String>,
}

/// Structured, strictly validated uninstall execution plan resolved exclusively inside Rust.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectUninstallPlan {
    /// Invoke canonical `%SystemRoot%\System32\msiexec.exe` directly with `["/X", product_guid]`.
    MsiProductGuid { product_guid: String },
    /// Invoke a verified non-reparse regular `.exe` directly with vetted non-silent arguments (zero shell).
    VerifiedVendorExe {
        executable_path: PathBuf,
        args: Vec<String>,
        expected_install_location: Option<PathBuf>,
    },
    /// Open Valve's official `steam://uninstall/<numeric_appid>` protocol route via verified `steam.exe`.
    SteamUninstallUri { uri: String },
    /// Invoke Windows' official `Windows.Management.Deployment.PackageManager::RemovePackageAsync`
    /// WinRT API for a validated current-user removable package.
    AppxPackageRemoval { package_full_name: String },
}

/// Result of launching a direct verified uninstaller or package removal flow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirectUninstallExecutionOutcome {
    /// Direct uninstaller or package-manager removal finished synchronously/waitably with an exit status.
    Completed { exit_code: Option<i32> },
    /// Official launcher dialog (e.g., `steam://uninstall/<AppId>`) opened; wait for user confirmation.
    LaunchedInteractive,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LauncherHandoffError {
    PlatformUnsupported(String),
    DisallowedRoute(String),
    LauncherNotInstalled(String),
    LaunchFailed(String),
}

impl std::fmt::Display for LauncherHandoffError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PlatformUnsupported(m)
            | Self::DisallowedRoute(m)
            | Self::LauncherNotInstalled(m)
            | Self::LaunchFailed(m) => f.write_str(m),
        }
    }
}

/// Platform-neutral contract for read-only installed app/game discovery and direct verified uninstall.
pub trait InstalledAppProvider: Send + Sync {
    fn is_supported(&self) -> bool;

    fn collect_raw_inventory(&self, volumes: &[VolumeInfo]) -> RawInstalledInventory;

    fn verify_existing_directory(&self, path: &Path) -> Option<PathBuf>;

    /// Verifies that an `.exe` exists on disk as a regular non-reparse file and returns its
    /// canonical long path. Returns `None` if missing, a directory, a symlink/reparse point, or invalid.
    fn verify_existing_regular_exe(&self, _path: &Path) -> Option<PathBuf> {
        None
    }

    /// Bounded read-only check for kernel driver binaries (`.sys`) or driver package installers
    /// directly inside an install directory so kernel/hardware drivers stay protected even if their
    /// registry display name omits the word "driver".
    fn directory_contains_driver_artifacts(&self, _path: &Path) -> bool {
        false
    }

    /// Executes a strictly validated direct uninstall plan (MSI, verified vendor `.exe`,
    /// `steam://uninstall/<appid>`, or WinRT `PackageManager::RemovePackageAsync`) with zero shell execution.
    fn execute_direct_uninstall(
        &self,
        plan: &DirectUninstallPlan,
    ) -> Result<DirectUninstallExecutionOutcome, LauncherHandoffError>;
}

/// Fail-closed read-only provider used on Linux and macOS.
#[derive(Debug, Default)]
pub struct UnsupportedInstalledAppProvider;

impl InstalledAppProvider for UnsupportedInstalledAppProvider {
    fn is_supported(&self) -> bool {
        false
    }

    fn collect_raw_inventory(&self, _volumes: &[VolumeInfo]) -> RawInstalledInventory {
        RawInstalledInventory::default()
    }

    fn verify_existing_directory(&self, _path: &Path) -> Option<PathBuf> {
        None
    }

    fn execute_direct_uninstall(
        &self,
        _plan: &DirectUninstallPlan,
    ) -> Result<DirectUninstallExecutionOutcome, LauncherHandoffError> {
        Err(LauncherHandoffError::PlatformUnsupported(
            "Direct app and game uninstall is only available on Windows.".into(),
        ))
    }
}

#[cfg(test)]
pub mod mock {
    use std::collections::HashSet;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    use crate::domain::drive::VolumeInfo;
    use crate::domain::installed_apps::{is_allowlisted_handoff_uri, is_valid_msi_product_guid};
    use crate::domain::platform::{normalize_path_key_for_os, HostOsFamily};

    use super::{
        DirectUninstallExecutionOutcome, DirectUninstallPlan, InstalledAppProvider,
        LauncherHandoffError, RawInstalledInventory,
    };

    pub struct MockInstalledAppProvider {
        pub supported: bool,
        pub inventory: Mutex<RawInstalledInventory>,
        pub existing_dirs: Mutex<HashSet<String>>,
        pub existing_exes: Mutex<HashSet<String>>,
        pub driver_dirs: Mutex<HashSet<String>>,
        pub next_launch_result:
            Mutex<Result<DirectUninstallExecutionOutcome, LauncherHandoffError>>,
        pub executed_plans: Mutex<Vec<DirectUninstallPlan>>,
    }

    impl MockInstalledAppProvider {
        pub fn windows_with(
            inventory: RawInstalledInventory,
            existing_dirs: impl IntoIterator<Item = PathBuf>,
        ) -> Self {
            let mut set = HashSet::new();
            for d in existing_dirs {
                set.insert(normalize_path_key_for_os(&d, HostOsFamily::Windows));
            }
            Self {
                supported: true,
                inventory: Mutex::new(inventory),
                existing_dirs: Mutex::new(set),
                existing_exes: Mutex::new(HashSet::new()),
                driver_dirs: Mutex::new(HashSet::new()),
                next_launch_result: Mutex::new(Ok(
                    DirectUninstallExecutionOutcome::LaunchedInteractive,
                )),
                executed_plans: Mutex::new(Vec::new()),
            }
        }

        pub fn with_existing_exes(self, exes: impl IntoIterator<Item = PathBuf>) -> Self {
            {
                let mut guard = self.existing_exes.lock().expect("mock exes lock");
                for e in exes {
                    guard.insert(normalize_path_key_for_os(&e, HostOsFamily::Windows));
                }
            }
            self
        }

        pub fn with_driver_dirs(self, dirs: impl IntoIterator<Item = PathBuf>) -> Self {
            {
                let mut guard = self.driver_dirs.lock().expect("mock driver dirs lock");
                for d in dirs {
                    guard.insert(normalize_path_key_for_os(&d, HostOsFamily::Windows));
                }
            }
            self
        }

        pub fn set_inventory(&self, next: RawInstalledInventory) {
            *self.inventory.lock().expect("mock inventory lock") = next;
        }

        pub fn set_launch_result(
            &self,
            next: Result<DirectUninstallExecutionOutcome, LauncherHandoffError>,
        ) {
            *self.next_launch_result.lock().expect("mock launch lock") = next;
        }

        pub fn take_executed_plans(&self) -> Vec<DirectUninstallPlan> {
            std::mem::take(&mut *self.executed_plans.lock().expect("mock plans lock"))
        }
    }

    impl InstalledAppProvider for MockInstalledAppProvider {
        fn is_supported(&self) -> bool {
            self.supported
        }

        fn collect_raw_inventory(&self, _volumes: &[VolumeInfo]) -> RawInstalledInventory {
            self.inventory.lock().expect("mock inventory lock").clone()
        }

        fn verify_existing_directory(&self, path: &Path) -> Option<PathBuf> {
            let key = normalize_path_key_for_os(path, HostOsFamily::Windows);
            let dirs = self.existing_dirs.lock().expect("mock dirs lock");
            if dirs.contains(&key) {
                Some(path.to_path_buf())
            } else {
                None
            }
        }

        fn verify_existing_regular_exe(&self, path: &Path) -> Option<PathBuf> {
            let key = normalize_path_key_for_os(path, HostOsFamily::Windows);
            let exes = self.existing_exes.lock().expect("mock exes lock");
            if exes.contains(&key) {
                Some(path.to_path_buf())
            } else {
                None
            }
        }

        fn directory_contains_driver_artifacts(&self, path: &Path) -> bool {
            let key = normalize_path_key_for_os(path, HostOsFamily::Windows);
            self.driver_dirs
                .lock()
                .expect("mock driver dirs lock")
                .contains(&key)
        }

        fn execute_direct_uninstall(
            &self,
            plan: &DirectUninstallPlan,
        ) -> Result<DirectUninstallExecutionOutcome, LauncherHandoffError> {
            if !self.supported {
                return Err(LauncherHandoffError::PlatformUnsupported(
                    "Mock platform does not support Windows direct uninstall.".into(),
                ));
            }
            match plan {
                DirectUninstallPlan::MsiProductGuid { product_guid } => {
                    if !is_valid_msi_product_guid(product_guid) {
                        return Err(LauncherHandoffError::DisallowedRoute(format!(
                            "Invalid MSI product GUID rejected: {product_guid}"
                        )));
                    }
                }
                DirectUninstallPlan::SteamUninstallUri { uri } => {
                    if !is_allowlisted_handoff_uri(uri) {
                        return Err(LauncherHandoffError::DisallowedRoute(format!(
                            "Disallowed Steam URI rejected: {uri}"
                        )));
                    }
                }
                DirectUninstallPlan::AppxPackageRemoval { package_full_name } => {
                    return Err(LauncherHandoffError::DisallowedRoute(format!(
                        "Direct AppX/Store package removal for '{package_full_name}' is disabled to protect local game saves and personal data."
                    )));
                }
                DirectUninstallPlan::VerifiedVendorExe {
                    executable_path, ..
                } => {
                    if self.verify_existing_regular_exe(executable_path).is_none() {
                        return Err(LauncherHandoffError::LauncherNotInstalled(format!(
                            "Verified vendor uninstaller not found: {}",
                            executable_path.display()
                        )));
                    }
                }
            }
            let res = self
                .next_launch_result
                .lock()
                .expect("mock launch lock")
                .clone();
            if res.is_ok() {
                self.executed_plans
                    .lock()
                    .expect("mock plans lock")
                    .push(plan.clone());
            }
            res
        }
    }
}
