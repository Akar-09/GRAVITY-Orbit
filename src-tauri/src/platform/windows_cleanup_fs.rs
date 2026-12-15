use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::Read;
use std::mem::zeroed;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS,
    ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_LOCK_VIOLATION,
    ERROR_NOT_SAME_DEVICE, ERROR_NOT_SUPPORTED, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND,
    ERROR_PRIVILEGE_NOT_HELD, ERROR_SHARING_VIOLATION, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
    MAX_PATH,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileDispositionInfo, FileDispositionInfoEx, FileRenameInfo, FindClose,
    FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetCompressedFileSizeW, GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
    GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW,
    SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FIND_FIRST_EX_LARGE_FETCH, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_APARTMENTTHREADED,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};
use windows_sys::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHBrowseForFolderW, SHGetPathFromIDListW,
    SHOpenFolderAndSelectItems, ShellExecuteW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS,
    BROWSEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::domain::cleanup::normalize_win_path_key;
use crate::domain::drive::normalize_volume_guid;
use crate::domain::scan::align_to_cluster_bytes;
use crate::platform::cleanup_fs::{
    CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe, ResolvedCanonicalPaths,
    VerifiedMoveEntryKind, VerifiedMoveOutcome, VerifiedMoveTarget, VerifiedRegularFileTarget,
};
use crate::platform::windows_fs::{
    is_cloud_container_reparse_tag, is_name_surrogate_reparse_tag, to_extended_wide_path,
};

const FILE_ATTR_READONLY: u32 = 0x0000_0001;
const FILE_ATTR_SYSTEM: u32 = 0x0000_0004;
const FILE_ATTR_DIRECTORY: u32 = 0x0000_0010;
const FILE_ATTR_SPARSE_FILE: u32 = 0x0000_0200;
const FILE_ATTR_REPARSE_POINT: u32 = 0x0000_0400;
const FILE_ATTR_COMPRESSED: u32 = 0x0000_0800;
const FILE_ATTR_OFFLINE: u32 = 0x0000_1000;
const FILE_ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
const FILE_ATTR_UNPINNED: u32 = 0x0010_0000;
const FILE_ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

const CLOUD_RECALL_MASK: u32 =
    FILE_ATTR_OFFLINE | FILE_ATTR_RECALL_ON_OPEN | FILE_ATTR_RECALL_ON_DATA_ACCESS;
const COMPRESSED_PROBE_MASK: u32 =
    FILE_ATTR_SPARSE_FILE | FILE_ATTR_COMPRESSED | FILE_ATTR_UNPINNED;
const IO_REPARSE_TAG_APPEXECLINK: u32 = 0x8000_001B;
const WIN32_FILE_READ_DATA: u32 = 0x0000_0001;
const WIN32_FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
const WIN32_DELETE_ACCESS: u32 = 0x0001_0000;
const WIN32_SYNCHRONIZE: u32 = 0x0010_0000;
const WIN32_INVALID_FILE_SIZE: u32 = 0xFFFF_FFFF;
const FILE_DISPOSITION_DELETE: u32 = 0x0000_0001;
const FILE_DISPOSITION_POSIX_SEMANTICS: u32 = 0x0000_0002;

#[repr(C)]
struct RawFileDispositionInfo {
    delete_file: u8,
}

#[repr(C)]
struct RawFileDispositionInfoEx {
    flags: u32,
}

struct ThreadErrorModeGuard {
    previous_mode: THREAD_ERROR_MODE,
    restorable: bool,
}

impl ThreadErrorModeGuard {
    fn suppress_critical_dialogs() -> Self {
        let mut previous_mode: THREAD_ERROR_MODE = 0;
        // SAFETY: Suppresses modal OS critical-error dialogs on the current thread only.
        let ok = unsafe {
            let current = GetThreadErrorMode();
            SetThreadErrorMode(current | SEM_FAILCRITICALERRORS, &mut previous_mode)
        };
        Self {
            previous_mode,
            restorable: ok != 0,
        }
    }
}

impl Drop for ThreadErrorModeGuard {
    fn drop(&mut self) {
        if self.restorable {
            // SAFETY: Restores the saved thread error mode.
            unsafe {
                let _ = SetThreadErrorMode(self.previous_mode, null_mut());
            }
        }
    }
}

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
            // SAFETY: Valid Win32 handle owned by this guard.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct FindGuard(HANDLE);

impl Drop for FindGuard {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
            // SAFETY: Valid search handle returned by FindFirstFileExW.
            unsafe {
                let _ = FindClose(self.0);
            }
        }
    }
}

