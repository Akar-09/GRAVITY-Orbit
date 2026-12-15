use std::sync::OnceLock;

use chrono::{SecondsFormat, Utc};
use windows_sys::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_ACCESS_DENIED, ERROR_BAD_NETPATH, ERROR_DEVICE_NOT_CONNECTED,
    ERROR_DEV_NOT_EXIST, ERROR_DRIVE_LOCKED, ERROR_MEDIA_CHANGED, ERROR_NOT_READY,
    ERROR_PATH_NOT_FOUND, ERROR_PRIVILEGE_NOT_HELD,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW,
    GetVolumeNameForVolumeMountPointW,
};
use windows_sys::Win32::System::Diagnostics::Debug::{
    GetThreadErrorMode, SetThreadErrorMode, SEM_FAILCRITICALERRORS, THREAD_ERROR_MODE,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

use crate::domain::drive::{
    format_display_name, normalize_volume_guid, resolve_volume_capacity, DriveType, RawVolumeSpace,
    StableIdKind, UnavailableReason, VolumeInfo, VolumeStatus,
};
use crate::domain::error::{AppError, AppResult};
use crate::platform::DriveProvider;

// Standard Win32 GetDriveTypeW ABI constants (winbase.h)
const WIN32_DRIVE_REMOVABLE: u32 = 2;
const WIN32_DRIVE_FIXED: u32 = 3;
const WIN32_DRIVE_RAMDISK: u32 = 6;

// Win32 file-system capability flag indicating per-user disk quota support (winnt.h)
const WIN32_FILE_VOLUME_QUOTAS: u32 = 0x0000_0020;

// Additional Win32 / HRESULT-as-Win32 codes for locked or absent devices
const WIN32_ERROR_DEVICE_NOT_AVAILABLE: u32 = 4319;
const FVE_E_LOCKED_VOLUME_UNSIGNED: u32 = 0x8031_0000;

/// Official `DISK_SPACE_INFORMATION` layout (`fileapi.h`, Windows 10 Build 17763+ / Windows 11).
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct Win32DiskSpaceInformation {
    actual_total_allocation_units: u64,
    actual_available_allocation_units: u64,
    actual_pool_unavailable_allocation_units: u64,
    caller_total_allocation_units: u64,
    caller_available_allocation_units: u64,
    caller_pool_unavailable_allocation_units: u64,
    used_allocation_units: u64,
    total_reserved_allocation_units: u64,
    volume_storage_reserve_allocation_units: u64,
    available_committed_allocation_units: u64,
    pool_available_allocation_units: u64,
    sectors_per_allocation_unit: u32,
    bytes_per_sector: u32,
}

type GetDiskSpaceInformationWFn =
    unsafe extern "system" fn(*const u16, *mut Win32DiskSpaceInformation) -> i32;

fn resolve_get_disk_space_information_fn() -> Option<GetDiskSpaceInformationWFn> {
    static CACHED_FN: OnceLock<Option<GetDiskSpaceInformationWFn>> = OnceLock::new();
    *CACHED_FN.get_or_init(|| {
        let module_name = to_wide_null("kernel32.dll");
        // SAFETY: `kernel32.dll` is permanently loaded in every Win32 process; both module and symbol
        // strings are properly NUL-terminated (`UTF-16` and `ASCII` respectively).
        unsafe {
            let module = GetModuleHandleW(module_name.as_ptr());
            if module.is_null() {
                return None;
            }
            let proc = GetProcAddress(module, c"GetDiskSpaceInformationW".as_ptr().cast::<u8>())?;
            Some(std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                GetDiskSpaceInformationWFn,
            >(proc))
        }
    })
}

/// Suppresses modal Windows "Insert a disk into drive X:" system dialogs on the current worker thread
/// while preserving any existing thread error-mode flags.
struct ThreadErrorModeGuard {
    previous_mode: THREAD_ERROR_MODE,
    restorable: bool,
}

impl ThreadErrorModeGuard {
    fn suppress_critical_dialogs() -> Self {
        let mut previous_mode: THREAD_ERROR_MODE = 0;
        // SAFETY: `GetThreadErrorMode` and `SetThreadErrorMode` operate strictly on the calling
        // OS thread's error-mode mask; `previous_mode` is a valid stack-allocated `u32`.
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
            // SAFETY: Restores the previous thread error mode saved at guard construction.
            unsafe {
                let _ = SetThreadErrorMode(self.previous_mode, std::ptr::null_mut());
            }
        }
    }
}

