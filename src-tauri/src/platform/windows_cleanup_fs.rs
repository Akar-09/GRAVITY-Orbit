use std::ffi::{c_void, OsStr, OsString};
use std::fs;
use std::io::Read;
use std::mem::zeroed;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetLastError, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS,
    ERROR_FILE_EXISTS, ERROR_FILE_NOT_FOUND, ERROR_INVALID_PARAMETER, ERROR_LOCK_VIOLATION,
    ERROR_NOT_SAME_DEVICE, ERROR_NOT_SUPPORTED, ERROR_NO_MORE_FILES, ERROR_PATH_NOT_FOUND,
    ERROR_PRIVILEGE_NOT_HELD, ERROR_SHARING_VIOLATION, E_NOINTERFACE, FILETIME, HANDLE,
    INVALID_HANDLE_VALUE, MAX_PATH, S_OK,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FileDispositionInfo, FileDispositionInfoEx, FileRenameInfo, FindClose,
    FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetCompressedFileSizeW, GetDriveTypeW, GetFileInformationByHandle, GetFinalPathNameByHandleW,
    GetVolumeInformationW, GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, QueryDosDeviceW,
    SetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FIND_FIRST_EX_LARGE_FETCH, OPEN_EXISTING, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER,
    HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD,
};
use windows_sys::Win32::UI::Shell::{
    ILCreateFromPathW, ILFree, SHBrowseForFolderW, SHCreateItemFromParsingName,
    SHGetPathFromIDListW, SHOpenFolderAndSelectItems, SHQueryRecycleBinW, ShellExecuteW,
    BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW, COPYENGINE_E_RECYCLE_BIN_NOT_FOUND,
    COPYENGINE_E_RECYCLE_FORCE_NUKE, COPYENGINE_E_RECYCLE_PATH_TOO_LONG,
    COPYENGINE_E_RECYCLE_SIZE_TOO_BIG, COPYENGINE_E_RECYCLE_UNKNOWN_ERROR,
    COPYENGINE_E_USER_CANCELLED, FOFX_ADDUNDORECORD, FOFX_EARLYFAILURE, FOFX_RECYCLEONDELETE,
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_NORECURSEREPARSE, FOF_SILENT,
    FOF_WANTNUKEWARNING, SHQUERYRBINFO, SIGDN_FILESYSPATH, TSF_DELETE_RECYCLE_IF_POSSIBLE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::domain::cleanup::normalize_win_path_key;
use crate::domain::drive::normalize_volume_guid;
use crate::domain::scan::align_to_cluster_bytes;
use crate::platform::cleanup_fs::{
    CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe, ResolvedCanonicalPaths,
    VerifiedDirectoryTarget, VerifiedMoveEntryKind, VerifiedMoveOutcome, VerifiedMoveTarget,
    VerifiedRecycleTarget, VerifiedRegularFileTarget,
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
        //
        // Serialize concurrent in-process probes with `EXCLUSIVE_SHARE_PROBE_LOCK` (held only across
        // the instant open+close, never across sleeps) so parallel live-safety batches and manual
        // removal inspections never flag each other as "open in another program". Retry briefly on
        // `ERROR_SHARING_VIOLATION` / `ERROR_LOCK_VIOLATION` outside the lock so transient antivirus
        // or shell teardown handles clear without weakening detection of genuinely open files.
        static EXCLUSIVE_SHARE_PROBE_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
        let lock = EXCLUSIVE_SHARE_PROBE_LOCK.get_or_init(|| Mutex::new(()));
        for next_delay_ms in [Some(25u64), Some(50), Some(75), None] {
            let probe_result = {
                let _guard = lock.lock().unwrap_or_else(|e| e.into_inner());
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
                if excl_handle != INVALID_HANDLE_VALUE && !excl_handle.is_null() {
                    let _g_excl = HandleGuard(excl_handle);
                    Ok(())
                } else {
                    Err(unsafe { GetLastError() })
                }
            };
            match probe_result {
                Ok(()) => return (file_id, links, false),
                Err(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION) => {
                    if let Some(delay_ms) = next_delay_ms {
                        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
                    } else {
                        return (file_id, links, true);
                    }
                }
                Err(_) => return (file_id, links, false),
            }
        }
        (file_id, links, true)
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
        let is_dir = (attrs & FILE_ATTR_DIRECTORY) != 0;
        if is_disallowed_reparse(attrs, reparse_tag) || (attrs & FILE_ATTR_REPARSE_POINT) != 0 {
            return Err(CleanupFsError::ReparsePointDetected(
                path.display().to_string(),
            ));
        }
        if (attrs & CLOUD_RECALL_MASK) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Cloud-recall placeholder items cannot be removed offline.".into(),
            ));
        }
        if (attrs & FILE_ATTR_SYSTEM) != 0 {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "Protected Windows system-attribute item.".into(),
            ));
        }
        if (attrs & FILE_ATTR_READONLY) != 0 {
            return Err(CleanupFsError::AccessDenied(format!(
                "'{}' is marked read-only in Windows.",
                path.display()
            )));
        }

        let wide = to_extended_wide_path(path, false);
        let open_flags = FILE_FLAG_OPEN_REPARSE_POINT
            | if is_dir {
                FILE_FLAG_BACKUP_SEMANTICS
            } else {
                0
            };
        // SAFETY: Requests `WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES` with full sharing
        // (`FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`) and `FILE_FLAG_OPEN_REPARSE_POINT`
        // (plus `FILE_FLAG_BACKUP_SEMANTICS` for directories) so Windows runs `SeAccessCheck` against
        // the current user's token without modifying the entry. The handle is closed immediately.
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                null(),
                OPEN_EXISTING,
                open_flags,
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

    fn recycle_verified_target(
        &self,
        path: &Path,
        expected: &VerifiedRecycleTarget,
    ) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();

        let (expected_vol_id, mount_root) = match expected {
            VerifiedRecycleTarget::RegularFile(f) => (f.volume_id.as_str(), f.mount_root.as_path()),
            VerifiedRecycleTarget::Directory(d) => (d.volume_id.as_str(), d.mount_root.as_path()),
        };

        // 1. Re-verify no reparse ancestors, stable volume match, and canonical containment
        self.verify_no_reparse_ancestors(path, mount_root)?;
        let (live_vol_id, live_vol_mount) = self.resolve_volume_for_path(path)?;
        let (exp_vol_id, exp_vol_mount) = self.resolve_volume_for_path(mount_root)?;
        if live_vol_id != expected_vol_id
            || exp_vol_id != expected_vol_id
            || normalize_win_path_key(&live_vol_mount) != normalize_win_path_key(&exp_vol_mount)
        {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Volume identity changed before moving to Recycle Bin (expected '{expected_vol_id}', resolved '{live_vol_id}')."
            )));
        }

        let canonical = self.resolve_canonical_path_within_mount(path, mount_root)?;
        let live_probe = self.probe_entry(&canonical.mount_anchored_path, 4096, true)?;
        if !live_probe.exists {
            return Err(CleanupFsError::NotFound);
        }
        if live_probe.is_reparse || live_probe.is_name_surrogate_reparse {
            return Err(CleanupFsError::ReparsePointDetected(
                canonical.mount_anchored_path.display().to_string(),
            ));
        }
        if live_probe.is_system || live_probe.is_cloud_recall {
            return Err(CleanupFsError::ProtectedOrUnsafe(
                "System or cloud-placeholder item cannot be moved to the Recycle Bin.".into(),
            ));
        }
        if live_probe.is_readonly {
            return Err(CleanupFsError::AccessDenied(format!(
                "'{}' is marked read-only in Windows.",
                canonical.mount_anchored_path.display()
            )));
        }

        let live_target_bytes: u64 = match expected {
            VerifiedRecycleTarget::RegularFile(exp_file) => {
                if live_probe.is_dir {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Target changed from regular file to directory before Recycle Bin move."
                            .into(),
                    ));
                }
                if live_probe.is_in_use {
                    return Err(CleanupFsError::InUse(
                        canonical.mount_anchored_path.display().to_string(),
                    ));
                }
                if exp_file.require_single_hardlink && live_probe.hardlink_count != 1 {
                    return Err(CleanupFsError::MultipleHardLinks(live_probe.hardlink_count));
                }
                if live_probe.file_id != Some(exp_file.file_id)
                    || live_probe.logical_bytes != exp_file.logical_bytes
                    || live_probe.modified_time_100ns != exp_file.modified_time_100ns
                    || live_probe.creation_time_100ns != exp_file.creation_time_100ns
                {
                    return Err(CleanupFsError::IdentityMismatch(
                        "File identity, size, or timestamps changed before moving to Recycle Bin."
                            .into(),
                    ));
                }
                live_probe.allocated_bytes.max(live_probe.logical_bytes)
            }
            VerifiedRecycleTarget::Directory(exp_dir) => {
                if !live_probe.is_dir {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Target changed from directory to regular file before Recycle Bin move."
                            .into(),
                    ));
                }
                if live_probe.file_id != Some(exp_dir.root_file_id)
                    || live_probe.creation_time_100ns != exp_dir.root_creation_time_100ns
                {
                    return Err(CleanupFsError::IdentityMismatch(
                        "Folder identity changed before moving to Recycle Bin.".into(),
                    ));
                }
                // Re-verify immediately before COM invocation that the folder subtree still has
                // zero junctions, symlinks, mount points, system/read-only/cloud files, or locked files!
                let (subtree_files, _) = self.reverify_directory_subtree_for_mutation(
                    &canonical.mount_anchored_path,
                    mount_root,
                    25_000,
                    64,
                )?;
                subtree_files
                    .iter()
                    .map(|(_, f)| f.logical_bytes)
                    .fold(0u64, u64::saturating_add)
            }
        };

        // 2. Run strict pre-flight Recycle Bin availability/policy/quota check, then invoke Windows
        //    Shell `IFileOperation` with `FOFX_RECYCLEONDELETE` + `FOF_WANTNUKEWARNING` +
        //    `PreDeleteItem`/`PostDeleteItem` verifying the `$Recycle.Bin` destination item!
        recycle_via_windows_ifileoperation(&canonical.mount_anchored_path, live_target_bytes)
    }

    fn delete_verified_directory_tree(
        &self,
        path: &Path,
        expected: &VerifiedDirectoryTarget,
    ) -> Result<(), CleanupFsError> {
        let _err_mode = ThreadErrorModeGuard::suppress_critical_dialogs();

        self.verify_no_reparse_ancestors(path, &expected.mount_root)?;
        let (live_vol_id, live_vol_mount) = self.resolve_volume_for_path(path)?;
        let (exp_vol_id, exp_vol_mount) = self.resolve_volume_for_path(&expected.mount_root)?;
        if live_vol_id != expected.volume_id
            || exp_vol_id != expected.volume_id
            || normalize_win_path_key(&live_vol_mount) != normalize_win_path_key(&exp_vol_mount)
        {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Volume identity changed before folder deletion (expected '{}', resolved '{}').",
                expected.volume_id, live_vol_id
            )));
        }

        let canonical = self.resolve_canonical_path_within_mount(path, &expected.mount_root)?;
        let root_probe = self.probe_entry(&canonical.mount_anchored_path, 4096, false)?;
        if !root_probe.exists {
            return Err(CleanupFsError::NotFound);
        }
        if !root_probe.is_dir || root_probe.is_reparse || root_probe.is_name_surrogate_reparse {
            return Err(CleanupFsError::ReparsePointDetected(
                canonical.mount_anchored_path.display().to_string(),
            ));
        }
        if root_probe.file_id != Some(expected.root_file_id)
            || root_probe.creation_time_100ns != expected.root_creation_time_100ns
        {
            return Err(CleanupFsError::IdentityMismatch(
                "Folder identity changed after confirmation.".into(),
            ));
        }

        // Full re-verification pass BEFORE mutating a single byte so any newly introduced junction,
        // locked file, multi-hardlink file, or system file aborts cleanly with zero partial mutation!
        let (files_to_delete, dirs_bottom_up) = self.reverify_directory_subtree_for_mutation(
            &canonical.mount_anchored_path,
            &expected.mount_root,
            25_000,
            64,
        )?;

        // Delete every verified regular file via exclusive handle-bound unlink first
        for (file_path, file_target) in &files_to_delete {
            let expected_file = VerifiedRegularFileTarget {
                volume_id: expected.volume_id.clone(),
                mount_root: expected.mount_root.clone(),
                logical_bytes: file_target.logical_bytes,
                modified_time_100ns: file_target.modified_time_100ns,
                creation_time_100ns: file_target.creation_time_100ns,
                file_id: file_target.file_id,
                require_single_hardlink: true,
            };
            self.delete_verified_regular_file(file_path, &expected_file)?;
        }

        // Delete every verified subdirectory bottom-up (deepest first, ending with target root)
        // via exclusive non-reparse directory handles!
        for (dir_path, dir_fid, dir_ctime) in &dirs_bottom_up {
            self.delete_verified_empty_directory_handle(
                dir_path,
                &expected.volume_id,
                &expected.mount_root,
                *dir_fid,
                *dir_ctime,
            )?;
        }

        self.delete_verified_empty_directory_handle(
            &canonical.mount_anchored_path,
            &expected.volume_id,
            &expected.mount_root,
            expected.root_file_id,
            expected.root_creation_time_100ns,
        )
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