fn filetime_to_u64(ft: FILETIME) -> u64 {
    (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
}

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn decode_wide_nul(buf: &[u16]) -> OsString {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
}

fn is_dot_or_dotdot(buf: &[u16]) -> bool {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let dot = u16::from(b'.');
    len == 0 || (len == 1 && buf[0] == dot) || (len == 2 && buf[0] == dot && buf[1] == dot)
}

fn map_win32_err(code: u32, path: &Path) -> CleanupFsError {
    match code {
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => CleanupFsError::NotFound,
        ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS => CleanupFsError::AlreadyExists,
        ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION => {
            CleanupFsError::InUse(format!("{} (Win32 error {code})", path.display()))
        }
        ERROR_ACCESS_DENIED | ERROR_PRIVILEGE_NOT_HELD => {
            CleanupFsError::AccessDenied(format!("{} (Win32 error {code})", path.display()))
        }
        ERROR_NOT_SAME_DEVICE => CleanupFsError::CrossVolumeNotAllowed,
        _ => CleanupFsError::Io(format!("{} (Win32 error {code})", path.display())),
    }
}

fn is_disallowed_reparse(attrs: u32, reparse_tag: u32) -> bool {
    if (attrs & FILE_ATTR_REPARSE_POINT) == 0 {
        return false;
    }
    if is_name_surrogate_reparse_tag(reparse_tag) || reparse_tag == IO_REPARSE_TAG_APPEXECLINK {
        return true;
    }
    // Cloud container directories (`IO_REPARSE_TAG_CLOUD*`) are real local directories when online,
    // whereas any other unknown reparse tag is treated conservatively as disallowed.
    !is_cloud_container_reparse_tag(reparse_tag)
}

fn inspect_find_single_with_name(
    path: &Path,
) -> Result<(OsString, u32, u32, u64, u64, u64), CleanupFsError> {
    let trimmed = PathBuf::from(
        path.as_os_str()
            .to_string_lossy()
            .trim_end_matches(['\\', '/']),
    );
    if trimmed.as_os_str().is_empty() {
        return Err(CleanupFsError::NotFound);
    }
    let wide = to_extended_wide_path(&trimmed, false);
    let mut data: WIN32_FIND_DATAW = unsafe { zeroed() };
    // SAFETY: FindFirstFileExW probes directory entry metadata directly (including dwReserved0 reparse tag
    // and canonical long leaf cFileName) without following junctions/symlinks or opening file data handles.
    let handle = unsafe {
        FindFirstFileExW(
            wide.as_ptr(),
            FindExInfoBasic,
            (&mut data as *mut WIN32_FIND_DATAW).cast(),
            FindExSearchNameMatch,
            null(),
            0,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        let code = unsafe { GetLastError() };
        return Err(map_win32_err(code, path));
    }
    let _guard = FindGuard(handle);

    let canonical_leaf = decode_wide_nul(&data.cFileName);
    let attrs = data.dwFileAttributes;
    let reparse_tag = if (attrs & FILE_ATTR_REPARSE_POINT) != 0 {
        data.dwReserved0
    } else {
        0
    };
    let logical_bytes = (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow);
    let mtime = filetime_to_u64(data.ftLastWriteTime);
    let ctime = filetime_to_u64(data.ftCreationTime);
    Ok((
        canonical_leaf,
        attrs,
        reparse_tag,
        logical_bytes,
        mtime,
        ctime,
    ))
}

fn inspect_find_single(path: &Path) -> Result<(u32, u32, u64, u64, u64), CleanupFsError> {
    let (_, attrs, reparse_tag, logical_bytes, mtime, ctime) = inspect_find_single_with_name(path)?;
    Ok((attrs, reparse_tag, logical_bytes, mtime, ctime))
}

fn strip_extended_dos_prefix(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    let stripped = raw
        .strip_prefix(r"\\?\UNC\")
        .map(|rest| format!(r"\\{rest}"))
        .or_else(|| raw.strip_prefix(r"\\?\").map(str::to_string))
        .unwrap_or_else(|| raw.into_owned());
    PathBuf::from(stripped)
}

#[cfg(test)]
#[derive(Debug, Clone)]
pub enum PostRenameFault {
    PathQueryError(String),
    UnexpectedResolvedPath(PathBuf),
}

#[derive(Debug, Default)]
pub struct WindowsCleanupFs {
    #[cfg(test)]
    injected_post_rename_fault: std::sync::Mutex<Option<PostRenameFault>>,
}

impl WindowsCleanupFs {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(test)]
    pub fn inject_next_post_rename_fault(&self, fault: PostRenameFault) {
        if let Ok(mut g) = self.injected_post_rename_fault.lock() {
            *g = Some(fault);
        }
    }

    fn query_handle_identity_and_share(
        path: &Path,
        is_dir: bool,
        check_exclusive: bool,
    ) -> (Option<(u64, u64)>, u32, bool) {
        let wide = to_extended_wide_path(path, false);
        let flags = if is_dir {
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS
        } else {
            FILE_FLAG_OPEN_REPARSE_POINT
        };

        // First probe metadata with shared access so we always obtain `(volume_serial, file_index)` and `nNumberOfLinks`.
        let mut file_id = None;
        let mut links = 1u32;

        // SAFETY: `dwDesiredAccess = FILE_READ_ATTRIBUTES` + `FILE_FLAG_OPEN_REPARSE_POINT` reads NTFS metadata
        // without opening data streams, without hydrating cloud files, and without following reparse links.
        let shared_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                flags,
                null_mut(),
            )
        };
        if shared_handle != INVALID_HANDLE_VALUE && !shared_handle.is_null() {
            let _g = HandleGuard(shared_handle);
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
            // SAFETY: Valid open metadata handle and stack-allocated BY_HANDLE_FILE_INFORMATION.
            if unsafe { GetFileInformationByHandle(shared_handle, &mut info) != 0 } {
                let idx = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
                file_id = Some((u64::from(info.dwVolumeSerialNumber), idx));
                links = info.nNumberOfLinks.max(1);
            }
        }

        if !check_exclusive || is_dir {
            return (file_id, links, false);
        }

        // Probe with `WIN32_FILE_READ_DATA | WIN32_FILE_READ_ATTRIBUTES` and `dwShareMode = 0`
        // (called only for non-cloud, non-reparse regular files) so NTFS invokes `IoCheckShareAccess`
        // and flags ANY file open in another process — even handles opened with permissive `FILE_SHARE_*`!
        // SAFETY: Opens and immediately closes handle without reading file bytes.
        let excl_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_FILE_READ_DATA | WIN32_FILE_READ_ATTRIBUTES,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if excl_handle == INVALID_HANDLE_VALUE || excl_handle.is_null() {
            let code = unsafe { GetLastError() };
            let in_use = matches!(code, ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION);
            return (file_id, links, in_use);
        }
        let _g_excl = HandleGuard(excl_handle);
        (file_id, links, false)
    }

    fn query_final_dos_path_by_handle(
        handle: HANDLE,
        err_path: &Path,
    ) -> Result<PathBuf, CleanupFsError> {
        let mut stack_buf = [0u16; MAX_PATH as usize + 64];
        // SAFETY: Queries the normalized DOS path (`VOLUME_NAME_DOS | FILE_NAME_NORMALIZED == 0`)
        // for an open file or directory handle into `stack_buf`.
        let needed = unsafe {
            GetFinalPathNameByHandleW(handle, stack_buf.as_mut_ptr(), stack_buf.len() as u32, 0)
        };
        if needed == 0 {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, err_path));
        }
        if (needed as usize) < stack_buf.len() {
            return Ok(PathBuf::from(OsString::from_wide(
                &stack_buf[..needed as usize],
            )));
        }

        let mut dyn_buf = vec![0u16; needed as usize + 4];
        // SAFETY: Retries with dynamically sized UTF-16 buffer for long paths (> MAX_PATH).
        let written = unsafe {
            GetFinalPathNameByHandleW(handle, dyn_buf.as_mut_ptr(), dyn_buf.len() as u32, 0)
        };
        if written == 0 || (written as usize) >= dyn_buf.len() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, err_path));
        }
        Ok(PathBuf::from(OsString::from_wide(
            &dyn_buf[..written as usize],
        )))
    }

    fn open_directory_final_dos_path(dir: &Path) -> Result<PathBuf, CleanupFsError> {
        let wide = to_extended_wide_path(dir, false);
        // SAFETY: Opens directory metadata handle (`FILE_FLAG_BACKUP_SEMANTICS`) to resolve its
        // Mount-Manager DOS path (supporting real volumes, `subst` drives, and test roots alike).
        let dir_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                null_mut(),
            )
        };
        if dir_handle == INVALID_HANDLE_VALUE || dir_handle.is_null() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, dir));
        }
        let _guard = HandleGuard(dir_handle);
        Self::query_final_dos_path_by_handle(dir_handle, dir)
    }
}

impl CleanupFsOps for WindowsCleanupFs {
    fn resolve_volume_for_path(&self, path: &Path) -> Result<(String, PathBuf), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let clean_str = path
            .to_string_lossy()
            .strip_prefix(r"\\?\")
            .map(|s| s.to_string())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        if clean_str.starts_with(r"\\") {
            return Err(CleanupFsError::Io(
                "Network UNC shares are not supported for local volume cleanup.".into(),
            ));
        }

        let bytes = clean_str.as_bytes();
        let drive_prefix_root = if bytes.len() >= 2
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && (bytes.len() == 2 || bytes[2] == b'\\' || bytes[2] == b'/')
        {
            let root = format!("{}:\\", (bytes[0] as char).to_ascii_uppercase());
            let root_w = to_wide_null(OsStr::new(&root));
            // SAFETY: `root_w` is a NUL-terminated `"X:\\\0"` buffer.
            let dt = unsafe { GetDriveTypeW(root_w.as_ptr()) };
            if matches!(dt, 2 | 3 | 6) {
                Some(root)
            } else {
                None
            }
        } else {
            None
        };

        let wide_in = to_wide_null(OsStr::new(&clean_str));
        let mut mount_buf = [0u16; MAX_PATH as usize + 16];
        // SAFETY: GetVolumePathNameW writes the NUL-terminated volume mount root into `mount_buf`.
        let ok_mount = unsafe {
            GetVolumePathNameW(
                wide_in.as_ptr(),
                mount_buf.as_mut_ptr(),
                mount_buf.len() as u32,
            ) != 0
        };
        let mut mount_str = if ok_mount {
            let mount_os = decode_wide_nul(&mount_buf);
            let mut s = mount_os.to_string_lossy().into_owned();
            if !s.ends_with('\\') {
                s.push('\\');
            }
            s
        } else {
            let code = unsafe { GetLastError() };
            let Some(ref fallback_root) = drive_prefix_root else {
                return Err(map_win32_err(code, path));
            };
            fallback_root.clone()
        };
        if !mount_str.ends_with('\\') {
            mount_str.push('\\');
        }

        let probe_volume_identity = |candidate_mount: &str| -> Option<(String, PathBuf)> {
            let candidate_path = PathBuf::from(candidate_mount);
            let candidate_w = to_wide_null(candidate_path.as_os_str());

            let mut guid_buf = [0u16; 64];
            // SAFETY: Queries canonical `\\?\Volume{GUID}\` identifier for `candidate_w`.
            let guid_ok = unsafe {
                GetVolumeNameForVolumeMountPointW(
                    candidate_w.as_ptr(),
                    guid_buf.as_mut_ptr(),
                    guid_buf.len() as u32,
                ) != 0
            };
            if guid_ok {
                let raw_guid = decode_wide_nul(&guid_buf).to_string_lossy().into_owned();
                if let Some(vol_id) = normalize_volume_guid(&raw_guid) {
                    return Some((vol_id, candidate_path));
                }
            }

            let mut serial: u32 = 0;
            // SAFETY: Secondary volume serial fallback matching `windows_drives.rs`.
            let serial_ok = unsafe {
                GetVolumeInformationW(
                    candidate_w.as_ptr(),
                    null_mut(),
                    0,
                    &mut serial,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    0,
                ) != 0
            };
            if serial_ok && serial != 0 {
                let hi = (serial >> 16) & 0xFFFF;
                let lo = serial & 0xFFFF;
                return Some((format!("serial:{hi:04x}-{lo:04x}"), candidate_path));
            }
            None
        };

        if let Some(resolved) = probe_volume_identity(&mount_str) {
            return Ok(resolved);
        }

        // On `subst` drives (`Z:\sub\file`), `GetVolumePathNameW` returns the parent subdirectory
        // (`Z:\sub\`) rather than `Z:\`, which fails both `GetVolumeNameForVolumeMountPointW` and
        // `GetVolumeInformationW`. Fall back to the verified logical drive root (`Z:\`).
        if let Some(ref root_drive) = drive_prefix_root {
            if !mount_str.eq_ignore_ascii_case(root_drive) {
                if let Some(resolved) = probe_volume_identity(root_drive) {
                    return Ok(resolved);
                }
            }
            let letter = root_drive.trim_end_matches('\\').to_ascii_uppercase();
            return Ok((format!("mount:{letter}"), PathBuf::from(root_drive)));
        }

        let letter = mount_str.trim_end_matches('\\').to_ascii_uppercase();
        Ok((format!("mount:{letter}"), PathBuf::from(mount_str)))
    }

