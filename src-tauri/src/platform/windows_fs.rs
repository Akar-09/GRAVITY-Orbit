use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use windows_sys::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_ACCESS_DENIED, ERROR_BAD_NETPATH, ERROR_DEVICE_NOT_CONNECTED,
    ERROR_DEV_NOT_EXIST, ERROR_DRIVE_LOCKED, ERROR_FILE_NOT_FOUND, ERROR_IO_DEVICE,
    ERROR_LOCK_VIOLATION, ERROR_MEDIA_CHANGED, ERROR_NOT_READY, ERROR_NO_MORE_FILES,
    ERROR_NO_SUCH_DEVICE, ERROR_PATH_NOT_FOUND, ERROR_PRIVILEGE_NOT_HELD, ERROR_SHARING_VIOLATION,
    HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    FindClose, FindExInfoBasic, FindExSearchNameMatch, FindFirstFileExW, FindNextFileW,
    GetCompressedFileSizeW, GetDiskFreeSpaceW, GetVolumeNameForVolumeMountPointW,
    FIND_FIRST_EX_LARGE_FETCH, WIN32_FIND_DATAW,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};

use crate::domain::drive::normalize_volume_guid;
use crate::domain::scan::SkipReason;
use crate::platform::fs_reader::{
    DirReadError, FileAllocError, FileSizingStrategy, FsEntryReader, RawDirEntry, ScannedNodeKind,
};

const FILE_ATTR_DIRECTORY: u32 = 0x0000_0010;
const FILE_ATTR_SPARSE_FILE: u32 = 0x0000_0200;
const FILE_ATTR_REPARSE_POINT: u32 = 0x0000_0400;
const FILE_ATTR_COMPRESSED: u32 = 0x0000_0800;
const FILE_ATTR_OFFLINE: u32 = 0x0000_1000;
const FILE_ATTR_RECALL_ON_OPEN: u32 = 0x0004_0000;
const FILE_ATTR_UNPINNED: u32 = 0x0010_0000;
const FILE_ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x0040_0000;

const SPECIAL_ALLOC_ATTR_MASK: u32 = FILE_ATTR_SPARSE_FILE
    | FILE_ATTR_COMPRESSED
    | FILE_ATTR_OFFLINE
    | FILE_ATTR_UNPINNED
    | FILE_ATTR_RECALL_ON_DATA_ACCESS
    | FILE_ATTR_REPARSE_POINT;

// Win32 reparse tag constants & masks (`winnt.h`)
const REPARSE_TAG_NAME_SURROGATE_BIT: u32 = 0x2000_0000;
const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
const IO_REPARSE_TAG_SYMLINK: u32 = 0xA000_000C;
const IO_REPARSE_TAG_APPEXECLINK: u32 = 0x8000_001B;
const IO_REPARSE_TAG_CLOUD_BASE: u32 = 0x9000_001A;
const IO_REPARSE_TAG_CLOUD_MASK: u32 = !0x0000_F000;

const WIN32_INVALID_FILE_SIZE: u32 = 0xFFFF_FFFF;
const WIN32_ERROR_DEVICE_NOT_AVAILABLE: u32 = 4319;
const FVE_E_LOCKED_VOLUME_UNSIGNED: u32 = 0x8031_0000;

struct ThreadErrorModeGuard {
    previous_mode: THREAD_ERROR_MODE,
    restorable: bool,
}

impl ThreadErrorModeGuard {
    fn suppress_critical_dialogs() -> Self {
        let mut previous_mode: THREAD_ERROR_MODE = 0;
        // SAFETY: Modifies only the calling worker thread's critical-error dialog flag.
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
            // SAFETY: Restores the calling thread's saved error mode.
            unsafe {
                let _ = SetThreadErrorMode(self.previous_mode, std::ptr::null_mut());
            }
        }
    }
}

struct FindHandleGuard(HANDLE);

impl Drop for FindHandleGuard {
    fn drop(&mut self) {
        if self.0 != INVALID_HANDLE_VALUE && !self.0.is_null() {
            // SAFETY: `self.0` is a valid search handle returned by `FindFirstFileExW`.
            unsafe {
                let _ = FindClose(self.0);
            }
        }
    }
}