struct SubtreeFileDeleteRecord {
    logical_bytes: u64,
    modified_time_100ns: u64,
    creation_time_100ns: u64,
    file_id: crate::domain::platform::FileObjectId,
}

type VerifiedSubtreeMutationPlan = (
    Vec<(PathBuf, SubtreeFileDeleteRecord)>,
    Vec<(PathBuf, crate::domain::platform::FileObjectId, u64)>,
);

impl WindowsCleanupFs {
    /// Bounded, symlink-safe recursive re-verification immediately prior to folder Recycle Bin
    /// or permanent directory deletion. Refuses ANY reparse point/junction/symlink/mount point,
    /// system/read-only/cloud-placeholder item, locked file, or multi-hardlink file.
    /// Returns `(files_to_delete, subdirs_bottom_up_excluding_root)`.
    fn reverify_directory_subtree_for_mutation(
        &self,
        root_dir: &Path,
        mount_root: &Path,
        max_entries: usize,
        max_depth: usize,
    ) -> Result<VerifiedSubtreeMutationPlan, CleanupFsError> {
        let mut files: Vec<(PathBuf, SubtreeFileDeleteRecord)> = Vec::new();
        let mut subdirs_postorder: Vec<(PathBuf, crate::domain::platform::FileObjectId, u64)> =
            Vec::new();
        let mut visited_count = 0usize;

        #[allow(clippy::too_many_arguments)]
        fn walk(
            fs_ops: &WindowsCleanupFs,
            dir: &Path,
            mount_root: &Path,
            depth: usize,
            max_entries: usize,
            max_depth: usize,
            visited: &mut usize,
            files: &mut Vec<(PathBuf, SubtreeFileDeleteRecord)>,
            subdirs: &mut Vec<(PathBuf, crate::domain::platform::FileObjectId, u64)>,
        ) -> Result<(), CleanupFsError> {
            if depth > max_depth {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "Folder nesting exceeds GRAVITY's bounded verification depth.".into(),
                ));
            }
            let mut children: Vec<CleanupChildEntry> = Vec::new();
            let mut limit_hit = false;
            fs_ops.list_dir_entries(dir, &mut |entry| {
                *visited = visited.saturating_add(1);
                if *visited > max_entries {
                    limit_hit = true;
                    return false;
                }
                children.push(entry);
                true
            })?;
            if limit_hit {
                return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                    "Folder contains more than {max_entries} items; select smaller subfolders so GRAVITY can verify every item safely."
                )));
            }

            for child in children {
                let child_path = dir.join(&child.name);
                if child.is_reparse || child.is_name_surrogate_reparse {
                    return Err(CleanupFsError::ReparsePointDetected(format!(
                        "Folder contains a junction, mount point, or symbolic link ('{}') and cannot be removed.",
                        child_path.display()
                    )));
                }
                if child.is_system || child.is_cloud_recall {
                    return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                        "Folder contains a system or cloud-placeholder item ('{}').",
                        child_path.display()
                    )));
                }
                if child.is_readonly {
                    return Err(CleanupFsError::AccessDenied(format!(
                        "Folder contains a read-only item ('{}').",
                        child_path.display()
                    )));
                }

                let probe = fs_ops.probe_entry(&child_path, 4096, !child.is_dir)?;
                if !probe.exists {
                    return Err(CleanupFsError::IdentityMismatch(format!(
                        "Folder contents changed during verification ('{}' vanished).",
                        child_path.display()
                    )));
                }
                if probe.is_reparse || probe.is_name_surrogate_reparse {
                    return Err(CleanupFsError::ReparsePointDetected(
                        child_path.display().to_string(),
                    ));
                }
                if probe.is_system || probe.is_cloud_recall {
                    return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                        "Folder contains a protected system or cloud-placeholder item ('{}').",
                        child_path.display()
                    )));
                }
                if probe.is_readonly {
                    return Err(CleanupFsError::AccessDenied(format!(
                        "Folder contains a read-only item ('{}').",
                        child_path.display()
                    )));
                }
                let Some(fid) = probe.file_id else {
                    return Err(CleanupFsError::IdentityMismatch(format!(
                        "Could not verify NTFS identity for '{}'.",
                        child_path.display()
                    )));
                };

                if probe.is_dir {
                    // Verify canonical containment inside mount_root before descending
                    let _ = fs_ops.resolve_canonical_path_within_mount(&child_path, mount_root)?;
                    walk(
                        fs_ops,
                        &child_path,
                        mount_root,
                        depth + 1,
                        max_entries,
                        max_depth,
                        visited,
                        files,
                        subdirs,
                    )?;
                    subdirs.push((child_path, fid, probe.creation_time_100ns));
                } else {
                    if probe.is_in_use {
                        return Err(CleanupFsError::InUse(child_path.display().to_string()));
                    }
                    if probe.hardlink_count != 1 {
                        return Err(CleanupFsError::MultipleHardLinks(probe.hardlink_count));
                    }
                    fs_ops.probe_delete_permission(&child_path)?;
                    files.push((
                        child_path,
                        SubtreeFileDeleteRecord {
                            logical_bytes: probe.logical_bytes,
                            modified_time_100ns: probe.modified_time_100ns,
                            creation_time_100ns: probe.creation_time_100ns,
                            file_id: fid,
                        },
                    ));
                }
            }
            Ok(())
        }

        walk(
            self,
            root_dir,
            mount_root,
            0,
            max_entries,
            max_depth,
            &mut visited_count,
            &mut files,
            &mut subdirs_postorder,
        )?;
        Ok((files, subdirs_postorder))
    }

    fn delete_verified_empty_directory_handle(
        &self,
        dir_path: &Path,
        expected_volume_id: &str,
        mount_root: &Path,
        expected_file_id: crate::domain::platform::FileObjectId,
        expected_ctime: u64,
    ) -> Result<(), CleanupFsError> {
        self.verify_no_reparse_ancestors(dir_path, mount_root)?;
        let (live_vol_id, _) = self.resolve_volume_for_path(dir_path)?;
        if live_vol_id != expected_volume_id {
            return Err(CleanupFsError::IdentityMismatch(
                "Volume identity changed before removing directory.".into(),
            ));
        }

        let wide = to_extended_wide_path(dir_path, false);
        // SAFETY: Opens exclusive non-following directory handle (`dwShareMode = 0`) for identity
        // verification and handle-bound disposition unlink.
        let dir_handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                WIN32_DELETE_ACCESS | WIN32_FILE_READ_ATTRIBUTES,
                0,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
                null_mut(),
            )
        };
        if dir_handle == INVALID_HANDLE_VALUE || dir_handle.is_null() {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, dir_path));
        }
        let _guard = HandleGuard(dir_handle);

        let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { zeroed() };
        if unsafe { GetFileInformationByHandle(dir_handle, &mut info) == 0 } {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, dir_path));
        }
        if (info.dwFileAttributes & FILE_ATTR_DIRECTORY) == 0
            || (info.dwFileAttributes & FILE_ATTR_REPARSE_POINT) != 0
            || (info.dwFileAttributes & (FILE_ATTR_SYSTEM | FILE_ATTR_READONLY | CLOUD_RECALL_MASK))
                != 0
        {
            return Err(CleanupFsError::ProtectedOrUnsafe(format!(
                "Directory '{}' attributes changed or became a reparse point before removal.",
                dir_path.display()
            )));
        }

        let live_idx = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
        let live_fid = (u64::from(info.dwVolumeSerialNumber), live_idx);
        let live_ctime = filetime_to_u64(info.ftCreationTime);
        if live_fid != expected_file_id || live_ctime != expected_ctime {
            return Err(CleanupFsError::IdentityMismatch(format!(
                "Directory '{}' identity changed before removal.",
                dir_path.display()
            )));
        }

        let disp_ex = RawFileDispositionInfoEx {
            flags: FILE_DISPOSITION_DELETE | FILE_DISPOSITION_POSIX_SEMANTICS,
        };
        let ex_ok = unsafe {
            SetFileInformationByHandle(
                dir_handle,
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
            return Err(map_win32_err(ex_err, dir_path));
        }

        let disp_basic = RawFileDispositionInfo { delete_file: 1 };
        let basic_ok = unsafe {
            SetFileInformationByHandle(
                dir_handle,
                FileDispositionInfo,
                (&disp_basic as *const RawFileDispositionInfo).cast(),
                std::mem::size_of::<RawFileDispositionInfo>() as u32,
            ) != 0
        };
        if !basic_ok {
            let code = unsafe { GetLastError() };
            return Err(map_win32_err(code, dir_path));
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Native Windows Shell `IFileOperation` Recycle Bin (strictly NO silent nuke!)
// ---------------------------------------------------------------------------

const CLSID_FILE_OPERATION: GUID = GUID {
    data1: 0x3ad0_5575,
    data2: 0x8857,
    data3: 0x4850,
    data4: [0x92, 0x77, 0x11, 0xb8, 0x5b, 0xdb, 0x8e, 0x09],
};
const IID_IFILE_OPERATION: GUID = GUID {
    data1: 0x947a_ab5f,
    data2: 0x0a5c,
    data3: 0x4c13,
    data4: [0xb4, 0xd6, 0x4b, 0xf7, 0x83, 0x6f, 0xc9, 0xf8],
};
const IID_ISHELL_ITEM: GUID = GUID {
    data1: 0x4382_6d1e,
    data2: 0xe718,
    data3: 0x42ee,
    data4: [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
};
const IID_IFILE_OPERATION_PROGRESS_SINK: GUID = GUID {
    data1: 0x04b0_f1a7,
    data2: 0x9490,
    data3: 0x44bc,
    data4: [0x96, 0xe1, 0x42, 0x96, 0xa3, 0x12, 0x52, 0xe2],
};
const IID_IUNKNOWN: GUID = GUID {
    data1: 0x0000_0000,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

fn guid_eq(a: &GUID, b: &GUID) -> bool {
    a.data1 == b.data1 && a.data2 == b.data2 && a.data3 == b.data3 && a.data4 == b.data4
}

#[repr(C)]
struct IUnknownVtbl {
    query_interface:
        unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

#[repr(C)]
struct IShellItemVtbl {
    base: IUnknownVtbl,
    _bind_to_handler: *const c_void,
    _get_parent: *const c_void,
    get_display_name: unsafe extern "system" fn(*mut c_void, i32, *mut *mut u16) -> HRESULT,
}

#[repr(C)]
struct IFileOperationVtbl {
    base: IUnknownVtbl,
    advise: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut u32) -> HRESULT,
    unadvise: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
    set_operation_flags: unsafe extern "system" fn(*mut c_void, u32) -> HRESULT,
    _set_progress_message: *const c_void,
    _set_progress_dialog: *const c_void,
    _set_properties: *const c_void,
    _set_owner_window: *const c_void,
    _apply_properties_to_item: *const c_void,
    _apply_properties_to_items: *const c_void,
    _rename_item: *const c_void,
    _rename_items: *const c_void,
    _move_item: *const c_void,
    _move_items: *const c_void,
    _copy_item: *const c_void,
    _copy_items: *const c_void,
    delete_item: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> HRESULT,
    _delete_items: *const c_void,
    _new_item: *const c_void,
    perform_operations: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    get_any_operations_aborted: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
}

#[repr(C)]
struct IFileOperationProgressSinkVtbl {
    base: IUnknownVtbl,
    start_operations: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    finish_operations: unsafe extern "system" fn(*mut c_void, HRESULT) -> HRESULT,
    pre_rename_item:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *const u16) -> HRESULT,
    post_rename_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *const u16,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    pre_move_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *mut c_void,
        *const u16,
    ) -> HRESULT,
    post_move_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *mut c_void,
        *const u16,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    pre_copy_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *mut c_void,
        *const u16,
    ) -> HRESULT,
    post_copy_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *mut c_void,
        *const u16,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    pre_delete_item: unsafe extern "system" fn(*mut c_void, u32, *mut c_void) -> HRESULT,
    post_delete_item:
        unsafe extern "system" fn(*mut c_void, u32, *mut c_void, HRESULT, *mut c_void) -> HRESULT,
    pre_new_item: unsafe extern "system" fn(*mut c_void, u32, *mut c_void, *const u16) -> HRESULT,
    post_new_item: unsafe extern "system" fn(
        *mut c_void,
        u32,
        *mut c_void,
        *const u16,
        *const u16,
        u32,
        HRESULT,
        *mut c_void,
    ) -> HRESULT,
    update_progress: unsafe extern "system" fn(*mut c_void, u32, u32) -> HRESULT,
    reset_timer: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    pause_timer: unsafe extern "system" fn(*mut c_void) -> HRESULT,
    resume_timer: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

#[repr(C)]
struct RecycleOnlyProgressSink {
    vtbl: *const IFileOperationProgressSinkVtbl,
    ref_count: AtomicU32,
    expected_drive_prefix_lower: String,
    pre_delete_called: bool,
    post_delete_called: bool,
    aborted_non_recycle: bool,
    saw_recycled_item: bool,
    verified_recycled_path: Option<PathBuf>,
    last_delete_hr: HRESULT,
}

unsafe extern "system" fn sink_query_interface(
    this: *mut c_void,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || riid.is_null() {
        return E_NOINTERFACE;
    }
    let iid = unsafe { &*riid };
    if guid_eq(iid, &IID_IUNKNOWN) || guid_eq(iid, &IID_IFILE_OPERATION_PROGRESS_SINK) {
        unsafe {
            *ppv = this;
            sink_add_ref(this);
        }
        S_OK
    } else {
        unsafe {
            *ppv = null_mut();
        }
        E_NOINTERFACE
    }
}

unsafe extern "system" fn sink_add_ref(this: *mut c_void) -> u32 {
    let sink = unsafe { &*(this as *const RecycleOnlyProgressSink) };
    sink.ref_count.fetch_add(1, Ordering::Relaxed) + 1
}

unsafe extern "system" fn sink_release(this: *mut c_void) -> u32 {
    let sink = unsafe { &*(this as *const RecycleOnlyProgressSink) };
    sink.ref_count
        .fetch_sub(1, Ordering::AcqRel)
        .saturating_sub(1)
}

unsafe extern "system" fn sink_noop_0(_this: *mut c_void) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_1(_this: *mut c_void, _a: HRESULT) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_2(_this: *mut c_void, _a: u32, _b: u32) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_rename(
    _this: *mut c_void,
    _f: u32,
    _i: *mut c_void,
    _n: *const u16,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_post_rename(
    _this: *mut c_void,
    _f: u32,
    _i: *mut c_void,
    _n: *const u16,
    _hr: HRESULT,
    _new_i: *mut c_void,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_move(
    _this: *mut c_void,
    _f: u32,
    _i: *mut c_void,
    _d: *mut c_void,
    _n: *const u16,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_post_move(
    _this: *mut c_void,
    _f: u32,
    _i: *mut c_void,
    _d: *mut c_void,
    _n: *const u16,
    _hr: HRESULT,
    _new_i: *mut c_void,
) -> HRESULT {
    S_OK
}
unsafe extern "system" fn sink_noop_post_new(
    _this: *mut c_void,
    _f: u32,
    _d: *mut c_void,
    _n: *const u16,
    _t: *const u16,
    _a: u32,
    _hr: HRESULT,
    _new_i: *mut c_void,
) -> HRESULT {
    S_OK
}

/// Verifies that a filesystem path returned by `IShellItem::GetDisplayName(SIGDN_FILESYSPATH)`
/// in `PostDeleteItem` is genuinely inside `$Recycle.Bin` on the expected drive.
fn is_verified_recycle_bin_destination_path(
    recycled_path: &Path,
    expected_drive_prefix_lower: &str,
) -> bool {
    let raw = recycled_path.to_string_lossy();
    let clean = raw
        .strip_prefix(r"\\?\")
        .unwrap_or(&raw)
        .replace('/', "\\")
        .to_ascii_lowercase();
    if expected_drive_prefix_lower.len() < 3 || !clean.starts_with(expected_drive_prefix_lower) {
        return false;
    }
    let after_drive = &clean[expected_drive_prefix_lower.len()..];
    // Recycled payload paths have the form `X:\$Recycle.Bin\<SID>\$Rxxxxxx...`
    if let Some(rest) = after_drive.strip_prefix("$recycle.bin\\") {
        let mut parts = rest.split('\\').filter(|s| !s.is_empty());
        let first = parts.next();
        let second = parts.next();
        first.is_some() && second.is_some()
    } else {
        false
    }
}

/// Strictly refuses any deletion where Windows Shell does not advertise
/// `TSF_DELETE_RECYCLE_IF_POSSIBLE` (`0x80`), guaranteeing zero silent permanent deletion fallback!
unsafe extern "system" fn sink_pre_delete_item(
    this: *mut c_void,
    dw_flags: u32,
    _psi_item: *mut c_void,
) -> HRESULT {
    let sink = unsafe { &mut *(this as *mut RecycleOnlyProgressSink) };
    sink.pre_delete_called = true;
    if (dw_flags & (TSF_DELETE_RECYCLE_IF_POSSIBLE as u32)) == 0 {
        sink.aborted_non_recycle = true;
        return COPYENGINE_E_RECYCLE_FORCE_NUKE;
    }
    S_OK
}

unsafe extern "system" fn sink_post_delete_item(
    this: *mut c_void,
    _dw_flags: u32,
    _psi_item: *mut c_void,
    hr_delete: HRESULT,
    psi_newly_created: *mut c_void,
) -> HRESULT {
    let sink = unsafe { &mut *(this as *mut RecycleOnlyProgressSink) };
    sink.post_delete_called = true;
    sink.last_delete_hr = hr_delete;
    if hr_delete >= 0 && !psi_newly_created.is_null() {
        let mut raw_name: *mut u16 = null_mut();
        // SAFETY: `psi_newly_created` is a valid `IShellItem` passed by `IFileOperation`;
        // slot 5 is `IShellItem::GetDisplayName`. Any allocated wide string is freed via `CoTaskMemFree`.
        let name_hr = unsafe {
            let item_vtbl = *(psi_newly_created as *const *const IShellItemVtbl);
            ((*item_vtbl).get_display_name)(psi_newly_created, SIGDN_FILESYSPATH, &mut raw_name)
        };
        if name_hr >= 0 && !raw_name.is_null() {
            let mut len = 0usize;
            while len < 32_768 && unsafe { *raw_name.add(len) } != 0 {
                len += 1;
            }
            let slice = unsafe { std::slice::from_raw_parts(raw_name, len) };
            let decoded = OsString::from_wide(slice);
            unsafe {
                CoTaskMemFree(raw_name.cast());
            }
            let recycled = PathBuf::from(decoded);
            if is_verified_recycle_bin_destination_path(
                &recycled,
                &sink.expected_drive_prefix_lower,
            ) && fs::symlink_metadata(&recycled).is_ok()
            {
                sink.saw_recycled_item = true;
                sink.verified_recycled_path = Some(recycled);
            }
        }
    }
    S_OK
}

static RECYCLE_SINK_VTBL: IFileOperationProgressSinkVtbl = IFileOperationProgressSinkVtbl {
    base: IUnknownVtbl {
        query_interface: sink_query_interface,
        add_ref: sink_add_ref,
        release: sink_release,
    },
    start_operations: sink_noop_0,
    finish_operations: sink_noop_1,
    pre_rename_item: sink_noop_rename,
    post_rename_item: sink_noop_post_rename,
    pre_move_item: sink_noop_move,
    post_move_item: sink_noop_post_move,
    pre_copy_item: sink_noop_move,
    post_copy_item: sink_noop_post_move,
    pre_delete_item: sink_pre_delete_item,
    post_delete_item: sink_post_delete_item,
    pre_new_item: sink_noop_rename,
    post_new_item: sink_noop_post_new,
    update_progress: sink_noop_2,
    reset_timer: sink_noop_0,
    pause_timer: sink_noop_0,
    resume_timer: sink_noop_0,
};

struct ComReleaseGuard(*mut c_void);

impl Drop for ComReleaseGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is a live COM interface pointer whose first word is an `IUnknownVtbl`.
            unsafe {
                let vtbl = *(self.0 as *const *const IUnknownVtbl);
                ((*vtbl).release)(self.0);
            }
        }
    }
}

fn describe_recycle_bin_hresult(hr: HRESULT, aborted_non_recycle: bool) -> String {
    if aborted_non_recycle || hr == COPYENGINE_E_RECYCLE_FORCE_NUKE {
        return "Windows Recycle Bin is disabled or unavailable on this drive, so GRAVITY left the item untouched instead of permanently deleting it. You can choose Delete permanently separately if you want to remove it without the Recycle Bin.".into();
    }
    if hr == COPYENGINE_E_RECYCLE_SIZE_TOO_BIG {
        return "Item exceeds the maximum Windows Recycle Bin size configured for this drive, so GRAVITY left it untouched. You can choose Delete permanently separately or adjust Recycle Bin size in Windows.".into();
    }
    if hr == COPYENGINE_E_RECYCLE_BIN_NOT_FOUND {
        return "Windows Recycle Bin is not available on this drive (for example, removable, subst, or non-Recycle-Bin storage), so GRAVITY left the item untouched. You can choose Delete permanently separately.".into();
    }
    if hr == COPYENGINE_E_RECYCLE_PATH_TOO_LONG {
        return "Path is too long for the Windows Recycle Bin, so GRAVITY left the item untouched. You can choose Delete permanently separately.".into();
    }
    if hr == COPYENGINE_E_RECYCLE_UNKNOWN_ERROR || hr == COPYENGINE_E_USER_CANCELLED {
        return "Windows could not move this item to the Recycle Bin, so GRAVITY left it untouched. You can choose Delete permanently separately.".into();
    }
    format!(
        "Windows Recycle Bin refused the item (HRESULT 0x{:08X}), so GRAVITY left it untouched.",
        hr as u32
    )
}

struct RegKeyGuard(HKEY);

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Valid HKEY opened with `RegOpenKeyExW`.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn read_reg_dword_readonly(root: HKEY, subkey: &str, value_name: &str) -> Option<u32> {
    let subkey_w = to_wide_null(OsStr::new(subkey));
    let mut hkey: HKEY = null_mut();
    // SAFETY: Read-only registry open with NUL-terminated UTF-16 subkey.
    let open_rc = unsafe { RegOpenKeyExW(root, subkey_w.as_ptr(), 0, KEY_READ, &mut hkey) };
    if open_rc != 0 || hkey.is_null() {
        return None;
    }
    let _guard = RegKeyGuard(hkey);
    let val_w = to_wide_null(OsStr::new(value_name));
    let mut reg_type: u32 = 0;
    let mut data: u32 = 0;
    let mut data_len: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: Queries a 4-byte REG_DWORD into `data`.
    let rc = unsafe {
        RegQueryValueExW(
            hkey,
            val_w.as_ptr(),
            null_mut(),
            &mut reg_type,
            (&mut data as *mut u32).cast::<u8>(),
            &mut data_len,
        )
    };
    if rc == 0 && reg_type == REG_DWORD && data_len == 4 {
        Some(data)
    } else {
        None
    }
}

/// Extracts lowercase `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` from `\\?\Volume{...}\`.
fn extract_volume_guid_braced(volume_guid_path: &str) -> Option<String> {
    let start = volume_guid_path.find('{')?;
    let end = volume_guid_path[start..].find('}')? + start;
    let guid = volume_guid_path[start..=end].to_ascii_lowercase();
    if guid.len() == 38 {
        Some(guid)
    } else {
        None
    }
}

/// Reads per-volume Recycle Bin settings (`NukeOnDelete`, `MaxCapacity` in MiB) from
/// `HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume\{<GUID>}`.
fn read_volume_bitbucket_settings(volume_guid_braced: &str) -> (Option<u32>, Option<u32>) {
    let base = r"Software\Microsoft\Windows\CurrentVersion\Explorer\BitBucket\Volume";
    let direct = format!(r"{base}\{volume_guid_braced}");
    let nuke = read_reg_dword_readonly(HKEY_CURRENT_USER, &direct, "NukeOnDelete");
    let cap = read_reg_dword_readonly(HKEY_CURRENT_USER, &direct, "MaxCapacity");
    if nuke.is_some() || cap.is_some() {
        return (nuke, cap);
    }

    // Fallback case-insensitive subkey match in case Windows stored uppercase hex GUIDs.
    let base_w = to_wide_null(OsStr::new(base));
    let mut hbase: HKEY = null_mut();
    let open_rc =
        unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, base_w.as_ptr(), 0, KEY_READ, &mut hbase) };
    if open_rc != 0 || hbase.is_null() {
        return (None, None);
    }
    let _guard = RegKeyGuard(hbase);
    let target_lower = volume_guid_braced.to_ascii_lowercase();
    for idx in 0..64u32 {
        let mut name_buf = [0u16; 128];
        let mut name_len: u32 = name_buf.len() as u32;
        let rc = unsafe {
            RegEnumKeyExW(
                hbase,
                idx,
                name_buf.as_mut_ptr(),
                &mut name_len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if rc != 0 {
            break;
        }
        let sub = OsString::from_wide(&name_buf[..name_len as usize])
            .to_string_lossy()
            .into_owned();
        if sub.to_ascii_lowercase() == target_lower {
            let full = format!(r"{base}\{sub}");
            return (
                read_reg_dword_readonly(HKEY_CURRENT_USER, &full, "NukeOnDelete"),
                read_reg_dword_readonly(HKEY_CURRENT_USER, &full, "MaxCapacity"),
            );
        }
    }
    (None, None)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecycleBinPreflightSnapshot {
    drive_type: u32,
    is_subst_drive: bool,
    path_utf16_len: usize,
    policy_no_recycle_files: bool,
    policy_nuke_on_delete: bool,
    volume_nuke_on_delete: Option<u32>,
    volume_max_capacity_mib: Option<u32>,
    sh_query_succeeded: bool,
    target_bytes: u64,
}

/// Pure, fail-closed pre-flight policy gate evaluated BEFORE invoking Windows `IFileOperation`.
/// Rejects drives, policies, or sizes where Windows would refuse recycling or risk permanent deletion.
fn evaluate_recycle_bin_preflight_policy(
    snap: &RecycleBinPreflightSnapshot,
) -> Result<(), CleanupFsError> {
    const DRIVE_FIXED: u32 = 3;
    const MAX_RECYCLE_PATH_UTF16: usize = 248;

    if snap.is_subst_drive {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Windows Recycle Bin is not available on virtual/subst drives, so GRAVITY left the item untouched. You can choose Delete permanently separately.".into(),
        ));
    }
    if snap.drive_type != DRIVE_FIXED {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Windows Recycle Bin is only supported on local fixed drives, so GRAVITY left the item untouched. You can choose Delete permanently separately.".into(),
        ));
    }
    if snap.path_utf16_len >= MAX_RECYCLE_PATH_UTF16 {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Path is too long for the Windows Recycle Bin, so GRAVITY left the item untouched. You can choose Delete permanently separately.".into(),
        ));
    }
    if snap.policy_no_recycle_files || snap.policy_nuke_on_delete {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Windows Explorer policy disables the Recycle Bin on this PC, so GRAVITY left the item untouched instead of permanently deleting it. You can choose Delete permanently separately.".into(),
        ));
    }
    if snap.volume_nuke_on_delete == Some(1) {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Windows Recycle Bin is configured to bypass the Recycle Bin on this drive ('Remove files immediately'), so GRAVITY left the item untouched. You can choose Delete permanently separately.".into(),
        ));
    }
    if let Some(max_mib) = snap.volume_max_capacity_mib {
        let max_bytes = u64::from(max_mib).saturating_mul(1024 * 1024);
        if max_mib == 0 || snap.target_bytes >= max_bytes {
            return Err(CleanupFsError::RecycleBinUnavailable(
                "Item exceeds the maximum Windows Recycle Bin capacity configured for this drive, so GRAVITY left it untouched instead of permanently deleting it. You can choose Delete permanently separately or increase Recycle Bin capacity in Windows.".into(),
            ));
        }
    }
    if !snap.sh_query_succeeded {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Windows Recycle Bin could not be verified as available on this drive, so GRAVITY left the item untouched. You can choose Delete permanently separately.".into(),
        ));
    }
    Ok(())
}