#[derive(Debug, Default)]
pub struct WindowsDriveProvider;

impl WindowsDriveProvider {
    pub fn new() -> Self {
        Self
    }
}

impl DriveProvider for WindowsDriveProvider {
    fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>> {
        let _error_mode_guard = ThreadErrorModeGuard::suppress_critical_dialogs();

        // SAFETY: Clears thread-local last-error before `GetLogicalDrives` so `mask == 0` with
        // `code == 0` (zero logical drives) is distinguished from an actual Win32 API failure.
        let drive_mask = unsafe {
            SetLastError(0);
            GetLogicalDrives()
        };
        if drive_mask == 0 {
            // SAFETY: Reads the calling thread's last Win32 error code.
            let code = unsafe { GetLastError() };
            if code == 0 {
                return Ok(Vec::new());
            }
            return Err(AppError::drive_query(
                "Windows failed to enumerate logical drives.",
                Some(format!("Win32 error code {code}")),
            ));
        }

        let observed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut volumes = Vec::new();

        for bit in 0..26u32 {
            if (drive_mask & (1u32 << bit)) == 0 {
                continue;
            }

            let letter_char = char::from(b'A' + (bit as u8));
            let letter_str = letter_char.to_string();
            let mount_point = format!("{letter_char}:\\");
            let wide_root = to_wide_null(&mount_point);

            // SAFETY: `wide_root` is a valid NUL-terminated UTF-16 string (`"X:\\\0"`).
            let raw_type = unsafe { GetDriveTypeW(wide_root.as_ptr()) };
            let Some((drive_type, is_removable)) = classify_drive_type(raw_type) else {
                // Excludes unknown, missing root, mapped network (DRIVE_REMOTE), and optical (DRIVE_CDROM) drives.
                continue;
            };

            let guid_id = query_volume_guid(&wide_root);
            let vol_meta = query_volume_metadata(&wide_root);

            let (volume_id, stable_id_kind) = if let Some(guid) = guid_id {
                (guid, StableIdKind::VolumeGuid)
            } else if let Some(serial) = vol_meta.serial_number.filter(|&s| s != 0) {
                (
                    format!("serial:{:04x}-{:04x}", serial >> 16, serial & 0xFFFF),
                    StableIdKind::VolumeSerial,
                )
            } else {
                (format!("mount:{letter_char}:"), StableIdKind::MountFallback)
            };

            let label = vol_meta.label.filter(|s| !s.trim().is_empty());
            let file_system = vol_meta.file_system.filter(|s| !s.trim().is_empty());
            let display_name = format_display_name(label.as_deref(), Some(&letter_str), drive_type);

            let space_result = query_raw_volume_space(&wide_root, vol_meta.supports_quotas);
            volumes.push(build_volume_info_from_space(
                VolumeIdentityFields {
                    volume_id,
                    stable_id_kind,
                    drive_letter: Some(letter_str),
                    mount_point,
                    label,
                    display_name,
                    file_system,
                    drive_type,
                    is_removable,
                    observed_at: observed_at.clone(),
                },
                space_result,
            ));
        }

        Ok(volumes)
    }
}

struct VolumeIdentityFields {
    volume_id: String,
    stable_id_kind: StableIdKind,
    drive_letter: Option<String>,
    mount_point: String,
    label: Option<String>,
    display_name: String,
    file_system: Option<String>,
    drive_type: DriveType,
    is_removable: bool,
    observed_at: String,
}