/// Encodes `path` as a lossless WTF-16 extended-length Win32 path (`\\?\X:\...`),
/// preserving unpaired UTF-16 surrogates and supporting paths > 260 `WCHAR`s.
pub fn to_extended_wide_path(path: &Path, append_wildcard: bool) -> Vec<u16> {
    let raw: Vec<u16> = path.as_os_str().encode_wide().collect();
    let slash = u16::from(b'\\');
    let qmark = u16::from(b'?');
    let dot = u16::from(b'.');

    let already_extended = raw.len() >= 4
        && raw[0] == slash
        && raw[1] == slash
        && (raw[2] == qmark || raw[2] == dot)
        && raw[3] == slash;

    let is_unc = !already_extended && raw.len() >= 2 && raw[0] == slash && raw[1] == slash;

    let mut out = Vec::with_capacity(raw.len() + 12);
    if already_extended {
        out.extend_from_slice(&raw);
    } else if is_unc {
        out.extend(OsStr::new(r"\\?\UNC\").encode_wide());
        out.extend_from_slice(&raw[2..]);
    } else {
        out.extend(OsStr::new(r"\\?\").encode_wide());
        out.extend_from_slice(&raw);
    }

    if append_wildcard {
        if out.last().copied() != Some(slash) {
            out.push(slash);
        }
        out.push(u16::from(b'*'));
    }

    out.push(0);
    out
}

fn to_wide_null_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn decode_os_filename(buf: &[u16]) -> OsString {
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    OsString::from_wide(&buf[..len])
}

fn is_dot_or_dotdot(slice: &[u16]) -> bool {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    let dot = u16::from(b'.');
    len == 0 || (len == 1 && slice[0] == dot) || (len == 2 && slice[0] == dot && slice[1] == dot)
}

pub const fn is_name_surrogate_reparse_tag(tag: u32) -> bool {
    (tag & REPARSE_TAG_NAME_SURROGATE_BIT) != 0
}

pub const fn is_cloud_container_reparse_tag(tag: u32) -> bool {
    (tag & IO_REPARSE_TAG_CLOUD_MASK) == IO_REPARSE_TAG_CLOUD_BASE
}

pub const fn is_disconnect_win32_error(code: u32) -> bool {
    matches!(
        code,
        ERROR_NOT_READY
            | ERROR_MEDIA_CHANGED
            | WIN32_ERROR_DEVICE_NOT_AVAILABLE
            | ERROR_DEVICE_NOT_CONNECTED
            | ERROR_DEV_NOT_EXIST
            | ERROR_NO_SUCH_DEVICE
            | ERROR_IO_DEVICE
            | ERROR_BAD_NETPATH
            | ERROR_DRIVE_LOCKED
            | FVE_E_LOCKED_VOLUME_UNSIGNED
    )
}

pub fn classify_find_entry(
    name: OsString,
    attrs: u32,
    reparse_tag: u32,
    size_high: u32,
    size_low: u32,
) -> RawDirEntry {
    let is_dir = (attrs & FILE_ATTR_DIRECTORY) != 0;
    let is_reparse = (attrs & FILE_ATTR_REPARSE_POINT) != 0;

    if is_dir {
        if is_reparse {
            // Name-surrogate reparse directories (NTFS junctions, mounted volumes, directory symlinks,
            // WSL/container links) redirect the namespace and are NEVER traversed.
            if is_name_surrogate_reparse_tag(reparse_tag) {
                let reason = match reparse_tag {
                    IO_REPARSE_TAG_MOUNT_POINT => SkipReason::JunctionOrMountPoint,
                    IO_REPARSE_TAG_SYMLINK => SkipReason::Symlink,
                    _ => SkipReason::OtherReparse,
                };
                return RawDirEntry {
                    name,
                    kind: ScannedNodeKind::SkippedReparse {
                        reason,
                        is_directory: true,
                    },
                };
            }

            // Windows Cloud Files directories (`IO_REPARSE_TAG_CLOUD*`, e.g., OneDrive, Desktop/Documents
            // Known Folder Backup) are real local directory containers, NOT namespace links. Traverse them
            // unless marked offline / recall-on-open so locally stored user files are accurately measured.
            if is_cloud_container_reparse_tag(reparse_tag)
                && (attrs & (FILE_ATTR_OFFLINE | FILE_ATTR_RECALL_ON_OPEN)) == 0
            {
                return RawDirEntry {
                    name,
                    kind: ScannedNodeKind::Directory,
                };
            }

            return RawDirEntry {
                name,
                kind: ScannedNodeKind::SkippedReparse {
                    reason: SkipReason::OtherReparse,
                    is_directory: true,
                },
            };
        }

        return RawDirEntry {
            name,
            kind: ScannedNodeKind::Directory,
        };
    }

    // Skip all name-surrogate file reparse points (file symlinks, WSL symlinks, WCI links)
    // and Windows Store AppExecLink 0-byte stubs so targets are never double-counted.
    if is_reparse {
        if reparse_tag == IO_REPARSE_TAG_SYMLINK {
            return RawDirEntry {
                name,
                kind: ScannedNodeKind::SkippedReparse {
                    reason: SkipReason::Symlink,
                    is_directory: false,
                },
            };
        }
        if is_name_surrogate_reparse_tag(reparse_tag) || reparse_tag == IO_REPARSE_TAG_APPEXECLINK {
            return RawDirEntry {
                name,
                kind: ScannedNodeKind::SkippedReparse {
                    reason: SkipReason::OtherReparse,
                    is_directory: false,
                },
            };
        }
    }

    let logical_bytes = (u64::from(size_high) << 32) | u64::from(size_low);

    // HSM stubs marked FILE_ATTRIBUTE_RECALL_ON_OPEN can recall on handle open; never open them.
    let sizing = if (attrs & FILE_ATTR_RECALL_ON_OPEN) != 0 {
        FileSizingStrategy::ZeroLocalRecallOnOpen
    } else if (attrs & SPECIAL_ALLOC_ATTR_MASK) != 0 {
        FileSizingStrategy::ProbeCompressedSize
    } else {
        FileSizingStrategy::ClusterAligned
    };

    RawDirEntry {
        name,
        kind: ScannedNodeKind::RegularFile {
            logical_bytes,
            sizing,
        },
    }
}

#[derive(Debug, Default)]
pub struct WindowsFsEntryReader;

impl WindowsFsEntryReader {
    pub fn new() -> Self {
        Self
    }
}

impl FsEntryReader for WindowsFsEntryReader {
    fn query_cluster_bytes(&self, mount_root: &Path) -> u64 {
        let _guard = ThreadErrorModeGuard::suppress_critical_dialogs();
        let mut root_os = mount_root.as_os_str().to_os_string();
        if !mount_root.to_string_lossy().ends_with('\\') {
            root_os.push(r"\");
        }
        let wide = to_wide_null_os(&root_os);

        let mut sectors_per_cluster: u32 = 0;
        let mut bytes_per_sector: u32 = 0;
        let mut free_clusters: u32 = 0;
        let mut total_clusters: u32 = 0;

        // SAFETY: `wide` is a NUL-terminated root path and all four output pointers are valid stack `u32`s.
        let ok = unsafe {
            GetDiskFreeSpaceW(
                wide.as_ptr(),
                &mut sectors_per_cluster,
                &mut bytes_per_sector,
                &mut free_clusters,
                &mut total_clusters,
            )
        };

        if ok != 0 {
            let cluster =
                u64::from(sectors_per_cluster).saturating_mul(u64::from(bytes_per_sector));
            if cluster > 0 {
                return cluster;
            }
        }
        4096
    }

    fn verify_volume_mounted(&self, mount_root: &Path, expected_volume_id: &str) -> bool {
        let _guard = ThreadErrorModeGuard::suppress_critical_dialogs();
        let mut root_os = mount_root.as_os_str().to_os_string();
        if !mount_root.to_string_lossy().ends_with('\\') {
            root_os.push(r"\");
        }
        let wide = to_wide_null_os(&root_os);

        if expected_volume_id.starts_with("vol:{") {
            let mut guid_buf = [0u16; 64];
            // SAFETY: `wide` is NUL-terminated UTF-16 and `guid_buf` is a writable 64-`u16` stack array.
            let ok = unsafe {
                GetVolumeNameForVolumeMountPointW(
                    wide.as_ptr(),
                    guid_buf.as_mut_ptr(),
                    guid_buf.len() as u32,
                )
            };
            if ok == 0 {
                return false;
            }
            let raw = decode_os_filename(&guid_buf).to_string_lossy().into_owned();
            return normalize_volume_guid(&raw).as_deref() == Some(expected_volume_id);
        }

        mount_root.exists()
    }

    fn read_directory(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
    ) -> Result<(), DirReadError> {
        let _guard = ThreadErrorModeGuard::suppress_critical_dialogs();
        let pattern = to_extended_wide_path(dir, true);

        // SAFETY: Zeroed `WIN32_FIND_DATAW` is valid plain-old-data for Win32 output population.
        let mut find_data: WIN32_FIND_DATAW = unsafe { std::mem::zeroed() };

        // SAFETY: `pattern` is NUL-terminated UTF-16 (`"\\?\X:\...\*\0"`), `find_data` is writable,
        // and `lpSearchFilter` is null as required for `FindExSearchNameMatch`.
        let handle = unsafe {
            FindFirstFileExW(
                pattern.as_ptr(),
                FindExInfoBasic,
                (&mut find_data as *mut WIN32_FIND_DATAW).cast(),
                FindExSearchNameMatch,
                std::ptr::null(),
                FIND_FIRST_EX_LARGE_FETCH,
            )
        };

        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            // SAFETY: Reads calling thread's Win32 error immediately after `FindFirstFileExW` failed.
            let err = unsafe { GetLastError() };
            return match err {
                ERROR_FILE_NOT_FOUND | ERROR_NO_MORE_FILES => Ok(()),
                ERROR_PATH_NOT_FOUND => Err(DirReadError::Vanished),
                ERROR_ACCESS_DENIED
                | ERROR_PRIVILEGE_NOT_HELD
                | ERROR_SHARING_VIOLATION
                | ERROR_LOCK_VIOLATION => {
                    Err(DirReadError::AccessDenied(format!("Win32 error {err}")))
                }
                code if is_disconnect_win32_error(code) => Err(DirReadError::VolumeDisconnected(
                    format!("Win32 error {code}"),
                )),
                code => Err(DirReadError::IoError(format!("Win32 error {code}"))),
            };
        }

        let _find_guard = FindHandleGuard(handle);

        loop {
            if !is_dot_or_dotdot(&find_data.cFileName) {
                let name = decode_os_filename(&find_data.cFileName);
                let entry = classify_find_entry(
                    name,
                    find_data.dwFileAttributes,
                    find_data.dwReserved0,
                    find_data.nFileSizeHigh,
                    find_data.nFileSizeLow,
                );
                if !on_entry(entry) {
                    return Ok(());
                }
            }

            // SAFETY: `handle` is an open search handle guarded by `_find_guard`, and `find_data` is writable.
            let has_next = unsafe { FindNextFileW(handle, &mut find_data) };
            if has_next == 0 {
                // SAFETY: Reads calling thread's Win32 error immediately after `FindNextFileW` returned 0.
                let err = unsafe { GetLastError() };
                return if err == ERROR_NO_MORE_FILES {
                    Ok(())
                } else if is_disconnect_win32_error(err) {
                    Err(DirReadError::VolumeDisconnected(format!(
                        "Win32 error {err}"
                    )))
                } else {
                    Err(DirReadError::IoError(format!("Win32 error {err}")))
                };
            }
        }
    }

    fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError> {
        let _guard = ThreadErrorModeGuard::suppress_critical_dialogs();
        let wide = to_extended_wide_path(file_path, false);
        let mut high: u32 = 0;

        // SAFETY: Clears thread last-error so `low == 0xFFFF_FFFF` on a legitimate `4 GiB - 1` file
        // is distinguished from an actual `GetCompressedFileSizeW` failure (`GetLastError() != 0`).
        let (low, err) = unsafe {
            SetLastError(0);
            let low = GetCompressedFileSizeW(wide.as_ptr(), &mut high);
            let err = if low == WIN32_INVALID_FILE_SIZE {
                GetLastError()
            } else {
                0
            };
            (low, err)
        };

        if low == WIN32_INVALID_FILE_SIZE && err != 0 {
            return match err {
                ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Err(FileAllocError::Vanished),
                ERROR_ACCESS_DENIED
                | ERROR_PRIVILEGE_NOT_HELD
                | ERROR_SHARING_VIOLATION
                | ERROR_LOCK_VIOLATION => Err(FileAllocError::AccessDenied),
                code if is_disconnect_win32_error(code) => Err(FileAllocError::VolumeDisconnected),
                _ => Err(FileAllocError::IoError),
            };
        }

        Ok((u64::from(high) << 32) | u64::from(low))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_junctions_cloud_dirs_symlinks_and_recall_files_accurately() {
        let junction = classify_find_entry(
            OsString::from("Documents and Settings"),
            FILE_ATTR_DIRECTORY | FILE_ATTR_REPARSE_POINT,
            IO_REPARSE_TAG_MOUNT_POINT,
            0,
            0,
        );
        assert_eq!(
            junction.kind,
            ScannedNodeKind::SkippedReparse {
                reason: SkipReason::JunctionOrMountPoint,
                is_directory: true,
            }
        );

        // OneDrive synced directory (`0x9000_001A`) is a non-surrogate local container and MUST be traversed!
        let onedrive_dir = classify_find_entry(
            OsString::from("OneDrive"),
            FILE_ATTR_DIRECTORY | FILE_ATTR_REPARSE_POINT,
            0x9000_101A,
            0,
            0,
        );
        assert_eq!(onedrive_dir.kind, ScannedNodeKind::Directory);

        // WSL symlink file (`0xA000_001D` has name-surrogate bit `0x2000_0000`) must be skipped!
        let wsl_symlink_file = classify_find_entry(
            OsString::from("wsl_link"),
            FILE_ATTR_REPARSE_POINT,
            0xA000_001D,
            0,
            4096,
        );
        assert_eq!(
            wsl_symlink_file.kind,
            ScannedNodeKind::SkippedReparse {
                reason: SkipReason::OtherReparse,
                is_directory: false,
            }
        );

        // OneDrive cloud placeholder file (`0x9000_001A` + `RECALL_ON_DATA_ACCESS`) probes GetCompressedFileSizeW
        let cloud_file = classify_find_entry(
            OsString::from("Video.mp4"),
            FILE_ATTR_REPARSE_POINT | FILE_ATTR_RECALL_ON_DATA_ACCESS,
            0x9000_001A,
            0,
            500_000_000,
        );
        assert_eq!(
            cloud_file.kind,
            ScannedNodeKind::RegularFile {
                logical_bytes: 500_000_000,
                sizing: FileSizingStrategy::ProbeCompressedSize,
            }
        );

        // HSM recall-on-open stub (`FILE_ATTR_RECALL_ON_OPEN`) must NOT open a handle
        let hsm_stub = classify_find_entry(
            OsString::from("archived.bak"),
            FILE_ATTR_RECALL_ON_OPEN,
            0,
            0,
            900_000,
        );
        assert_eq!(
            hsm_stub.kind,
            ScannedNodeKind::RegularFile {
                logical_bytes: 900_000,
                sizing: FileSizingStrategy::ZeroLocalRecallOnOpen,
            }
        );
    }

    #[test]
    fn encodes_extended_wide_paths_losslessly_including_unpaired_surrogates() {
        let surrogate_name = OsString::from_wide(&[0x0043, 0x003A, 0x005C, 0xD800, 0x0061]);
        let p = Path::new(&surrogate_name);
        let encoded = to_extended_wide_path(p, false);
        assert!(encoded.contains(&0xD800));
        assert_eq!(encoded.last(), Some(&0));
    }
}