fn preflight_verify_recycle_bin_available(
    clean_path: &str,
    target_bytes: u64,
) -> Result<String, CleanupFsError> {
    let bytes = clean_path.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Windows Recycle Bin requires a local drive-letter path, so GRAVITY left the item untouched.".into(),
        ));
    }
    let drive_letter = (bytes[0] as char).to_ascii_uppercase();
    let drive_root = format!("{drive_letter}:\\");
    let drive_device = format!("{drive_letter}:");
    let drive_root_w = to_wide_null(OsStr::new(&drive_root));
    let drive_device_w = to_wide_null(OsStr::new(&drive_device));

    // SAFETY: `drive_root_w` is NUL-terminated `"X:\\\0"`.
    let drive_type = unsafe { GetDriveTypeW(drive_root_w.as_ptr()) };

    let mut dos_buf = [0u16; 1024];
    // SAFETY: Queries DOS device target for `"X:"` into `dos_buf`.
    let dos_len = unsafe {
        QueryDosDeviceW(
            drive_device_w.as_ptr(),
            dos_buf.as_mut_ptr(),
            dos_buf.len() as u32,
        )
    };
    let is_subst_drive = if dos_len > 0 {
        decode_wide_nul(&dos_buf)
            .to_string_lossy()
            .starts_with(r"\??\")
    } else {
        false
    };

    let explorer_policy_key = r"Software\Microsoft\Windows\CurrentVersion\Policies\Explorer";
    let policy_no_recycle_files =
        read_reg_dword_readonly(HKEY_CURRENT_USER, explorer_policy_key, "NoRecycleFiles")
            == Some(1)
            || read_reg_dword_readonly(HKEY_LOCAL_MACHINE, explorer_policy_key, "NoRecycleFiles")
                == Some(1);
    let policy_nuke_on_delete =
        read_reg_dword_readonly(HKEY_CURRENT_USER, explorer_policy_key, "NukeOnDelete") == Some(1)
            || read_reg_dword_readonly(HKEY_LOCAL_MACHINE, explorer_policy_key, "NukeOnDelete")
                == Some(1);

    let mut vol_guid_buf = [0u16; 128];
    let (volume_nuke_on_delete, volume_max_capacity_mib) = unsafe {
        if GetVolumeNameForVolumeMountPointW(
            drive_root_w.as_ptr(),
            vol_guid_buf.as_mut_ptr(),
            vol_guid_buf.len() as u32,
        ) != 0
        {
            let vol_str = decode_wide_nul(&vol_guid_buf)
                .to_string_lossy()
                .into_owned();
            if let Some(braced) = extract_volume_guid_braced(&vol_str) {
                read_volume_bitbucket_settings(&braced)
            } else {
                (None, None)
            }
        } else {
            (None, None)
        }
    };

    let mut rb_info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // SAFETY: `rb_info.cbSize` is initialized and `drive_root_w` is NUL-terminated.
    let sh_query_succeeded =
        unsafe { SHQueryRecycleBinW(drive_root_w.as_ptr(), &mut rb_info) >= 0 };

    let snap = RecycleBinPreflightSnapshot {
        drive_type,
        is_subst_drive,
        path_utf16_len: clean_path.encode_utf16().count(),
        policy_no_recycle_files,
        policy_nuke_on_delete,
        volume_nuke_on_delete,
        volume_max_capacity_mib,
        sh_query_succeeded,
        target_bytes,
    };
    evaluate_recycle_bin_preflight_policy(&snap)?;
    Ok(drive_root.to_ascii_lowercase())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RecycleOperationObservation {
    clean_path: String,
    pre_delete_called: bool,
    post_delete_called: bool,
    aborted_non_recycle: bool,
    effective_hr: HRESULT,
    any_aborted: bool,
    saw_recycled_item: bool,
    verified_recycled_path_exists_in_bin: bool,
    source_still_exists: bool,
}

/// Pure post-operation verification gate: Recycle Bin removal succeeds ONLY when Windows positively
/// confirmed both `PreDeleteItem` (with `TSF_DELETE_RECYCLE_IF_POSSIBLE`) and `PostDeleteItem`
/// returning a verified destination item physically present in `$Recycle.Bin`, AND the source path
/// is no longer present. Never reports unverified removal as Recycle Bin success!
fn verify_recycle_operation_outcome(
    obs: &RecycleOperationObservation,
) -> Result<(), CleanupFsError> {
    if obs.aborted_non_recycle
        || matches!(
            obs.effective_hr,
            COPYENGINE_E_RECYCLE_UNKNOWN_ERROR
                | COPYENGINE_E_RECYCLE_FORCE_NUKE
                | COPYENGINE_E_RECYCLE_SIZE_TOO_BIG
                | COPYENGINE_E_RECYCLE_PATH_TOO_LONG
                | COPYENGINE_E_RECYCLE_BIN_NOT_FOUND
        )
    {
        return Err(CleanupFsError::RecycleBinUnavailable(
            describe_recycle_bin_hresult(obs.effective_hr, obs.aborted_non_recycle),
        ));
    }

    if obs.effective_hr < 0 || obs.any_aborted {
        let u_hr = obs.effective_hr as u32;
        if u_hr == 0x8007_0005 {
            return Err(CleanupFsError::AccessDenied(obs.clean_path.clone()));
        }
        if u_hr == 0x8007_0020 || u_hr == 0x8007_0021 {
            return Err(CleanupFsError::InUse(obs.clean_path.clone()));
        }
        return Err(CleanupFsError::RecycleBinUnavailable(
            describe_recycle_bin_hresult(obs.effective_hr, obs.aborted_non_recycle),
        ));
    }

    let positively_verified_in_bin = obs.pre_delete_called
        && obs.post_delete_called
        && obs.saw_recycled_item
        && obs.verified_recycled_path_exists_in_bin;

    if !positively_verified_in_bin {
        if obs.source_still_exists {
            return Err(CleanupFsError::RecycleBinUnavailable(
                "Windows did not move this item into the Recycle Bin; item remains untouched."
                    .into(),
            ));
        }
        // Fail closed: NEVER report `Ok(())` when the source vanished without positive `$Recycle.Bin` proof!
        return Err(CleanupFsError::Io(
            "Recycle Bin move could not be verified: Windows did not return a confirmed item inside $Recycle.Bin."
                .into(),
        ));
    }

    if obs.source_still_exists {
        return Err(CleanupFsError::RecycleBinUnavailable(
            "Item is still present at its original path after Recycle Bin request; GRAVITY did not mark it recycled."
                .into(),
        ));
    }

    Ok(())
}

fn recycle_via_windows_ifileoperation(
    canonical_path: &Path,
    target_bytes: u64,
) -> Result<(), CleanupFsError> {
    let raw = canonical_path.to_string_lossy();
    let clean = raw
        .strip_prefix(r"\\?\")
        .unwrap_or(&raw)
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_string();
    if clean.is_empty() || clean.chars().any(char::is_control) {
        return Err(CleanupFsError::ProtectedOrUnsafe(
            "Invalid local path for Windows Recycle Bin.".into(),
        ));
    }

    // 1. Pre-flight Recycle Bin availability, policy (`NoRecycleFiles` / `NukeOnDelete`),
    //    `subst`/drive-type, path length, `MaxCapacity`, and `SHQueryRecycleBinW` verification.
    let expected_drive_prefix_lower = preflight_verify_recycle_bin_available(&clean, target_bytes)?;

    // SAFETY: STA COM initialization paired with `CoUninitialize`; all COM pointers are released via
    // `ComReleaseGuard` before `CoUninitialize`, and `sink` stays pinned on the stack while advised.
    unsafe {
        let init_hr = CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let should_uninit = init_hr == 0 || init_hr == 1;

        let result = (|| -> Result<(), CleanupFsError> {
            let mut file_op_ptr: *mut c_void = null_mut();
            let create_hr = CoCreateInstance(
                &CLSID_FILE_OPERATION,
                null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_IFILE_OPERATION,
                &mut file_op_ptr,
            );
            if create_hr < 0 || file_op_ptr.is_null() {
                return Err(CleanupFsError::RecycleBinUnavailable(format!(
                    "Windows Shell File Operation service is unavailable (HRESULT 0x{:08X}).",
                    create_hr as u32
                )));
            }
            let _op_guard = ComReleaseGuard(file_op_ptr);
            let op_vtbl = *(file_op_ptr as *const *const IFileOperationVtbl);

            let path_w = to_wide_null(OsStr::new(&clean));
            let mut item_ptr: *mut c_void = null_mut();
            let item_hr = SHCreateItemFromParsingName(
                path_w.as_ptr(),
                null_mut(),
                &IID_ISHELL_ITEM,
                &mut item_ptr,
            );
            if item_hr < 0 || item_ptr.is_null() {
                return Err(CleanupFsError::RecycleBinUnavailable(format!(
                    "Windows Shell could not resolve '{}' for the Recycle Bin (HRESULT 0x{:08X}).",
                    clean, item_hr as u32
                )));
            }
            let _item_guard = ComReleaseGuard(item_ptr);

            // Include `FOF_WANTNUKEWARNING` alongside `FOFX_RECYCLEONDELETE` + `FOF_ALLOWUNDO`
            // so `FOF_NOCONFIRMATION` can NEVER silently auto-confirm a permanent deletion fallback
            // if Windows Shell ever attempts one despite pre-flight checks and `PreDeleteItem`.
            let flags = FOFX_RECYCLEONDELETE
                | FOF_ALLOWUNDO
                | FOF_SILENT
                | FOF_NOERRORUI
                | FOF_NOCONFIRMATION
                | FOF_WANTNUKEWARNING
                | FOF_NORECURSEREPARSE
                | FOFX_EARLYFAILURE
                | FOFX_ADDUNDORECORD;
            let flags_hr = ((*op_vtbl).set_operation_flags)(file_op_ptr, flags);
            if flags_hr < 0 {
                return Err(CleanupFsError::RecycleBinUnavailable(format!(
                    "Could not configure Windows Recycle Bin flags (HRESULT 0x{:08X}).",
                    flags_hr as u32
                )));
            }

            let mut sink = RecycleOnlyProgressSink {
                vtbl: &RECYCLE_SINK_VTBL,
                ref_count: AtomicU32::new(1),
                expected_drive_prefix_lower,
                pre_delete_called: false,
                post_delete_called: false,
                aborted_non_recycle: false,
                saw_recycled_item: false,
                verified_recycled_path: None,
                last_delete_hr: S_OK,
            };
            let sink_ptr = (&mut sink as *mut RecycleOnlyProgressSink).cast::<c_void>();
            let mut cookie: u32 = 0;
            let advise_hr = ((*op_vtbl).advise)(file_op_ptr, sink_ptr, &mut cookie);
            if advise_hr < 0 {
                return Err(CleanupFsError::RecycleBinUnavailable(format!(
                    "Could not attach Recycle Bin safety monitor (HRESULT 0x{:08X}).",
                    advise_hr as u32
                )));
            }

            let queue_hr = ((*op_vtbl).delete_item)(file_op_ptr, item_ptr, null_mut());
            let perf_hr = if queue_hr >= 0 {
                ((*op_vtbl).perform_operations)(file_op_ptr)
            } else {
                queue_hr
            };
            let mut any_aborted: i32 = 0;
            let _ = ((*op_vtbl).get_any_operations_aborted)(file_op_ptr, &mut any_aborted);
            let _ = ((*op_vtbl).unadvise)(file_op_ptr, cookie);

            let effective_hr = if sink.last_delete_hr < 0 {
                sink.last_delete_hr
            } else {
                perf_hr
            };

            let verified_recycled_path_exists_in_bin = sink
                .verified_recycled_path
                .as_deref()
                .is_some_and(|p| fs::symlink_metadata(p).is_ok());

            let obs = RecycleOperationObservation {
                clean_path: clean.clone(),
                pre_delete_called: sink.pre_delete_called,
                post_delete_called: sink.post_delete_called,
                aborted_non_recycle: sink.aborted_non_recycle,
                effective_hr,
                any_aborted: any_aborted != 0,
                saw_recycled_item: sink.saw_recycled_item,
                verified_recycled_path_exists_in_bin,
                source_still_exists: Path::new(&clean).exists(),
            };
            verify_recycle_operation_outcome(&obs)
        })();

        if should_uninit {
            CoUninitialize();
        }
        result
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

    #[test]
    fn concurrent_exclusive_probes_do_not_self_collide_while_open_file_stays_in_use() {
        use std::sync::atomic::AtomicUsize;
        use std::sync::Arc;

        let dir = tempfile::tempdir().expect("tempdir");
        let target = Arc::new(dir.path().join("probe_race_target.bin"));
        fs::write(&*target, b"gravity-probe-test-bytes").expect("write target");

        let false_in_use = Arc::new(AtomicUsize::new(0));
        let mut handles = Vec::new();
        for _ in 0..8 {
            let path = Arc::clone(&target);
            let counter = Arc::clone(&false_in_use);
            handles.push(std::thread::spawn(move || {
                let fs_ops = WindowsCleanupFs::default();
                for _ in 0..40 {
                    let probe = fs_ops.probe_entry(&path, 4096, true).expect("probe");
                    assert!(probe.exists);
                    if probe.is_in_use {
                        counter.fetch_add(1, Ordering::Relaxed);
                    }
                }
            }));
        }
        for h in handles {
            h.join().expect("thread join");
        }
        assert_eq!(
            false_in_use.load(Ordering::Relaxed),
            0,
            "concurrent in-process exclusive probes must not report each other as in use"
        );

        // A file genuinely held open (even with shared read) MUST still be reported as in use.
        let held = fs::File::open(&*target).expect("open read handle");
        let fs_ops = WindowsCleanupFs::default();
        let locked_probe = fs_ops.probe_entry(&target, 4096, true).expect("probe open");
        assert!(
            locked_probe.is_in_use,
            "genuinely open file must still be flagged as in use"
        );
        drop(held);
    }

    #[test]
    fn recycle_bin_preflight_and_post_verification_never_allow_silent_permanent_delete() {
        let base_ok = RecycleBinPreflightSnapshot {
            drive_type: 3, // DRIVE_FIXED
            is_subst_drive: false,
            path_utf16_len: 42,
            policy_no_recycle_files: false,
            policy_nuke_on_delete: false,
            volume_nuke_on_delete: Some(0),
            volume_max_capacity_mib: Some(4096),
            sh_query_succeeded: true,
            target_bytes: 16 * 1024 * 1024,
        };
        assert!(evaluate_recycle_bin_preflight_policy(&base_ok).is_ok());

        // 1. Pre-flight rejects subst, non-fixed, policy disable, per-volume NukeOnDelete,
        //    MaxCapacity overflow, long paths, and failed SHQueryRecycleBin BEFORE IFileOperation!
        let mut s = base_ok.clone();
        s.is_subst_drive = true;
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.drive_type = 2; // DRIVE_REMOVABLE
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.policy_no_recycle_files = true;
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.policy_nuke_on_delete = true;
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.volume_nuke_on_delete = Some(1);
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.volume_max_capacity_mib = Some(10);
        s.target_bytes = 10 * 1024 * 1024;
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.path_utf16_len = 250;
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        let mut s = base_ok.clone();
        s.sh_query_succeeded = false;
        assert!(matches!(
            evaluate_recycle_bin_preflight_policy(&s),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        // 2. Destination path validation strictly requires `<drive>:\$Recycle.Bin\<sid>\<entry>`
        assert!(is_verified_recycle_bin_destination_path(
            Path::new(r"C:\$Recycle.Bin\S-1-5-21-1000-2000-3000-1001\$R123456.bin"),
            r"c:\"
        ));
        assert!(!is_verified_recycle_bin_destination_path(
            Path::new(r"D:\$Recycle.Bin\S-1-5-21-1000-2000-3000-1001\$R123456.bin"),
            r"c:\"
        ));
        assert!(!is_verified_recycle_bin_destination_path(
            Path::new(r"C:\Temp\not_recycle_bin.bin"),
            r"c:\"
        ));
        assert!(!is_verified_recycle_bin_destination_path(
            Path::new(r"C:\$Recycle.Bin\S-1-5-21-1000-2000-3000-1001"),
            r"c:\"
        ));

        // 3. Post-operation verification requires positive proof of arrival in `$Recycle.Bin`
        //    AND disappearance from source; an unverified disappearance NEVER returns `Ok(())`!
        let verified_ok = RecycleOperationObservation {
            clean_path: r"C:\Users\Alex\Downloads\sample.bin".into(),
            pre_delete_called: true,
            post_delete_called: true,
            aborted_non_recycle: false,
            effective_hr: S_OK,
            any_aborted: false,
            saw_recycled_item: true,
            verified_recycled_path_exists_in_bin: true,
            source_still_exists: false,
        };
        assert!(verify_recycle_operation_outcome(&verified_ok).is_ok());

        // Regression for previous `&& source.exists()` bug: if source vanished WITHOUT a
        // verified `$Recycle.Bin` item, we MUST return an error and NEVER report Recycle Bin success!
        let mut unverified_vanished = verified_ok.clone();
        unverified_vanished.saw_recycled_item = false;
        unverified_vanished.verified_recycled_path_exists_in_bin = false;
        unverified_vanished.source_still_exists = false;
        assert!(matches!(
            verify_recycle_operation_outcome(&unverified_vanished),
            Err(CleanupFsError::Io(_))
        ));

        // If source still exists without Recycle Bin item -> RecycleBinUnavailable
        let mut untouched = verified_ok.clone();
        untouched.saw_recycled_item = false;
        untouched.verified_recycled_path_exists_in_bin = false;
        untouched.source_still_exists = true;
        assert!(matches!(
            verify_recycle_operation_outcome(&untouched),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        // If `PreDeleteItem` aborted non-recycle -> RecycleBinUnavailable
        let mut aborted = verified_ok.clone();
        aborted.aborted_non_recycle = true;
        assert!(matches!(
            verify_recycle_operation_outcome(&aborted),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        // If recycled item does not exist on disk in `$Recycle.Bin` -> fail closed
        let mut missing_bin_item = verified_ok.clone();
        missing_bin_item.verified_recycled_path_exists_in_bin = false;
        assert!(verify_recycle_operation_outcome(&missing_bin_item).is_err());

        // If source still exists despite sink callback -> fail closed
        let mut still_present = verified_ok.clone();
        still_present.source_still_exists = true;
        assert!(matches!(
            verify_recycle_operation_outcome(&still_present),
            Err(CleanupFsError::RecycleBinUnavailable(_))
        ));

        // If PreDeleteItem or PostDeleteItem never fired -> fail closed
        let mut no_callbacks = verified_ok.clone();
        no_callbacks.pre_delete_called = false;
        assert!(verify_recycle_operation_outcome(&no_callbacks).is_err());
    }
}
