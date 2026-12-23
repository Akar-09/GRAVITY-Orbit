#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::ffi::OsStr;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Unambiguous suffix tag appended ONLY when a raw POSIX directory entry contains invalid UTF-8
/// byte sequences, guaranteeing that distinct raw byte names (for example `b"bad\x80.bin"` vs
/// `b"bad\xff.bin"`) never collide onto the same Unicode replacement character (`\u{FFFD}`) while
/// allowing IPC & safety guards to fail closed on lossy/non-UTF-8 targets.
pub const NON_UTF8_HEX_MARKER: &str = " [non-utf8:";

/// Encodes raw POSIX filename bytes into a collision-free UTF-8 display/index string:
/// - Valid UTF-8 is returned verbatim with `is_non_utf8 = false`.
/// - Invalid UTF-8 appends a deterministic lowercase hex digest of the exact raw bytes
///   (`"bad\u{FFFD}.bin [non-utf8:626164802e62696e]"`) and returns `is_non_utf8 = true`,
///   guaranteeing injectivity across any two distinct non-UTF-8 byte sequences.
pub fn encode_raw_unix_name_bytes(bytes: &[u8]) -> (String, bool) {
    if let Ok(valid) = std::str::from_utf8(bytes) {
        return (valid.to_string(), false);
    }
    let lossy = String::from_utf8_lossy(bytes);
    let mut hex = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    (format!("{lossy}{NON_UTF8_HEX_MARKER}{hex}]"), true)
}

/// Zero-allocation hot-path variant of [`encode_os_name_lossless`]: borrows valid UTF-8 filenames
/// directly (`Cow::Borrowed`) and allocates a collision-free raw-hex tagged string only when invalid
/// non-UTF-8 bytes are present on Unix.
pub fn encode_os_name_cow(os_name: &OsStr) -> (Cow<'_, str>, bool) {
    if let Some(valid) = os_name.to_str() {
        return (Cow::Borrowed(valid), false);
    }
    let (owned, non_utf8) = encode_os_name_lossless(os_name);
    (Cow::Owned(owned), non_utf8)
}

/// Encodes an `OsStr` filename into a collision-free UTF-8 string across platforms.
/// On Unix, inspects the raw underlying byte slice (`OsStrExt::as_bytes`) so distinct
/// non-UTF-8 filenames never collapse onto `\u{FFFD}`.
pub fn encode_os_name_lossless(os_name: &OsStr) -> (String, bool) {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        encode_raw_unix_name_bytes(os_name.as_bytes())
    }
    #[cfg(not(unix))]
    {
        match os_name.to_str() {
            Some(valid) => (valid.to_string(), false),
            None => (os_name.to_string_lossy().into_owned(), true),
        }
    }
}

/// Returns `true` if a path string contains GRAVITY's non-UTF-8 marker or a Unicode replacement
/// character (`\u{FFFD}`), signaling that exact byte-for-byte OS path resolution is uncertain.
pub fn has_non_utf8_placeholder_marker(raw: &str) -> bool {
    raw.contains(NON_UTF8_HEX_MARKER) || raw.contains('\u{FFFD}')
}

/// Cross-platform 128-bit file/directory object identity:
/// - Windows: `(u64::from(dwVolumeSerialNumber), 64-bit NTFS file index)`
/// - Linux / macOS: `(st_dev as u64, st_ino as u64)`
pub type FileObjectId = (u64, u64);

pub const WINDOWS_EPOCH_UNIX_DIFF_SECS: i64 = 11_644_473_600;