fn build_volume_info_from_space(
    id: VolumeIdentityFields,
    space_result: Result<RawVolumeSpace, u32>,
) -> VolumeInfo {
    match space_result {
        Ok(raw_space) => match resolve_volume_capacity(raw_space) {
            Ok(capacity) => {
                let caller_avail = capacity.available_free_bytes;
                VolumeInfo {
                    volume_id: id.volume_id,
                    stable_id_kind: id.stable_id_kind,
                    is_stable_id: id.stable_id_kind.is_stable(),
                    drive_letter: id.drive_letter,
                    mount_point: id.mount_point,
                    label: id.label,
                    display_name: id.display_name,
                    file_system: id.file_system,
                    drive_type: id.drive_type,
                    is_removable: id.is_removable,
                    status: VolumeStatus::Ready,
                    capacity: Some(capacity),
                    caller_available_free_bytes: Some(caller_avail),
                    unavailable_reason: None,
                    status_message: None,
                    observed_at: id.observed_at,
                    container_id: None,
                    capacity_note: None,
                    is_case_sensitive: Some(false),
                }
            }
            Err(unreliable) => {
                let reason = UnavailableReason::UnreliableVolumeTotal;
                VolumeInfo {
                    volume_id: id.volume_id,
                    stable_id_kind: id.stable_id_kind,
                    is_stable_id: id.stable_id_kind.is_stable(),
                    drive_letter: id.drive_letter,
                    mount_point: id.mount_point,
                    label: id.label,
                    display_name: id.display_name,
                    file_system: id.file_system,
                    drive_type: id.drive_type,
                    is_removable: id.is_removable,
                    status: VolumeStatus::Unavailable,
                    capacity: None,
                    caller_available_free_bytes: unreliable.caller_available_free_bytes,
                    unavailable_reason: Some(reason),
                    status_message: Some(reason.user_message().to_string()),
                    observed_at: id.observed_at,
                    container_id: None,
                    capacity_note: None,
                    is_case_sensitive: Some(false),
                }
            }
        },
        Err(win32_err) => {
            let reason = map_win32_unavailable_reason(win32_err);
            VolumeInfo {
                volume_id: id.volume_id,
                stable_id_kind: id.stable_id_kind,
                is_stable_id: id.stable_id_kind.is_stable(),
                drive_letter: id.drive_letter,
                mount_point: id.mount_point,
                label: id.label,
                display_name: id.display_name,
                file_system: id.file_system,
                drive_type: id.drive_type,
                is_removable: id.is_removable,
                status: VolumeStatus::Unavailable,
                capacity: None,
                caller_available_free_bytes: None,
                unavailable_reason: Some(reason),
                status_message: Some(reason.user_message().to_string()),
                observed_at: id.observed_at,
                container_id: None,
                capacity_note: None,
                is_case_sensitive: Some(false),
            }
        }
    }
}

pub fn classify_drive_type(raw_type: u32) -> Option<(DriveType, bool)> {
    match raw_type {
        WIN32_DRIVE_FIXED => Some((DriveType::Fixed, false)),
        WIN32_DRIVE_REMOVABLE => Some((DriveType::Removable, true)),
        WIN32_DRIVE_RAMDISK => Some((DriveType::Ramdisk, false)),
        _ => None,
    }
}

pub fn map_win32_unavailable_reason(code: u32) -> UnavailableReason {
    match code {
        ERROR_NOT_READY | ERROR_MEDIA_CHANGED | WIN32_ERROR_DEVICE_NOT_AVAILABLE => {
            UnavailableReason::MediaNotPresent
        }
        ERROR_ACCESS_DENIED | ERROR_PRIVILEGE_NOT_HELD => UnavailableReason::AccessDenied,
        ERROR_DRIVE_LOCKED | FVE_E_LOCKED_VOLUME_UNSIGNED => UnavailableReason::Locked,
        ERROR_DEVICE_NOT_CONNECTED
        | ERROR_PATH_NOT_FOUND
        | ERROR_BAD_NETPATH
        | ERROR_DEV_NOT_EXIST => UnavailableReason::Disconnected,
        _ => UnavailableReason::IoError,
    }
}