    fn verify_no_reparse_ancestors(
        &self,
        path: &Path,
        stop_at_mount: &Path,
    ) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let mount_key = crate::domain::cleanup::normalize_win_path_key(stop_at_mount);

        let mut chain: Vec<PathBuf> = Vec::new();
        let mut cursor: Option<&Path> = Some(path);
        while let Some(cur) = cursor {
            let cur_key = crate::domain::cleanup::normalize_win_path_key(cur);
            if cur_key.is_empty() || cur_key == mount_key {
                break;
            }
            chain.push(cur.to_path_buf());
            cursor = cur.parent();
        }
        chain.reverse();

        for prefix in chain {
            match inspect_find_single(&prefix) {
                Ok((attrs, reparse_tag, _, _, _)) => {
                    if is_disallowed_reparse(attrs, reparse_tag) {
                        return Err(CleanupFsError::ReparsePointDetected(
                            prefix.display().to_string(),
                        ));
                    }
                }
                Err(CleanupFsError::NotFound) => {
                    // Missing leaf/parent segments (e.g. destination path before restore) cannot be reparse links.
                    break;
                }
                Err(other) => return Err(other),
            }
        }
        Ok(())
    }

    fn resolve_canonical_path_within_mount(
        &self,
        path: &Path,
        mount_root: &Path,
    ) -> Result<ResolvedCanonicalPaths, CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        self.verify_no_reparse_ancestors(path, mount_root)?;

        let mount_final_raw = Self::open_directory_final_dos_path(mount_root)?;
        let mount_final = strip_extended_dos_prefix(&mount_final_raw);
        let mount_final_str = mount_final.to_string_lossy();
        let mount_final_trimmed = mount_final_str.trim_end_matches(['\\', '/']);
        let mount_final_lower = mount_final_trimmed.to_ascii_lowercase();

        // Try direct metadata handle first (expands all 8.3 segments along the entire path without
        // reading content or hydrating cloud files).
        let wide = to_extended_wide_path(path, false);
        // SAFETY: `FILE_READ_ATTRIBUTES` + `FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT`
        // opens a metadata-only handle without following leaf reparse points or touching data streams.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };

        let target_final = if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
            let _guard = HandleGuard(handle);
            let raw_final = Self::query_final_dos_path_by_handle(handle, path)?;
            strip_extended_dos_prefix(&raw_final)
        } else {
            let code = unsafe { GetLastError() };
            if !matches!(
                code,
                ERROR_SHARING_VIOLATION
                    | ERROR_LOCK_VIOLATION
                    | ERROR_ACCESS_DENIED
                    | ERROR_PRIVILEGE_NOT_HELD
            ) {
                return Err(map_win32_err(code, path));
            }
            // Fallback for locked kernel/system files (e.g., `pagefile.sys`, `hiberfil.sys`, `SAM`):
            // canonicalize the parent directory by handle and resolve the exact long leaf name via `FindFirstFileExW`.
            let Some(parent) = path.parent() else {
                return Err(map_win32_err(code, path));
            };
            let parent_final_raw = Self::open_directory_final_dos_path(parent)?;
            let parent_final = strip_extended_dos_prefix(&parent_final_raw);
            let (canonical_leaf, _, _, _, _, _) = inspect_find_single_with_name(path)?;
            if canonical_leaf.is_empty() {
                return Err(CleanupFsError::IdentityMismatch(format!(
                    "Could not resolve canonical filename for '{}'.",
                    path.display()
                )));
            }
            parent_final.join(canonical_leaf)
        };

        let target_final_str = target_final.to_string_lossy();
        let target_final_trimmed = target_final_str.trim_end_matches(['\\', '/']);
        let target_final_lower = target_final_trimmed.to_ascii_lowercase();

        if target_final_lower == mount_final_lower {
            return Ok(ResolvedCanonicalPaths {
                mount_anchored_path: mount_root.to_path_buf(),
                host_final_path: target_final,
            });
        }

        let expected_prefix = format!("{mount_final_lower}\\");
        if !target_final_lower.starts_with(&expected_prefix) {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Canonical path '{}' resolved outside mount root '{}'.",
                target_final.display(),
                mount_root.display()
            )));
        }

        let rel_canonical = &target_final_trimmed[expected_prefix.len()..];
        let mut anchored = PathBuf::from(
            mount_root
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_string(),
        );
        if anchored.to_string_lossy().ends_with(':') {
            anchored = PathBuf::from(format!("{}\\", anchored.display()));
        }
        for seg in rel_canonical.split('\\').filter(|s| !s.is_empty()) {
            anchored.push(seg);
        }

        Ok(ResolvedCanonicalPaths {
            mount_anchored_path: anchored,
            host_final_path: target_final,
        })
    }

    fn probe_entry(
        &self,
        path: &Path,
        cluster_bytes: u64,
        check_exclusive: bool,
    ) -> Result<CleanupNodeProbe, CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let (attrs, reparse_tag, logical_bytes, mtime, ctime) = match inspect_find_single(path) {
            Ok(tuple) => tuple,
            Err(CleanupFsError::NotFound) => {
                return Ok(CleanupNodeProbe {
                    exists: false,
                    is_dir: false,
                    is_reparse: false,
                    is_name_surrogate_reparse: false,
                    is_system: false,
                    is_readonly: false,
                    is_cloud_recall: false,
                    logical_bytes: 0,
                    allocated_bytes: 0,
                    modified_time_100ns: 0,
                    creation_time_100ns: 0,
                    file_id: None,
                    hardlink_count: 0,
                    is_in_use: false,
                    owner_uid: None,
                    is_immutable: false,
                });
            }
            Err(err) => return Err(err),
        };

        let is_dir = (attrs & FILE_ATTR_DIRECTORY) != 0;
        let is_reparse = (attrs & FILE_ATTR_REPARSE_POINT) != 0;
        let is_disallowed = is_disallowed_reparse(attrs, reparse_tag);
        let is_system = (attrs & FILE_ATTR_SYSTEM) != 0;
        let is_readonly = (attrs & FILE_ATTR_READONLY) != 0;
        let is_cloud_recall = (attrs & CLOUD_RECALL_MASK) != 0;

        let allocated_bytes = if is_dir || is_disallowed || is_cloud_recall {
            0
        } else if (attrs & COMPRESSED_PROBE_MASK) != 0 {
            self.query_compressed_file_bytes(path)
                .unwrap_or_else(|| align_to_cluster_bytes(logical_bytes, cluster_bytes))
        } else {
            align_to_cluster_bytes(logical_bytes, cluster_bytes)
        };

        let (file_id, hardlink_count, is_in_use) = if is_disallowed || is_cloud_recall {
            (None, 1, false)
        } else {
            Self::query_handle_identity_and_share(path, is_dir, check_exclusive)
        };

        Ok(CleanupNodeProbe {
            exists: true,
            is_dir,
            is_reparse,
            is_name_surrogate_reparse: is_disallowed,
            is_system,
            is_readonly,
            is_cloud_recall,
            logical_bytes,
            allocated_bytes,
            modified_time_100ns: mtime,
            creation_time_100ns: ctime,
            file_id,
            hardlink_count,
            is_in_use,
            owner_uid: None,
            is_immutable: false,
        })
    }

    fn probe_delete_permission(&self, path: &Path) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let (attrs, reparse_tag, _, _, _) = inspect_find_single(path)?;
        if (attrs & FILE_ATTR_DIRECTORY) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Directories cannot be permanently deleted as regular files.".into(),
            ));
        }
        if is_disallowed_reparse(attrs, reparse_tag) || (attrs & FILE_ATTR_REPARSE_POINT) != 0 {
            return Err(CleanupFsError::ReparsePointDetected(
                path.display().to_string(),
            ));
        }
        if (attrs & CLOUD_RECALL_MASK) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Cloud-recall placeholder files cannot be permanently deleted offline.".into(),
            ));
        }
        if (attrs & FILE_ATTR_SYSTEM) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Protected Windows system-attribute file.".into(),
            ));
        }
        if (attrs & FILE_ATTR_READONLY) != 0 {
            return Err(CleanupFsError::AccessDenied(format!(
                "'{}' is marked read-only in Windows.",
                path.display()
            )));
        }

        let wide = to_extended_wide_path(path, false);
        // SAFETY: Requests `WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES` with full sharing
        // (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`) and `FILE_FLAG_OPEN_REPARSE_POINT`
        // so Windows runs `SeAccessCheck` against the current user's token without modifying the file
        // and without reading data streams. The handle is closed immediately by `HandleGuard`.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, path));
        }
        let _guard = HandleGuard(handle);
        Ok(())
    }

    fn list_dir_entries(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(CleanupChildEntry) -> bool,
    ) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let search_w = to_extended_wide_path(dir, true);
        let mut data: WIN32_FIND_DATAW = unsafe { zeroed() };

        // SAFETY: Enumerates direct children of `dir` with large-fetch buffer and FindExInfoBasic.
        let handle = unsafe {
            FindFirstFileExW(
                search_w.as_ptr(),
                FindExInfoBasic,
                (&mut data as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                null(),
                FIND_FIRST_EX_LARGE_FETCH,
            )
        };
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            let code = unsafe { GetLastError() };
            if code == ERROR_FILE_NOT_FOUND {
                return Ok(());
            }
            return Err(map_win32_err(code, dir));
        }
        let _guard = FindGuard(handle);

        loop {
            if !is_dot_or_dotdot(&data.cFileName) {
                let attrs = data.dwFileAttributes;
                let reparse_tag = if (attrs & FILE_ATTR_REPARSE_POINT) != 0 {
                    data.dwReserved0
                } else {
                    0
                };
                let entry = CleanupChildEntry {
                    name: decode_wide_nul(&data.cFileName),
                    is_dir: (attrs & FILE_ATTR_DIRECTORY) != 0,
                    is_reparse: (attrs & FILE_ATTR_REPARSE_POINT) != 0,
                    is_name_surrogate_reparse: is_disallowed_reparse(attrs, reparse_tag),
                    is_system: (attrs & FILE_ATTR_SYSTEM) != 0,
                    is_readonly: (attrs & FILE_ATTR_READONLY) != 0,
                    is_cloud_recall: (attrs & CLOUD_RECALL_MASK) != 0,
                    logical_bytes: (u64::from(data.nFileSizeHigh) << 32)
                        | u64::from(data.nFileSizeLow),
                    needs_compressed_size_probe: (attrs & COMPRESSED_PROBE_MASK) != 0,
                    modified_time_100ns: filetime_to_u64(data.ftLastWriteTime),
                    creation_time_100ns: filetime_to_u64(data.ftCreationTime),
                };
                if !on_entry(entry) {
                    return Ok(());
                }
            }

            // SAFETY: Advances `handle` to next directory entry.
            let has_next = unsafe { FindNextFileW(handle, &mut data) != 0 };
            if !has_next {
                let code = unsafe { GetLastError() };
                if code == ERROR_NO_MORE_FILES {
                    break;
                }
                return Err(map_win32_err(code, dir));
            }
        }

        Ok(())
    }

    fn query_compressed_file_bytes(&self, file_path: &Path) -> Option<u64> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let wide = to_extended_wide_path(file_path, false);
        let mut high: u32 = 0;
        // SAFETY: Queries allocated cluster footprint without opening data handles.
        let low = unsafe {
            SetLastError(0);
            GetCompressedFileSizeW(wide.as_ptr(), &mut high)
        };
        if low == WIN32_INVALID_FILE_SIZE {
            let err = unsafe { GetLastError() };
            if err != 0 {
                return None;
            }
        }
        Some((u64::from(high) << 32) | u64::from(low))
    }

    fn read_small_text_prefix(&self, file_path: &Path, max_bytes: usize) -> Option<String> {
        let probe = self.probe_entry(file_path, 4096, false).ok()?;
        if !probe.exists || probe.is_dir || probe.is_name_surrogate_reparse || probe.is_cloud_recall
        {
            return None;
        }
        let mut f = fs::File::open(file_path).ok()?;
        let mut buf = vec![0u8; max_bytes.min(65_536)];
        let n = f.read(&mut buf).ok()?;
        buf.truncate(n);
        String::from_utf8(buf).ok()
    }

    fn ensure_plain_dir_all(&self, dir: &Path, stop_at_mount: &Path) -> Result<(), CleanupFsError> {
        self.verify_no_reparse_ancestors(dir, stop_at_mount)?;
        fs::create_dir_all(dir)
            .map_err(|e| CleanupFsError::Io(format!("{}: {e}", dir.display())))?;
        self.verify_no_reparse_ancestors(dir, stop_at_mount)
    }

    fn move_verified_entry_same_volume(
        &self,
        src: &Path,
        dst: &Path,
        expected: &VerifiedMoveTarget,
    ) -> Result<VerifiedMoveOutcome, CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();

        let Some(dst_parent) = dst.parent() else {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Destination path has no parent directory.".into(),
            ));
        };
        let Some(dst_leaf) = dst.file_name() else {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Destination path has no leaf filename.".into(),
            ));
        };
        if dst_leaf.is_empty() {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Destination leaf filename cannot be empty.".into(),
            ));
        }
        let dst_leaf_lossy = dst_leaf.to_string_lossy();
        if dst_leaf_lossy == "."
            || dst_leaf_lossy == ".."
            || dst_leaf_lossy.contains(['\\', '/', ':'])
            || dst_leaf_lossy.ends_with([' ', '.'])
        {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Destination leaf filename '{}' contains disallowed separators, ADS stream syntax, or trailing dots/spaces.",
                dst_leaf_lossy
            )));
        }

        let src_key = normalize_win_path_key(src);
        let dst_key = normalize_win_path_key(dst);
        let dst_parent_key = normalize_win_path_key(dst_parent);
        let mount_key = normalize_win_path_key(&expected.mount_root);
        let mount_prefix = format!("{mount_key}\\");

        if src_key == dst_key {
            return Err(CleanupFsError::AlreadyExists);
        }
        if src_key == mount_key || !src_key.starts_with(&mount_prefix) {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Source '{}' is not strictly inside mount root '{}'.",
                src.display(),
                expected.mount_root.display()
            )));
        }
        if dst_key == mount_key || !dst_key.starts_with(&mount_prefix) {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Destination '{}' is not strictly inside mount root '{}'.",
                dst.display(),
                expected.mount_root.display()
            )));
        }
        if dst_parent_key != mount_key && !dst_parent_key.starts_with(&mount_prefix) {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Destination parent '{}' is outside mount root '{}'.",
                dst_parent.display(),
                expected.mount_root.display()
            )));
        }

        // 1. Verify no ancestor between `expected.mount_root` and `src` or `dst` is a junction/symlink.
        self.verify_no_reparse_ancestors(src, &expected.mount_root)?;
        self.verify_no_reparse_ancestors(dst, &expected.mount_root)?;

        // 2. Re-verify volume identity and strict containment under `expected.mount_root`.
        let (src_vol_id, src_vol_mount) = self.resolve_volume_for_path(src)?;
        let (dst_vol_id, dst_vol_mount) = self.resolve_volume_for_path(dst_parent)?;
        let (exp_vol_id, exp_vol_mount) = self.resolve_volume_for_path(&expected.mount_root)?;
        if src_vol_id != dst_vol_id
            || normalize_win_path_key(&src_vol_mount) != normalize_win_path_key(&dst_vol_mount)
        {
            return Err(CleanupFsError::CrossVolumeNotAllowed);
        }
        if src_vol_id != expected.volume_id
            || exp_vol_id != expected.volume_id
            || normalize_win_path_key(&src_vol_mount) != normalize_win_path_key(&exp_vol_mount)
        {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Volume identity changed before move (expected '{}', resolved '{}').",
                expected.volume_id, src_vol_id
            )));
        }

        // Canonicalize `mount_root`, `src`, and `dst_parent` beforehand so any 8.3 alias mismatch
        // or directory substitution is caught when compared against the open kernel handles.
        let mount_final_dos = Self::open_directory_final_dos_path(&expected.mount_root)?;
        let canonical_src = self.resolve_canonical_path_within_mount(src, &expected.mount_root)?;
        let canonical_src_key = normalize_win_path_key(&canonical_src.mount_anchored_path);
        let Some(canonical_src_rel) = canonical_src_key.strip_prefix(&mount_prefix) else {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Canonical source '{}' escaped mount root '{}'.",
                canonical_src.mount_anchored_path.display(),
                expected.mount_root.display()
            )));
        };
        let expected_src_final_key =
            normalize_win_path_key(&mount_final_dos.join(canonical_src_rel));

        let expected_dst_parent_final_key = if dst_parent_key == mount_key {
            normalize_win_path_key(&mount_final_dos)
        } else {
            let canonical_dst_parent =
                self.resolve_canonical_path_within_mount(dst_parent, &expected.mount_root)?;
            let canonical_dst_parent_key =
                normalize_win_path_key(&canonical_dst_parent.mount_anchored_path);
            let Some(canonical_dst_parent_rel) =
                canonical_dst_parent_key.strip_prefix(&mount_prefix)
            else {
                return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                    "Canonical destination parent '{}' escaped mount root '{}'.",
                    canonical_dst_parent.mount_anchored_path.display(),
                    expected.mount_root.display()
                )));
            };
            normalize_win_path_key(&mount_final_dos.join(canonical_dst_parent_rel))
        };

        // 3. Pre-check directory entry flags without opening file data streams.
        let (find_attrs, find_reparse_tag, _, _, _) = inspect_find_single(src)?;
        if is_disallowed_reparse(find_attrs, find_reparse_tag)
            || (find_attrs & FILE_ATTR_REPARSE_POINT) != 0
        {
            return Err(CleanupFsError::ReparsePointDetected(
                src.display().to_string(),
            ));
        }
        if (find_attrs & CLOUD_RECALL_MASK) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Cloud-recall placeholder item cannot be moved.".into(),
            ));
        }
        if (find_attrs & FILE_ATTR_SYSTEM) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "System-attributed item cannot be moved.".into(),
            ));
        }
        if (find_attrs & FILE_ATTR_READONLY) != 0 {
            return Err(CleanupFsError::AccessDenied(format!(
                "'{}' is marked read-only in Windows.",
                src.display()
            )));
        }

        let expect_dir = matches!(expected.kind, VerifiedMoveEntryKind::Directory { .. });
        let found_dir = (find_attrs & FILE_ATTR_DIRECTORY) != 0;
        if found_dir != expect_dir {
            return Err(CleanupFsError::IdentityMismatch(
                "Source entry kind changed between regular file and directory before move.".into(),
            ));
        }

        // 4. Open ONE exclusive Win32 handle to `src` (`dwShareMode = 0`, `FILE_FLAG_OPEN_REPARSE_POINT`).
        //    Binds the exact kernel file/directory object throughout identity verification AND rename!
        let src_wide = to_extended_wide_path(src, false);
        let src_open_flags = if expect_dir {
            FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS
        } else {
            FILE_FLAG_OPEN_REPARSE_POINT
        };
        // SAFETY: `src_wide` is a valid NUL-terminated extended-length UTF-16 path.
        let src_handle = unsafe {
            CreateFileW(
                src_wide.as_ptr(),
                WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES | WIN32_SYNCHRONIZE,
                0,
                null(),
                OPEN_EXISTING,
                src_open_flags,
                null_mut(),
            )
        };
        if src_handle == INVALID_HANDLE_VALUE || src_handle.is_null() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, src));
        }
        let _src_guard = HandleGuard(src_handle);

        // 5. Inspect attributes, link count, size, timestamps, and `(volume_serial, file_index)`
        //    directly on THAT open source handle before mutating anything.
        let mut src_info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
        // SAFETY: `src_handle` is valid and `src_info` is stack-allocated.
        if unsafe { GetFileInformationByHandle(src_handle, &mut src_info) == 0 } {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, src));
        }
        if (src_info.dwFileAttributes & FILE_ATTR_REPARSE_POINT) != 0 {
            return Err(CleanupFsError::ReparsePointDetected(
                src.display().to_string(),
            ));
        }
        if (src_info.dwFileAttributes & FILE_ATTR_READONLY) != 0 {
            return Err(CleanupFsError::AccessDenied(
                "Item attributes changed to read-only before move.".into(),
            ));
        }
        if (src_info.dwFileAttributes & (FILE_ATTR_SYSTEM | CLOUD_RECALL_MASK)) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Item attributes changed to system or cloud-recall before move.".into(),
            ));
        }

        let live_idx =
            (u64::from(src_info.nFileIndexHigh) << 32) | u64::from(src_info.nFileIndexLow);
        let live_file_id = (u64::from(src_info.dwVolumeSerialNumber), live_idx);
        let live_size =
            (u64::from(src_info.nFileSizeHigh) << 32) | u64::from(src_info.nFileSizeLow);
        let live_mtime = filetime_to_u64(src_info.ftLastWriteTime);
        let live_ctime = filetime_to_u64(src_info.ftCreationTime);

        match expected.kind {
            VerifiedMoveEntryKind::RegularFile {
                logical_bytes,
                modified_time_100ns,
                creation_time_100ns,
                file_id,
                require_single_hardlink,
            } => {
                if (src_info.dwFileAttributes & FILE_ATTR_DIRECTORY) != 0 {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Opened source handle resolved to a directory instead of the verified regular file."
                            .into(),
                    ));
                }
                if require_single_hardlink && src_info.nNumberOfLinks != 1 {
                    return Err(CleanupFsError::MultipleHardLinks(src_info.nNumberOfLinks));
                }
                if live_file_id != file_id
                    || live_size != logical_bytes
                    || live_mtime != modified_time_100ns
                    || live_ctime != creation_time_100ns
                {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Source file identity, size, or timestamps changed before move.".into(),
                    ));
                }
            }
            VerifiedMoveEntryKind::Directory {
                root_creation_time_100ns,
                root_file_id,
            } => {
                if (src_info.dwFileAttributes & FILE_ATTR_DIRECTORY) == 0 {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Opened source handle resolved to a file instead of the verified directory."
                            .into(),
                    ));
                }
                if live_file_id != root_file_id || live_ctime != root_creation_time_100ns {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Source directory identity or creation timestamp changed before move."
                            .into(),
                    ));
                }
            }
        }

        let actual_src_final_dos = Self::query_final_dos_path_by_handle(src_handle, src)?;
        if normalize_win_path_key(&actual_src_final_dos) != expected_src_final_key {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Canonical source handle path '{}' no longer matches verified path '{}'.",
                actual_src_final_dos.display(),
                src.display()
            )));
        }

        // 6. Open and pin `dst_parent` with `FILE_SHARE_READ | FILE_SHARE_WRITE` (omitting
        //    `FILE_SHARE_DELETE`) so the destination parent cannot be deleted, renamed, or have
        //    any ancestor directory renamed during `SetFileInformationByHandle` (note: Windows
        //    NTFS requires `FILE_SHARE_WRITE` on `dst_parent_handle` for `FileRenameInfo` itself).
        let dst_parent_wide = to_extended_wide_path(dst_parent, false);
        // SAFETY: `dst_parent_wide` is a valid NUL-terminated extended-length UTF-16 path.
        let dst_parent_handle = unsafe {
            CreateFileW(
                dst_parent_wide.as_ptr(),
                WIN32_FILE_READ_DATA | WIN32_FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if dst_parent_handle == INVALID_HANDLE_VALUE || dst_parent_handle.is_null() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, dst_parent));
        }
        let _dst_parent_guard = HandleGuard(dst_parent_handle);

        let mut dst_parent_info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
        // SAFETY: `dst_parent_handle` is valid and `dst_parent_info` is stack-allocated.
        if unsafe { GetFileInformationByHandle(dst_parent_handle, &mut dst_parent_info) == 0 } {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, dst_parent));
        }
        if (dst_parent_info.dwFileAttributes & FILE_ATTR_DIRECTORY) == 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Destination parent handle is not a directory.".into(),
            ));
        }
        if (dst_parent_info.dwFileAttributes & FILE_ATTR_REPARSE_POINT) != 0 {
            return Err(CleanupFsError::ReparsePointDetected(
                dst_parent.display().to_string(),
            ));
        }
        if dst_parent_info.dwVolumeSerialNumber != src_info.dwVolumeSerialNumber {
            return Err(CleanupFsError::CrossVolumeNotAllowed);
        }

        let actual_dst_parent_final_dos =
            Self::query_final_dos_path_by_handle(dst_parent_handle, dst_parent)?;
        if normalize_win_path_key(&actual_dst_parent_final_dos) != expected_dst_parent_final_key {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Canonical destination parent handle path '{}' no longer matches verified parent '{}'.",
                actual_dst_parent_final_dos.display(),
                dst_parent.display()
            )));
        }
        // Re-verify absence of reparse ancestors on the canonical destination chain WHILE
        // `dst_parent_handle` is already pinned without `FILE_SHARE_DELETE`.
        self.verify_no_reparse_ancestors(
            &strip_extended_dos_prefix(&actual_dst_parent_final_dos),
            &strip_extended_dos_prefix(&mount_final_dos),
        )?;

        // Pre-verify destination leaf does not exist as a reparse point or existing entry before kernel rename.
        match inspect_find_single(dst) {
            Ok(_) => return Err(CleanupFsError::AlreadyExists),
            Err(CleanupFsError::NotFound) => {}
            Err(other) => return Err(other),
        }

        // 7. Rename `src_handle` directly via `SetFileInformationByHandle(..., FileRenameInfo)` with
        //    `FILE_RENAME_INFO.RootDirectory = NULL`, `ReplaceIfExists = FALSE` (0), and the
        //    extended-length canonical absolute destination path derived from `dst_parent_handle`.
        //    Never falls back to `MoveFileExW` or permanent deletion!
        let resolved_dst_host_path =
            strip_extended_dos_prefix(&actual_dst_parent_final_dos).join(dst_leaf);
        let mut dst_wide = to_extended_wide_path(&resolved_dst_host_path, false);
        if dst_wide.last() == Some(&0) {
            dst_wide.pop();
        }
        if dst_wide.is_empty() {
            return Err(CleanupFsError::Io(
                "Encoded destination path for handle rename was empty.".into(),
            ));
        }
        let name_byte_len = dst_wide
            .len()
            .checked_mul(std::mem::size_of::<u16>())
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| {
                CleanupFsError::Io("Destination path length overflowed Win32 rename buffer.".into())
            })?;

        let name_offset = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
        let total_bytes = (name_offset + (name_byte_len as usize) + std::mem::size_of::<u16>())
            .max(std::mem::size_of::<FILE_RENAME_INFO>());
        let words = total_bytes.div_ceil(std::mem::size_of::<u64>());
        let mut aligned_buf = vec![0u64; words];

        // SAFETY: `aligned_buf` is 8-byte aligned, zero-initialized (`ReplaceIfExists = FALSE / 0`,
        // `RootDirectory = NULL`), and sized to hold `FILE_RENAME_INFO` through `FileName` + NUL.
        unsafe {
            let base_ptr = aligned_buf.as_mut_ptr().cast::<u8>();
            let header_ptr = base_ptr.cast::<FILE_RENAME_INFO>();
            (*header_ptr).RootDirectory = null_mut();
            (*header_ptr).FileNameLength = name_byte_len;
            let name_dst = base_ptr.add(name_offset).cast::<u16>();
            std::ptr::copy_nonoverlapping(dst_wide.as_ptr(), name_dst, dst_wide.len());
        }

        // SAFETY: `src_handle` was opened with `WIN32_DELETE_ACCESS | WIN32_SYNCHRONIZE` and
        // `aligned_buf` holds a valid `FILE_RENAME_INFO` with `ReplaceIfExists == FALSE`.
        let rename_ok = unsafe {
            SetFileInformationByHandle(
                src_handle,
                FileRenameInfo,
                aligned_buf.as_ptr().cast(),
                total_bytes as u32,
            ) != 0
        };
        if !rename_ok {
            let code = unsafe { GetLastError() };
            let err_path = if matches!(code, ERROR_ALREADY_EXISTS | ERROR_FILE_EXISTS) {
                dst
            } else {
                src
            };
            return Err(map_win32_err(code, err_path));
        }

        // 8. At this point `SetFileInformationByHandle` HAS ALREADY COMMITTED the rename in NTFS.
        //    Any failure or unexpected path during post-rename handle verification MUST return
        //    `Ok(VerifiedMoveOutcome::CommittedNeedsReconciliation)` rather than `Err(...)` so
        //    callers preserve recovery records and never assume the source remained unmoved!
        #[cfg(test)]
        let injected_fault = self
            .injected_post_rename_fault
            .lock()
            .ok()
            .and_then(|mut g| g.take());

        #[cfg(test)]
        let post_path_result: Result<PathBuf, CleanupFsError> = match injected_fault {
            Some(PostRenameFault::PathQueryError(msg)) => Err(CleanupFsError::Io(msg)),
            Some(PostRenameFault::UnexpectedResolvedPath(fake_path)) => Ok(fake_path),
            None => Self::query_final_dos_path_by_handle(src_handle, dst),
        };
        #[cfg(not(test))]
        let post_path_result = Self::query_final_dos_path_by_handle(src_handle, dst);

        let post_final_dos = match post_path_result {
            Ok(path) => path,
            Err(post_err) => {
                return Ok(VerifiedMoveOutcome::CommittedNeedsReconciliation {
                    warning: format!(
                        "Post-rename handle path query failed after kernel rename committed: {post_err}"
                    ),
                });
            }
        };

        let expected_post_key = normalize_win_path_key(&actual_dst_parent_final_dos.join(dst_leaf));
        if normalize_win_path_key(&post_final_dos) != expected_post_key {
            return Ok(VerifiedMoveOutcome::CommittedNeedsReconciliation {
                warning: format!(
                    "Post-rename handle path '{}' differed from expected destination '{}' after kernel rename committed.",
                    post_final_dos.display(),
                    dst.display()
                ),
            });
        }

        Ok(VerifiedMoveOutcome::CommittedVerified)
    }

    fn delete_verified_regular_file(
        &self,
        path: &Path,
        expected: &VerifiedRegularFileTarget,
    ) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();

        // 1. Verify no ancestor between `expected.mount_root` and `path` is a junction/symlink.
        self.verify_no_reparse_ancestors(path, &expected.mount_root)?;

        // 2. Re-verify volume identity and strict containment under `expected.mount_root`.
        let (live_vol_id, live_vol_mount) = self.resolve_volume_for_path(path)?;
        let (exp_vol_id, exp_vol_mount) = self.resolve_volume_for_path(&expected.mount_root)?;
        if live_vol_id != expected.volume_id
            || exp_vol_id != expected.volume_id
            || normalize_win_path_key(&live_vol_mount) != normalize_win_path_key(&exp_vol_mount)
        {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Volume identity changed before deletion (expected '{}', resolved '{}').",
                expected.volume_id, live_vol_id
            )));
        }

        let path_key = normalize_win_path_key(path);
        let mount_key = normalize_win_path_key(&expected.mount_root);
        let mount_prefix = format!("{mount_key}\\");
        let Some(rel_suffix) = path_key.strip_prefix(&mount_prefix) else {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "'{}' is not strictly inside mount root '{}'.",
                path.display(),
                expected.mount_root.display()
            )));
        };
        if rel_suffix.is_empty() {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Refusing to target a drive or scope root for deletion.".into(),
            ));
        }

        let mount_final_dos = Self::open_directory_final_dos_path(&expected.mount_root)?;
        // Canonicalize `path` beforehand so any 8.3 alias mismatch or directory substitution is rejected
        // and compare `actual_final_dos` against the canonical resolved target inside `mount_root`.
        let canonical_before_open =
            self.resolve_canonical_path_within_mount(path, &expected.mount_root)?;
        let canonical_rel_key = normalize_win_path_key(&canonical_before_open.mount_anchored_path);
        let Some(canonical_rel_suffix) = canonical_rel_key.strip_prefix(&mount_prefix) else {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Canonical path '{}' escaped mount root '{}'.",
                canonical_before_open.mount_anchored_path.display(),
                expected.mount_root.display()
            )));
        };
        let expected_final_key =
            normalize_win_path_key(&mount_final_dos.join(canonical_rel_suffix));

        // 3. Pre-check directory entry flags without opening file data streams.
        let (find_attrs, find_reparse_tag, _, _, _) = inspect_find_single(path)?;
        if (find_attrs & FILE_ATTR_DIRECTORY) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Directories cannot be permanently deleted; use Quarantine instead.".into(),
            ));
        }
        if is_disallowed_reparse(find_attrs, find_reparse_tag)
            || (find_attrs & FILE_ATTR_REPARSE_POINT) != 0
        {
            return Err(CleanupFsError::ReparsePointDetected(
                path.display().to_string(),
            ));
        }
        if (find_attrs & CLOUD_RECALL_MASK) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Cloud-recall placeholder file cannot be permanently deleted.".into(),
            ));
        }
        if (find_attrs & FILE_ATTR_SYSTEM) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "System file is excluded from permanent deletion.".into(),
            ));
        }
        if (find_attrs & FILE_ATTR_READONLY) != 0 {
            return Err(CleanupFsError::AccessDenied(format!(
                "'{}' is marked read-only in Windows.",
                path.display()
            )));
        }

        // 4. Open ONE exclusive Win32 handle (`DELETE | FILE_READ_ATTRIBUTES`, `dwShareMode = 0`,
        // `FILE_FLAG_OPEN_REPARSE_POINT`). Fails immediately with `ERROR_SHARING_VIOLATION` if the
        // file is open in any other process, and never follows a reparse point!
        let wide = to_extended_wide_path(path, false);
        // SAFETY: `wide` is a valid NUL-terminated extended-length UTF-16 buffer.
        let file_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if file_handle == INVALID_HANDLE_VALUE || file_handle.is_null() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, path));
        }
        let _handle_guard = HandleGuard(file_handle);

        // 5. Inspect file attributes, hard-link count, size, timestamps, and `(volume_serial, file_index)`
        // directly on THAT open handle before deleting.
        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
        // SAFETY: `file_handle` is valid and `info` is stack-allocated.
        if unsafe { GetFileInformationByHandle(file_handle, &mut info) == 0 } {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, path));
        }

        if (info.dwFileAttributes & FILE_ATTR_DIRECTORY) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Opened handle resolved to a directory instead of a regular file.".into(),
            ));
        }
        if (info.dwFileAttributes & FILE_ATTR_REPARSE_POINT) != 0 {
            return Err(CleanupFsError::ReparsePointDetected(
                path.display().to_string(),
            ));
        }
        if (info.dwFileAttributes & FILE_ATTR_READONLY) != 0 {
            return Err(CleanupFsError::AccessDenied(
                "File attributes changed to read-only before deletion.".into(),
            ));
        }
        if (info.dwFileAttributes & (FILE_ATTR_SYSTEM | CLOUD_RECALL_MASK)) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "File attributes changed to system or cloud-recall before deletion.".into(),
            ));
        }
        if expected.require_single_hardlink && info.nNumberOfLinks != 1 {
            return Err(CleanupFsError::MultipleHardLinks(info.nNumberOfLinks));
        }

        let live_idx = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        let live_file_id = (u64::from(info.dwVolumeSerialNumber), live_idx);
        let live_size = (u64::from(info.nFileSizeHigh) << 32) | u64::from(info.nFileSizeLow);
        let live_mtime = filetime_to_u64(info.ftLastWriteTime);
        let live_ctime = filetime_to_u64(info.ftCreationTime);

        if live_file_id != expected.file_id
            || live_size != expected.logical_bytes
            || live_mtime != expected.modified_time_100ns
            || live_ctime != expected.creation_time_100ns
        {
            return Err(CleanupFsError::IdentityMismatch(
                "File identity, size, or timestamps changed after the cleanup scan.".into(),
            ));
        }

        // 6. Verify the canonical path of the open handle matches the expected path inside `mount_root`.
        let actual_final_dos = Self::query_final_dos_path_by_handle(file_handle, path)?;
        if normalize_win_path_key(&actual_final_dos) != expected_final_key {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Canonical handle path '{}' no longer matches scanned path '{}'.",
                actual_final_dos.display(),
                path.display()
            )));
        }

        // 7. Delete through THAT exact verified handle using `SetFileInformationByHandle`.
        let disp_ex = RawFileDispositionInfoEx {
            flags: FILE_DISPOSITION_DELETE | FILE_DISPOSITION_POSIX_SEMANTICS,
        };
        // SAFETY: `file_handle` was opened with `WIN32_DELETE_ACCESS` and `disp_ex` matches Win32 `FILE_DISPOSITION_INFO_EX`.
        let ex_ok = unsafe {
            SetFileInformationByHandle(
                file_handle,
                FileDispositionInfoEx,
                (&disp_ex as *const RawFileDispositionInfoEx).cast(),
                std::mem::size_of::<RawFileDispositionInfoEx>() as u32,
            ) != 0
        };
        if ex_ok {
            return Ok(());
        }

        let ex_err = unsafe { GetLastError() };
        if !matches!(ex_err, ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED) {
            return Err(map_win32_err(ex_err, path));
        }

        let disp_basic = RawFileDispositionInfo { delete_file: 1 };
        // SAFETY: Fallback to standard `FileDispositionInfo` on filesystems that do not support POSIX unlink flags.
        let basic_ok = unsafe {
            SetFileInformationByHandle(
                file_handle,
                FileDispositionInfo,
                (&disp_basic as *const RawFileDispositionInfo).cast(),
                std::mem::size_of::<RawFileDispositionInfo>() as u32,
            ) != 0
        };
        if !basic_ok {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, path));
        }
        Ok(())
    }

    fn pick_folder_dialog(&self, title: &str) -> Option<PathBuf> {
        // SAFETY: Standard Win32 STA COM initialization paired with CoUninitialize and CoTaskMemFree
        // for SHBrowseForFolderW folder selection.
        unsafe {
            let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            let should_uninit = hr == 0 || hr == 1; // S_OK or S_FALSE

            let title_w = to_wide_null(OsStr::new(title));
            let mut display_buf = [0u16; MAX_PATH as usize];
            let mut bi: BROWSEINFOW = zeroed();
            bi.pszDisplayName = display_buf.as_mut_ptr();
            bi.lpszTitle = title_w.as_ptr();
            bi.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;

            let pidl = SHBrowseForFolderW(&bi);
            let mut picked = None;
            if !pidl.is_null() {
                let mut path_buf = [0u16; MAX_PATH as usize + 16];
                if SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr()) != 0 {
                    let decoded = decode_wide_nul(&path_buf);
                    if !decoded.is_empty() {
                        picked = Some(PathBuf::from(decoded));
                    }
                }
                CoTaskMemFree(pidl.cast());
            }

            if should_uninit {
                CoUninitialize();
            }
            picked
        }
    }

    fn reveal_in_file_explorer(
        &self,
        path: &Path,
        select_item: bool,
    ) -> Result<(), CleanupFsError> {
        let probe = self.probe_entry(path, 4096, false)?;
        if !probe.exists {
            return Err(CleanupFsError::NotFound);
        }

        let raw = path.to_string_lossy();
        let clean = raw.strip_prefix(r"\\?\").unwrap_or(&raw).replace('/', "\\");
        if clean.is_empty() || clean.chars().any(char::is_control) {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Invalid local path for Windows Explorer.".into(),
            ));
        }

        let is_drive_root = clean.len() <= 3 && clean.as_bytes().get(1) == Some(&b':');
        let should_select = (select_item || !probe.is_dir) && !is_drive_root;

        // SAFETY: Standard Win32 STA COM initialization paired with CoUninitialize; ILCreateFromPathW
        // returns a PIDL freed with ILFree after SHOpenFolderAndSelectItems, with ShellExecuteW("open")
        // fallback for drive roots or direct folder opens.
        unsafe {
            let hr = CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32);
            let should_uninit = hr == 0 || hr == 1;

            let mut opened = false;
            if should_select {
                let target_w = to_wide_null(OsStr::new(&clean));
                let pidl = ILCreateFromPathW(target_w.as_ptr());
                if !pidl.is_null() {
                    let sel_hr = SHOpenFolderAndSelectItems(pidl, 0, null(), 0);
                    ILFree(pidl);
                    if sel_hr >= 0 {
                        opened = true;
                    }
                }
            }

            if !opened {
                let dir_str = if probe.is_dir {
                    clean.clone()
                } else {
                    Path::new(&clean)
                        .parent()
                        .map(|p| p.display().to_string())
                        .unwrap_or(clean)
                };
                let verb_w = to_wide_null(OsStr::new("open"));
                let dir_w = to_wide_null(OsStr::new(&dir_str));
                let res = ShellExecuteW(
                    null_mut(),
                    verb_w.as_ptr(),
                    dir_w.as_ptr(),
                    null(),
                    null(),
                    SW_SHOWNORMAL,
                );
                opened = (res as isize) > 32;
            }

            if should_uninit {
                CoUninitialize();
            }

            if opened {
                Ok(())
            } else {
                Err(CleanupFsError::Io(
                    "Windows File Explorer could not open the requested location.".into(),
                ))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_verified_file_move_target(
        fs_ops: &WindowsCleanupFs,
        src: &Path,
        mount_root: &Path,
    ) -> VerifiedMoveTarget {
        let (volume_id, _) = fs_ops
            .resolve_volume_for_path(mount_root)
            .expect("resolve volume_id for test mount_root");
        let probe = fs_ops
            .probe_entry(src, 4096, false)
            .expect("probe source file");
        assert!(probe.exists && !probe.is_dir);
        VerifiedMoveTarget {
            volume_id,
            mount_root: mount_root.to_path_buf(),
            kind: VerifiedMoveEntryKind::RegularFile {
                file_id: probe.file_id.expect("NTFS file_id"),
                logical_bytes: probe.logical_bytes,
                modified_time_100ns: probe.modified_time_100ns,
                creation_time_100ns: probe.creation_time_100ns,
                require_single_hardlink: true,
            },
        }
    }

    #[test]
    fn win32_handle_rename_verifies_destination_containment_parent_pinning_and_post_rename_fault_outcomes(
    ) {
        let temp = tempfile::tempdir().expect("tempdir");
        let mount_root = temp.path().join("MountSubtree");
        let outside_root = temp.path().join("OutsideSubtree");
        let src_dir = mount_root.join("Src");
        let dst_chain_top = mount_root.join("VaultTop");
        let dst_parent = dst_chain_top.join("SlotParent");
        for d in [&src_dir, &dst_parent, &outside_root] {
            fs::create_dir_all(d).expect("create test dir");
        }

        let fs_ops = WindowsCleanupFs::new();

        // 1. Verify kernel-level guarantees while `dst_parent` is pinned with
        //    `FILE_SHARE_READ | FILE_SHARE_WRITE` (omitting `FILE_SHARE_DELETE`), matching step 6
        //    of `move_verified_entry_same_volume`:
        //    - deleting `dst_parent` is blocked by the kernel
        //    - renaming `dst_parent` is blocked by the kernel
        //    - renaming an ancestor directory (`VaultTop`) above `dst_parent` is blocked by the kernel
        //    - opening `dst_parent` with `DELETE` access is blocked with `ERROR_SHARING_VIOLATION`!
        //    (Note: Windows NTFS requires `FILE_SHARE_WRITE` on `dst_parent_handle` for
        //    `SetFileInformationByHandle(..., FileRenameInfo)` itself to add the directory entry.)
        {
            let dst_parent_wide = to_extended_wide_path(&dst_parent, false);
            // SAFETY: Valid extended-length wide path to disposable test directory.
            let pinned_handle = unsafe {
                CreateFileW(
                    dst_parent_wide.as_ptr(),
                    WIN32_FILE_READ_DATA | WIN32_FILE_READ_ATTRIBUTES,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                    null_mut(),
                )
            };
            assert!(
                pinned_handle != INVALID_HANDLE_VALUE && !pinned_handle.is_null(),
                "pinning dst_parent must succeed"
            );
            let _pin_guard = HandleGuard(pinned_handle);

            assert!(
                fs::remove_dir(&dst_parent).is_err(),
                "removing pinned dst_parent must be blocked"
            );
            assert!(
                fs::rename(&dst_parent, dst_chain_top.join("RenamedSlot")).is_err(),
                "renaming pinned dst_parent must be blocked"
            );
            assert!(
                fs::rename(&dst_chain_top, mount_root.join("RenamedVaultTop")).is_err(),
                "renaming ancestor above pinned dst_parent must be blocked"
            );

            // SAFETY: Attempt to open pinned `dst_parent` with `WIN32_DELETE_ACCESS`.
            let delete_open = unsafe {
                CreateFileW(
                    dst_parent_wide.as_ptr(),
                    WIN32_DELETE_ACCESS,
                    FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                    null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                    null_mut(),
                )
            };
            let delete_open_err = unsafe { GetLastError() };
            assert_eq!(
                delete_open, INVALID_HANDLE_VALUE,
                "opening pinned dst_parent with DELETE access must fail"
            );
            assert_eq!(
                delete_open_err, ERROR_SHARING_VIOLATION,
                "expected ERROR_SHARING_VIOLATION when opening pinned dst_parent with DELETE"
            );
        }

        // 2. Destination containment & leaf hygiene checks reject unsafe targets BEFORE mutation:
        let f_containment = src_dir.join("containment.tmp");
        fs::write(&f_containment, b"CONTAINMENT-PAYLOAD").unwrap();
        let target_containment =
            build_verified_file_move_target(&fs_ops, &f_containment, &mount_root);

        // Destination outside `mount_root`
        assert!(matches!(
            fs_ops.move_verified_entry_same_volume(
                &f_containment,
                &outside_root.join("escaped.tmp"),
                &target_containment
            ),
            Err(CleanupFsError::ProtectedOrUnsafe(_) | CleanupFsError::IdentityMismatch(_))
        ));
        // Alternate Data Stream (`:stream`) or traversal leaf
        assert!(matches!(
            fs_ops.move_verified_entry_same_volume(
                &f_containment,
                &dst_parent.join("payload:ads"),
                &target_containment
            ),
            Err(CleanupFsError::ProtectedOrUnsafe(_))
        ));
        // Destination collision (`ReplaceIfExists = FALSE`) preserves BOTH files untouched
        let existing_dst = dst_parent.join("occupied.tmp");
        fs::write(&existing_dst, b"EXISTING-DST").unwrap();
        assert!(matches!(
            fs_ops.move_verified_entry_same_volume(
                &f_containment,
                &existing_dst,
                &target_containment
            ),
            Err(CleanupFsError::AlreadyExists)
        ));
        assert_eq!(fs::read(&f_containment).unwrap(), b"CONTAINMENT-PAYLOAD");
        assert_eq!(fs::read(&existing_dst).unwrap(), b"EXISTING-DST");

        // 3. Normal verified move returns `CommittedVerified` and preserves exact NTFS `file_id`:
        let orig_fid = fs_ops
            .probe_entry(&f_containment, 4096, false)
            .unwrap()
            .file_id
            .unwrap();
        let clean_dst = dst_parent.join("moved_clean.tmp");
        let outcome = fs_ops
            .move_verified_entry_same_volume(&f_containment, &clean_dst, &target_containment)
            .expect("clean handle move");
        assert_eq!(outcome, VerifiedMoveOutcome::CommittedVerified);
        assert!(!f_containment.exists());
        assert_eq!(fs::read(&clean_dst).unwrap(), b"CONTAINMENT-PAYLOAD");
        assert_eq!(
            fs_ops.probe_entry(&clean_dst, 4096, false).unwrap().file_id,
            Some(orig_fid)
        );

        // 4. Post-rename faults (`PathQueryError` and `UnexpectedResolvedPath`) fire AFTER the actual
        //    Win32 `SetFileInformationByHandle` rename commits, returning `CommittedNeedsReconciliation`
        //    while moving the real NTFS file object intact:
        let f_fault1 = src_dir.join("post_fault_1.tmp");
        fs::write(&f_fault1, b"POST-RENAME-FAULT-1").unwrap();
        let fid1 = fs_ops
            .probe_entry(&f_fault1, 4096, false)
            .unwrap()
            .file_id
            .unwrap();
        let t_fault1 = build_verified_file_move_target(&fs_ops, &f_fault1, &mount_root);
        let dst_fault1 = dst_parent.join("moved_fault_1.tmp");
        fs_ops.inject_next_post_rename_fault(PostRenameFault::PathQueryError(
            "simulated GetFinalPathNameByHandleW error after kernel rename".into(),
        ));
        let out1 = fs_ops
            .move_verified_entry_same_volume(&f_fault1, &dst_fault1, &t_fault1)
            .expect("post-rename PathQueryError returns Ok(CommittedNeedsReconciliation)");
        assert!(matches!(
            out1,
            VerifiedMoveOutcome::CommittedNeedsReconciliation { .. }
        ));
        assert!(!f_fault1.exists());
        assert_eq!(fs::read(&dst_fault1).unwrap(), b"POST-RENAME-FAULT-1");
        assert_eq!(
            fs_ops
                .probe_entry(&dst_fault1, 4096, false)
                .unwrap()
                .file_id,
            Some(fid1)
        );

        let f_fault2 = src_dir.join("post_fault_2.tmp");
        fs::write(&f_fault2, b"POST-RENAME-FAULT-2").unwrap();
        let fid2 = fs_ops
            .probe_entry(&f_fault2, 4096, false)
            .unwrap()
            .file_id
            .unwrap();
        let t_fault2 = build_verified_file_move_target(&fs_ops, &f_fault2, &mount_root);
        let dst_fault2 = dst_parent.join("moved_fault_2.tmp");
        fs_ops.inject_next_post_rename_fault(PostRenameFault::UnexpectedResolvedPath(
            dst_parent.join("unexpected_name.tmp"),
        ));
        let out2 = fs_ops
            .move_verified_entry_same_volume(&f_fault2, &dst_fault2, &t_fault2)
            .expect("post-rename UnexpectedResolvedPath returns Ok(CommittedNeedsReconciliation)");
        assert!(matches!(
            out2,
            VerifiedMoveOutcome::CommittedNeedsReconciliation { .. }
        ));
        assert!(!f_fault2.exists());
        assert_eq!(fs::read(&dst_fault2).unwrap(), b"POST-RENAME-FAULT-2");
        assert_eq!(
            fs_ops
                .probe_entry(&dst_fault2, 4096, false)
                .unwrap()
                .file_id,
            Some(fid2)
        );

        // 5. `cleanup_empty_quarantine_slot` preserves `manifest.json` whenever `payload` or
        //    `payload.staging` exists, and only cleans up when positively confirmed empty:
        let slot = dst_parent.join("slot-check");
        fs::create_dir_all(&slot).unwrap();
        let manifest = slot.join("manifest.json");
        let payload = slot.join("payload");
        fs::write(&manifest, b"{\"item_id\":\"q1\"}").unwrap();
        fs::write(&payload, b"PAYLOAD-DATA").unwrap();
        fs_ops.cleanup_empty_quarantine_slot(&slot);
        assert!(manifest.exists());
        assert!(payload.exists());

        fs::remove_file(&payload).unwrap();
        fs_ops.cleanup_empty_quarantine_slot(&slot);
        assert!(!manifest.exists());
        assert!(!slot.exists());
    }
}
