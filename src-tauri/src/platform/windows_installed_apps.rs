use std::collections::HashSet;
use std::ffi::{c_void, OsStr, OsString};
use std::fs::File;
use std::io::Read;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

use windows_sys::core::{GUID, HRESULT};
use windows_sys::Win32::Foundation::{
    CloseHandle, FreeLibrary, GetLastError, ERROR_CANCELLED, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS,
    ERROR_SUCCESS, HANDLE, HMODULE, MAX_PATH, S_OK, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileAttributesW, GetLongPathNameW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT,
    INVALID_FILE_ATTRIBUTES,
};
use windows_sys::Win32::System::Com::{
    CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CLASSES_ROOT,
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY, REG_DWORD,
    REG_EXPAND_SZ, REG_SZ,
};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{
    ShellExecuteExW, ShellExecuteW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::domain::drive::{VolumeInfo, VolumeStatus};
use crate::domain::installed_apps::{
    is_allowlisted_handoff_uri, is_valid_appx_package_full_name, is_valid_msi_product_guid,
    AppLauncherKind,
};
use crate::domain::platform::{is_same_or_descendant_key, normalize_path_key_for_os, HostOsFamily};
use crate::platform::installed_apps::{
    DirectUninstallExecutionOutcome, DirectUninstallPlan, InstalledAppProvider,
    LauncherHandoffError, ProtocolHandlerStatus, RawInstalledInventory, RawLauncherGameRecord,
    RawRegistryUninstallRecord,
};

const MAX_UNINSTALL_SUBKEYS_PER_HIVE: usize = 4096;
const MAX_LAUNCHER_SUBKEYS: usize = 1024;
const MAX_REG_VALUE_BYTES: usize = 8192;
const MAX_MANIFEST_FILES_PER_DIR: usize = 512;
const MAX_MANIFEST_FILE_BYTES: u64 = 262_144; // 256 KiB
const MAX_XBOX_GAMES_PER_ROOT: usize = 256;

fn to_wide_null(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn decode_wide_slice(slice: &[u16]) -> String {
    let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    OsString::from_wide(&slice[..end])
        .to_string_lossy()
        .into_owned()
}

struct OwnedRegKey(HKEY);

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` is an open HKEY returned by `RegOpenKeyExW`.
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

fn open_reg_key_readonly(root: HKEY, subkey: &str, extra_flags: u32) -> Option<OwnedRegKey> {
    let wide = to_wide_null(OsStr::new(subkey));
    let mut handle: HKEY = null_mut();
    // SAFETY: Strictly read-only registry open (`KEY_READ`). `wide` is NUL-terminated.
    let status =
        unsafe { RegOpenKeyExW(root, wide.as_ptr(), 0, KEY_READ | extra_flags, &mut handle) };
    if status == ERROR_SUCCESS && !handle.is_null() {
        Some(OwnedRegKey(handle))
    } else {
        None
    }
}

fn enum_subkey_names(key: &OwnedRegKey, max_entries: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut name_buf = [0u16; 512];
    for idx in 0..max_entries {
        let mut len = name_buf.len() as u32;
        // SAFETY: `key.0` is a valid read-only HKEY; `name_buf` capacity is passed in `len`.
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                idx as u32,
                name_buf.as_mut_ptr(),
                &mut len,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            )
        };
        if status == ERROR_NO_MORE_ITEMS {
            break;
        }
        if status == ERROR_SUCCESS && len > 0 {
            let name = OsString::from_wide(&name_buf[..(len as usize).min(name_buf.len())])
                .to_string_lossy()
                .into_owned();
            if !name.is_empty() {
                out.push(name);
            }
        }
    }
    out
}

fn read_reg_string(key: &OwnedRegKey, value_name: &str) -> Option<String> {
    let name_w = to_wide_null(OsStr::new(value_name));
    let mut val_type: u32 = 0;
    let mut buf_bytes: u32 = 0;
    // SAFETY: Query required byte size first with null buffer.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name_w.as_ptr(),
            null_mut(),
            &mut val_type,
            null_mut(),
            &mut buf_bytes,
        )
    };
    if status != ERROR_SUCCESS
        || buf_bytes == 0
        || (buf_bytes as usize) > MAX_REG_VALUE_BYTES
        || !matches!(val_type, REG_SZ | REG_EXPAND_SZ)
    {
        return None;
    }

    let u16_len = (buf_bytes as usize).div_ceil(2) + 1;
    let mut wide_buf = vec![0u16; u16_len];
    let mut actual_bytes = (wide_buf.len() * 2) as u32;
    // SAFETY: `wide_buf` is appropriately sized for `actual_bytes` UTF-16 code units.
    let status2 = unsafe {
        RegQueryValueExW(
            key.0,
            name_w.as_ptr(),
            null_mut(),
            &mut val_type,
            wide_buf.as_mut_ptr().cast(),
            &mut actual_bytes,
        )
    };
    if status2 != ERROR_SUCCESS && status2 != ERROR_MORE_DATA {
        return None;
    }
    let decoded = decode_wide_slice(&wide_buf).trim().to_string();
    if decoded.is_empty() {
        None
    } else {
        Some(decoded)
    }
}

fn read_reg_dword(key: &OwnedRegKey, value_name: &str) -> Option<u32> {
    let name_w = to_wide_null(OsStr::new(value_name));
    let mut val_type: u32 = 0;
    let mut raw: u32 = 0;
    let mut size: u32 = std::mem::size_of::<u32>() as u32;
    // SAFETY: `raw` is a 4-byte stack buffer matching `size`.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            name_w.as_ptr(),
            null_mut(),
            &mut val_type,
            (&mut raw as *mut u32).cast(),
            &mut size,
        )
    };
    if status == ERROR_SUCCESS && val_type == REG_DWORD && size == 4 {
        Some(raw)
    } else {
        None
    }
}

const XBOX_APP_AUMID_PREFIX: &str = "microsoft.gamingapp_8wekyb3d8bbwe!";

const DISALLOWED_HANDLER_BINARIES: &[&str] = &[
    "cmd.exe",
    "powershell.exe",
    "pwsh.exe",
    "mshta.exe",
    "wscript.exe",
    "cscript.exe",
    "rundll32.exe",
    "regsvr32.exe",
    "bash.exe",
    "wsl.exe",
    "conhost.exe",
    "explorer.exe",
    "reg.exe",
    "regedit.exe",
    "certutil.exe",
    "bitsadmin.exe",
    "schtasks.exe",
    "wmic.exe",
    "forfiles.exe",
    "pcalua.exe",
    "installutil.exe",
    "msbuild.exe",
    "csc.exe",
    "python.exe",
    "pythonw.exe",
    "py.exe",
    "pyw.exe",
    "node.exe",
    "java.exe",
    "javaw.exe",
    "pnputil.exe",
    "dpinst.exe",
    "dpinst64.exe",
    "dpinst32.exe",
    "devcon.exe",
    "dism.exe",
    "wusa.exe",
    "pkgmgr.exe",
    "sc.exe",
    "net.exe",
    "net1.exe",
    "driverquery.exe",
    "infdefaultinstall.exe",
    "wevtutil.exe",
    "bcdedit.exe",
    "diskpart.exe",
    "lodctr.exe",
    "wsreset.exe",
];

/// Parses a Windows `shell\open\command` value into an absolute `.exe` path while rejecting
/// control characters, shell/script interpreters, relative paths, and non-executable targets.
pub(crate) fn extract_command_executable_path(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }

    let candidate = if let Some(after_quote) = trimmed.strip_prefix('"') {
        let end = after_quote.find('"')?;
        after_quote[..end].trim()
    } else {
        let lower = trimmed.to_ascii_lowercase();
        let exe_pos = lower.find(".exe")?;
        let after_exe = exe_pos + 4;
        if let Some(next_ch) = trimmed[after_exe..].chars().next() {
            if !next_ch.is_ascii_whitespace() {
                return None;
            }
        }
        trimmed[..after_exe].trim()
    };

    if candidate.is_empty() || candidate.contains('%') {
        return None;
    }

    let bytes = candidate.as_bytes();
    if bytes.len() < 7
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return None;
    }

    let path = PathBuf::from(candidate);
    let file_name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if !file_name.ends_with(".exe") {
        return None;
    }
    if DISALLOWED_HANDLER_BINARIES.contains(&file_name.as_str()) {
        return None;
    }
    Some(path)
}

fn expand_long_regular_file_path(path: &Path) -> Option<PathBuf> {
    let raw = path.to_string_lossy();
    let clean = raw
        .trim()
        .trim_matches('"')
        .strip_prefix(r"\\?\")
        .unwrap_or(raw.trim().trim_matches('"'))
        .trim();
    if clean.is_empty() || clean.chars().any(char::is_control) {
        return None;
    }
    let wide = to_wide_null(OsStr::new(clean));
    // SAFETY: Strictly read-only attribute query; checks regular file exists and is not a reparse point.
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES
        || (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0
        || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return None;
    }

    let mut stack_buf = [0u16; MAX_PATH as usize + 64];
    // SAFETY: `wide` is NUL-terminated; `GetLongPathNameW` expands 8.3 names read-only.
    let needed = unsafe {
        GetLongPathNameW(
            wide.as_ptr(),
            stack_buf.as_mut_ptr(),
            stack_buf.len() as u32,
        )
    };
    if needed == 0 {
        return Some(PathBuf::from(clean));
    }
    if (needed as usize) < stack_buf.len() {
        return Some(PathBuf::from(OsString::from_wide(
            &stack_buf[..needed as usize],
        )));
    }
    let mut dyn_buf = vec![0u16; needed as usize + 4];
    // SAFETY: Dynamically sized retry buffer for long paths.
    let written =
        unsafe { GetLongPathNameW(wide.as_ptr(), dyn_buf.as_mut_ptr(), dyn_buf.len() as u32) };
    if written == 0 || (written as usize) >= dyn_buf.len() {
        return Some(PathBuf::from(clean));
    }
    Some(PathBuf::from(OsString::from_wide(
        &dyn_buf[..written as usize],
    )))
}

fn verify_existing_regular_file(path: &Path) -> Option<PathBuf> {
    expand_long_regular_file_path(path)
}

fn verify_existing_regular_exe_path(path: &Path) -> Option<PathBuf> {
    let canon = expand_long_regular_file_path(path)?;
    let leaf = canon.file_name()?.to_str()?.to_ascii_lowercase();
    if !leaf.ends_with(".exe") {
        return None;
    }
    Some(canon)
}

fn resolve_canonical_msiexec_exe() -> Option<PathBuf> {
    let sys_root = std::env::var_os("SystemRoot")
        .or_else(|| std::env::var_os("WINDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let candidate = sys_root.join("System32").join("msiexec.exe");
    verify_existing_regular_exe_path(&candidate)
}

fn read_user_choice_prog_id(scheme: &str) -> Option<String> {
    let subkey = format!(
        r"Software\Microsoft\Windows\Shell\Associations\UrlAssociations\{scheme}\UserChoice"
    );
    let key = open_reg_key_readonly(HKEY_CURRENT_USER, &subkey, 0)?;
    read_reg_string(&key, "ProgId")
}

fn read_prog_id_aumid(prog_id: &str) -> Option<String> {
    let hkcu_path = format!(r"Software\Classes\{prog_id}\Application");
    if let Some(k) = open_reg_key_readonly(HKEY_CURRENT_USER, &hkcu_path, 0) {
        if let Some(aumid) = read_reg_string(&k, "AppUserModelID") {
            return Some(aumid);
        }
    }
    let hkcr_path = format!(r"{prog_id}\Application");
    let k = open_reg_key_readonly(HKEY_CLASSES_ROOT, &hkcr_path, 0)?;
    read_reg_string(&k, "AppUserModelID")
}

fn read_scheme_open_command(scheme: &str) -> Option<String> {
    if let Some(prog_id) = read_user_choice_prog_id(scheme) {
        let hkcu_cmd = format!(r"Software\Classes\{prog_id}\shell\open\command");
        if let Some(k) = open_reg_key_readonly(HKEY_CURRENT_USER, &hkcu_cmd, 0) {
            if let Some(cmd) = read_reg_string(&k, "") {
                return Some(cmd);
            }
        }
        let hkcr_cmd = format!(r"{prog_id}\shell\open\command");
        if let Some(k) = open_reg_key_readonly(HKEY_CLASSES_ROOT, &hkcr_cmd, 0) {
            if let Some(cmd) = read_reg_string(&k, "") {
                return Some(cmd);
            }
        }
    }

    let hkcu_cmd = format!(r"Software\Classes\{scheme}\shell\open\command");
    if let Some(k) = open_reg_key_readonly(HKEY_CURRENT_USER, &hkcu_cmd, 0) {
        if let Some(cmd) = read_reg_string(&k, "") {
            return Some(cmd);
        }
    }

    let hkcr_cmd = format!(r"{scheme}\shell\open\command");
    let k = open_reg_key_readonly(HKEY_CLASSES_ROOT, &hkcr_cmd, 0)?;
    read_reg_string(&k, "")
}

fn has_hkcu_shell_command_override(scheme: &str) -> bool {
    let hkcu_cmd = format!(r"Software\Classes\{scheme}\shell\open\command");
    if let Some(k) = open_reg_key_readonly(HKEY_CURRENT_USER, &hkcu_cmd, 0) {
        if read_reg_string(&k, "").is_some() {
            return true;
        }
    }
    false
}

/// Verifies `msxbox:` resolves to the official Microsoft Xbox app (`Microsoft.GamingApp_8wekyb3d8bbwe!`)
/// rather than a hijacked command or unrelated handler.
fn verify_xbox_app_handler() -> bool {
    if has_hkcu_shell_command_override("msxbox") {
        return false;
    }
    if open_reg_key_readonly(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\Classes\msxbox\shell\open\command",
        0,
    )
    .and_then(|k| read_reg_string(&k, ""))
    .is_some()
    {
        return false;
    }

    if discover_xbox_launcher_install_path().is_none() {
        return false;
    }

    if let Some(prog_id) = read_user_choice_prog_id("msxbox") {
        let Some(aumid) = read_prog_id_aumid(&prog_id) else {
            return false;
        };
        return aumid
            .to_ascii_lowercase()
            .starts_with(XBOX_APP_AUMID_PREFIX);
    }

    let ext_key = open_reg_key_readonly(
        HKEY_CLASSES_ROOT,
        r"Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\PackageRepository\Extensions\windows.protocol\msxbox",
        0,
    )
    .or_else(|| {
        open_reg_key_readonly(
            HKEY_CURRENT_USER,
            r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\PackageRepository\Extensions\windows.protocol\msxbox",
            0,
        )
    });

    let Some(ext_key) = ext_key else {
        return false;
    };

    let prog_ids = enum_subkey_names(&ext_key, 32);
    if prog_ids.is_empty() {
        return false;
    }

    let mut matched_xbox = false;
    for prog_id in prog_ids {
        let Some(aumid) = read_prog_id_aumid(&prog_id) else {
            return false;
        };
        if aumid
            .to_ascii_lowercase()
            .starts_with(XBOX_APP_AUMID_PREFIX)
        {
            matched_xbox = true;
        } else {
            // Another non-Xbox handler also claims `msxbox:`; fail closed to guided instructions
            // unless `UserChoice` unambiguously selected the official Xbox app above.
            return false;
        }
    }

    matched_xbox
}

fn discover_steam_root_dir() -> Option<PathBuf> {
    let steam_root_raw = open_reg_key_readonly(HKEY_CURRENT_USER, r"Software\Valve\Steam", 0)
        .and_then(|k| read_reg_string(&k, "SteamPath"))
        .or_else(|| {
            open_reg_key_readonly(
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Valve\Steam",
                KEY_WOW64_32KEY,
            )
            .and_then(|k| read_reg_string(&k, "InstallPath"))
        })?;
    expand_long_dir_path(&PathBuf::from(steam_root_raw.replace('/', "\\")))
}

/// Verifies `steam:` resolves to an existing `steam.exe` regular file (and matches Steam's
/// registered install root when known).
fn verify_steam_handler(known_steam_root: Option<&Path>) -> bool {
    let Some(cmd) = read_scheme_open_command("steam") else {
        return false;
    };
    let Some(exe_path) = extract_command_executable_path(&cmd) else {
        return false;
    };
    let leaf_ok = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("steam.exe"));
    if !leaf_ok {
        return false;
    }
    let Some(verified_exe) = verify_existing_regular_file(&exe_path) else {
        return false;
    };
    if let Some(root) = known_steam_root {
        let Some(parent) = verified_exe.parent().and_then(expand_long_dir_path) else {
            return false;
        };
        if normalize_path_key_for_os(&parent, HostOsFamily::Windows)
            != normalize_path_key_for_os(root, HostOsFamily::Windows)
        {
            return false;
        }
    }
    true
}

/// Verifies `com.epicgames.launcher:` resolves to an existing `EpicGamesLauncher.exe` regular file.
fn verify_epic_handler() -> bool {
    let Some(cmd) = read_scheme_open_command("com.epicgames.launcher") else {
        return false;
    };
    let Some(exe_path) = extract_command_executable_path(&cmd) else {
        return false;
    };
    let leaf_ok = exe_path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("epicgameslauncher.exe"));
    if !leaf_ok {
        return false;
    }
    verify_existing_regular_file(&exe_path).is_some()
}

/// Dynamic WinRT bridge to `Windows.Management.Deployment.PackageManager` loaded from `combase.dll`.
/// Uses official verified COM/WinRT vtable interfaces with zero shell/PowerShell invocation.
mod winrt_package_manager {
    use super::*;

    type HString = *mut c_void;
    type RoInitializeFn = unsafe extern "system" fn(i32) -> HRESULT;
    type RoUninitializeFn = unsafe extern "system" fn();
    type RoActivateInstanceFn = unsafe extern "system" fn(HString, *mut *mut c_void) -> HRESULT;
    type WindowsCreateStringFn =
        unsafe extern "system" fn(*const u16, u32, *mut HString) -> HRESULT;
    type WindowsDeleteStringFn = unsafe extern "system" fn(HString) -> HRESULT;

    const RO_INIT_MULTITHREADED: i32 = 1;
    const S_FALSE_HR: HRESULT = 1;
    const RPC_E_CHANGED_MODE: HRESULT = 0x8001_0106u32 as i32;

    const IID_IPACKAGE_MANAGER: GUID = GUID {
        data1: 0x9a7d_4b65,
        data2: 0x5e8f,
        data3: 0x4fc7,
        data4: [0xa2, 0xe5, 0x7f, 0x69, 0x25, 0xcb, 0x8b, 0x53],
    };

    struct CombaseModule {
        handle: HMODULE,
        ro_initialize: RoInitializeFn,
        ro_uninitialize: RoUninitializeFn,
        ro_activate_instance: RoActivateInstanceFn,
        windows_create_string: WindowsCreateStringFn,
        windows_delete_string: WindowsDeleteStringFn,
    }

    impl CombaseModule {
        fn load() -> Option<Self> {
            let dll_w = to_wide_null(OsStr::new("combase.dll"));
            // SAFETY: Loads the standard system WinRT runtime DLL `combase.dll`.
            let handle = unsafe { LoadLibraryW(dll_w.as_ptr()) };
            if handle.is_null() {
                return None;
            }
            unsafe fn load_sym<T>(handle: HMODULE, name: &[u8]) -> Option<T> {
                let proc = GetProcAddress(handle, name.as_ptr())?;
                Some(std::mem::transmute_copy(&proc))
            }
            // SAFETY: Each exported symbol matches the documented WinRT C ABI signature in `roapi.h` / `winstring.h`.
            let loaded = unsafe {
                (|| -> Option<Self> {
                    Some(Self {
                        handle,
                        ro_initialize: load_sym(handle, b"RoInitialize\0")?,
                        ro_uninitialize: load_sym(handle, b"RoUninitialize\0")?,
                        ro_activate_instance: load_sym(handle, b"RoActivateInstance\0")?,
                        windows_create_string: load_sym(handle, b"WindowsCreateString\0")?,
                        windows_delete_string: load_sym(handle, b"WindowsDeleteString\0")?,
                    })
                })()
            };
            if loaded.is_none() {
                // SAFETY: Release library handle if any symbol lookup failed.
                unsafe {
                    let _ = FreeLibrary(handle);
                }
            }
            loaded
        }
    }

    impl Drop for CombaseModule {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                // SAFETY: Paired with `LoadLibraryW` in `CombaseModule::load`.
                unsafe {
                    let _ = FreeLibrary(self.handle);
                }
            }
        }
    }

    struct RoScope<'a> {
        combase: &'a CombaseModule,
        should_uninit: bool,
    }

    impl<'a> RoScope<'a> {
        fn init(combase: &'a CombaseModule) -> Result<Self, HRESULT> {
            // SAFETY: Initializes WinRT apartment; handles already-initialized apartment gracefully.
            let hr = unsafe { (combase.ro_initialize)(RO_INIT_MULTITHREADED) };
            if hr == S_OK || hr == S_FALSE_HR {
                Ok(Self {
                    combase,
                    should_uninit: true,
                })
            } else if hr == RPC_E_CHANGED_MODE {
                Ok(Self {
                    combase,
                    should_uninit: false,
                })
            } else {
                Err(hr)
            }
        }
    }

    impl Drop for RoScope<'_> {
        fn drop(&mut self) {
            if self.should_uninit {
                // SAFETY: Paired with successful `RoInitialize`.
                unsafe {
                    (self.combase.ro_uninitialize)();
                }
            }
        }
    }

    struct OwnedHString<'a> {
        combase: &'a CombaseModule,
        raw: HString,
    }

    impl<'a> OwnedHString<'a> {
        fn new(combase: &'a CombaseModule, text: &str) -> Result<Self, HRESULT> {
            let wide: Vec<u16> = OsStr::new(text).encode_wide().collect();
            let mut raw: HString = null_mut();
            // SAFETY: `wide` slice length matches passed u32 count.
            let hr = unsafe {
                (combase.windows_create_string)(wide.as_ptr(), wide.len() as u32, &mut raw)
            };
            if hr != S_OK {
                return Err(hr);
            }
            Ok(Self { combase, raw })
        }
    }

    impl Drop for OwnedHString<'_> {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                // SAFETY: Paired with `WindowsCreateString`.
                unsafe {
                    let _ = (self.combase.windows_delete_string)(self.raw);
                }
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        unsafe fn vtable_entry(&self, index: usize) -> *const c_void {
            let vtbl = *(self.0 as *const *const *const c_void);
            *vtbl.add(index)
        }

        unsafe fn query_interface(&self, iid: &GUID) -> Result<ComPtr, HRESULT> {
            type QiFn =
                unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT;
            let f: QiFn = std::mem::transmute(self.vtable_entry(0));
            let mut out: *mut c_void = null_mut();
            let hr = f(self.0, iid as *const GUID, &mut out);
            if hr == S_OK && !out.is_null() {
                Ok(ComPtr(out))
            } else {
                Err(hr)
            }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: Standard `IUnknown::Release` at vtable slot 2.
                unsafe {
                    type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                    let f: ReleaseFn = std::mem::transmute(self.vtable_entry(2));
                    let _ = f(self.0);
                }
            }
        }
    }

    fn activate_package_manager(combase: &CombaseModule) -> Result<ComPtr, HRESULT> {
        let class_id = OwnedHString::new(combase, "Windows.Management.Deployment.PackageManager")?;
        let mut inspectable: *mut c_void = null_mut();
        // SAFETY: Activates documented WinRT runtime class `Windows.Management.Deployment.PackageManager`.
        let hr = unsafe { (combase.ro_activate_instance)(class_id.raw, &mut inspectable) };
        if hr != S_OK || inspectable.is_null() {
            return Err(hr);
        }
        let insp = ComPtr(inspectable);
        // SAFETY: QI to documented `IPackageManager` interface IID.
        unsafe { insp.query_interface(&IID_IPACKAGE_MANAGER) }
    }

    pub(super) fn is_available() -> bool {
        let Some(combase) = CombaseModule::load() else {
            return false;
        };
        let Ok(_ro) = RoScope::init(&combase) else {
            return false;
        };
        // Keep the COM interface in a local declared after the apartment guard.
        // In Rust 2021 a tail-expression Result can outlive the guard, calling
        // IUnknown::Release after RoUninitialize has torn down the apartment.
        let Ok(_manager) = activate_package_manager(&combase) else {
            return false;
        };
        true
    }
}

fn expand_long_dir_path(path: &Path) -> Option<PathBuf> {
    let raw = path.to_string_lossy();
    let clean = raw
        .trim()
        .trim_matches('"')
        .strip_prefix(r"\\?\")
        .unwrap_or(raw.trim().trim_matches('"'))
        .trim();
    if clean.is_empty() || clean.chars().any(char::is_control) {
        return None;
    }
    let wide = to_wide_null(OsStr::new(clean));
    // SAFETY: Strictly read-only attribute query; checks directory exists and is not a reparse trap.
    let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
    if attrs == INVALID_FILE_ATTRIBUTES
        || (attrs & FILE_ATTRIBUTE_DIRECTORY) == 0
        || (attrs & FILE_ATTRIBUTE_REPARSE_POINT) != 0
    {
        return None;
    }

    let mut stack_buf = [0u16; MAX_PATH as usize + 64];
    // SAFETY: `wide` is NUL-terminated; `GetLongPathNameW` expands 8.3 names read-only.
    let needed = unsafe {
        GetLongPathNameW(
            wide.as_ptr(),
            stack_buf.as_mut_ptr(),
            stack_buf.len() as u32,
        )
    };
    if needed == 0 {
        return Some(PathBuf::from(clean));
    }
    if (needed as usize) < stack_buf.len() {
        return Some(PathBuf::from(OsString::from_wide(
            &stack_buf[..needed as usize],
        )));
    }
    let mut dyn_buf = vec![0u16; needed as usize + 4];
    // SAFETY: Dynamically sized retry buffer for long paths.
    let written =
        unsafe { GetLongPathNameW(wide.as_ptr(), dyn_buf.as_mut_ptr(), dyn_buf.len() as u32) };
    if written == 0 || (written as usize) >= dyn_buf.len() {
        return Some(PathBuf::from(clean));
    }
    Some(PathBuf::from(OsString::from_wide(
        &dyn_buf[..written as usize],
    )))
}

fn read_bounded_utf8_file(path: &Path, max_bytes: u64) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > max_bytes {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(max_bytes as usize));
    file.take(max_bytes).read_to_end(&mut buf).ok()?;
    if buf.starts_with(&[0xFF, 0xFE]) && buf.len() >= 4 {
        let u16s: Vec<u16> = buf[2..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        return Some(String::from_utf16_lossy(&u16s));
    }
    let text = String::from_utf8_lossy(&buf);
    Some(text.trim_start_matches('\u{FEFF}').to_string())
}

fn collect_uninstall_hive(
    root: HKEY,
    subkey_path: &str,
    wow_flags: u32,
    hive_tag: &str,
    out: &mut Vec<RawRegistryUninstallRecord>,
) {
    let Some(parent) = open_reg_key_readonly(root, subkey_path, wow_flags) else {
        return;
    };
    for sub_name in enum_subkey_names(&parent, MAX_UNINSTALL_SUBKEYS_PER_HIVE) {
        let Some(entry_key) = open_reg_key_readonly(parent.0, &sub_name, wow_flags) else {
            continue;
        };
        let Some(display_name) = read_reg_string(&entry_key, "DisplayName") else {
            continue;
        };
        let publisher = read_reg_string(&entry_key, "Publisher");
        let display_version = read_reg_string(&entry_key, "DisplayVersion");
        let install_location = read_reg_string(&entry_key, "InstallLocation");
        let system_component = read_reg_dword(&entry_key, "SystemComponent") == Some(1);
        let no_remove = read_reg_dword(&entry_key, "NoRemove") == Some(1);
        let has_parent_key = read_reg_string(&entry_key, "ParentKeyName").is_some()
            || read_reg_string(&entry_key, "ParentDisplayName").is_some();
        let release_type = read_reg_string(&entry_key, "ReleaseType");
        let windows_installer = read_reg_dword(&entry_key, "WindowsInstaller") == Some(1);
        let raw_uninstall_string = read_reg_string(&entry_key, "UninstallString");
        let has_uninstall_command = raw_uninstall_string.is_some()
            || read_reg_string(&entry_key, "QuietUninstallString").is_some()
            || read_reg_string(&entry_key, "ModifyPath").is_some();

        out.push(RawRegistryUninstallRecord {
            hive_tag: hive_tag.to_string(),
            key_name: sub_name,
            display_name,
            publisher,
            display_version,
            install_location,
            system_component,
            no_remove,
            has_parent_key,
            release_type,
            windows_installer,
            has_uninstall_command,
            raw_uninstall_string,
        });
    }
}

pub(crate) struct ParsedXboxManifest {
    pub identity_name: String,
    pub display_name: Option<String>,
    pub publisher: Option<String>,
    pub store_id: Option<String>,
}

/// Parses Xbox `MicrosoftGame.config` or `AppxManifest.xml` content safely without external XML crates.
/// Returns `Some(ParsedXboxManifest)` ONLY when verified `<Identity Name="...">`
/// AND either `<Publisher>` or `<StoreId>` are present (prevents lookalike folders from verifying).
pub(crate) fn parse_xbox_game_manifest_xml(xml: &str) -> Option<ParsedXboxManifest> {
    let identity_name = extract_xml_tag_attr(xml, "Identity", "Name")
        .filter(|s| s.len() >= 2 && s.chars().any(|c| c.is_ascii_alphanumeric()))?;
    let publisher = extract_xml_tag_attr(xml, "Identity", "Publisher")
        .or_else(|| extract_xml_element_text(xml, "PublisherDisplayName"));
    let store_id = extract_xml_element_text(xml, "StoreId")
        .filter(|s| s.len() >= 8 && s.len() <= 24 && s.bytes().all(|b| b.is_ascii_alphanumeric()));

    // Require corroborating publisher or StoreId metadata alongside Identity.
    if publisher.is_none() && store_id.is_none() {
        return None;
    }

    let display_name = extract_xml_tag_attr(xml, "ShellVisuals", "DefaultDisplayName")
        .or_else(|| extract_xml_element_text(xml, "DisplayName"))
        .filter(|s| !s.starts_with("ms-resource:") && !s.trim().is_empty());

    Some(ParsedXboxManifest {
        identity_name,
        display_name,
        publisher,
        store_id,
    })
}

fn extract_xml_tag_attr(xml: &str, tag: &str, attr: &str) -> Option<String> {
    let needle = format!("<{tag}");
    let mut offset = 0usize;
    while let Some(pos) = xml[offset..].find(&needle) {
        let start = offset + pos + needle.len();
        let next_ch = xml[start..].chars().next();
        if !matches!(next_ch, Some(' ' | '\t' | '\r' | '\n' | '>' | '/')) {
            offset = start;
            continue;
        }
        let end_tag = xml[start..].find('>')?;
        let tag_body = &xml[start..start + end_tag];
        if let Some(val) = find_attr_in_tag_body(tag_body, attr) {
            return Some(unescape_basic_xml(&val));
        }
        offset = start + end_tag;
    }
    None
}

fn find_attr_in_tag_body(body: &str, attr: &str) -> Option<String> {
    let bytes = body.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < bytes.len() && !matches!(bytes[i], b'=' | b' ' | b'\t' | b'\r' | b'\n' | b'/') {
            i += 1;
        }
        let key = &body[key_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            i += 1;
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        if quote != b'"' && quote != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != quote {
            i += 1;
        }
        let val = &body[val_start..i];
        if i < bytes.len() {
            i += 1;
        }
        if key.eq_ignore_ascii_case(attr) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

fn extract_xml_element_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let start_idx = xml.find(&open)?;
    let after_open = &xml[start_idx + open.len()..];
    let gt_pos = after_open.find('>')?;
    if after_open[..gt_pos].trim_end().ends_with('/') {
        return None;
    }
    let inner_start = &after_open[gt_pos + 1..];
    let end_pos = inner_start.find(&close)?;
    let raw = inner_start[..end_pos].trim();
    if raw.is_empty() {
        None
    } else {
        Some(unescape_basic_xml(raw))
    }
}

fn unescape_basic_xml(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

/// Reads `<mount>\.GamingRoot` (binary header `RGBX` followed by UTF-16LE root folder name such as `XboxGames`).
fn read_gaming_root_folder_name(mount_root: &Path) -> Option<String> {
    let path = mount_root.join(".GamingRoot");
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_file() || meta.len() < 12 || meta.len() > 4096 {
        return None;
    }
    let mut buf = Vec::new();
    File::open(&path)
        .ok()?
        .take(4096)
        .read_to_end(&mut buf)
        .ok()?;
    if !buf.starts_with(b"RGBX") || buf.len() < 10 {
        return None;
    }
    // Header is 8 bytes (`RGBX` + u32 version/count), followed by NUL-terminated UTF-16LE folder name.
    let u16s: Vec<u16> = buf[8..]
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let decoded = decode_wide_slice(&u16s)
        .trim()
        .trim_matches(['\\', '/'])
        .to_string();
    if decoded.is_empty()
        || decoded.contains("..")
        || decoded.contains(':')
        || decoded.chars().any(char::is_control)
    {
        return None;
    }
    Some(decoded)
}

fn discover_xbox_launcher_install_path() -> Option<PathBuf> {
    let packages_key = open_reg_key_readonly(
        HKEY_CURRENT_USER,
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
        0,
    )?;
    for pkg_name in enum_subkey_names(&packages_key, MAX_LAUNCHER_SUBKEYS) {
        if !pkg_name
            .to_ascii_lowercase()
            .starts_with("microsoft.gamingapp_")
        {
            continue;
        }
        if let Some(sub) = open_reg_key_readonly(packages_key.0, &pkg_name, 0) {
            if let Some(root_str) = read_reg_string(&sub, "PackageRootFolder") {
                return Some(PathBuf::from(root_str));
            }
        }
    }
    None
}

const PROTECTED_APPX_PREFIXES: &[&str] = &[
    "windows.",
    "microsoft.windows",
    "microsoft.vclibs",
    "microsoft.ui.",
    "microsoft.net.",
    "microsoft.directx",
    "microsoft.gamingapp_",
    "microsoft.gamingservices",
    "microsoft.xbox",
    "microsoft.storepurchaseapp",
    "microsoft.windowsstore",
    "microsoft.desktopappinstaller",
    "microsoft.secHealthui",
    "microsoft.aad.",
    "microsoft.accounts",
    "microsoft.services.store",
    "microsoft.webmediaextensions",
    "microsoft.hevc",
    "microsoft.vp9",
    "microsoft.av1",
    "microsoft.edge",
];

/// Verifies that a current-user AppX/Store package full name is registered in HKCU AppModel
/// and is not a protected Windows, framework, inbox, Xbox platform, or runtime package.
#[cfg(test)]
fn is_removable_current_user_appx_package_registered(package_full_name: &str) -> bool {
    if !is_valid_appx_package_full_name(package_full_name) {
        return false;
    }
    let lower = package_full_name.to_ascii_lowercase();
    if PROTECTED_APPX_PREFIXES
        .iter()
        .any(|pfx| lower.starts_with(&pfx.to_ascii_lowercase()))
    {
        return false;
    }
    let subkey = format!(
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages\{package_full_name}"
    );
    open_reg_key_readonly(HKEY_CURRENT_USER, &subkey, 0).is_some()
}

/// Enumerates removable current-user AppX/Store package full names from HKCU AppModel Repository,
/// strictly excluding system, framework, inbox, Xbox platform, and Windows runtime packages.
fn collect_removable_current_user_appx_packages() -> Vec<String> {
    let Some(packages_key) = open_reg_key_readonly(
        HKEY_CURRENT_USER,
        r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages",
        0,
    ) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for pkg_name in enum_subkey_names(&packages_key, MAX_UNINSTALL_SUBKEYS_PER_HIVE) {
        if !is_valid_appx_package_full_name(&pkg_name) {
            continue;
        }
        let lower = pkg_name.to_ascii_lowercase();
        if PROTECTED_APPX_PREFIXES
            .iter()
            .any(|pfx| lower.starts_with(&pfx.to_ascii_lowercase()))
        {
            continue;
        }
        out.push(pkg_name);
    }
    out
}

fn match_xbox_appx_package_full_name(identity_name: &str, packages: &[String]) -> Option<String> {
    let prefix = format!("{}_", identity_name.trim().to_ascii_lowercase());
    if prefix.len() < 4 {
        return None;
    }
    let mut matches: Vec<&String> = packages
        .iter()
        .filter(|pkg| pkg.to_ascii_lowercase().starts_with(&prefix))
        .collect();
    if matches.len() == 1 {
        Some(matches.remove(0).clone())
    } else {
        None
    }
}

fn collect_xbox_games(volumes: &[VolumeInfo], out: &mut Vec<RawLauncherGameRecord>) {
    let launcher_install_location = discover_xbox_launcher_install_path();
    let user_appx_packages = collect_removable_current_user_appx_packages();
    let mut seen_dirs: HashSet<String> = HashSet::new();

    for vol in volumes {
        if vol.status != VolumeStatus::Ready {
            continue;
        }
        let mount_root = PathBuf::from(&vol.mount_point);
        let mut candidate_roots: Vec<PathBuf> = Vec::new();
        if let Some(custom_root) = read_gaming_root_folder_name(&mount_root) {
            candidate_roots.push(mount_root.join(custom_root));
        }
        candidate_roots.push(mount_root.join("XboxGames"));
        candidate_roots.push(mount_root.join("ModifiableWindowsApps"));

        let mut visited_roots: HashSet<String> = HashSet::new();
        for root_dir in candidate_roots {
            let root_key = normalize_path_key_for_os(&root_dir, HostOsFamily::Windows);
            if root_key.is_empty() || !visited_roots.insert(root_key) {
                continue;
            }
            let Some(canon_root) = expand_long_dir_path(&root_dir) else {
                continue;
            };
            let Ok(read_dir) = std::fs::read_dir(&canon_root) else {
                continue;
            };
            for entry in read_dir.flatten().take(MAX_XBOX_GAMES_PER_ROOT) {
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                if !ft.is_dir() || ft.is_symlink() {
                    continue;
                }
                let game_dir = entry.path();
                let Some(canon_game_dir) = expand_long_dir_path(&game_dir) else {
                    continue;
                };
                let dir_key = normalize_path_key_for_os(&canon_game_dir, HostOsFamily::Windows);
                if !seen_dirs.insert(dir_key) {
                    continue;
                }

                // Strictly require a real Xbox/GDK manifest file inside the game folder.
                let manifest_candidates = [
                    canon_game_dir.join("Content").join("MicrosoftGame.config"),
                    canon_game_dir.join("MicrosoftGame.config"),
                    canon_game_dir.join("Content").join("appxmanifest.xml"),
                    canon_game_dir.join("appxmanifest.xml"),
                ];
                let mut parsed_manifest = None;
                for mf in &manifest_candidates {
                    if let Some(xml) = read_bounded_utf8_file(mf, MAX_MANIFEST_FILE_BYTES) {
                        if let Some(parsed) = parse_xbox_game_manifest_xml(&xml) {
                            parsed_manifest = Some(parsed);
                            break;
                        }
                    }
                }
                let Some(ParsedXboxManifest {
                    identity_name,
                    display_name: maybe_title,
                    publisher,
                    store_id,
                }) = parsed_manifest
                else {
                    continue;
                };
                let folder_name = canon_game_dir
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| identity_name.clone());
                let display_name = maybe_title.unwrap_or(folder_name);

                let appx_package_full_name =
                    match_xbox_appx_package_full_name(&identity_name, &user_appx_packages);

                out.push(RawLauncherGameRecord {
                    launcher: AppLauncherKind::Xbox,
                    external_id: identity_name,
                    display_name,
                    publisher,
                    display_version: None,
                    install_location: canon_game_dir,
                    launcher_install_location: launcher_install_location.clone(),
                    store_id,
                    appx_package_full_name,
                    vendor_uninstaller_path: None,
                });
            }
        }
    }
}

/// Parses quoted key-value pairs from Valve VDF/ACF files (`libraryfolders.vdf` and `appmanifest_*.acf`).
pub(crate) fn parse_vdf_key_values(text: &str) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in text.lines() {
        let mut tokens: Vec<String> = Vec::new();
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '/' && chars.peek() == Some(&'/') {
                break;
            }
            if c == '"' {
                let mut val = String::new();
                while let Some(ch) = chars.next() {
                    if ch == '\\' {
                        if let Some(esc) = chars.next() {
                            match esc {
                                '\\' => val.push('\\'),
                                '"' => val.push('"'),
                                'n' => val.push('\n'),
                                't' => val.push('\t'),
                                other => {
                                    val.push('\\');
                                    val.push(other);
                                }
                            }
                        }
                    } else if ch == '"' {
                        break;
                    } else {
                        val.push(ch);
                    }
                }
                tokens.push(val);
            }
        }
        if tokens.len() >= 2 {
            pairs.push((tokens[0].clone(), tokens[1].clone()));
        }
    }
    pairs
}

fn collect_steam_games(out: &mut Vec<RawLauncherGameRecord>) {
    let steam_root_str = open_reg_key_readonly(HKEY_CURRENT_USER, r"Software\Valve\Steam", 0)
        .and_then(|k| read_reg_string(&k, "SteamPath"))
        .or_else(|| {
            open_reg_key_readonly(
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Valve\Steam",
                KEY_WOW64_32KEY,
            )
            .and_then(|k| read_reg_string(&k, "InstallPath"))
        });
    let Some(steam_root_raw) = steam_root_str else {
        return;
    };
    let steam_root = PathBuf::from(steam_root_raw.replace('/', "\\"));
    let Some(canon_steam_root) = expand_long_dir_path(&steam_root) else {
        return;
    };

    let mut library_roots: Vec<PathBuf> = vec![canon_steam_root.clone()];
    let vdf_path = canon_steam_root
        .join("steamapps")
        .join("libraryfolders.vdf");
    if let Some(vdf_text) = read_bounded_utf8_file(&vdf_path, MAX_MANIFEST_FILE_BYTES) {
        for (k, v) in parse_vdf_key_values(&vdf_text) {
            if k.eq_ignore_ascii_case("path") && !v.trim().is_empty() {
                let candidate = PathBuf::from(v.replace('/', "\\"));
                if let Some(canon_lib) = expand_long_dir_path(&candidate) {
                    library_roots.push(canon_lib);
                }
            }
        }
    }

    let mut seen_libs: HashSet<String> = HashSet::new();
    let mut seen_appids: HashSet<String> = HashSet::new();

    for lib_root in library_roots {
        let lib_key = normalize_path_key_for_os(&lib_root, HostOsFamily::Windows);
        if !seen_libs.insert(lib_key) {
            continue;
        }
        let steamapps = lib_root.join("steamapps");
        let Ok(read_dir) = std::fs::read_dir(&steamapps) else {
            continue;
        };
        for entry in read_dir.flatten().take(MAX_MANIFEST_FILES_PER_DIR) {
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let lower_name = file_name.to_ascii_lowercase();
            if !lower_name.starts_with("appmanifest_") || !lower_name.ends_with(".acf") {
                continue;
            }
            let Some(acf_text) = read_bounded_utf8_file(&entry.path(), MAX_MANIFEST_FILE_BYTES)
            else {
                continue;
            };
            let pairs = parse_vdf_key_values(&acf_text);
            let mut appid: Option<String> = None;
            let mut name: Option<String> = None;
            let mut installdir: Option<String> = None;
            for (k, v) in pairs {
                if k.eq_ignore_ascii_case("appid") && appid.is_none() {
                    appid = Some(v);
                } else if k.eq_ignore_ascii_case("name") && name.is_none() {
                    name = Some(v);
                } else if k.eq_ignore_ascii_case("installdir") && installdir.is_none() {
                    installdir = Some(v);
                }
            }
            let (Some(appid), Some(name), Some(installdir)) = (appid, name, installdir) else {
                continue;
            };
            let trimmed_id = appid.trim().to_string();
            if trimmed_id.is_empty()
                || trimmed_id.len() > 10
                || !trimmed_id.bytes().all(|b| b.is_ascii_digit())
                || trimmed_id == "228980"
            {
                continue;
            }
            let clean_dir = installdir.trim();
            if clean_dir.is_empty()
                || clean_dir.contains(['\\', '/', ':'])
                || clean_dir == "."
                || clean_dir == ".."
            {
                continue;
            }
            let game_path = steamapps.join("common").join(clean_dir);
            let Some(canon_game_path) = expand_long_dir_path(&game_path) else {
                continue;
            };
            if !seen_appids.insert(trimmed_id.clone()) {
                continue;
            }
            out.push(RawLauncherGameRecord {
                launcher: AppLauncherKind::Steam,
                external_id: trimmed_id,
                display_name: name.trim().to_string(),
                publisher: None,
                display_version: None,
                install_location: canon_game_path,
                launcher_install_location: Some(canon_steam_root.clone()),
                store_id: None,
                appx_package_full_name: None,
                vendor_uninstaller_path: None,
            });
        }
    }
}

fn collect_epic_games(out: &mut Vec<RawLauncherGameRecord>) {
    let launcher_dir = open_reg_key_readonly(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\Epic Games\EpicGamesLauncher",
        KEY_WOW64_32KEY,
    )
    .and_then(|k| read_reg_string(&k, "AppDataPath"))
    .map(PathBuf::from);

    let program_data = std::env::var_os("ProgramData")
        .map_or_else(|| PathBuf::from(r"C:\ProgramData"), PathBuf::from);
    let manifests_dir = program_data
        .join("Epic")
        .join("EpicGamesLauncher")
        .join("Data")
        .join("Manifests");
    let Ok(read_dir) = std::fs::read_dir(&manifests_dir) else {
        return;
    };

    let mut seen_ids: HashSet<String> = HashSet::new();
    for entry in read_dir.flatten().take(MAX_MANIFEST_FILES_PER_DIR) {
        let path = entry.path();
        let is_item_ext = match path.extension().and_then(|e| e.to_str()) {
            Some(ext) => ext.eq_ignore_ascii_case("item"),
            None => false,
        };
        if !is_item_ext {
            continue;
        }
        let Some(raw_json) = read_bounded_utf8_file(&path, MAX_MANIFEST_FILE_BYTES) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw_json) else {
            continue;
        };
        if val
            .get("bIsIncompleteInstall")
            .and_then(serde_json::Value::as_bool)
            == Some(true)
        {
            continue;
        }
        let Some(app_name) = val
            .get("AppName")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        if let Some(main_app) = val
            .get("MainGameAppName")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            if !main_app.eq_ignore_ascii_case(app_name) {
                continue;
            }
        }
        let Some(display_name) = val
            .get("DisplayName")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(install_raw) = val
            .get("InstallLocation")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let Some(canon_install) = expand_long_dir_path(Path::new(install_raw)) else {
            continue;
        };
        let ext_id = val
            .get("CatalogItemId")
            .and_then(serde_json::Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(app_name)
            .to_string();
        if !seen_ids.insert(ext_id.to_ascii_lowercase()) {
            continue;
        }
        let version = val
            .get("AppVersionString")
            .and_then(serde_json::Value::as_str)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        out.push(RawLauncherGameRecord {
            launcher: AppLauncherKind::EpicGames,
            external_id: ext_id,
            display_name: display_name.to_string(),
            publisher: None,
            display_version: version,
            install_location: canon_install,
            launcher_install_location: launcher_dir.clone(),
            store_id: None,
            appx_package_full_name: None,
            vendor_uninstaller_path: None,
        });
    }
}

fn collect_gog_games(out: &mut Vec<RawLauncherGameRecord>) {
    let Some(parent) = open_reg_key_readonly(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\GOG.com\Games",
        KEY_WOW64_32KEY,
    ) else {
        return;
    };
    let launcher_dir = open_reg_key_readonly(
        HKEY_LOCAL_MACHINE,
        r"SOFTWARE\WOW6432Node\GOG.com\GalaxyClient\paths",
        KEY_WOW64_32KEY,
    )
    .and_then(|k| read_reg_string(&k, "client"))
    .map(PathBuf::from);

    for sub_name in enum_subkey_names(&parent, MAX_LAUNCHER_SUBKEYS) {
        let Some(sub) = open_reg_key_readonly(parent.0, &sub_name, KEY_WOW64_32KEY) else {
            continue;
        };
        let Some(name) = read_reg_string(&sub, "gameName") else {
            continue;
        };
        let Some(raw_path) = read_reg_string(&sub, "path") else {
            continue;
        };
        let Some(canon_path) = expand_long_dir_path(Path::new(&raw_path)) else {
            continue;
        };
        let game_id = read_reg_string(&sub, "gameID").unwrap_or(sub_name);
        let vendor_uninstaller_path = ["unins000.exe", "unins001.exe"]
            .iter()
            .find_map(|name| verify_existing_regular_exe_path(&canon_path.join(name)));
        out.push(RawLauncherGameRecord {
            launcher: AppLauncherKind::GogGalaxy,
            external_id: game_id,
            display_name: name,
            publisher: None,
            display_version: read_reg_string(&sub, "ver"),
            install_location: canon_path,
            launcher_install_location: launcher_dir.clone(),
            store_id: None,
            appx_package_full_name: None,
            vendor_uninstaller_path,
        });
    }
}

/// Bounded read-only check for root-level kernel driver binaries (`.sys`), `.inf`+`.cat` driver
/// packages, or Windows driver installer tools (`dpinst*.exe`, `pnputil.exe`, `devcon.exe`) inside
/// a verified install directory. Checks only depth 0 plus any immediate `driver`/`drivers` subfolder
/// (skipping symlinks/reparse points) so normal user apps that bundle optional helper DLLs deeply in
/// nested subdirectories are not over-blocked.
fn directory_contains_root_driver_artifacts(dir: &Path) -> bool {
    const MAX_ROOT_ENTRIES: usize = 128;
    const MAX_DRIVER_SUBDIR_ENTRIES: usize = 64;

    let Some(canon_dir) = expand_long_dir_path(dir) else {
        return false;
    };
    let Ok(read_dir) = std::fs::read_dir(&canon_dir) else {
        return false;
    };

    let mut saw_inf = false;
    let mut saw_cat = false;
    let mut driver_subdirs: Vec<PathBuf> = Vec::new();

    for entry in read_dir.flatten().take(MAX_ROOT_ENTRIES) {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if ft.is_dir() {
            if matches!(name.as_str(), "driver" | "drivers" | "x64" | "amd64") {
                driver_subdirs.push(entry.path());
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        if name.ends_with(".sys")
            || name == "pnputil.exe"
            || name == "devcon.exe"
            || (name.starts_with("dpinst") && name.ends_with(".exe"))
        {
            return true;
        }
        if name.ends_with(".inf") {
            saw_inf = true;
        } else if name.ends_with(".cat") {
            saw_cat = true;
        }
        if saw_inf && saw_cat {
            return true;
        }
    }

    for sub in driver_subdirs {
        let Ok(sub_rd) = std::fs::read_dir(&sub) else {
            continue;
        };
        let mut sub_inf = false;
        let mut sub_cat = false;
        for entry in sub_rd.flatten().take(MAX_DRIVER_SUBDIR_ENTRIES) {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() || !ft.is_file() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(".sys") || (name.starts_with("dpinst") && name.ends_with(".exe")) {
                return true;
            }
            if name.ends_with(".inf") {
                sub_inf = true;
            } else if name.ends_with(".cat") {
                sub_cat = true;
            }
            if sub_inf && sub_cat {
                return true;
            }
        }
    }

    false
}

#[derive(Debug, Default)]
pub struct WindowsInstalledAppProvider;

impl WindowsInstalledAppProvider {
    pub fn new() -> Self {
        Self
    }
}

impl InstalledAppProvider for WindowsInstalledAppProvider {
    fn is_supported(&self) -> bool {
        true
    }

    fn collect_raw_inventory(&self, volumes: &[VolumeInfo]) -> RawInstalledInventory {
        let mut registry_apps = Vec::new();
        collect_uninstall_hive(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_WOW64_64KEY,
            "hklm64",
            &mut registry_apps,
        );
        collect_uninstall_hive(
            HKEY_LOCAL_MACHINE,
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            KEY_WOW64_32KEY,
            "hklm32",
            &mut registry_apps,
        );
        collect_uninstall_hive(
            HKEY_CURRENT_USER,
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            0,
            "hkcu",
            &mut registry_apps,
        );

        let mut launcher_games = Vec::new();
        collect_xbox_games(volumes, &mut launcher_games);
        collect_steam_games(&mut launcher_games);
        collect_epic_games(&mut launcher_games);
        collect_gog_games(&mut launcher_games);

        let steam_root = discover_steam_root_dir();
        let protocol_handlers = ProtocolHandlerStatus {
            msiexec_available: resolve_canonical_msiexec_exe().is_some(),
            package_manager_available: winrt_package_manager::is_available(),
            steam: verify_steam_handler(steam_root.as_deref()),
            xbox_app: verify_xbox_app_handler(),
            epic_games: verify_epic_handler(),
        };

        RawInstalledInventory {
            registry_apps,
            launcher_games,
            protocol_handlers,
            warnings: Vec::new(),
        }
    }

    fn verify_existing_directory(&self, path: &Path) -> Option<PathBuf> {
        expand_long_dir_path(path)
    }

    fn verify_existing_regular_exe(&self, path: &Path) -> Option<PathBuf> {
        verify_existing_regular_exe_path(path)
    }

    fn directory_contains_driver_artifacts(&self, path: &Path) -> bool {
        directory_contains_root_driver_artifacts(path)
    }

    fn execute_direct_uninstall(
        &self,
        plan: &DirectUninstallPlan,
    ) -> Result<DirectUninstallExecutionOutcome, LauncherHandoffError> {
        match plan {
            DirectUninstallPlan::MsiProductGuid { product_guid } => {
                if !is_valid_msi_product_guid(product_guid) {
                    return Err(LauncherHandoffError::DisallowedRoute(format!(
                        "Refused invalid MSI product GUID: '{product_guid}'."
                    )));
                }
                let msiexec = resolve_canonical_msiexec_exe().ok_or_else(|| {
                    LauncherHandoffError::LauncherNotInstalled(
                        "Windows Installer (msiexec.exe) could not be verified in System32.".into(),
                    )
                })?;
                // Interactive MSI uninstall only (`/X {GUID}` — NEVER `/qn`, `/quiet`, or `"runas"`).
                let params = format!("/X {}", product_guid.trim());
                let exit_code = shell_execute_exe_and_wait(&msiexec, Some(&params), None)?;
                Ok(DirectUninstallExecutionOutcome::Completed { exit_code })
            }
            DirectUninstallPlan::VerifiedVendorExe {
                executable_path,
                args,
                expected_install_location,
            } => {
                let canon_exe =
                    verify_existing_regular_exe_path(executable_path).ok_or_else(|| {
                        LauncherHandoffError::LauncherNotInstalled(format!(
                            "Verified app uninstaller no longer exists as a regular executable: {}",
                            executable_path.display()
                        ))
                    })?;
                let leaf = canon_exe
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(str::to_ascii_lowercase)
                    .unwrap_or_default();
                if DISALLOWED_HANDLER_BINARIES.contains(&leaf.as_str()) || leaf == "msiexec.exe" {
                    return Err(LauncherHandoffError::DisallowedRoute(format!(
                        "Refused disallowed executable target: '{leaf}'."
                    )));
                }
                if let Some(expected_dir) = expected_install_location {
                    let Some(canon_dir) = expand_long_dir_path(expected_dir) else {
                        return Err(LauncherHandoffError::LauncherNotInstalled(
                            "Expected install directory could no longer be verified before launching the uninstaller."
                                .into(),
                        ));
                    };
                    let exe_key = normalize_path_key_for_os(&canon_exe, HostOsFamily::Windows);
                    let dir_key = normalize_path_key_for_os(&canon_dir, HostOsFamily::Windows);
                    if !is_same_or_descendant_key(&exe_key, &dir_key) {
                        return Err(LauncherHandoffError::DisallowedRoute(
                            "Uninstaller executable resolved outside the verified install directory."
                                .into(),
                        ));
                    }
                }
                for arg in args {
                    if !is_safe_interactive_uninstaller_arg(arg) {
                        return Err(LauncherHandoffError::DisallowedRoute(format!(
                            "Refused unsafe or silent uninstaller argument: '{arg}'."
                        )));
                    }
                }
                let joined_args = if args.is_empty() {
                    None
                } else {
                    Some(format_win32_arg_list(args))
                };
                let working_dir = canon_exe.parent().map(Path::to_path_buf);
                let exit_code = shell_execute_exe_and_wait(
                    &canon_exe,
                    joined_args.as_deref(),
                    working_dir.as_deref(),
                )?;
                Ok(DirectUninstallExecutionOutcome::Completed { exit_code })
            }
            DirectUninstallPlan::SteamUninstallUri { uri } => {
                if !is_allowlisted_handoff_uri(uri) {
                    return Err(LauncherHandoffError::DisallowedRoute(format!(
                        "Refused disallowed protocol URI: '{uri}'."
                    )));
                }
                let steam_root = discover_steam_root_dir();
                if !verify_steam_handler(steam_root.as_deref()) {
                    return Err(LauncherHandoffError::LauncherNotInstalled(
                        "GRAVITY could not verify that the 'steam:' handler resolves to Steam on this PC."
                            .into(),
                    ));
                }
                let verb_w = to_wide_null(OsStr::new("open"));
                let uri_w = to_wide_null(OsStr::new(uri));
                // SAFETY: STA COM init + `ShellExecuteW("open")` on strictly allowlisted `steam://uninstall/<appid>`.
                let shell_res = unsafe {
                    let hr = CoInitializeEx(
                        null(),
                        (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
                    );
                    let should_uninit = hr == 0 || hr == 1;
                    let res = ShellExecuteW(
                        null_mut(),
                        verb_w.as_ptr(),
                        uri_w.as_ptr(),
                        null(),
                        null(),
                        SW_SHOWNORMAL,
                    );
                    if should_uninit {
                        CoUninitialize();
                    }
                    res as isize
                };
                if shell_res > 32 {
                    Ok(DirectUninstallExecutionOutcome::LaunchedInteractive)
                } else {
                    Err(LauncherHandoffError::LaunchFailed(format!(
                        "Windows could not open Steam's uninstall dialog '{uri}' (ShellExecuteW status {shell_res})."
                    )))
                }
            }
            DirectUninstallPlan::AppxPackageRemoval { package_full_name } => Err(
                LauncherHandoffError::DisallowedRoute(format!(
                    "Direct AppX/Store package removal for '{package_full_name}' is disabled to protect local game saves and personal data: Windows Package Manager (RemovePackageAsync) deletes local package AppData and restricts PreserveApplicationData to development-mode packages."
                )),
            ),
        }
    }
}

