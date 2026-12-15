use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::OnceLock;

use windows_sys::core::GUID;
use windows_sys::Win32::Foundation::MAX_PATH;
use windows_sys::Win32::Storage::FileSystem::{GetLongPathNameW, GetTempPathW};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::SystemInformation::{
    GetSystemDirectoryW, GetSystemWow64DirectoryW, GetWindowsDirectoryW,
};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_CameraRoll, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads,
    FOLDERID_LocalAppData, FOLDERID_LocalAppDataLow, FOLDERID_Music, FOLDERID_Pictures,
    FOLDERID_Profile, FOLDERID_ProgramData, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesCommon,
    FOLDERID_ProgramFilesCommonX64, FOLDERID_ProgramFilesCommonX86, FOLDERID_ProgramFilesX64,
    FOLDERID_ProgramFilesX86, FOLDERID_Public, FOLDERID_RoamingAppData, FOLDERID_SavedGames,
    FOLDERID_Screenshots, FOLDERID_SkyDrive, FOLDERID_System, FOLDERID_SystemX86,
    FOLDERID_UserProfiles, FOLDERID_Videos, FOLDERID_Windows, SHGetKnownFolderPath,
    KF_FLAG_DONT_VERIFY,
};

use crate::domain::cleanup::normalize_win_path_key;
use crate::platform::safety_env::{SafetyEnvironmentProvider, SafetyEnvironmentSnapshot};

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn expand_long_path_if_exists(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw);
    if clean.is_empty() {
        return path.to_path_buf();
    }
    let wide = to_wide_null(OsStr::new(clean));
    let mut stack_buf = [0u16; MAX_PATH as usize + 64];
    // SAFETY: `wide` is NUL-terminated; `GetLongPathNameW` expands any 8.3 short-name components
    // (such as `C:\Users\CONTOS~1\...`) into their canonical long names without modifying disk state.
    let needed = unsafe {
        GetLongPathNameW(
            wide.as_ptr(),
            stack_buf.as_mut_ptr(),
            stack_buf.len() as u32,
        )
    };
    if needed == 0 {
        return PathBuf::from(clean);
    }
    if (needed as usize) < stack_buf.len() {
        return PathBuf::from(OsString::from_wide(&stack_buf[..needed as usize]));
    }
    let mut dyn_buf = vec![0u16; needed as usize + 4];
    // SAFETY: Retries with dynamically sized UTF-16 buffer when long path exceeds stack buffer.
    let written =
        unsafe { GetLongPathNameW(wide.as_ptr(), dyn_buf.as_mut_ptr(), dyn_buf.len() as u32) };
    if written == 0 || (written as usize) >= dyn_buf.len() {
        return PathBuf::from(clean);
    }
    PathBuf::from(OsString::from_wide(&dyn_buf[..written as usize]))
}

fn query_known_folder_with_flags(folder_id: &GUID, flags: u32) -> Option<PathBuf> {
    let mut raw_ptr: *mut u16 = null_mut();
    // SAFETY: `SHGetKnownFolderPath` allocates a NUL-terminated PWSTR via COM task allocator
    // on `S_OK` (`0`), which MUST be freed with `CoTaskMemFree`. Neither `0` (`KF_FLAG_DEFAULT`)
    // nor `KF_FLAG_DONT_VERIFY` creates or mutates folders on disk.
    let hr = unsafe { SHGetKnownFolderPath(folder_id, flags, null_mut(), &mut raw_ptr) };
    if hr != 0 || raw_ptr.is_null() {
        if !raw_ptr.is_null() {
            // SAFETY: Free non-null buffer if returned despite error.
            unsafe {
                CoTaskMemFree(raw_ptr.cast());
            }
        }
        return None;
    }

    // SAFETY: `raw_ptr` points to a valid NUL-terminated UTF-16 string returned by `SHGetKnownFolderPath`.
    let decoded = unsafe {
        let mut len = 0usize;
        while *raw_ptr.add(len) != 0 {
            len += 1;
        }
        let slice = std::slice::from_raw_parts(raw_ptr, len);
        let os = OsString::from_wide(slice);
        CoTaskMemFree(raw_ptr.cast());
        os
    };

    if decoded.is_empty() {
        None
    } else {
        Some(expand_long_path_if_exists(Path::new(&decoded)))
    }
}

