#![forbid(unsafe_code)]

use std::path::PathBuf;

use crate::domain::platform::HostOsFamily;

/// Authoritative snapshot of OS-discovered system directories, program installation roots,
/// and user profile Known Folders used by GRAVITY's central file-safety policy engine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SafetyEnvironmentSnapshot {
    pub os_family: HostOsFamily,
    pub current_uid: Option<u32>,
    pub windows_dir: Option<PathBuf>,
    pub system_dir: Option<PathBuf>,
    pub system_x86_dir: Option<PathBuf>,
    pub program_files_dirs: Vec<PathBuf>,
    pub program_data_dir: Option<PathBuf>,
    pub users_root_dir: Option<PathBuf>,
    pub public_profile_dir: Option<PathBuf>,
    pub current_user_profile_dir: Option<PathBuf>,
    pub current_user_local_appdata_dir: Option<PathBuf>,
    pub current_user_locallow_appdata_dir: Option<PathBuf>,
    pub current_user_roaming_appdata_dir: Option<PathBuf>,
    pub current_user_approved_known_dirs: Vec<PathBuf>,
    pub extra_protected_dirs: Vec<PathBuf>,
    pub system_temp_dir: Option<PathBuf>,
    pub current_exe_path: Option<PathBuf>,
    pub gravity_install_dirs: Vec<PathBuf>,
}

pub trait SafetyEnvironmentProvider: Send + Sync {
    fn snapshot(&self) -> SafetyEnvironmentSnapshot;
}

/// Deterministic static provider used for non-Windows stubs and multi-volume / custom-root tests.
#[derive(Debug, Clone, Default)]
pub struct StaticSafetyEnvProvider {
    snapshot: SafetyEnvironmentSnapshot,
}

impl StaticSafetyEnvProvider {
    pub fn new(snapshot: SafetyEnvironmentSnapshot) -> Self {
        Self { snapshot }
    }
}

impl SafetyEnvironmentProvider for StaticSafetyEnvProvider {
    fn snapshot(&self) -> SafetyEnvironmentSnapshot {
        self.snapshot.clone()
    }
}