fn is_safe_interactive_uninstaller_arg(arg: &str) -> bool {
    let trimmed = arg.trim();
    if trimmed.is_empty() || trimmed.len() > 260 {
        return false;
    }
    if trimmed
        .chars()
        .any(|c| c.is_control() || matches!(c, '&' | '|' | ';' | '<' | '>' | '^' | '%' | '!' | '`'))
    {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    !matches!(
        lower.as_str(),
        "/s" | "-s"
            | "/silent"
            | "-silent"
            | "--silent"
            | "/verysilent"
            | "-verysilent"
            | "--verysilent"
            | "/q"
            | "-q"
            | "/qn"
            | "/qb"
            | "/quiet"
            | "-quiet"
            | "--quiet"
            | "/unattended"
            | "--unattended"
            | "/norestart"
            | "/forcerestart"
            | "/suppressmsgboxes"
            | "--no-prompt"
            | "-y"
            | "/y"
    )
}

fn format_win32_arg_list(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.chars().any(char::is_whitespace) || arg.contains('"') {
                format!("\"{}\"", arg.replace('"', "\\\""))
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Executes a verified canonical `.exe` directly with verb `"open"` (NEVER `"runas"`, NEVER shell)
/// via `ShellExecuteExW(SEE_MASK_NOCLOSEPROCESS)` and waits for its process handle to exit.
fn shell_execute_exe_and_wait(
    exe_path: &Path,
    params: Option<&str>,
    working_dir: Option<&Path>,
) -> Result<Option<i32>, LauncherHandoffError> {
    let verb_w = to_wide_null(OsStr::new("open"));
    let file_w = to_wide_null(exe_path.as_os_str());
    let params_w = params.map(|p| to_wide_null(OsStr::new(p)));
    let dir_w = working_dir.map(|d| to_wide_null(d.as_os_str()));

    let mut sei: SHELLEXECUTEINFOW = unsafe { zeroed() };
    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    sei.fMask = SEE_MASK_NOCLOSEPROCESS;
    sei.lpVerb = verb_w.as_ptr();
    sei.lpFile = file_w.as_ptr();
    sei.lpParameters = params_w.as_ref().map_or(null(), |v| v.as_ptr());
    sei.lpDirectory = dir_w.as_ref().map_or(null(), |v| v.as_ptr());
    sei.nShow = SW_SHOWNORMAL;

    // SAFETY: STA COM init + direct `ShellExecuteExW("open")` on a verified regular `.exe` (no shell).
    let (launched, last_err, h_proc): (bool, u32, HANDLE) = unsafe {
        let hr = CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        let should_uninit = hr == 0 || hr == 1;
        let ok = ShellExecuteExW(&mut sei) != 0;
        let err = if ok { 0 } else { GetLastError() };
        if should_uninit {
            CoUninitialize();
        }
        (ok, err, sei.hProcess)
    };

    if !launched {
        if last_err == ERROR_CANCELLED {
            return Err(LauncherHandoffError::LaunchFailed(
                "Uninstall was cancelled at the Windows confirmation prompt.".into(),
            ));
        }
        return Err(LauncherHandoffError::LaunchFailed(format!(
            "Windows could not start the official uninstaller (error {last_err})."
        )));
    }

    if h_proc.is_null() {
        return Ok(None);
    }

    // SAFETY: `h_proc` is an owned process handle from `SEE_MASK_NOCLOSEPROCESS`; wait and always close.
    let exit_code = unsafe {
        let wait = WaitForSingleObject(h_proc, INFINITE);
        let mut code: u32 = 0;
        let got = wait == WAIT_OBJECT_0 && GetExitCodeProcess(h_proc, &mut code) != 0;
        let _ = CloseHandle(h_proc);
        if got {
            Some(code as i32)
        } else {
            None
        }
    };
    Ok(exit_code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xbox_manifest_parser_accepts_verified_manifest_and_rejects_lookalike_xml() {
        let valid_xml = r#"<?xml version="1.0" encoding="utf-8"?>
<Game configVersion="1">
  <Identity Name="Activision.CallOfDuty" Publisher="CN=Activision Publishing" Version="1.0.0.0" />
  <StoreId>9P1234567890</StoreId>
  <ShellVisuals DefaultDisplayName="Call of Duty" />
</Game>"#;
        let parsed = parse_xbox_game_manifest_xml(valid_xml).expect("verified Xbox manifest");
        assert_eq!(parsed.identity_name, "Activision.CallOfDuty");
        assert_eq!(parsed.display_name.as_deref(), Some("Call of Duty"));
        assert_eq!(
            parsed.publisher.as_deref(),
            Some("CN=Activision Publishing")
        );
        assert_eq!(parsed.store_id.as_deref(), Some("9P1234567890"));

        // Lookalike XML without Identity or without Publisher/StoreId must be rejected!
        let missing_identity = r#"<Game><ShellVisuals DefaultDisplayName="Fake Game" /></Game>"#;
        assert!(parse_xbox_game_manifest_xml(missing_identity).is_none());

        let identity_only = r#"<Game><Identity Name="Fake.Only" /></Game>"#;
        assert!(parse_xbox_game_manifest_xml(identity_only).is_none());
    }

    #[test]
    fn steam_vdf_parser_extracts_escaped_library_paths_and_acf_fields() {
        let vdf = r#"
"libraryfolders"
{
    "0"
    {
        "path"      "C:\\Program Files (x86)\\Steam"
    }
    "1"
    {
        "path"      "D:\\SteamLibrary"
    }
}
"#;
        let pairs = parse_vdf_key_values(vdf);
        let paths: Vec<&str> = pairs
            .iter()
            .filter(|(k, _)| k == "path")
            .map(|(_, v)| v.as_str())
            .collect();
        assert_eq!(
            paths,
            vec![r"C:\Program Files (x86)\Steam", r"D:\SteamLibrary"]
        );

        let acf = r#"
"AppState"
{
    "appid"         "1938090"
    "name"          "Call of Duty"
    "installdir"    "Call of Duty HQ"
}
"#;
        let acf_pairs = parse_vdf_key_values(acf);
        assert!(acf_pairs
            .iter()
            .any(|(k, v)| k == "appid" && v == "1938090"));
        assert!(acf_pairs
            .iter()
            .any(|(k, v)| k == "installdir" && v == "Call of Duty HQ"));
    }

    #[test]
    fn command_executable_extractor_accepts_legit_launchers_and_rejects_shell_hijacks() {
        assert_eq!(
            extract_command_executable_path(r#""C:\Program Files (x86)\Steam\steam.exe" -- "%1""#),
            Some(PathBuf::from(r"C:\Program Files (x86)\Steam\steam.exe"))
        );
        assert_eq!(
            extract_command_executable_path(
                r#"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win32\EpicGamesLauncher.exe "%1""#
            ),
            Some(PathBuf::from(
                r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win32\EpicGamesLauncher.exe"
            ))
        );

        // Reject shell interpreters, script hosts, env expansion, relative paths, and control chars.
        assert!(extract_command_executable_path(r#"cmd.exe /c start "" "%1""#).is_none());
        assert!(
            extract_command_executable_path(r#""C:\Windows\System32\cmd.exe" /c calc.exe"#)
                .is_none()
        );
        assert!(extract_command_executable_path(
            r#""C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe" -Command "%1""#
        )
        .is_none());
        assert!(extract_command_executable_path(r#""%COMSPEC%" /c "%1""#).is_none());
        assert!(extract_command_executable_path(r"steam.exe %1").is_none());
        assert!(extract_command_executable_path(r#""C:\Tools\helper.bat" "%1""#).is_none());
        assert!(extract_command_executable_path("C:\\Program Files\\Steam\\steam.exe\n").is_some());
        assert!(
            extract_command_executable_path("C:\\Program Files\\Steam\\steam.exe\x00calc")
                .is_none()
        );
    }

    #[test]
    fn winrt_package_manager_activates_and_probes_nonexistent_package_readonly() {
        assert!(
            winrt_package_manager::is_available(),
            "Windows 10/11 combase WinRT PackageManager should activate cleanly"
        );
        assert!(
            !is_removable_current_user_appx_package_registered(
                "Gravity.NonExistentProbePkg_1.0.0.0_x64__8wekyb3d8bbwe"
            ),
            "Non-existent package must not be reported as registered"
        );
        assert!(
            !is_removable_current_user_appx_package_registered(
                "Microsoft.WindowsStore_22401.1401.0.0_x64__8wekyb3d8bbwe"
            ),
            "Protected Microsoft system/store prefix must never be treated as removable"
        );
    }

    #[test]
    fn refuses_disallowed_or_silent_uninstaller_args() {
        assert!(is_safe_interactive_uninstaller_arg("--uninstall"));
        assert!(is_safe_interactive_uninstaller_arg("/uninstall"));
        assert!(is_safe_interactive_uninstaller_arg("-uninstall"));
        assert!(!is_safe_interactive_uninstaller_arg("/S"));
        assert!(!is_safe_interactive_uninstaller_arg("/SILENT"));
        assert!(!is_safe_interactive_uninstaller_arg("/VERYSILENT"));
        assert!(!is_safe_interactive_uninstaller_arg("/qn"));
        assert!(!is_safe_interactive_uninstaller_arg("--quiet"));
        assert!(!is_safe_interactive_uninstaller_arg(
            "--uninstall & calc.exe"
        ));
        assert!(!is_safe_interactive_uninstaller_arg("%TEMP%\\evil.exe"));
    }

    #[test]
    fn refuses_direct_appx_package_removal_and_detects_root_driver_artifacts() {
        let provider = WindowsInstalledAppProvider::new();
        let res = provider.execute_direct_uninstall(&DirectUninstallPlan::AppxPackageRemoval {
            package_full_name: "38985CA0.COREBase_1.0.253.0_x64_ww_5bkah9njm3e9g".into(),
        });
        assert!(
            matches!(res, Err(LauncherHandoffError::DisallowedRoute(_))),
            "Direct AppX/Store RemovePackageAsync must fail closed to protect local saves and AppData"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let clean_app = dir.path().join("CleanApp");
        std::fs::create_dir_all(&clean_app).unwrap();
        std::fs::write(clean_app.join("app.exe"), b"MZ").unwrap();
        assert!(!directory_contains_root_driver_artifacts(&clean_app));

        let drv_app = dir.path().join("PacketFilter");
        std::fs::create_dir_all(&drv_app).unwrap();
        std::fs::write(drv_app.join("npcap.sys"), b"driver").unwrap();
        assert!(directory_contains_root_driver_artifacts(&drv_app));

        let inf_app = dir.path().join("UsbPackage");
        std::fs::create_dir_all(inf_app.join("drivers")).unwrap();
        std::fs::write(inf_app.join("drivers").join("dev.inf"), b"[Version]").unwrap();
        std::fs::write(inf_app.join("drivers").join("dev.cat"), b"cat").unwrap();
        assert!(directory_contains_root_driver_artifacts(&inf_app));
    }
}