fn query_known_folder(folder_id: &GUID) -> Option<PathBuf> {
    query_known_folder_with_flags(folder_id, KF_FLAG_DONT_VERIFY as u32)
}

fn query_win32_dir_fn(call: unsafe extern "system" fn(*mut u16, u32) -> u32) -> Option<PathBuf> {
    let mut buf = [0u16; MAX_PATH as usize + 32];
    // SAFETY: Win32 directory query functions (`GetWindowsDirectoryW`, `GetSystemDirectoryW`,
    // `GetSystemWow64DirectoryW`) write a NUL-terminated UTF-16 path into `buf`.
    let len = unsafe { call(buf.as_mut_ptr(), buf.len() as u32) } as usize;
    if len == 0 {
        return None;
    }
    if len < buf.len() {
        let p = PathBuf::from(OsString::from_wide(&buf[..len]));
        return Some(expand_long_path_if_exists(&p));
    }
    let mut dyn_buf = vec![0u16; len + 4];
    // SAFETY: Retries with exact buffer length requested by Win32 API.
    let written = unsafe { call(dyn_buf.as_mut_ptr(), dyn_buf.len() as u32) } as usize;
    if written == 0 || written >= dyn_buf.len() {
        return None;
    }
    let p = PathBuf::from(OsString::from_wide(&dyn_buf[..written]));
    Some(expand_long_path_if_exists(&p))
}

fn query_win32_temp_dir() -> Option<PathBuf> {
    let mut buf = [0u16; MAX_PATH as usize + 32];
    // SAFETY: `GetTempPathW` takes buffer capacity first and buffer pointer second.
    let len = unsafe { GetTempPathW(buf.len() as u32, buf.as_mut_ptr()) } as usize;
    if len == 0 || len >= buf.len() {
        return std::env::var_os("TEMP")
            .filter(|s| !s.is_empty())
            .map(|s| expand_long_path_if_exists(Path::new(&s)));
    }
    let raw = PathBuf::from(OsString::from_wide(&buf[..len]));
    Some(expand_long_path_if_exists(&raw))
}

fn push_unique_path(list: &mut Vec<PathBuf>, candidate: Option<PathBuf>) {
    let Some(path) = candidate else {
        return;
    };
    let key = normalize_win_path_key(&path);
    if key.is_empty() {
        return;
    }
    if !list
        .iter()
        .any(|existing| normalize_win_path_key(existing) == key)
    {
        list.push(path);
    }
}

fn env_dir(var_name: &str) -> Option<PathBuf> {
    std::env::var_os(var_name)
        .filter(|v| !v.is_empty())
        .map(|v| expand_long_path_if_exists(Path::new(&v)))
}