/// Converts a POSIX `(tv_sec, tv_nsec)` timestamp into 100-nanosecond ticks since `1601-01-01 UTC`
/// (matching Win32 `FILETIME` precision so shared staleness/TOCTOU checks remain uniform across OSes).
pub fn unix_timespec_to_filetime_100ns(secs: i64, nsecs: i64) -> u64 {
    let adjusted_secs = secs.saturating_add(WINDOWS_EPOCH_UNIX_DIFF_SECS);
    if adjusted_secs <= 0 {
        return 0;
    }
    let base_ticks = (adjusted_secs as u64).saturating_mul(10_000_000);
    let sub_ticks = if nsecs > 0 {
        (nsecs as u64).min(999_999_999) / 100
    } else {
        0
    };
    base_ticks.saturating_add(sub_ticks)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HostOsFamily {
    Windows,
    Linux,
    Macos,
}

impl Default for HostOsFamily {
    fn default() -> Self {
        Self::current()
    }
}

impl HostOsFamily {
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    pub fn from_os_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "windows" | "win32" => Self::Windows,
            "macos" | "darwin" | "osx" => Self::Macos,
            _ => Self::Linux,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Macos => "macos",
        }
    }

    pub const fn is_unix(self) -> bool {
        matches!(self, Self::Linux | Self::Macos)
    }

    pub const fn default_case_sensitive_paths(self) -> bool {
        matches!(self, Self::Linux)
    }

    pub const fn path_separator(self) -> char {
        match self {
            Self::Windows => '\\',
            Self::Linux | Self::Macos => '/',
        }
    }

    pub const fn path_separator_str(self) -> &'static str {
        match self {
            Self::Windows => "\\",
            Self::Linux | Self::Macos => "/",
        }
    }

    pub const fn os_display_name(self) -> &'static str {
        match self {
            Self::Windows => "Windows",
            Self::Linux => "Linux",
            Self::Macos => "macOS",
        }
    }

    pub const fn file_manager_name(self) -> &'static str {
        match self {
            Self::Windows => "File Explorer",
            Self::Linux => "File Manager",
            Self::Macos => "Finder",
        }
    }

    pub const fn reveal_action_label(self) -> &'static str {
        match self {
            Self::Windows => "Show in Explorer",
            Self::Linux => "Show in File Manager",
            Self::Macos => "Reveal in Finder",
        }
    }

    pub const fn trash_name(self) -> &'static str {
        match self {
            Self::Windows => "Recycle Bin",
            Self::Linux | Self::Macos => "Trash",
        }
    }

    pub const fn app_uninstall_guidance(self) -> &'static str {
        match self {
            Self::Windows => "Windows Settings > Apps",
            Self::Linux => "your Linux package manager (apt, dnf, Flatpak, or Snap)",
            Self::Macos => "Finder > Applications (or the application's uninstaller)",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformCapabilities {
    pub os_family: HostOsFamily,
    pub arch: String,
    pub path_separator: String,
    pub default_case_sensitive_paths: bool,
    pub supports_verified_manual_delete: bool,
    pub supports_verified_cleanup_delete: bool,
    pub supports_verified_quarantine: bool,
    pub supports_windows_app_uninstall: bool,
    pub supports_read_only_cleanup_inspection: bool,
    pub supports_system_tray: bool,
    pub supports_secure_ai_key_store: bool,
    pub os_display_name: String,
    pub file_manager_name: String,
    pub reveal_action_label: String,
    pub trash_name: String,
    pub destructive_read_only_reason: Option<String>,
}

impl PlatformCapabilities {
    pub fn for_host(
        os_family: HostOsFamily,
        arch: impl Into<String>,
        supports_system_tray: bool,
        supports_secure_ai_key_store: bool,
    ) -> Self {
        let verified_destructive = matches!(os_family, HostOsFamily::Windows);
        let destructive_read_only_reason = if verified_destructive {
            None
        } else {
            Some(format!(
                "In-app file deletion and Quarantine moves are held in fail-closed read-only mode on {} because POSIX directory-entry unlink/rename does not bind exclusively to an open file handle like Win32 SetFileInformationByHandle. Use {} to inspect items or move files to {} safely.",
                os_family.os_display_name(),
                os_family.reveal_action_label(),
                os_family.trash_name(),
            ))
        };

        Self {
            os_family,
            arch: arch.into(),
            path_separator: os_family.path_separator_str().to_string(),
            default_case_sensitive_paths: os_family.default_case_sensitive_paths(),
            supports_verified_manual_delete: verified_destructive,
            supports_verified_cleanup_delete: verified_destructive,
            supports_verified_quarantine: verified_destructive,
            supports_windows_app_uninstall: verified_destructive,
            supports_read_only_cleanup_inspection: true,
            supports_system_tray,
            supports_secure_ai_key_store,
            os_display_name: os_family.os_display_name().to_string(),
            file_manager_name: os_family.file_manager_name().to_string(),
            reveal_action_label: os_family.reveal_action_label().to_string(),
            trash_name: os_family.trash_name().to_string(),
            destructive_read_only_reason,
        }
    }
}

pub fn has_windows_drive_prefix(raw: &str) -> bool {
    let stripped = raw.strip_prefix(r"\\?\").unwrap_or(raw);
    let b = stripped.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
}

pub fn is_posix_rooted_str(raw: &str) -> bool {
    raw.starts_with('/') && !raw.starts_with("//")
}

/// Collapse duplicate `/` separators in a POSIX path while preserving leading `/`.
pub fn collapse_posix_slashes(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_slash = false;
    for ch in raw.chars() {
        if ch == '/' {
            if !prev_slash {
                out.push('/');
            }
            prev_slash = true;
        } else {
            out.push(ch);
            prev_slash = false;
        }
    }
    if out.len() > 1 && out.ends_with('/') {
        out.pop();
    }
    out
}

/// Normalizes a path into a canonical comparison key with explicit case-sensitivity control:
/// - Windows-style paths (`C:\...`, `\\?\C:\...`, `\\server\share`) normalize to `'\\'` separators,
///   trim trailing `'\\'` (`"C:\\"` -> `"c:"`), and fold ASCII case.
/// - POSIX-style paths (`/`, `/home/alice`, `/Volumes/CaseAPFS`) normalize to `'/'` separators,
///   preserve `"/"` as `"/"` (never `""`), preserve exact case when `case_sensitive` is `true`
///   (Linux and case-sensitive APFS), and fold ASCII case when `case_sensitive` is `false`.
pub fn normalize_path_key_with_case(
    p: &Path,
    os_family: HostOsFamily,
    case_sensitive: bool,
) -> String {
    let raw = p.to_string_lossy();
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if is_posix_rooted_str(trimmed) || (os_family.is_unix() && trimmed.starts_with('/')) {
        let collapsed = collapse_posix_slashes(trimmed);
        if case_sensitive {
            collapsed
        } else {
            collapsed.to_ascii_lowercase()
        }
    } else if has_windows_drive_prefix(trimmed)
        || trimmed.starts_with(r"\\")
        || trimmed.starts_with("//")
    {
        let trimmed_ext = trimmed
            .strip_prefix(r"\\?\UNC\")
            .map(|rest| format!(r"\\{rest}"))
            .or_else(|| trimmed.strip_prefix(r"\\?\").map(str::to_string))
            .unwrap_or_else(|| trimmed.to_string());
        let unified = trimmed_ext.replace('/', "\\");
        unified.trim_end_matches('\\').to_ascii_lowercase()
    } else if os_family.is_unix() {
        let collapsed = collapse_posix_slashes(trimmed);
        if case_sensitive {
            collapsed
        } else {
            collapsed.to_ascii_lowercase()
        }
    } else {
        let unified = trimmed.replace('/', "\\");
        unified.trim_end_matches('\\').to_ascii_lowercase()
    }
}

/// Normalizes a path into a canonical comparison key using the host OS family's default case policy.
pub fn normalize_path_key_for_os(p: &Path, os_family: HostOsFamily) -> String {
    normalize_path_key_with_case(p, os_family, os_family.default_case_sensitive_paths())
}

/// Strips `root_key` from `target_key` if `target_key` equals `root_key` (returning `Some("")`)
/// or resides strictly inside `root_key` (returning `Some(relative_without_leading_sep)`).
pub fn strip_root_path_key<'a>(target_key: &'a str, root_key: &str) -> Option<&'a str> {
    if target_key.is_empty() || root_key.is_empty() {
        return None;
    }
    if target_key == root_key {
        return Some("");
    }
    if root_key == "/" {
        return target_key.strip_prefix('/');
    }
    let sep = if root_key.starts_with('/') { '/' } else { '\\' };
    let rest = target_key.strip_prefix(root_key)?;
    rest.strip_prefix(sep)
}

pub fn is_same_or_descendant_key(target_key: &str, protected_root_key: &str) -> bool {
    strip_root_path_key(target_key, protected_root_key).is_some()
}

pub fn path_keys_overlap(a: &str, b: &str) -> bool {
    is_same_or_descendant_key(a, b) || is_same_or_descendant_key(b, a)
}

/// Joins a mount point (such as `"C:\\"`, `"/"`, or `"/Volumes/Data"`) with a volume-relative path
/// using the mount point's native separator without producing `"/\\"` or `"//"`.
pub fn join_mount_and_relative_display(mount_point: &str, relative_path: &str) -> String {
    if is_posix_rooted_str(mount_point) {
        let clean_rel = relative_path.trim_start_matches(['/', '\\']);
        if mount_point == "/" {
            if clean_rel.is_empty() {
                "/".to_string()
            } else {
                format!("/{clean_rel}")
            }
        } else {
            let base = mount_point.trim_end_matches('/');
            if clean_rel.is_empty() {
                base.to_string()
            } else {
                format!("{base}/{clean_rel}")
            }
        }
    } else {
        let clean_rel = relative_path.trim_start_matches(['\\', '/']);
        if clean_rel.is_empty() {
            if mount_point.ends_with('\\') {
                mount_point.to_string()
            } else {
                format!("{mount_point}\\")
            }
        } else if mount_point.ends_with('\\') {
            format!("{mount_point}{clean_rel}")
        } else {
            format!("{mount_point}\\{clean_rel}")
        }
    }
}

/// Appends one direct child entry name onto an existing directory display path (`"C:\\"`, `"/"`,
/// `"/home/alice"`, or `"C:\\Users\\Alice"`).
pub fn join_child_display_path(parent_display: &str, child_name: &str) -> String {
    if is_posix_rooted_str(parent_display) {
        if parent_display == "/" {
            format!("/{child_name}")
        } else {
            format!("{}/{child_name}", parent_display.trim_end_matches('/'))
        }
    } else if parent_display.ends_with('\\') || parent_display.ends_with('/') {
        format!("{parent_display}{child_name}")
    } else {
        format!("{parent_display}\\{child_name}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_posix_and_windows_path_keys_without_collapsing_root_or_linux_case() {
        assert_eq!(
            normalize_path_key_for_os(Path::new("/"), HostOsFamily::Linux),
            "/"
        );
        assert_eq!(
            normalize_path_key_for_os(Path::new("///"), HostOsFamily::Macos),
            "/"
        );
        assert_eq!(
            normalize_path_key_for_os(Path::new("/home/alice/Report.tar/"), HostOsFamily::Linux),
            "/home/alice/Report.tar"
        );
        assert_ne!(
            normalize_path_key_for_os(Path::new("/home/alice/Report.tar"), HostOsFamily::Linux),
            normalize_path_key_for_os(Path::new("/home/alice/report.tar"), HostOsFamily::Linux),
        );
        assert_eq!(
            normalize_path_key_for_os(Path::new("/Users/Alice/Movies/"), HostOsFamily::Macos),
            "/users/alice/movies"
        );
        assert_eq!(
            normalize_path_key_for_os(Path::new(r"\\?\C:\Users\Alice\"), HostOsFamily::Windows),
            r"c:\users\alice"
        );
        assert_eq!(
            normalize_path_key_for_os(Path::new(r"C:\"), HostOsFamily::Linux),
            "c:"
        );

        assert_eq!(strip_root_path_key("/", "/"), Some(""));
        assert_eq!(
            strip_root_path_key("/home/alice/clip.mp4", "/"),
            Some("home/alice/clip.mp4")
        );
        assert_eq!(
            strip_root_path_key("/Volumes/Data/clip.mp4", "/Volumes/Data"),
            Some("clip.mp4")
        );
        assert_eq!(strip_root_path_key("/Volumes/Data2", "/Volumes/Data"), None);
        assert!(is_same_or_descendant_key("/usr/bin/bash", "/usr"));
        assert!(!is_same_or_descendant_key("/usr_local/bin", "/usr"));

        assert_eq!(join_mount_and_relative_display("/", ""), "/");
        assert_eq!(
            join_mount_and_relative_display("/", "home/alice"),
            "/home/alice"
        );
        assert_eq!(
            join_mount_and_relative_display("/Volumes/Media", "Videos/clip.mov"),
            "/Volumes/Media/Videos/clip.mov"
        );
        assert_eq!(
            join_mount_and_relative_display(r"C:\", r"Users\Alice"),
            r"C:\Users\Alice"
        );
    }

    #[test]
    fn preserves_case_sensitive_apfs_keys_and_collision_free_non_utf8_names() {
        // 1. Case-sensitive APFS volume on macOS keeps `Report.tar` vs `report.tar` distinct!
        let upper = normalize_path_key_with_case(
            Path::new("/Volumes/CaseAPFS/Report.tar"),
            HostOsFamily::Macos,
            true,
        );
        let lower = normalize_path_key_with_case(
            Path::new("/Volumes/CaseAPFS/report.tar"),
            HostOsFamily::Macos,
            true,
        );
        assert_eq!(upper, "/Volumes/CaseAPFS/Report.tar");
        assert_eq!(lower, "/Volumes/CaseAPFS/report.tar");
        assert_ne!(upper, lower);

        // 2. Non-UTF-8 Linux byte sequences NEVER collapse onto the same `\u{FFFD}` name
        let (a_name, a_non_utf8) = encode_raw_unix_name_bytes(b"bad_\x80.bin");
        let (b_name, b_non_utf8) = encode_raw_unix_name_bytes(b"bad_\xff.bin");
        let (ok_name, ok_non_utf8) = encode_raw_unix_name_bytes(b"normal_video.mp4");

        assert!(a_non_utf8);
        assert!(b_non_utf8);
        assert!(!ok_non_utf8);
        assert_eq!(ok_name, "normal_video.mp4");
        assert_ne!(a_name, b_name);
        assert!(has_non_utf8_placeholder_marker(&a_name));
        assert!(has_non_utf8_placeholder_marker(&b_name));
        assert!(!has_non_utf8_placeholder_marker(&ok_name));
    }
}