fn to_wide_null(input: &str) -> Vec<u16> {
    input.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide_buffer(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

fn query_volume_guid(wide_root: &[u16]) -> Option<String> {
    let mut buf = [0u16; 64];
    // SAFETY: `wide_root` is NUL-terminated UTF-16 and `buf` is a writable 64-`u16` stack buffer.
    let ok = unsafe {
        GetVolumeNameForVolumeMountPointW(wide_root.as_ptr(), buf.as_mut_ptr(), buf.len() as u32)
    };
    if ok == 0 {
        return None;
    }
    let raw = from_wide_buffer(&buf);
    normalize_volume_guid(&raw)
}

struct RawVolumeMetadata {
    label: Option<String>,
    serial_number: Option<u32>,
    file_system: Option<String>,
    supports_quotas: Option<bool>,
}

fn query_volume_metadata(wide_root: &[u16]) -> RawVolumeMetadata {
    let mut label_buf = [0u16; 261];
    let mut fs_buf = [0u16; 261];
    let mut serial: u32 = 0;
    let mut max_comp_len: u32 = 0;
    let mut fs_flags: u32 = 0;

    // SAFETY: All output buffers are stack-allocated (`MAX_PATH + 1` = 261 `WCHAR`s) with exact lengths passed to Win32.
    let ok = unsafe {
        GetVolumeInformationW(
            wide_root.as_ptr(),
            label_buf.as_mut_ptr(),
            label_buf.len() as u32,
            &mut serial,
            &mut max_comp_len,
            &mut fs_flags,
            fs_buf.as_mut_ptr(),
            fs_buf.len() as u32,
        )
    };

    if ok == 0 {
        return RawVolumeMetadata {
            label: None,
            serial_number: None,
            file_system: None,
            supports_quotas: None,
        };
    }

    RawVolumeMetadata {
        label: Some(from_wide_buffer(&label_buf)),
        serial_number: Some(serial),
        file_system: Some(from_wide_buffer(&fs_buf)),
        supports_quotas: Some((fs_flags & WIN32_FILE_VOLUME_QUOTAS) != 0),
    }
}

/// Queries volume-wide and caller-available disk space under standard user privileges.
///
/// Prefers `GetDiskSpaceInformationW` (Windows 10 Build 17763+ / Windows 11) so `ActualTotalAllocationUnits`
/// and `ActualAvailableAllocationUnits` provide true volume-wide totals even when per-user NTFS disk quotas
/// cap `CallerTotalAllocationUnits`. Falls back to `GetDiskFreeSpaceExW` only when `GetDiskSpaceInformationW`
/// is unavailable or unsupported, allowing `resolve_volume_capacity` to reject any unverified/quota-limited total.
fn query_raw_volume_space(
    wide_root: &[u16],
    filesystem_supports_quotas: Option<bool>,
) -> Result<RawVolumeSpace, u32> {
    if let Some(get_disk_space_info) = resolve_get_disk_space_information_fn() {
        let mut info = Win32DiskSpaceInformation::default();
        // SAFETY: `wide_root` is a valid NUL-terminated UTF-16 root path (`"X:\\\0"`), and `info`
        // matches the exact C ABI layout of `DISK_SPACE_INFORMATION` (`fileapi.h`).
        let hr = unsafe { get_disk_space_info(wide_root.as_ptr(), &mut info) };
        if hr >= 0 {
            return Ok(RawVolumeSpace::DiskSpaceInfo {
                actual_total_units: info.actual_total_allocation_units,
                actual_available_units: info.actual_available_allocation_units,
                caller_total_units: info.caller_total_allocation_units,
                caller_available_units: info.caller_available_allocation_units,
                sectors_per_unit: info.sectors_per_allocation_unit,
                bytes_per_sector: info.bytes_per_sector,
            });
        }
    }

    let mut caller_available_free_bytes: u64 = 0;
    let mut caller_total_bytes: u64 = 0;
    let mut volume_free_bytes: u64 = 0;

    // SAFETY: `wide_root` is NUL-terminated UTF-16 and the three `u64` pointers are valid stack locals.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide_root.as_ptr(),
            &mut caller_available_free_bytes,
            &mut caller_total_bytes,
            &mut volume_free_bytes,
        )
    };

    if ok == 0 {
        // SAFETY: Reads calling thread's Win32 error code immediately after failed API call.
        let code = unsafe { GetLastError() };
        Err(code)
    } else {
        Ok(RawVolumeSpace::FreeSpaceExFallback {
            caller_total_bytes,
            volume_free_bytes,
            caller_available_free_bytes,
            filesystem_supports_quotas,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_win32_error_codes_to_expected_reasons() {
        assert_eq!(
            map_win32_unavailable_reason(ERROR_NOT_READY),
            UnavailableReason::MediaNotPresent
        );
        assert_eq!(
            map_win32_unavailable_reason(ERROR_ACCESS_DENIED),
            UnavailableReason::AccessDenied
        );
        assert_eq!(
            map_win32_unavailable_reason(ERROR_DRIVE_LOCKED),
            UnavailableReason::Locked
        );
        assert_eq!(
            map_win32_unavailable_reason(FVE_E_LOCKED_VOLUME_UNSIGNED),
            UnavailableReason::Locked
        );
        assert_eq!(
            map_win32_unavailable_reason(ERROR_DEVICE_NOT_CONNECTED),
            UnavailableReason::Disconnected
        );
        assert_eq!(
            map_win32_unavailable_reason(99999),
            UnavailableReason::IoError
        );
    }

    #[test]
    fn filters_drive_types_to_local_fixed_removable_and_ramdisk() {
        assert_eq!(classify_drive_type(3), Some((DriveType::Fixed, false)));
        assert_eq!(classify_drive_type(2), Some((DriveType::Removable, true)));
        assert_eq!(classify_drive_type(6), Some((DriveType::Ramdisk, false)));
        assert_eq!(classify_drive_type(4), None); // Network share excluded
        assert_eq!(classify_drive_type(5), None); // Optical excluded
    }

    #[test]
    fn marks_volume_unavailable_when_quota_limited_total_is_smaller_than_volume_free() {
        let id = VolumeIdentityFields {
            volume_id: "vol:{quota-limited-test}".to_string(),
            stable_id_kind: StableIdKind::VolumeGuid,
            drive_letter: Some("Q".to_string()),
            mount_point: "Q:\\".to_string(),
            label: Some("QuotaShare".to_string()),
            display_name: "QuotaShare (Q:)".to_string(),
            file_system: Some("NTFS".to_string()),
            drive_type: DriveType::Fixed,
            is_removable: false,
            observed_at: "2026-12-04T02:50:00.000Z".to_string(),
        };

        let vol = build_volume_info_from_space(
            id,
            Ok(RawVolumeSpace::FreeSpaceExFallback {
                caller_total_bytes: 50_000_000_000,          // 50 GB quota limit
                volume_free_bytes: 420_000_000_000,          // 420 GB volume-wide free
                caller_available_free_bytes: 35_000_000_000, // 35 GB user quota remaining
                filesystem_supports_quotas: Some(true),
            }),
        );

        assert_eq!(vol.status, VolumeStatus::Unavailable);
        assert!(vol.capacity.is_none());
        assert_eq!(
            vol.unavailable_reason,
            Some(UnavailableReason::UnreliableVolumeTotal)
        );
        // Caller's own available space remains preserved distinctly!
        assert_eq!(vol.caller_available_free_bytes, Some(35_000_000_000));
    }

    #[test]
    fn discovers_live_windows_volumes_read_only() {
        assert!(
            resolve_get_disk_space_information_fn().is_some(),
            "Expected GetDiskSpaceInformationW on Windows 10 (1809+) / Windows 11"
        );

        let provider = WindowsDriveProvider::new();
        let volumes = provider.list_volumes().expect("live Windows volume query");
        assert!(
            !volumes.is_empty(),
            "Expected at least one local Windows volume (e.g. C:\\)"
        );

        let system_drive = volumes
            .iter()
            .find(|v| v.drive_letter.as_deref() == Some("C"))
            .expect("Expected C: drive on Windows host");
        assert_eq!(system_drive.status, VolumeStatus::Ready);
        assert!(system_drive.observed_at.ends_with('Z'));
        let cap = system_drive.capacity.as_ref().expect("C: capacity");
        assert!(cap.total_bytes > 0);
        assert!(cap.used_bytes <= cap.total_bytes);
        assert_eq!(cap.used_bytes + cap.free_bytes, cap.total_bytes);
        assert_eq!(
            system_drive.caller_available_free_bytes,
            Some(cap.available_free_bytes)
        );
    }
}