fn discover_windows_safety_environment() -> SafetyEnvironmentSnapshot {
    let windows_dir = query_win32_dir_fn(GetWindowsDirectoryW)
        .or_else(|| query_known_folder(&FOLDERID_Windows))
        .or_else(|| env_dir("SystemRoot"));

    let system_dir =
        query_win32_dir_fn(GetSystemDirectoryW).or_else(|| query_known_folder(&FOLDERID_System));

    let system_x86_dir = query_win32_dir_fn(GetSystemWow64DirectoryW)
        .or_else(|| query_known_folder(&FOLDERID_SystemX86));

    let mut program_files_dirs = Vec::new();
    for guid in [
        &FOLDERID_ProgramFiles,
        &FOLDERID_ProgramFilesX64,
        &FOLDERID_ProgramFilesX86,
        &FOLDERID_ProgramFilesCommon,
        &FOLDERID_ProgramFilesCommonX64,
        &FOLDERID_ProgramFilesCommonX86,
    ] {
        push_unique_path(&mut program_files_dirs, query_known_folder(guid));
    }
    for env_key in [
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "CommonProgramFiles",
        "CommonProgramFiles(x86)",
        "CommonProgramW6432",
    ] {
        push_unique_path(&mut program_files_dirs, env_dir(env_key));
    }

    let program_data_dir =
        query_known_folder(&FOLDERID_ProgramData).or_else(|| env_dir("ProgramData"));

    let users_root_dir = query_known_folder(&FOLDERID_UserProfiles);
    let public_profile_dir = query_known_folder(&FOLDERID_Public).or_else(|| env_dir("PUBLIC"));

    let current_user_profile_dir =
        query_known_folder(&FOLDERID_Profile).or_else(|| env_dir("USERPROFILE"));
    let current_user_local_appdata_dir =
        query_known_folder(&FOLDERID_LocalAppData).or_else(|| env_dir("LOCALAPPDATA"));
    let current_user_locallow_appdata_dir = query_known_folder(&FOLDERID_LocalAppDataLow);
    let current_user_roaming_appdata_dir =
        query_known_folder(&FOLDERID_RoamingAppData).or_else(|| env_dir("APPDATA"));

    let mut approved_known_dirs = Vec::new();
    for guid in [
        &FOLDERID_Desktop,
        &FOLDERID_Documents,
        &FOLDERID_Downloads,
        &FOLDERID_Music,
        &FOLDERID_Pictures,
        &FOLDERID_Videos,
        &FOLDERID_SavedGames,
        &FOLDERID_Screenshots,
        &FOLDERID_CameraRoll,
        &FOLDERID_SkyDrive,
    ] {
        // Require the resolved Known Personal Folder (including redirected folders on other
        // volumes) to exist as a real, accessible directory on disk before granting positive
        // personal-location eligibility.
        let verified_dir = query_known_folder_with_flags(guid, 0).filter(|p| p.is_dir());
        push_unique_path(&mut approved_known_dirs, verified_dir);
    }

    let system_temp_dir = query_win32_temp_dir();
    let current_exe_path = std::env::current_exe()
        .ok()
        .map(|p| expand_long_path_if_exists(&p));

    let mut gravity_install_dirs = Vec::new();
    if let Some(ref local_app) = current_user_local_appdata_dir {
        push_unique_path(&mut gravity_install_dirs, Some(local_app.join("GRAVITY")));
        push_unique_path(
            &mut gravity_install_dirs,
            Some(local_app.join("Programs").join("GRAVITY")),
        );
        push_unique_path(
            &mut gravity_install_dirs,
            Some(local_app.join("com.gravity.storagedetective")),
        );
    }
    if let Some(ref exe) = current_exe_path {
        if let Some(parent) = exe.parent() {
            let parent_name = parent
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            if parent_name == "gravity" {
                push_unique_path(&mut gravity_install_dirs, Some(parent.to_path_buf()));
            }
        }
    }

    SafetyEnvironmentSnapshot {
        os_family: crate::domain::platform::HostOsFamily::Windows,
        current_uid: None,
        windows_dir,
        system_dir,
        system_x86_dir,
        program_files_dirs,
        program_data_dir,
        users_root_dir,
        public_profile_dir,
        current_user_profile_dir,
        current_user_local_appdata_dir,
        current_user_locallow_appdata_dir,
        current_user_roaming_appdata_dir,
        current_user_approved_known_dirs: approved_known_dirs,
        extra_protected_dirs: Vec::new(),
        system_temp_dir,
        current_exe_path,
        gravity_install_dirs,
    }
}

#[derive(Debug, Default)]
pub struct WindowsSafetyEnvProvider {
    cached: OnceLock<SafetyEnvironmentSnapshot>,
}

impl WindowsSafetyEnvProvider {
    pub fn new() -> Self {
        Self {
            cached: OnceLock::new(),
        }
    }
}

impl SafetyEnvironmentProvider for WindowsSafetyEnvProvider {
    fn snapshot(&self) -> SafetyEnvironmentSnapshot {
        self.cached
            .get_or_init(discover_windows_safety_environment)
            .clone()
    }
}
