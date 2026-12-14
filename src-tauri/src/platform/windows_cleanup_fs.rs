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
    CreateFileW, FileDispositionInfo, FileDispositionInfoEx, FindClose, FindExInfoBasic,
    FindExSearchNameMatch, FindFirstFileExW, FindNextFileW, GetCompressedFileSizeW, GetDriveTypeW,
    GetFileInformationByHandle, GetFinalPathNameByHandleW, GetVolumeInformationW,
    GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, MoveFileExW, SetFileInformationByHandle,
    BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FIND_FIRST_EX_LARGE_FETCH, OPEN_EXISTING,
    WIN32_FIND_DATAW,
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
    CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe, VerifiedRegularFileTarget,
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

fn inspect_find_single(path: &Path) -> Result<(u32, u32, u64, u64, u64), CleanupFsError> {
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
    // SAFETY: FindFirstFileExW probes directory entry metadata directly (including dwReserved0 reparse tag)
    // without following junctions/symlinks or opening file data handles.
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

    let attrs = data.dwFileAttributes;
    let reparse_tag = if (attrs & FILE_ATTR_REPARSE_POINT) != 0 {
        data.dwReserved0
    } else {
        0
    };
    let logical_bytes = (u64::from(data.nFileSizeHigh) << 32) | u64::from(data.nFileSizeLow);
    let mtime = filetime_to_u64(data.ftLastWriteTime);
    let ctime = filetime_to_u64(data.ftCreationTime);
    Ok((attrs, reparse_tag, logical_bytes, mtime, ctime))
}

#[derive(Debug, Default)]
pub struct WindowsCleanupFs;

impl WindowsCleanupFs {
    pub fn new() -> Self {
        Self
    }

    fn query_handle_identity_and_share(
        path: &Path,
        is_dir: bool,
        check_exclusive: bool,
    ) -> (Option<(u32, u64)>, u32, bool) {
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
                file_id = Some((info.dwVolumeSerialNumber, idx));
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
            // In NTFS `NtfsCommonCreate`, security descriptor / ACL checks (`ERROR_ACCESS_DENIED`)
            // execute before `IoCheckShareAccess` (`ERROR_SHARING_VIOLATION`). A sharing violation
            // means the current user passed Windows permission checks, while another process holds
            // the file open without `FILE_SHARE_DELETE`.
            if matches!(code, ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) {
                return Ok(());
            }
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
        let mut buf = vec![0u8; max_bytes.min(512)];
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

    fn atomic_move_same_volume(&self, src: &Path, dst: &Path) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();
        let src_w = to_extended_wide_path(src, false);
        let dst_w = to_extended_wide_path(dst, false);

        // `dwFlags = 0` strictly forbids cross-volume copying AND forbids overwriting any existing target!
        // SAFETY: Both paths are valid NUL-terminated extended-length UTF-16 buffers.
        let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) != 0 };
        if !ok {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, src));
        }
        Ok(())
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
        let expected_final_key = normalize_win_path_key(&mount_final_dos.join(rel_suffix));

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
        let live_file_id = (info.dwVolumeSerialNumber, live_idx);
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

    fn cleanup_empty_quarantine_slot(&self, slot_dir: &Path) {
        let Ok(slot_probe) = self.probe_entry(slot_dir, 4096, false) else {
            return;
        };
        if !slot_probe.exists || !slot_probe.is_dir || slot_probe.is_name_surrogate_reparse {
            return;
        }

        // Never delete `payload` or `payload.staging`; only clean up `manifest.json` when no payload exists.
        let payload_exists = self
            .probe_entry(&slot_dir.join("payload"), 4096, false)
            .is_ok_and(|p| p.exists);
        let staging_exists = self
            .probe_entry(&slot_dir.join("payload.staging"), 4096, false)
            .is_ok_and(|p| p.exists);
        if payload_exists || staging_exists {
            return;
        }

        let manifest_path = slot_dir.join("manifest.json");
        if let Ok(m_probe) = self.probe_entry(&manifest_path, 4096, false) {
            if m_probe.exists && !m_probe.is_dir && !m_probe.is_name_surrogate_reparse {
                let _ = fs::remove_file(&manifest_path);
            }
        }

        // Non-recursive `remove_dir`: fails harmlessly if anything else remains in `slot_dir`.
        if fs::remove_dir(slot_dir).is_ok() {
            if let Some(batch_dir) = slot_dir.parent() {
                let _ = fs::remove_dir(batch_dir);
            }
        }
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
