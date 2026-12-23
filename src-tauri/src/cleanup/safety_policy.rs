#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};

use crate::cleanup::preview::{
    classify_documented_disposable_temp_file, classify_known_temp_directory_on_mount_for_os,
    verified_stale_modified_age_secs, HighConfidenceTempVerdict, TempLocationKind,
};
use crate::domain::cleanup::{
    CleanupEntryKind, FileSafetyClass, FileSafetyInspectionItem, FileSafetyReasonCode,
    ManualDeleteBlockReason, DEFAULT_TEMP_STALE_HOURS,
};
use crate::domain::explorer::{ScannedFileGroup, ScannedSafetyHint};
use crate::domain::platform::{
    is_same_or_descendant_key, normalize_path_key_for_os, path_keys_overlap, strip_root_path_key,
    FileObjectId, HostOsFamily,
};
use crate::platform::{CleanupFsError, CleanupFsOps, CleanupNodeProbe, SafetyEnvironmentSnapshot};

pub const MAX_SAFETY_BATCH_PATHS: usize = 250;
pub const MAX_FOLDER_BROWSE_VERIFY_ENTRIES: usize = 4_000;
pub const MAX_FOLDER_EXEC_VERIFY_ENTRIES: usize = 25_000;
const MAX_FOLDER_VERIFY_DEPTH: usize = 64;

pub const READ_ONLY_DETAIL_HEADLINE: &str = "This item can't be removed in GRAVITY.";
pub const ELIGIBLE_USER_DETAIL_HEADLINE: &str = "Ordinary user file — manual selection only.";
pub const ELIGIBLE_FOLDER_DETAIL_HEADLINE: &str =
    "Verified personal folder — Recycle Bin default, permanent deletion optional.";
pub const ELIGIBLE_STANDALONE_APP_DETAIL_HEADLINE: &str =
    "Verified standalone/portable app folder — Recycle Bin default, permanent deletion optional.";
pub const ELIGIBLE_TEMP_DETAIL_HEADLINE: &str =
    "Recognized temporary file — eligible after confirmation.";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryPolicyPurpose {
    CleanupScope,
    QuarantineVault,
    RestoreDestination,
    PersonalDataRoot,
}

#[derive(Debug, Clone)]
pub struct SafetyPolicyContext<'a> {
    pub expected_volume_id: &'a str,
    pub mount_root: &'a Path,
    pub app_local_data_dir: &'a Path,
    pub active_quarantine_root: &'a Path,
    pub default_quarantine_root: &'a Path,
    pub env: &'a SafetyEnvironmentSnapshot,
    /// Explicitly verified personal data directories registered by the current user (e.g. on secondary volumes).
    pub verified_personal_roots: &'a [PathBuf],
    /// Verified installation directories of registered Windows applications and managed games.
    /// Kept out of raw file/folder deletion so users uninstall them through their verified uninstaller.
    pub registered_app_install_dirs: &'a [PathBuf],
    /// Optional per-test overrides when testing synthetic user profiles on a mock mount root.
    pub current_user_profile_override: Option<&'a Path>,
    pub system_temp_override: Option<&'a Path>,
    /// True when `<mount_root>\Windows` exists on the target volume (identifies OS volumes,
    /// including secondary dual-boot or recovery Windows installations).
    pub volume_has_windows_dir: bool,
}

impl<'a> SafetyPolicyContext<'a> {
    pub const fn os_family(&self) -> HostOsFamily {
        self.env.os_family
    }

    pub fn norm_key(&self, p: &Path) -> String {
        normalize_path_key_for_os(p, self.env.os_family)
    }

    pub fn effective_current_user_profile(&self) -> Option<PathBuf> {
        if let Some(ov) = self.current_user_profile_override {
            return Some(ov.to_path_buf());
        }
        self.env.current_user_profile_dir.clone()
    }

    pub fn effective_system_temp(&self) -> Option<PathBuf> {
        if let Some(ov) = self.system_temp_override {
            return Some(ov.to_path_buf());
        }
        self.env.system_temp_dir.clone()
    }

    /// Returns the verified personal folder roots eligible for manual user-file review:
    /// resolved Known Personal Folders / XDG / macOS personal directories for the current user
    /// plus explicitly verified personal data directories.
    pub fn effective_approved_personal_roots(&self) -> Vec<PathBuf> {
        let mut roots: Vec<PathBuf> = Vec::new();
        let using_legacy_profile_override = match (
            self.current_user_profile_override,
            self.env.current_user_profile_dir.as_deref(),
        ) {
            (Some(ov), Some(env_prof)) => self.norm_key(ov) != self.norm_key(env_prof),
            (Some(_), None) => true,
            (None, _) => false,
        };

        if using_legacy_profile_override {
            if let Some(ov) = self.current_user_profile_override {
                let default_subs: &[&str] = match self.env.os_family {
                    HostOsFamily::Macos => &[
                        "Desktop",
                        "Documents",
                        "Downloads",
                        "Movies",
                        "Music",
                        "Pictures",
                    ],
                    HostOsFamily::Linux => &[
                        "Desktop",
                        "Documents",
                        "Downloads",
                        "Music",
                        "Pictures",
                        "Videos",
                    ],
                    HostOsFamily::Windows => &[
                        "Desktop",
                        "Documents",
                        "Downloads",
                        "Music",
                        "Pictures",
                        "Videos",
                        "Saved Games",
                        "OneDrive",
                    ],
                };
                for sub in default_subs {
                    roots.push(ov.join(sub));
                }
            }
        } else {
            roots.extend(self.env.current_user_approved_known_dirs.iter().cloned());
        }

        for extra in self.verified_personal_roots {
            roots.push(extra.clone());
        }
        roots
    }

    /// Pure structural check (used for zero-I/O scan-tree grouping) returning true only when
    /// `path` is a strict descendant of an approved Known Personal Folder or verified personal root
    /// on `mount_root`. Live safety checks re-verify canonical paths and directory attributes on disk.
    pub fn path_is_within_approved_personal_root(&self, path: &Path, mount_root: &Path) -> bool {
        let path_key = self.norm_key(path);
        let mount_key = self.norm_key(mount_root);
        if path_key.is_empty() || mount_key.is_empty() {
            return false;
        }
        for root in self.effective_approved_personal_roots() {
            let root_key = self.norm_key(&root);
            if root_key.is_empty() || root_key == mount_key {
                continue;
            }
            if root_applies_to_mount(&root_key, &mount_key)
                && path_key != root_key
                && is_same_or_descendant_key(&path_key, &root_key)
            {
                return true;
            }
        }
        false
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetectedGameInfo {
    pub game_title: String,
    pub launcher_name: String,
    pub badge_label: String,
    pub uninstall_guidance: String,
}

#[derive(Debug, Clone)]
pub struct VerifiedLiveFileIdentity {
    pub entry_kind: CleanupEntryKind,
    pub canonical_mount_path: PathBuf,
    pub canonical_host_path: PathBuf,
    pub file_id: FileObjectId,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub item_count: u64,
    pub files_count: u64,
    pub dirs_count: u64,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
    pub hardlink_count: u32,
}

#[derive(Debug, Clone)]
pub struct LiveFileSafetyVerdict {
    pub item: FileSafetyInspectionItem,
    pub verified_identity: Option<VerifiedLiveFileIdentity>,
}

const PAGING_AND_KERNEL_FILES: &[&str] = &[
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "dumpstack.log",
    "dumpstack.log.tmp",
    "memory.dmp",
];

const NTFS_METADATA_NAMES: &[&str] = &[
    "system volume information",
    "$recycle.bin",
    "recycler",
    "$extend",
    "$mft",
    "$mftmirr",
    "$logfile",
    "$volume",
    "$attrdef",
    "$bitmap",
    "$boot",
    "$badclus",
    "$secure",
    "$upcase",
    "$quota",
    "$objid",
    "$reparse",
];

const WINDOWS_OS_AND_BOOT_TOP_DIRS: &[&str] = &[
    "windows",
    "windows.old",
    "winnt",
    "boot",
    "efi",
    "recovery",
    "$winreagent",
    "$windows.~bt",
    "$windows.~ws",
    "$sysreset",
    "config.msi",
    "msocache",
    "perflogs",
    "system.sav",
    "swsetup",
];

const WINDOWS_BOOT_ROOT_FILES: &[&str] = &[
    "bootmgr",
    "bootnxt",
    "bootsect.bak",
    "bcd",
    "bcd.log",
    "bcd.log1",
    "bcd.log2",
    "ntldr",
    "nTDETECT.COM",
    "ntdetect.com",
    "io.sys",
    "msdos.sys",
    "autoexec.bat",
    "config.sys",
    "winre.wim",
    "boot.sdi",
];

const INSTALLED_APP_TOP_DIRS: &[&str] = &[
    "program files",
    "program files (x86)",
    "programdata",
    "windowsapps",
    "wpsystem",
    "wudownloadcache",
    "msixvc",
    "chocolatey",
];

const BUILTIN_SYSTEM_PROFILE_NAMES: &[&str] = &[
    "default",
    "default user",
    "all users",
    "defaultapppool",
    "systemprofile",
    "localservice",
    "networkservice",
];

const LEGACY_PROFILE_JUNCTION_NAMES: &[&str] = &[
    "application data",
    "cookies",
    "local settings",
    "my documents",
    "nethood",
    "printhood",
    "recent",
    "sendto",
    "start menu",
    "templates",
];

const RESERVED_DOS_DEVICE_STEMS: &[&str] = &[
    "con", "prn", "aux", "nul", "conin$", "conout$", "com1", "com2", "com3", "com4", "com5",
    "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8",
    "lpt9",
];

/// Validates raw path syntax before touching the filesystem:
/// rejects empty/relative strings, control/NUL bytes, UNC/device namespaces, alternate data
/// streams (`:` after drive letter), `.`/`..` traversal segments, trailing dots/spaces on any
/// segment, and reserved DOS device aliases.
pub fn validate_raw_path_hygiene(raw: &str) -> Result<(), String> {
    validate_raw_path_hygiene_for_os(raw, HostOsFamily::current())
}

pub fn validate_raw_path_hygiene_for_os(raw: &str, os_family: HostOsFamily) -> Result<(), String> {
    if raw.trim().is_empty() {
        return Err("File path is empty.".into());
    }
    if os_family.is_unix() {
        if crate::domain::platform::has_non_utf8_placeholder_marker(raw) {
            return Err(
                "Path contains non-UTF-8 byte placeholders and cannot be targeted for file actions."
                    .into(),
            );
        }
        if raw.chars().any(|c| c == '\0' || c.is_control()) {
            return Err("Path contains invalid control characters.".into());
        }
        if !raw.starts_with('/') {
            return Err(
                "Path must be an absolute local POSIX path starting with '/' (for example /home/user/Videos/file.mp4)."
                    .into(),
            );
        }
        if raw.starts_with("//") {
            return Err("Network or double-slash alias paths are blocked in GRAVITY.".into());
        }
        for seg in raw.split('/') {
            if seg.is_empty() {
                continue;
            }
            if seg == "." || seg == ".." {
                return Err(
                    "Relative path traversal segments ('.' or '..') are not allowed.".into(),
                );
            }
        }
        return Ok(());
    }

    if raw.starts_with(char::is_whitespace) || raw.ends_with(' ') {
        return Err(
            "Path segments cannot have leading whitespace or trailing spaces on Windows.".into(),
        );
    }
    let trimmed = raw;
    if trimmed.chars().any(|c| c == '\0' || c.is_control()) {
        return Err("Path contains invalid control characters.".into());
    }

    // Reject device & UNC namespaces (`\\.\`, `\\?\UNC\`, `\\?\Volume{`, `\\?\GLOBALROOT`, `\\server\share`).
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with(r"\\.\")
        || lower.starts_with("//./")
        || lower.starts_with(r"\\?\unc\")
        || lower.starts_with(r"\\?\volume")
        || lower.starts_with(r"\\?\globalroot")
    {
        return Err("Device and UNC alias paths are blocked in GRAVITY.".into());
    }

    let without_verbatim = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    if without_verbatim.starts_with(r"\\") || without_verbatim.starts_with("//") {
        return Err("Network UNC paths are not supported in GRAVITY.".into());
    }

    let bytes = without_verbatim.as_bytes();
    if bytes.len() < 3
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || (bytes[2] != b'\\' && bytes[2] != b'/')
    {
        return Err(
            "Path must be an absolute local drive path (for example D:\\Folder\\file.ext).".into(),
        );
    }

    let after_drive = &without_verbatim[2..];
    // Reject NTFS Alternate Data Streams (`file.txt:stream` or `folder:stream`).
    if after_drive.contains(':') {
        return Err("NTFS alternate data streams cannot be targeted in GRAVITY.".into());
    }

    for raw_seg in after_drive.split(['\\', '/']) {
        if raw_seg.is_empty() {
            continue;
        }
        if raw_seg == "." || raw_seg == ".." {
            return Err("Relative path traversal segments ('.' or '..') are not allowed.".into());
        }
        if raw_seg.ends_with('.') || raw_seg.ends_with(' ') {
            return Err(
                "Path segments ending with trailing dots or spaces are unsafe aliases on Windows."
                    .into(),
            );
        }
        let stem_lower = raw_seg
            .split('.')
            .next()
            .unwrap_or(raw_seg)
            .to_ascii_lowercase();
        if RESERVED_DOS_DEVICE_STEMS.contains(&stem_lower.as_str()) {
            return Err(format!(
                "Reserved Windows device name ('{raw_seg}') cannot be targeted."
            ));
        }
    }

    Ok(())
}

pub fn path_contains_potential_8dot3_alias(raw: &str) -> bool {
    if raw.trim().starts_with('/') {
        return false;
    }
    let without_verbatim = raw.trim().strip_prefix(r"\\?\").unwrap_or(raw.trim());
    let after_drive = without_verbatim.get(2..).unwrap_or(without_verbatim);
    for seg in after_drive.split(['\\', '/']) {
        let stem = seg.split('.').next().unwrap_or(seg);
        if let Some(tilde_pos) = stem.rfind('~') {
            let digits = &stem[tilde_pos + 1..];
            if tilde_pos >= 1
                && !digits.is_empty()
                && digits.len() <= 4
                && digits.chars().all(|c| c.is_ascii_digit())
            {
                return true;
            }
        }
    }
    false
}

/// Returns `true` when `discovered_root` belongs to the volume rooted at `mount_key` (and is not
/// merely an ancestor of a synthetic nested test `mount_key`).
fn root_applies_to_mount(root_key: &str, mount_key: &str) -> bool {
    is_same_or_descendant_key(root_key, mount_key)
}

fn is_chkdsk_found_dir(seg_lower: &str) -> bool {
    if let Some(rest) = seg_lower.strip_prefix("found.") {
        !rest.is_empty() && rest.len() <= 4 && rest.chars().all(|c| c.is_ascii_digit())
    } else {
        false
    }
}

fn is_registry_hive_leaf(leaf_lower: &str) -> bool {
    leaf_lower == "ntuser.dat"
        || leaf_lower.starts_with("ntuser.dat.log")
        || leaf_lower == "ntuser.ini"
        || leaf_lower == "ntuser.pol"
        || leaf_lower == "usrclass.dat"
        || leaf_lower.starts_with("usrclass.dat.log")
        || leaf_lower.ends_with(".regtrans-ms")
        || (leaf_lower.starts_with("ntuser.dat{") && leaf_lower.ends_with(".tm.blf"))
        || (leaf_lower.starts_with("usrclass.dat{") && leaf_lower.ends_with(".tm.blf"))
}

/// Detects managed game installations across Xbox / Microsoft Store, Steam, Epic Games,
/// GOG Galaxy, EA App / Origin, Ubisoft Connect, Battle.net, and Riot Games on ANY drive.
pub fn detect_managed_game_from_segments(
    orig_segs: &[&str],
    lower_segs: &[String],
) -> Option<DetectedGameInfo> {
    if lower_segs.is_empty() {
        return None;
    }

    let make = |title: &str, launcher: &str, short_launcher: &str| DetectedGameInfo {
        game_title: title.to_string(),
        launcher_name: launcher.to_string(),
        badge_label: format!("Protected • Uninstall through {short_launcher}"),
        uninstall_guidance: format!(
            "To free space safely without breaking {title}, uninstall it through {launcher}."
        ),
    };

    // 1. Xbox / Microsoft Gaming Services (`\XboxGames\<Title>\...`, `\ModifiableWindowsApps\<Title>\...`)
    if matches!(
        lower_segs[0].as_str(),
        "xboxgames" | "modifiablewindowsapps"
    ) && orig_segs.len() >= 2
    {
        let title = if orig_segs.len() >= 3 || !orig_segs[1].contains('.') {
            orig_segs[1]
        } else {
            "this game"
        };
        return Some(make(title, "the Xbox app", "Xbox"));
    }

    // 2. Steam (`...\steamapps\common\<Game>\...` or `...\steamapps\(downloading|shadercache|workshop)\...`)
    for idx in 0..lower_segs.len() {
        if lower_segs[idx] == "steamapps" {
            if idx + 2 < lower_segs.len() && lower_segs[idx + 1] == "common" {
                let title = orig_segs[idx + 2];
                return Some(make(title, "Steam", "Steam"));
            }
            if idx + 1 < lower_segs.len()
                && matches!(
                    lower_segs[idx + 1].as_str(),
                    "downloading" | "shadercache" | "workshop" | "compatdata"
                )
            {
                return Some(make("Steam game data", "Steam", "Steam"));
            }
        }
    }

    // 3. Epic Games (`...\Epic Games\<Game>\...` or `\EpicGames\<Game>\...`)
    for idx in 0..lower_segs.len() {
        if matches!(lower_segs[idx].as_str(), "epic games" | "epicgames")
            && idx + 2 <= orig_segs.len()
            && idx + 1 < orig_segs.len()
        {
            let candidate = orig_segs[idx + 1];
            let cand_lower = &lower_segs[idx + 1];
            if !matches!(
                cand_lower.as_str(),
                "launcher" | "directxredist" | "epic online services"
            ) {
                return Some(make(candidate, "the Epic Games Launcher", "Epic Games"));
            }
        }
    }

    // 4. GOG Galaxy (`...\GOG Galaxy\Games\<Game>\...` or `\GOG Games\<Game>\...`)
    for idx in 0..lower_segs.len() {
        if lower_segs[idx] == "gog games" && idx + 1 < orig_segs.len() {
            return Some(make(orig_segs[idx + 1], "GOG Galaxy", "GOG Galaxy"));
        }
        if lower_segs[idx] == "gog galaxy"
            && idx + 2 < orig_segs.len()
            && lower_segs[idx + 1] == "games"
        {
            return Some(make(orig_segs[idx + 2], "GOG Galaxy", "GOG Galaxy"));
        }
    }

    // 5. EA App / Origin (`\EA Games\<Game>\...`, `\Origin Games\<Game>\...`)
    for idx in 0..lower_segs.len() {
        if matches!(lower_segs[idx].as_str(), "ea games" | "origin games")
            && idx + 1 < orig_segs.len()
        {
            return Some(make(orig_segs[idx + 1], "the EA app", "EA app"));
        }
    }

    // 6. Ubisoft Connect (`...\Ubisoft Game Launcher\games\<Game>\...`)
    for idx in 0..lower_segs.len() {
        if lower_segs[idx] == "ubisoft game launcher"
            && idx + 2 < orig_segs.len()
            && lower_segs[idx + 1] == "games"
        {
            return Some(make(
                orig_segs[idx + 2],
                "Ubisoft Connect",
                "Ubisoft Connect",
            ));
        }
    }

    // 7. Battle.net (`\Battle.net\<Game>\...` where `<Game>` is not the `Battle.net` client dir itself)
    for idx in 0..lower_segs.len() {
        if lower_segs[idx] == "battle.net" && idx + 2 < orig_segs.len() {
            let sub = &lower_segs[idx + 1];
            if !matches!(sub.as_str(), "agent" | "battle.net.exe" | "cache") {
                return Some(make(orig_segs[idx + 1], "Battle.net", "Battle.net"));
            }
        }
    }

    // 8. Riot Games (`\Riot Games\<Game>\...`)
    for idx in 0..lower_segs.len() {
        if lower_segs[idx] == "riot games" && idx + 1 < orig_segs.len() {
            let sub = &lower_segs[idx + 1];
            if sub != "riot client" {
                return Some(make(orig_segs[idx + 1], "Riot Client", "Riot Client"));
            }
        }
    }

    None
}

#[derive(Debug, Clone)]
struct ProtectedMatch {
    reason_code: FileSafetyReasonCode,
    badge_label: String,
    detail_reason: String,
    uninstall_guidance: Option<String>,
    installed_game: Option<String>,
    launcher_label: Option<String>,
}

fn protected_os_for(os_family: HostOsFamily, detail: impl Into<String>) -> ProtectedMatch {
    let badge_label = match os_family {
        HostOsFamily::Windows => "Protected • Windows needs this",
        HostOsFamily::Macos => "Protected • macOS needs this",
        HostOsFamily::Linux => "Protected • Linux system file",
    };
    ProtectedMatch {
        reason_code: FileSafetyReasonCode::WindowsOsOrBoot,
        badge_label: badge_label.into(),
        detail_reason: detail.into(),
        uninstall_guidance: None,
        installed_game: None,
        launcher_label: None,
    }
}

fn protected_os(detail: impl Into<String>) -> ProtectedMatch {
    protected_os_for(HostOsFamily::Windows, detail)
}

fn protected_paging(leaf_name: &str) -> ProtectedMatch {
    ProtectedMatch {
        reason_code: FileSafetyReasonCode::PagingOrHibernationFile,
        badge_label: "Protected • Windows needs this".into(),
        detail_reason: format!(
            "'{leaf_name}' is managed by Windows virtual memory, hibernation, or crash recovery."
        ),
        uninstall_guidance: Some(
            "Manage virtual memory or hibernation in Windows System Settings instead of deleting this file."
                .into(),
        ),
        installed_game: None,
        launcher_label: None,
    }
}

fn protected_app_for(os_family: HostOsFamily, detail: impl Into<String>) -> ProtectedMatch {
    let guidance = match os_family {
        HostOsFamily::Windows => {
            "Uninstall applications through Windows Settings > Apps instead of deleting individual program files."
        }
        HostOsFamily::Macos => {
            "Remove applications from Finder > Applications (or run the app's uninstaller) instead of deleting internal bundle or Library files."
        }
        HostOsFamily::Linux => {
            "Remove packages through your Linux package manager (apt, dnf, Flatpak, or Snap) instead of deleting installed files directly."
        }
    };
    ProtectedMatch {
        reason_code: FileSafetyReasonCode::InstalledApplicationOrRuntime,
        badge_label: "Protected • Installed app".into(),
        detail_reason: detail.into(),
        uninstall_guidance: Some(guidance.into()),
        installed_game: None,
        launcher_label: None,
    }
}

fn protected_app(detail: impl Into<String>) -> ProtectedMatch {
    protected_app_for(HostOsFamily::Windows, detail)
}

const LINUX_OS_TOP_DIRS: &[&str] = &[
    "boot", "efi", "etc", "usr", "bin", "sbin", "lib", "lib32", "lib64", "libx32", "proc", "sys",
    "dev", "run", "srv", "root", "ostree", "cdrom",
];

const LINUX_APP_TOP_DIRS: &[&str] = &["opt", "snap", "nix"];

fn match_linux_structural_protection(
    path_key: &str,
    mount_key: &str,
    orig_segs: &[&str],
    lower_segs: &[String],
    ctx: &SafetyPolicyContext<'_>,
) -> Option<ProtectedMatch> {
    let first_orig = orig_segs[0];
    let first_lower = lower_segs[0].as_str();
    let leaf_orig = orig_segs[orig_segs.len() - 1];
    let leaf_lower = lower_segs[lower_segs.len() - 1].as_str();

    // 1. Linux swap & crash/hibernation images at volume root
    if orig_segs.len() == 1
        && matches!(
            leaf_lower,
            "swapfile" | "swap.img" | "swap" | "hiberfile" | "vmlinuz" | "initrd.img"
        )
    {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::PagingOrHibernationFile,
            badge_label: "Protected • Linux system file".into(),
            detail_reason: format!(
                "'{leaf_orig}' is a Linux swap, kernel, or boot image required by the operating system."
            ),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 2. Linux filesystem recovery & volume trash metadata
    if first_orig == "lost+found" || first_orig.starts_with(".Trash-") {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::SystemVolumeMetadata,
            badge_label: "Protected • Filesystem metadata".into(),
            detail_reason: "Filesystem recovery and volume metadata directories are protected."
                .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 3. Linux OS, kernel, boot, virtual/device, and library trees
    if LINUX_OS_TOP_DIRS.contains(&first_orig) || LINUX_OS_TOP_DIRS.contains(&first_lower) {
        return Some(protected_os_for(
            HostOsFamily::Linux,
            "Linux operating system, boot, configuration, and virtual/device paths are protected.",
        ));
    }

    // 4. `/opt`, `/snap`, `/nix` package and application trees
    if LINUX_APP_TOP_DIRS.contains(&first_orig) || LINUX_APP_TOP_DIRS.contains(&first_lower) {
        return Some(protected_app_for(
            HostOsFamily::Linux,
            "System-installed applications, Snap packages, and /opt software are managed by your package manager.",
        ));
    }

    // 5. `/var` hierarchy: allow `/var/tmp/<file>` through to documented POSIX temp checks,
    //    while protecting `/var` itself, `/var/lib`, `/var/cache`, `/var/log`, `/var/spool`, etc.
    if first_orig == "var" {
        if orig_segs.len() >= 3 && orig_segs[1] == "tmp" {
            return None;
        }
        if orig_segs.len() >= 2 && matches!(orig_segs[1], "flatpak" | "snap" | "cache" | "lib") {
            return Some(protected_app_for(
                HostOsFamily::Linux,
                "Linux package databases, Flatpak/Snap system stores, and /var/lib state are protected.",
            ));
        }
        return Some(protected_os_for(
            HostOsFamily::Linux,
            "Linux /var system state, logs, and service directories are protected.",
        ));
    }

    // 6. User homes (`/home/<user>` or discovered `users_root_dir` / `current_user_profile_dir`)
    let current_profile_opt = ctx.effective_current_user_profile();
    let cur_prof_key_opt = current_profile_opt.as_ref().map(|p| ctx.norm_key(p));

    let home_prefix_segs: Option<usize> = {
        let mut matched = None;
        if let Some(ref uroot) = ctx.env.users_root_dir {
            let ukey = ctx.norm_key(uroot);
            if root_applies_to_mount(&ukey, mount_key) && is_same_or_descendant_key(path_key, &ukey)
            {
                let count = strip_root_path_key(&ukey, mount_key)
                    .unwrap_or("")
                    .split('/')
                    .filter(|s| !s.is_empty())
                    .count();
                if count > 0 {
                    matched = Some(count);
                }
            }
        }
        if matched.is_none() && first_orig == "home" {
            matched = Some(1);
        }
        matched
    };

    if let Some(h_idx) = home_prefix_segs {
        if orig_segs.len() <= h_idx {
            return Some(protected_os_for(
                HostOsFamily::Linux,
                "The Linux /home root directory is protected.",
            ));
        }
        let is_current_user = cur_prof_key_opt.as_ref().is_some_and(|ck| {
            root_applies_to_mount(ck, mount_key) && is_same_or_descendant_key(path_key, ck)
        });
        if !is_current_user {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::OtherUserProfile,
                badge_label: "Protected • Another user's home".into(),
                detail_reason: "Another Linux user's home directory is protected and excluded."
                    .into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }

        let after_home = &orig_segs[h_idx + 1..];
        if after_home.is_empty() {
            return Some(protected_os_for(
                HostOsFamily::Linux,
                "Your Linux home directory root cannot be deleted.",
            ));
        }

        let sub = after_home[0];
        if sub == "snap" {
            return Some(protected_app_for(
                HostOsFamily::Linux,
                "Snap application data inside ~/snap is managed by Snap.",
            ));
        }
        if sub.starts_with('.') {
            // Allow `~/.cache/tmp/<file>` to proceed to POSIX temporary-file checks
            if sub == ".cache" && after_home.len() >= 3 && after_home[1] == "tmp" {
                return None;
            }
            if matches!(
                sub,
                ".ssh"
                    | ".gnupg"
                    | ".pki"
                    | ".aws"
                    | ".azure"
                    | ".kube"
                    | ".docker"
                    | ".config"
                    | ".netrc"
                    | ".npmrc"
                    | ".pypirc"
            ) || (sub == ".local"
                && after_home.get(1) == Some(&"share")
                && after_home.get(2) == Some(&"keyrings"))
            {
                return Some(ProtectedMatch {
                    reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
                    badge_label: "Protected • Security & credentials".into(),
                    detail_reason:
                        "Linux user SSH/GPG keys, keyrings, and configuration dotfiles are protected."
                            .into(),
                    uninstall_guidance: None,
                    installed_game: None,
                    launcher_label: None,
                });
            }
            return Some(protected_app_for(
                HostOsFamily::Linux,
                "Application state, Flatpak sandboxes, and dot-directories in your home folder are protected.",
            ));
        }
    }

    None
}

fn match_macos_structural_protection(
    path_key: &str,
    mount_key: &str,
    orig_segs: &[&str],
    lower_segs: &[String],
    ctx: &SafetyPolicyContext<'_>,
) -> Option<ProtectedMatch> {
    let first_lower = lower_segs[0].as_str();
    let leaf_orig = orig_segs[orig_segs.len() - 1];
    let leaf_lower = lower_segs[lower_segs.len() - 1].as_str();

    // 1. Time Machine backups on ANY volume
    if lower_segs.iter().any(|s| {
        s == "backups.backupdb"
            || s == ".mobilebackups"
            || s == ".mobilebackups.trash"
            || s.ends_with(".backupbundle")
    }) {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::SystemVolumeMetadata,
            badge_label: "Protected • Time Machine backup".into(),
            detail_reason: "Time Machine backup stores are managed by macOS Time Machine Settings."
                .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 2. APFS / HFS+ volume metadata on ANY volume
    if matches!(
        first_lower,
        ".spotlight-v100"
            | ".fseventsd"
            | ".documentrevisions-v100"
            | ".temporaryitems"
            | ".trashes"
            | ".vol"
            | ".file"
    ) || leaf_lower == ".apdisk"
    {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::SystemVolumeMetadata,
            badge_label: "Protected • Volume metadata".into(),
            detail_reason: "macOS Spotlight, FSEvents, and APFS volume metadata are protected."
                .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 3. macOS `.app` bundles and `.framework` / `.kext` / `.systemextension` bundles ANYWHERE
    for (idx, seg_lower) in lower_segs.iter().enumerate() {
        if seg_lower.ends_with(".app") {
            let bundle_name = orig_segs[idx];
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::InstalledApplicationOrRuntime,
                badge_label: "Protected • macOS app bundle".into(),
                detail_reason: format!(
                    "'{bundle_name}' is a macOS application bundle; removing individual files inside an .app bundle breaks code signing."
                ),
                uninstall_guidance: Some(
                    "Remove the whole application from Finder > Applications (or use its official uninstaller)."
                        .into(),
                ),
                installed_game: None,
                launcher_label: None,
            });
        }
        if seg_lower.ends_with(".kext") || seg_lower.ends_with(".systemextension") {
            return Some(protected_os_for(
                HostOsFamily::Macos,
                "macOS kernel and system extensions are protected.",
            ));
        }
        if seg_lower.ends_with(".framework")
            || seg_lower.ends_with(".prefpane")
            || seg_lower.ends_with(".appex")
        {
            return Some(protected_app_for(
                HostOsFamily::Macos,
                "macOS frameworks and application extensions are protected.",
            ));
        }
    }

    // 4. Virtual memory swap / sleepimage (`/private/var/vm/sleepimage`, `swapfile*`)
    if (first_lower == "private"
        && lower_segs.get(1).map(String::as_str) == Some("var")
        && lower_segs.get(2).map(String::as_str) == Some("vm"))
        || (first_lower == "var" && lower_segs.get(1).map(String::as_str) == Some("vm"))
    {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::PagingOrHibernationFile,
            badge_label: "Protected • macOS virtual memory".into(),
            detail_reason: format!("'{leaf_orig}' is managed by macOS virtual memory and sleep."),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 5. `$TMPDIR` exemption check BEFORE `/private/var` or `/var` protection
    if let Some(sys_tmp) = ctx.effective_system_temp() {
        let tk = ctx.norm_key(&sys_tmp);
        if !tk.is_empty()
            && root_applies_to_mount(&tk, mount_key)
            && path_key != tk
            && is_same_or_descendant_key(path_key, &tk)
        {
            return None;
        }
    }

    // 6. `/private/tmp` and `/private/var/tmp` allowed through to documented POSIX temp checks;
    //    all other `/private/*` (`/private/etc`, `/private/var/db`, `/private/var/folders`, etc.) protected!
    if first_lower == "private" {
        if lower_segs.len() >= 3 && lower_segs[1] == "tmp" {
            return None;
        }
        if lower_segs.len() >= 4 && lower_segs[1] == "var" && lower_segs[2] == "tmp" {
            return None;
        }
        return Some(protected_os_for(
            HostOsFamily::Macos,
            "macOS /private system databases, configuration, and protected caches cannot be modified in GRAVITY.",
        ));
    }
    if first_lower == "var" {
        if lower_segs.len() >= 3 && lower_segs[1] == "tmp" {
            return None;
        }
        return Some(protected_os_for(
            HostOsFamily::Macos,
            "macOS /var system state is protected.",
        ));
    }

    // 7. System-Integrity-Protected & macOS top-level OS / Application trees
    if matches!(
        first_lower,
        "system" | "usr" | "bin" | "sbin" | "library" | "cores" | "dev" | "etc"
    ) {
        return Some(protected_os_for(
            HostOsFamily::Macos,
            "macOS System Integrity Protection (SIP) and operating system directories are protected.",
        ));
    }
    if matches!(first_lower, "applications" | "opt") {
        return Some(protected_app_for(
            HostOsFamily::Macos,
            "Installed macOS applications and /opt packages are protected in GRAVITY.",
        ));
    }

    // 8. `/Users/<account>` isolation & `~/Library` protection
    if first_lower == "users" {
        if lower_segs.len() <= 1 {
            return Some(protected_os_for(
                HostOsFamily::Macos,
                "The macOS /Users root directory is protected.",
            ));
        }
        if lower_segs[1] == "shared" {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::OtherUserProfile,
                badge_label: "Protected • Shared macOS folder".into(),
                detail_reason: "Shared /Users/Shared items are read-only in GRAVITY.".into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }
        let is_current_user = ctx.effective_current_user_profile().is_some_and(|prof| {
            let pk = ctx.norm_key(&prof);
            root_applies_to_mount(&pk, mount_key) && is_same_or_descendant_key(path_key, &pk)
        });
        if !is_current_user {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::OtherUserProfile,
                badge_label: "Protected • Another user's home".into(),
                detail_reason: "Another macOS user's private home folder is protected.".into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }

        let after_home = &lower_segs[2..];
        if after_home.is_empty() {
            return Some(protected_os_for(
                HostOsFamily::Macos,
                "Your macOS user home directory root cannot be deleted.",
            ));
        }
        let sub = after_home[0].as_str();
        if sub == "applications" {
            return Some(protected_app_for(
                HostOsFamily::Macos,
                "Applications inside ~/Applications are managed through Finder.",
            ));
        }
        if sub == "library" {
            if after_home.get(1).map(String::as_str) == Some("keychains") {
                return Some(ProtectedMatch {
                    reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
                    badge_label: "Protected • Keychain & security".into(),
                    detail_reason: "macOS Keychain credentials and certificates are protected."
                        .into(),
                    uninstall_guidance: None,
                    installed_game: None,
                    launcher_label: None,
                });
            }
            return Some(protected_app_for(
                HostOsFamily::Macos,
                "macOS ~/Library application data, Containers, and Caches are managed by macOS and installed apps.",
            ));
        }
        if sub.starts_with('.') {
            if after_home.len() >= 3 && sub == ".cache" && after_home[1] == "tmp" {
                return None;
            }
            if matches!(
                sub,
                ".ssh" | ".gnupg" | ".aws" | ".azure" | ".kube" | ".docker" | ".config" | ".netrc"
            ) {
                return Some(ProtectedMatch {
                    reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
                    badge_label: "Protected • Security & credentials".into(),
                    detail_reason:
                        "User SSH/GPG keys, CLI credentials, and configuration dotfiles are protected."
                            .into(),
                    uninstall_guidance: None,
                    installed_game: None,
                    launcher_label: None,
                });
            }
            return Some(protected_app_for(
                HostOsFamily::Macos,
                "Hidden dot-directories and Trash inside your home folder are protected.",
            ));
        }
    }

    None
}

/// Pure structural evaluation against `mount_root` and discovered `SafetyEnvironmentSnapshot` roots.
/// Used identically by both `classify_scanned_tree_path` (in-memory scan tree) and
/// `evaluate_live_file_safety` (on BOTH raw and canonical paths).
fn match_structural_protection(
    path: &Path,
    mount_root: &Path,
    ctx: &SafetyPolicyContext<'_>,
) -> Option<ProtectedMatch> {
    let os_family = ctx.os_family();
    let path_key = ctx.norm_key(path);
    let mount_key = ctx.norm_key(mount_root);
    if path_key.is_empty() || mount_key.is_empty() {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::MalformedOrAliasPath,
            badge_label: "Protected • Invalid path".into(),
            detail_reason: "Path could not be normalized safely.".into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    if path_key == mount_key {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::DirectoryNotAllowed,
            badge_label: "Protected • Drive root".into(),
            detail_reason: "Drive roots cannot be deleted or moved.".into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 1. GRAVITY self-protection (running executable, install directories, app data/SQLite/logs, vaults)
    if let Some(ref exe) = ctx.env.current_exe_path {
        let exe_key = ctx.norm_key(exe);
        if !exe_key.is_empty() && path_key == exe_key {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::GravityApplicationData,
                badge_label: "Protected • GRAVITY app".into(),
                detail_reason: "GRAVITY's running executable is protected.".into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }
    }
    for gdir in [
        Some(ctx.app_local_data_dir),
        Some(ctx.active_quarantine_root),
        Some(ctx.default_quarantine_root),
    ]
    .into_iter()
    .flatten()
    .chain(ctx.env.gravity_install_dirs.iter().map(PathBuf::as_path))
    {
        let gkey = ctx.norm_key(gdir);
        if root_applies_to_mount(&gkey, &mount_key) && is_same_or_descendant_key(&path_key, &gkey) {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::GravityApplicationData,
                badge_label: "Protected • GRAVITY data".into(),
                detail_reason:
                    "GRAVITY's application files, database, logs, and Quarantine Vault are protected."
                        .into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }
    }
    for extra_prot in &ctx.env.extra_protected_dirs {
        let pkey = ctx.norm_key(extra_prot);
        if root_applies_to_mount(&pkey, &mount_key) && is_same_or_descendant_key(&path_key, &pkey) {
            return Some(protected_os_for(
                os_family,
                "Operating system and runtime protected directory cannot be modified in GRAVITY.",
            ));
        }
    }
    for app_dir in ctx.registered_app_install_dirs {
        let akey = ctx.norm_key(app_dir);
        if !akey.is_empty()
            && akey != mount_key
            && root_applies_to_mount(&akey, &mount_key)
            && is_same_or_descendant_key(&path_key, &akey)
        {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::InstalledApplicationOrRuntime,
                badge_label: "Protected • Installed app".into(),
                detail_reason:
                    "Registered application install folder is kept out of raw file deletion in GRAVITY."
                        .into(),
                uninstall_guidance: Some(
                    "Use Uninstall in GRAVITY to run this app's verified official uninstaller."
                        .into(),
                ),
                installed_game: None,
                launcher_label: None,
            });
        }
    }

    let rel_key = strip_root_path_key(&path_key, &mount_key)?;
    let raw_str = path.to_string_lossy();
    let clean_raw = raw_str.strip_prefix(r"\\?\").unwrap_or(&raw_str);
    let mount_raw_str = mount_root.to_string_lossy();
    let clean_mount_raw = mount_raw_str
        .strip_prefix(r"\\?\")
        .unwrap_or(&mount_raw_str)
        .trim_end_matches(['\\', '/']);

    let rel_orig = if clean_mount_raw.is_empty() && clean_raw.starts_with('/') {
        clean_raw.trim_start_matches('/')
    } else if clean_raw.len() > clean_mount_raw.len()
        && clean_raw
            .get(..clean_mount_raw.len())
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(clean_mount_raw))
    {
        clean_raw[clean_mount_raw.len()..].trim_start_matches(['\\', '/'])
    } else {
        rel_key
    };

    let orig_segs: Vec<&str> = rel_orig
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    if orig_segs.is_empty() {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::DirectoryNotAllowed,
            badge_label: "Protected • Drive root".into(),
            detail_reason: "Drive roots cannot be deleted or moved.".into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }
    let lower_segs: Vec<String> = orig_segs.iter().map(|s| s.to_ascii_lowercase()).collect();

    // Cross-platform managed game installations (Steam, Xbox, Epic, GOG, EA, Battle.net, Riot)
    // checked early on Linux & macOS too so Steam games under `~/.local/share/Steam/steamapps/common`
    // or `~/Library/Application Support/Steam/steamapps/common` surface `"Uninstall through Steam"`!
    if os_family.is_unix() {
        if let Some(game) = detect_managed_game_from_segments(&orig_segs, &lower_segs) {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::ManagedGameInstallation,
                badge_label: game.badge_label,
                detail_reason: format!(
                    "Installed game file ({}) managed by {}.",
                    game.game_title, game.launcher_name
                ),
                uninstall_guidance: Some(game.uninstall_guidance),
                installed_game: Some(game.game_title),
                launcher_label: Some(game.launcher_name),
            });
        }
        return match os_family {
            HostOsFamily::Linux => match_linux_structural_protection(
                &path_key,
                &mount_key,
                &orig_segs,
                &lower_segs,
                ctx,
            ),
            HostOsFamily::Macos => match_macos_structural_protection(
                &path_key,
                &mount_key,
                &orig_segs,
                &lower_segs,
                ctx,
            ),
            HostOsFamily::Windows => None,
        };
    }

    let mount_prefix = format!("{mount_key}\\");
    let first_lower = lower_segs[0].as_str();
    let leaf_orig = orig_segs[orig_segs.len() - 1];
    let leaf_lower = lower_segs[lower_segs.len() - 1].as_str();

    // 2. Paging, hibernation, swap, and kernel crash dump files on ANY volume (`C:`, `D:`, etc.)
    if PAGING_AND_KERNEL_FILES.contains(&leaf_lower) {
        return Some(protected_paging(leaf_orig));
    }

    // 3. NTFS & System Volume Metadata on ANY volume
    if NTFS_METADATA_NAMES.contains(&first_lower) || is_chkdsk_found_dir(first_lower) {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::SystemVolumeMetadata,
            badge_label: "Protected • System metadata".into(),
            detail_reason: "Filesystem and Windows volume metadata cannot be modified in GRAVITY."
                .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // 4. Registry hives & cryptographic/credential stores anywhere on the volume
    if is_registry_hive_leaf(leaf_lower) {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
            badge_label: "Protected • Windows registry".into(),
            detail_reason:
                "Windows user and system registry hives are required by your account and Windows."
                    .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }
    for win_pair in lower_segs.windows(2) {
        if win_pair[0] == "system32" && matches!(win_pair[1].as_str(), "config" | "winevt") {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
                badge_label: "Protected • Security & registry".into(),
                detail_reason:
                    "Windows registry hives and active system security logs are protected.".into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }
    }
    for win_tri in lower_segs.windows(3) {
        if win_tri[0] == "programdata"
            && win_tri[1] == "microsoft"
            && matches!(
                win_tri[2].as_str(),
                "crypto"
                    | "protect"
                    | "vault"
                    | "wlansvc"
                    | "Windows Defender"
                    | "windows defender"
            )
        {
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
                badge_label: "Protected • Security & credentials".into(),
                detail_reason:
                    "Windows cryptographic keys, credentials, and security stores are protected."
                        .into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }
    }

    // 5. Discovered Win32 OS / System directories (even when installed to non-standard folder names)
    for os_dir in [
        ctx.env.windows_dir.as_deref(),
        ctx.env.system_dir.as_deref(),
        ctx.env.system_x86_dir.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let os_key = ctx.norm_key(os_dir);
        if root_applies_to_mount(&os_key, &mount_key)
            && is_same_or_descendant_key(&path_key, &os_key)
        {
            return Some(protected_os(
                "Windows operating system files and components cannot be deleted in GRAVITY.",
            ));
        }
    }

    // 6. Volume-relative Windows OS, WinSxS, System32, Boot, EFI, and Recovery trees on ANY volume
    if WINDOWS_OS_AND_BOOT_TOP_DIRS.contains(&first_lower) {
        return Some(protected_os(
            "Windows operating system, boot, EFI, and recovery locations are protected.",
        ));
    }
    if lower_segs.len() == 1
        && (WINDOWS_BOOT_ROOT_FILES.contains(&leaf_lower) || leaf_lower.ends_with(".efi"))
    {
        return Some(protected_os(
            "Boot and firmware configuration files are required to start Windows.",
        ));
    }
    // Non-standard secondary Windows directory (e.g. `D:\CustomWindows\System32\...` or `D:\Win11\WinSxS\...`)
    if lower_segs.len() >= 2
        && matches!(
            lower_segs[1].as_str(),
            "system32" | "syswow64" | "winsxs" | "servicing" | "systemapps"
        )
    {
        return Some(protected_os(
            "Detected Windows system or servicing directory on this volume.",
        ));
    }
    if (leaf_lower == "winre.wim" || leaf_lower == "boot.sdi" || leaf_lower.ends_with(".efi"))
        && lower_segs
            .iter()
            .any(|s| matches!(s.as_str(), "efi" | "boot" | "recovery" | "windowsre"))
    {
        return Some(protected_os(
            "Windows EFI bootloader and Windows Recovery Environment files are protected.",
        ));
    }

    // 7. Managed Game Installations (checked BEFORE generic `Program Files` so Steam/Epic games
    //    inside `Program Files (x86)\Steam\steamapps\common\<Game>` show game-launcher guidance!)
    if let Some(game) = detect_managed_game_from_segments(&orig_segs, &lower_segs) {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::ManagedGameInstallation,
            badge_label: game.badge_label,
            detail_reason: format!(
                "Installed game file ({}) managed by {}.",
                game.game_title, game.launcher_name
            ),
            uninstall_guidance: Some(game.uninstall_guidance),
            installed_game: Some(game.game_title),
            launcher_label: Some(game.launcher_name),
        });
    }

    // 8. Discovered Win32 `Program Files*` and `ProgramData` Known Folders + volume-relative app trees
    for pf_dir in ctx
        .env
        .program_files_dirs
        .iter()
        .map(PathBuf::as_path)
        .chain(ctx.env.program_data_dir.as_deref())
    {
        let pf_key = ctx.norm_key(pf_dir);
        if root_applies_to_mount(&pf_key, &mount_key)
            && is_same_or_descendant_key(&path_key, &pf_key)
        {
            return Some(protected_app(
                "Installed program files and shared application data are protected in GRAVITY.",
            ));
        }
    }
    if INSTALLED_APP_TOP_DIRS.contains(&first_lower) {
        return Some(protected_app(
            "Installed applications, WindowsApps packages, and ProgramData are protected in GRAVITY.",
        ));
    }

    // 9. User Profiles (`Users\*`, `Documents and Settings\*`, or discovered `FOLDERID_UserProfiles`)
    let users_prefix_segs: Option<usize> = {
        let mut matched_len = None;
        if let Some(ref uroot) = ctx.env.users_root_dir {
            let ukey = ctx.norm_key(uroot);
            if root_applies_to_mount(&ukey, &mount_key)
                && is_same_or_descendant_key(&path_key, &ukey)
            {
                let rel_u = ukey
                    .strip_prefix(&mount_prefix)
                    .unwrap_or("")
                    .split('\\')
                    .filter(|s| !s.is_empty())
                    .count();
                if rel_u > 0 {
                    matched_len = Some(rel_u);
                }
            }
        }
        if matched_len.is_none() && matches!(first_lower, "users" | "documents and settings") {
            matched_len = Some(1);
        }
        matched_len
    };

    if let Some(u_idx) = users_prefix_segs {
        if lower_segs.len() <= u_idx {
            return Some(protected_os(
                "The Windows Users root directory is protected.",
            ));
        }
        let target_profile_lower = lower_segs[u_idx].as_str();
        if BUILTIN_SYSTEM_PROFILE_NAMES.contains(&target_profile_lower) {
            return Some(protected_os(
                "Built-in Windows system profile templates are protected.",
            ));
        }

        // Determine current user's profile folder on this mount (if any)
        let current_profile_opt = ctx.effective_current_user_profile();
        let is_current_user_profile = current_profile_opt.as_ref().is_some_and(|cur_prof| {
            let cur_key = ctx.norm_key(cur_prof);
            if root_applies_to_mount(&cur_key, &mount_key) {
                is_same_or_descendant_key(&path_key, &cur_key)
            } else {
                false
            }
        });

        if !is_current_user_profile {
            let detail = if target_profile_lower == "public" {
                "Shared Windows Public profile folders are read-only in GRAVITY."
            } else {
                "Another Windows user's private profile is protected and excluded."
            };
            return Some(ProtectedMatch {
                reason_code: FileSafetyReasonCode::OtherUserProfile,
                badge_label: "Protected • Another user's profile".into(),
                detail_reason: detail.into(),
                uninstall_guidance: None,
                installed_game: None,
                launcher_label: None,
            });
        }

        // Inside the current user's own profile (`Users\<CurrentUser>\...`)
        let after_profile = &lower_segs[u_idx + 1..];
        if after_profile.is_empty() {
            return Some(protected_os(
                "Your Windows user profile root directory cannot be deleted.",
            ));
        }

        let prof_sub = after_profile[0].as_str();
        if LEGACY_PROFILE_JUNCTION_NAMES.contains(&prof_sub) {
            return Some(protected_os(
                "Windows profile compatibility junctions and shell folders are protected.",
            ));
        }

        // Dot-directories & dot-files under `Users\<CurrentUser>\.*` hold credentials, SSH/GPG keys,
        // CLI tokens, and developer toolchains/runtimes; protect them unconditionally.
        if prof_sub.starts_with('.') {
            if matches!(
                prof_sub,
                ".ssh"
                    | ".gnupg"
                    | ".aws"
                    | ".azure"
                    | ".kube"
                    | ".docker"
                    | ".config"
                    | ".netrc"
                    | ".npmrc"
                    | ".pypirc"
            ) {
                return Some(ProtectedMatch {
                    reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
                    badge_label: "Protected • Security & credentials".into(),
                    detail_reason:
                        "User security keys, CLI credentials, and configuration dotfiles are protected."
                            .into(),
                    uninstall_guidance: None,
                    installed_game: None,
                    launcher_label: None,
                });
            }
            return Some(protected_app(
                "Developer toolchains, runtimes, and configuration dot-folders inside your profile are protected.",
            ));
        }

        if prof_sub == "appdata" {
            return classify_current_user_appdata_protection(after_profile);
        }
    }

    // Also handle redirected `AppData` Known Folders outside `Users\<CurrentUser>\AppData`
    for (appdata_opt, sub_kind) in [
        (
            ctx.env.current_user_roaming_appdata_dir.as_deref(),
            "roaming",
        ),
        (
            ctx.env.current_user_locallow_appdata_dir.as_deref(),
            "locallow",
        ),
        (ctx.env.current_user_local_appdata_dir.as_deref(), "local"),
    ] {
        if let Some(adir) = appdata_opt {
            let akey = ctx.norm_key(adir);
            if root_applies_to_mount(&akey, &mount_key)
                && is_same_or_descendant_key(&path_key, &akey)
            {
                let rel_after = path_key
                    .strip_prefix(&akey)
                    .unwrap_or("")
                    .trim_start_matches('\\');
                let mut synth: Vec<String> = vec!["appdata".into(), sub_kind.into()];
                synth.extend(
                    rel_after
                        .split('\\')
                        .filter(|s| !s.is_empty())
                        .map(str::to_string),
                );
                if let Some(m) = classify_current_user_appdata_protection(&synth) {
                    return Some(m);
                }
            }
        }
    }

    None
}

fn classify_current_user_appdata_protection(after_profile: &[String]) -> Option<ProtectedMatch> {
    // `after_profile[0] == "appdata"`
    if after_profile.len() <= 1 {
        return Some(protected_app("Your Windows AppData root is protected."));
    }
    let tier = after_profile[1].as_str();
    let rest = &after_profile[2..];

    // GRAVITY's own AppData subfolders
    if tier == "local"
        && rest
            .first()
            .is_some_and(|s| matches!(s.as_str(), "gravity" | "com.gravity.storagedetective"))
    {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::GravityApplicationData,
            badge_label: "Protected • GRAVITY data".into(),
            detail_reason: "GRAVITY's application files, database, and vault are protected.".into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // Security, credential, and cryptographic stores under `AppData\Roaming\Microsoft\*` or `AppData\Local\Microsoft\*`
    if matches!(tier, "roaming" | "local")
        && rest.len() >= 2
        && rest[0] == "microsoft"
        && matches!(
            rest[1].as_str(),
            "protect"
                | "crypto"
                | "credentials"
                | "systemcertificates"
                | "vault"
                | "tokenbroker"
                | "identitycache"
                | "oneauth"
                | "ngc"
        )
    {
        return Some(ProtectedMatch {
            reason_code: FileSafetyReasonCode::RegistryOrCredentialStore,
            badge_label: "Protected • Security & credentials".into(),
            detail_reason:
                "Windows user encryption keys, certificates, and saved credentials are protected."
                    .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        });
    }

    // Allow recognized temporary-file checks ONLY inside known disposable temp subtrees under `AppData\Local`:
    // - `AppData\Local\Temp\...` (`Tmp`)
    // - `AppData\Local\SquirrelTemp\...`
    // - `AppData\Local\Packages\<Pkg>\TempState\...` or `AppData\Local\Packages\<Pkg>\AC\Temp\...`
    // - `AppData\Local\<Vendor>\Temp\...` (`Tmp`) or `AppData\Local\<Vendor>\<App>\Temp\...`
    if tier == "local" && !rest.is_empty() {
        let first = rest[0].as_str();
        if matches!(first, "temp" | "tmp" | "squirreltemp") && rest.len() >= 2 {
            return None;
        }
        if first == "packages" {
            if rest.len() >= 4 && rest[2] == "tempstate" {
                return None;
            }
            if rest.len() >= 5 && rest[2] == "ac" && matches!(rest[3].as_str(), "temp" | "tmp") {
                return None;
            }
            return Some(protected_app(
                "Windows packaged app data (AppData\\Local\\Packages) is managed by Windows Settings > Apps.",
            ));
        }
        if !matches!(
            first,
            "programs" | "microsoft" | "docker" | "wsl" | "crashdumps"
        ) && ((rest.len() >= 3 && matches!(rest[1].as_str(), "temp" | "tmp"))
            || (rest.len() >= 4 && matches!(rest[2].as_str(), "temp" | "tmp")))
        {
            return None;
        }
    }

    Some(protected_app(
        "Application state, runtimes, and packages inside AppData are managed by installed apps.",
    ))
}

fn is_temp_extension(leaf_name: &str) -> bool {
    let lower = leaf_name.trim().to_ascii_lowercase();
    lower.ends_with(".tmp") || lower.ends_with(".temp")
}

/// Extracts `(parent, leaf_name)` for structural read-only scan-tree classification using the
/// syntax of `os_family`: Windows paths split on validated `\` / `/` separators (preserving drive
/// roots like `C:\`) even when evaluated on Unix hosts, while Linux/macOS preserve native POSIX
/// `Path::parent()` / `Path::file_name()` semantics including literal backslashes and exact case.
fn split_structural_parent_and_leaf_for_os(
    path: &Path,
    os_family: HostOsFamily,
) -> (Option<PathBuf>, String) {
    match os_family {
        HostOsFamily::Windows => {
            let raw = path.to_string_lossy();
            let trimmed = raw.trim_end_matches(['\\', '/']);
            if trimmed.len() <= 2 && trimmed.ends_with(':') {
                return (None, String::new());
            }
            if let Some(sep_idx) = trimmed.rfind(['\\', '/']) {
                let leaf = trimmed[sep_idx + 1..].to_string();
                let parent_slice = &trimmed[..sep_idx];
                let parent = if parent_slice.is_empty() {
                    None
                } else if parent_slice.len() == 2 && parent_slice.ends_with(':') {
                    Some(PathBuf::from(format!("{parent_slice}\\")))
                } else {
                    Some(PathBuf::from(parent_slice))
                };
                (parent, leaf)
            } else {
                (None, trimmed.to_string())
            }
        }
        HostOsFamily::Linux | HostOsFamily::Macos => {
            let leaf = path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let parent = path.parent().map(Path::to_path_buf);
            (parent, leaf)
        }
    }
}

/// Fast, zero-I/O structural safety classification for scan-tree rows (`get_largest_files` and
/// `get_explorer_listing`). Identifies structurally protected OS/app/game/profile entries
/// immediately and prevents non-user files from appearing in `Large user files`, while never
/// granting destructive eligibility until live `evaluate_live_file_safety` completes.
pub fn classify_scanned_tree_path(
    path: &Path,
    mount_root: &Path,
    ctx: &SafetyPolicyContext<'_>,
) -> ScannedSafetyHint {
    let os_family = ctx.os_family();
    let raw_str = path.to_string_lossy();
    if let Err(hygiene_err) = validate_raw_path_hygiene_for_os(&raw_str, os_family) {
        return ScannedSafetyHint {
            group: ScannedFileGroup::Protected,
            safety_class: FileSafetyClass::Protected,
            reason_code: FileSafetyReasonCode::MalformedOrAliasPath,
            is_structurally_protected: true,
            badge_label: "Protected • Restricted path".into(),
            detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
            detail_reason: hygiene_err,
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        };
    }

    if let Some(m) = match_structural_protection(path, mount_root, ctx) {
        return ScannedSafetyHint {
            group: ScannedFileGroup::Protected,
            safety_class: FileSafetyClass::Protected,
            reason_code: m.reason_code,
            is_structurally_protected: true,
            badge_label: m.badge_label,
            detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
            detail_reason: m.detail_reason,
            uninstall_guidance: m.uninstall_guidance,
            installed_game: m.installed_game,
            launcher_label: m.launcher_label,
        };
    }

    let sys_temp = ctx.effective_system_temp();
    let user_prof = ctx.effective_current_user_profile();
    let (parent_path, leaf_name) = split_structural_parent_and_leaf_for_os(path, os_family);

    // Root-level file directly on an OS volume (e.g. `C:\unknown_boot_flag.dat` or `/unknown_root_file`)
    let mount_key = ctx.norm_key(mount_root);
    let path_key = ctx.norm_key(path);
    let rel_depth = strip_root_path_key(&path_key, &mount_key)
        .map(|r| r.split(['\\', '/']).filter(|s| !s.is_empty()).count())
        .unwrap_or(0);
    let is_os_root_mount = ctx.volume_has_windows_dir || (os_family.is_unix() && mount_key == "/");
    if rel_depth == 1 && is_os_root_mount {
        let (badge, detail) = match os_family {
            HostOsFamily::Windows => (
                "Protected • Windows drive root",
                "Files directly at the root of a Windows OS drive are protected in GRAVITY.",
            ),
            HostOsFamily::Macos => (
                "Protected • macOS volume root",
                "Files directly at the root of the macOS startup volume are protected in GRAVITY.",
            ),
            HostOsFamily::Linux => (
                "Protected • Linux root filesystem",
                "Files directly at '/' on the Linux root filesystem are protected in GRAVITY.",
            ),
        };
        return ScannedSafetyHint {
            group: ScannedFileGroup::Protected,
            safety_class: FileSafetyClass::Protected,
            reason_code: FileSafetyReasonCode::WindowsOsOrBoot,
            is_structurally_protected: true,
            badge_label: badge.into(),
            detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
            detail_reason: detail.into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        };
    }

    let parent_temp_kind = parent_path.as_deref().and_then(|p| {
        classify_known_temp_directory_on_mount_for_os(
            p,
            mount_root,
            sys_temp.as_deref(),
            user_prof.as_deref(),
            os_family,
        )
    });

    if let Some(loc_kind) = parent_temp_kind {
        match classify_documented_disposable_temp_file(&leaf_name, loc_kind, "Temp", 2 * 86_400) {
            HighConfidenceTempVerdict::Eligible { .. } => {
                return ScannedSafetyHint {
                    group: ScannedFileGroup::TemporaryCandidate,
                    safety_class: FileSafetyClass::UnknownOrUnverified,
                    reason_code: FileSafetyReasonCode::DocumentedTempRule,
                    is_structurally_protected: false,
                    badge_label: "Temporary file • Review in Cleanup".into(),
                    detail_headline: "Review temporary files after live check.".into(),
                    detail_reason:
                        "Matches a documented temporary-file location; live age and lock check required."
                            .into(),
                    uninstall_guidance: None,
                    installed_game: None,
                    launcher_label: None,
                };
            }
            _ => {
                return ScannedSafetyHint {
                    group: ScannedFileGroup::CheckRequired,
                    safety_class: FileSafetyClass::UnknownOrUnverified,
                    reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                    is_structurally_protected: false,
                    badge_label: "Check required • App scratch file".into(),
                    detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
                    detail_reason:
                        "Unrecognized file inside a temporary directory is excluded because apps may still need it."
                            .into(),
                    uninstall_guidance: None,
                    installed_game: None,
                    launcher_label: None,
                };
            }
        }
    }

    if is_temp_extension(&leaf_name) {
        return ScannedSafetyHint {
            group: ScannedFileGroup::CheckRequired,
            safety_class: FileSafetyClass::UnknownOrUnverified,
            reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
            is_structurally_protected: false,
            badge_label: "Check required • Unverified temp file".into(),
            detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
            detail_reason:
                "Unrecognized .tmp/.temp file outside documented temporary rules is kept read-only."
                    .into(),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        };
    }

    if !ctx.path_is_within_approved_personal_root(path, mount_root) {
        let os_name = os_family.os_display_name();
        return ScannedSafetyHint {
            group: ScannedFileGroup::CheckRequired,
            safety_class: FileSafetyClass::UnknownOrUnverified,
            reason_code: FileSafetyReasonCode::UnverifiedPersonalLocation,
            is_structurally_protected: false,
            badge_label: "Check required • Unverified folder".into(),
            detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
            detail_reason: format!(
                "Folder has not been verified as a personal data location for your {os_name} account. Visible for disk accounting and read-only."
            ),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        };
    }

    if os_family.is_unix() {
        return ScannedSafetyHint {
            group: ScannedFileGroup::PersonalCandidate,
            safety_class: FileSafetyClass::OrdinaryEligibleUserFile,
            reason_code: FileSafetyReasonCode::ApprovedUserLocation,
            is_structurally_protected: false,
            badge_label: "User file • Read-only".into(),
            detail_headline: format!(
                "Read-only in GRAVITY on {} — use {}.",
                os_family.os_display_name(),
                os_family.reveal_action_label()
            ),
            detail_reason: format!(
                "Ordinary personal file in your {} folder. Use {} if you choose to move it to {} yourself.",
                os_family.os_display_name(),
                os_family.reveal_action_label(),
                os_family.trash_name()
            ),
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
        };
    }

    ScannedSafetyHint {
        group: ScannedFileGroup::PersonalCandidate,
        safety_class: FileSafetyClass::UnknownOrUnverified,
        reason_code: FileSafetyReasonCode::ApprovedUserLocation,
        is_structurally_protected: false,
        badge_label: "Check required".into(),
        detail_headline: "Checking live file safety…".into(),
        detail_reason:
            "Live Windows location, permission, attribute, and lock verification is required before any action."
                .into(),
        uninstall_guidance: None,
        installed_game: None,
        launcher_label: None,
    }
}

#[derive(Debug)]
enum AncestorInstallationCheck {
    VerifiedNoMarkers,
    Protected(ProtectedMatch),
    InspectionFailed(String),
}

fn probe_installation_marker(
    fs_ops: &dyn CleanupFsOps,
    marker_path: &Path,
    expect_dir: bool,
) -> Result<bool, String> {
    match fs_ops.probe_entry(marker_path, 4096, false) {
        Ok(p) => {
            if !p.exists {
                return Ok(false);
            }
            if p.is_reparse || p.is_name_surrogate_reparse || p.is_dir == expect_dir {
                Ok(true)
            } else {
                Ok(false)
            }
        }
        Err(CleanupFsError::NotFound) => Ok(false),
        Err(other) => Err(format!(
            "Could not verify installation marker '{}': {other}",
            marker_path.display()
        )),
    }
}

/// Bounded ancestor marker check (`<= 12` parent levels, zero directory walks) catching custom
/// standalone game installations (Unreal/Unity/Xbox/Steam/GOG/EA/Epic/Battle.net) and custom
/// installed software (`unins000.exe`, `unins000.dat`, `uninstall.exe`, `AppxManifest.xml`,
/// `resources\app.asar`, etc.) for BOTH binary and non-binary data files, while distinguishing
/// verified marker absence (`NotFound` / `!exists`) from failed metadata inspection (`AccessDenied` / `Io`).
fn detect_live_standalone_game_or_installed_app(
    canonical_file_path: &Path,
    mount_root: &Path,
    os_family: HostOsFamily,
    fs_ops: &dyn CleanupFsOps,
) -> AncestorInstallationCheck {
    const MAX_MARKER_ANCESTOR_LEVELS: usize = 12;
    let mount_key = normalize_path_key_for_os(mount_root, os_family);

    let mut cursor = canonical_file_path.parent();
    let mut depth = 0usize;
    while let Some(dir) = cursor {
        let dir_key = normalize_path_key_for_os(dir, os_family);
        if dir_key.is_empty() || dir_key == mount_key {
            return AncestorInstallationCheck::VerifiedNoMarkers;
        }
        if depth >= MAX_MARKER_ANCESTOR_LEVELS {
            return AncestorInstallationCheck::InspectionFailed(
                "Path nesting exceeds bounded installation-marker verification depth.".into(),
            );
        }

        // Verify the ancestor directory itself is readable and not a reparse/system folder.
        match fs_ops.probe_entry(dir, 4096, false) {
            Ok(dir_probe) => {
                if !dir_probe.exists || !dir_probe.is_dir {
                    return AncestorInstallationCheck::InspectionFailed(format!(
                        "Ancestor folder '{}' could not be verified as an active directory.",
                        dir.display()
                    ));
                }
                if dir_probe.is_reparse || dir_probe.is_name_surrogate_reparse {
                    return AncestorInstallationCheck::Protected(ProtectedMatch {
                        reason_code: FileSafetyReasonCode::ReparseOrSymlink,
                        badge_label: "Protected • Junction or symlink".into(),
                        detail_reason:
                            "Ancestor directory is a junction, mount point, or symbolic link."
                                .into(),
                        uninstall_guidance: None,
                        installed_game: None,
                        launcher_label: None,
                    });
                }
            }
            Err(err) => {
                return AncestorInstallationCheck::InspectionFailed(format!(
                    "Could not inspect ancestor folder '{}': {err}",
                    dir.display()
                ));
            }
        }

        let dir_title = dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "this application".into());

        // 1. Xbox / Microsoft Store standalone root markers
        for marker in ["MicrosoftGame.config", "gamelaunchhelper.exe"] {
            match probe_installation_marker(fs_ops, &dir.join(marker), false) {
                Ok(true) => {
                    return AncestorInstallationCheck::Protected(ProtectedMatch {
                        reason_code: FileSafetyReasonCode::ManagedGameInstallation,
                        badge_label: "Protected • Uninstall through Xbox".into(),
                        detail_reason: format!(
                            "Installed game file ({dir_title}) managed by Xbox."
                        ),
                        uninstall_guidance: Some(format!(
                            "To free space safely, uninstall {dir_title} through the Xbox app."
                        )),
                        installed_game: Some(dir_title),
                        launcher_label: Some("the Xbox app".into()),
                    });
                }
                Ok(false) => {}
                Err(msg) => return AncestorInstallationCheck::InspectionFailed(msg),
            }
        }

        // 2. Epic Games standalone marker
        match probe_installation_marker(fs_ops, &dir.join(".egstore"), true) {
            Ok(true) => {
                return AncestorInstallationCheck::Protected(ProtectedMatch {
                    reason_code: FileSafetyReasonCode::ManagedGameInstallation,
                    badge_label: "Protected • Uninstall through Epic Games".into(),
                    detail_reason: format!(
                        "Installed game file ({dir_title}) managed by the Epic Games Launcher."
                    ),
                    uninstall_guidance: Some(format!(
                        "To free space safely, uninstall {dir_title} through the Epic Games Launcher."
                    )),
                    installed_game: Some(dir_title),
                    launcher_label: Some("the Epic Games Launcher".into()),
                });
            }
            Ok(false) => {}
            Err(msg) => return AncestorInstallationCheck::InspectionFailed(msg),
        }

        // 3. Battle.net standalone marker
        match probe_installation_marker(fs_ops, &dir.join(".build.info"), false) {
            Ok(true) => {
                return AncestorInstallationCheck::Protected(ProtectedMatch {
                    reason_code: FileSafetyReasonCode::ManagedGameInstallation,
                    badge_label: "Protected • Uninstall through Battle.net".into(),
                    detail_reason: format!(
                        "Installed game file ({dir_title}) managed by Battle.net."
                    ),
                    uninstall_guidance: Some(format!(
                        "To free space safely, uninstall {dir_title} through Battle.net."
                    )),
                    installed_game: Some(dir_title),
                    launcher_label: Some("Battle.net".into()),
                });
            }
            Ok(false) => {}
            Err(msg) => return AncestorInstallationCheck::InspectionFailed(msg),
        }

        // 4. Unity / Unreal / Steam / GOG / EA standalone game markers (protects binaries AND data files!)
        let unreal_binaries = dir.join("Engine").join("Binaries");
        let game_markers: [(&str, PathBuf, bool); 9] = [
            ("UnityPlayer.dll", dir.join("UnityPlayer.dll"), false),
            (
                "UnityCrashHandler64.exe",
                dir.join("UnityCrashHandler64.exe"),
                false,
            ),
            ("Engine/Binaries", unreal_binaries, true),
            ("steam_appid.txt", dir.join("steam_appid.txt"), false),
            ("steam_api64.dll", dir.join("steam_api64.dll"), false),
            ("steam_api.dll", dir.join("steam_api.dll"), false),
            ("goggame.dll", dir.join("goggame.dll"), false),
            ("__Installer", dir.join("__Installer"), true),
            (".itch.toml", dir.join(".itch.toml"), false),
        ];
        for (_label, marker_path, expect_dir) in game_markers {
            match probe_installation_marker(fs_ops, &marker_path, expect_dir) {
                Ok(true) => {
                    return AncestorInstallationCheck::Protected(ProtectedMatch {
                        reason_code: FileSafetyReasonCode::ManagedGameInstallation,
                        badge_label: "Protected • Installed game".into(),
                        detail_reason: format!(
                            "'{dir_title}' contains installed game markers and is protected in GRAVITY."
                        ),
                        uninstall_guidance: Some(format!(
                            "Uninstall {dir_title} through its game launcher or {}.",
                            os_family.app_uninstall_guidance()
                        )),
                        installed_game: Some(dir_title),
                        launcher_label: Some("its game launcher".into()),
                    });
                }
                Ok(false) => {}
                Err(msg) => return AncestorInstallationCheck::InspectionFailed(msg),
            }
        }

        // 5. Custom installed application markers (Inno Setup, NSIS, MSIX/AppX, Electron, macOS bundle, Flatpak/AppImage)
        //    Applied to ALL files under the installation directory, including non-binary data files!
        let electron_asar = dir.join("resources").join("app.asar");
        let macos_plist = dir.join("Contents").join("Info.plist");
        let app_markers: [(&str, PathBuf, bool); 10] = [
            ("AppxManifest.xml", dir.join("AppxManifest.xml"), false),
            ("unins000.exe", dir.join("unins000.exe"), false),
            ("unins000.dat", dir.join("unins000.dat"), false),
            ("uninstall.exe", dir.join("uninstall.exe"), false),
            ("uninst.exe", dir.join("uninst.exe"), false),
            ("uninstaller.exe", dir.join("uninstaller.exe"), false),
            ("resources/app.asar", electron_asar, false),
            ("Contents/Info.plist", macos_plist, false),
            (".flatpak-info", dir.join(".flatpak-info"), false),
            ("AppRun", dir.join("AppRun"), false),
        ];
        for (rel, marker_path, expect_dir) in app_markers {
            match probe_installation_marker(fs_ops, &marker_path, expect_dir) {
                Ok(true) => {
                    return AncestorInstallationCheck::Protected(protected_app_for(
                        os_family,
                        format!(
                            "'{dir_title}' is an installed application directory (detected '{rel}')."
                        ),
                    ));
                }
                Ok(false) => {}
                Err(msg) => return AncestorInstallationCheck::InspectionFailed(msg),
            }
        }

        cursor = dir.parent();
        depth += 1;
    }

    AncestorInstallationCheck::VerifiedNoMarkers
}

enum PersonalLocationVerdict {
    VerifiedApprovedRoot,
    UnverifiedLocation,
    InspectionFailed(String),
}

fn verify_live_positive_personal_location(
    canonical_mount_path: &Path,
    canonical_host_path: &Path,
    ctx: &SafetyPolicyContext<'_>,
    fs_ops: &dyn CleanupFsOps,
) -> PersonalLocationVerdict {
    let mount_key = ctx.norm_key(ctx.mount_root);
    let cand_mount_key = ctx.norm_key(canonical_mount_path);
    let cand_host_key = ctx.norm_key(canonical_host_path);
    if mount_key.is_empty() || cand_mount_key.is_empty() || cand_host_key.is_empty() {
        return PersonalLocationVerdict::InspectionFailed(
            "Canonical file path could not be normalized for personal-folder verification.".into(),
        );
    }

    let mut saw_probe_error: Option<String> = None;

    for raw_root in ctx.effective_approved_personal_roots() {
        let raw_root_key = ctx.norm_key(&raw_root);
        if raw_root_key.is_empty()
            || raw_root_key == mount_key
            || !root_applies_to_mount(&raw_root_key, &mount_key)
        {
            continue;
        }

        let might_match = (cand_mount_key != raw_root_key
            && is_same_or_descendant_key(&cand_mount_key, &raw_root_key))
            || path_contains_potential_8dot3_alias(&raw_root.to_string_lossy());
        if !might_match {
            continue;
        }

        if validate_directory_or_target_for_cleanup_route(
            &raw_root,
            ctx.mount_root,
            ctx,
            DirectoryPolicyPurpose::PersonalDataRoot,
        )
        .is_err()
        {
            continue;
        }

        if let Err(err) = fs_ops.verify_no_reparse_ancestors(&raw_root, ctx.mount_root) {
            match err {
                CleanupFsError::NotFound => continue,
                other => {
                    saw_probe_error = Some(format!(
                        "Could not verify personal folder ancestors for '{}': {other}",
                        raw_root.display()
                    ));
                    continue;
                }
            }
        }

        let canon_root = match fs_ops.resolve_canonical_path_within_mount(&raw_root, ctx.mount_root)
        {
            Ok(c) => c,
            Err(CleanupFsError::NotFound) => continue,
            Err(other) => {
                saw_probe_error = Some(format!(
                    "Could not resolve canonical personal folder '{}': {other}",
                    raw_root.display()
                ));
                continue;
            }
        };

        if validate_directory_or_target_for_cleanup_route(
            &canon_root.mount_anchored_path,
            ctx.mount_root,
            ctx,
            DirectoryPolicyPurpose::PersonalDataRoot,
        )
        .is_err()
        {
            continue;
        }

        let root_probe = match fs_ops.probe_entry(&canon_root.mount_anchored_path, 4096, false) {
            Ok(p) => p,
            Err(CleanupFsError::NotFound) => continue,
            Err(other) => {
                saw_probe_error = Some(format!(
                    "Could not inspect personal folder '{}': {other}",
                    canon_root.mount_anchored_path.display()
                ));
                continue;
            }
        };

        if !root_probe.exists
            || !root_probe.is_dir
            || root_probe.is_reparse
            || root_probe.is_name_surrogate_reparse
            || root_probe.is_system
        {
            continue;
        }

        let canon_root_mount_key = ctx.norm_key(&canon_root.mount_anchored_path);
        let canon_root_host_key = ctx.norm_key(&canon_root.host_final_path);
        if canon_root_mount_key.is_empty()
            || canon_root_mount_key == mount_key
            || canon_root_host_key.is_empty()
        {
            continue;
        }

        let inside_mount = cand_mount_key != canon_root_mount_key
            && is_same_or_descendant_key(&cand_mount_key, &canon_root_mount_key);
        let inside_host = cand_host_key != canon_root_host_key
            && is_same_or_descendant_key(&cand_host_key, &canon_root_host_key);
        if inside_mount && inside_host {
            return PersonalLocationVerdict::VerifiedApprovedRoot;
        }
    }

    if let Some(err_msg) = saw_probe_error {
        PersonalLocationVerdict::InspectionFailed(err_msg)
    } else {
        PersonalLocationVerdict::UnverifiedLocation
    }
}

#[allow(clippy::too_many_arguments)]
fn build_blocked_verdict(
    requested_path: &str,
    normalized_path_key: String,
    canonical_path: Option<String>,
    safety_class: FileSafetyClass,
    reason_code: FileSafetyReasonCode,
    badge_label: impl Into<String>,
    detail_reason: impl Into<String>,
    uninstall_guidance: Option<String>,
    installed_game: Option<String>,
    launcher_label: Option<String>,
    probe: Option<&CleanupNodeProbe>,
) -> LiveFileSafetyVerdict {
    let entry_kind = if probe.is_some_and(|p| p.is_dir) {
        CleanupEntryKind::Directory
    } else {
        CleanupEntryKind::File
    };
    LiveFileSafetyVerdict {
        item: FileSafetyInspectionItem {
            requested_path: requested_path.to_string(),
            normalized_path_key,
            canonical_path,
            entry_kind,
            safety_class,
            reason_code,
            can_recycle: false,
            can_manual_delete: false,
            can_auto_cleanup: false,
            can_quarantine: false,
            badge_label: badge_label.into(),
            detail_headline: READ_ONLY_DETAIL_HEADLINE.into(),
            detail_reason: detail_reason.into(),
            uninstall_guidance,
            installed_game,
            launcher_label,
            allocated_bytes: probe.map_or(0, |p| p.allocated_bytes),
            logical_bytes: probe.map_or(0, |p| p.logical_bytes),
            hardlink_count: probe.map_or(1, |p| p.hardlink_count),
            is_in_use: probe.is_some_and(|p| p.is_in_use),
            is_readonly: probe.is_some_and(|p| p.is_readonly),
        },
        verified_identity: None,
    }
}

/// Authoritative live file-only safety evaluation (blocks directories; preserved for legacy callers).
pub fn evaluate_live_file_safety(
    raw_path: &str,
    ctx: &SafetyPolicyContext<'_>,
    fs_ops: &dyn CleanupFsOps,
    cluster_bytes: u64,
    now_utc: DateTime<Utc>,
) -> LiveFileSafetyVerdict {
    evaluate_live_entry_safety(raw_path, ctx, fs_ops, cluster_bytes, now_utc, false, 0)
}

/// Authoritative live safety evaluation for BOTH regular files and eligible personal/standalone
/// folders. Executed during Storage Explorer inspection AND again immediately before Move to
/// Recycle Bin, permanent deletion, or Quarantine.
pub fn evaluate_live_entry_safety(
    raw_path: &str,
    ctx: &SafetyPolicyContext<'_>,
    fs_ops: &dyn CleanupFsOps,
    cluster_bytes: u64,
    now_utc: DateTime<Utc>,
    allow_directories: bool,
    max_folder_entries: usize,
) -> LiveFileSafetyVerdict {
    let os_family = ctx.os_family();
    let verified_destructive = matches!(os_family, HostOsFamily::Windows);
    let trimmed = raw_path;
    let req_path_buf = PathBuf::from(raw_path.trim());
    let norm_key = ctx.norm_key(&req_path_buf);

    // 1. Strict raw path hygiene (ADS, traversal, device names, trailing dots/spaces, UNC)
    if let Err(hygiene_msg) = validate_raw_path_hygiene_for_os(raw_path, os_family) {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            None,
            FileSafetyClass::Protected,
            FileSafetyReasonCode::MalformedOrAliasPath,
            "Protected • Restricted path",
            hygiene_msg,
            None,
            None,
            None,
            None,
        );
    }

    // 2. Verify live volume identity & strict mount containment
    let (resolved_vid, _) = match fs_ops.resolve_volume_for_path(&req_path_buf) {
        Ok(pair) => pair,
        Err(err) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::VolumeUnavailableOrStale,
                "Check required • Drive unavailable",
                format!("Could not verify drive for path ({err})."),
                None,
                None,
                None,
                None,
            );
        }
    };
    if resolved_vid != ctx.expected_volume_id {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            None,
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::OutsideSelectedVolume,
            "Check required • Different drive",
            "File belongs to a different volume than the currently selected drive.",
            None,
            None,
            None,
            None,
        );
    }

    let mount_key = ctx.norm_key(ctx.mount_root);
    if norm_key == mount_key {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            None,
            FileSafetyClass::Protected,
            FileSafetyReasonCode::DirectoryNotAllowed,
            "Protected • Drive root",
            "Drive roots cannot be deleted or moved.",
            None,
            None,
            None,
            None,
        );
    }
    if !is_same_or_descendant_key(&norm_key, &mount_key) {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            None,
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::OutsideSelectedVolume,
            "Check required • Outside drive",
            "File is not strictly inside the selected drive mount.",
            None,
            None,
            None,
            None,
        );
    }

    // 3. Structural check on raw path BEFORE handle probing so locked OS files (`pagefile.sys`,
    //    `System32\config\SAM`, etc.) always surface their exact `Protected` reason!
    let maybe_raw_structural = match_structural_protection(&req_path_buf, ctx.mount_root, ctx);
    if let Some(m) = maybe_raw_structural {
        // Probe metadata read-only (non-exclusive) solely so accurate measured size can be reported if readable.
        let ro_probe = fs_ops.probe_entry(&req_path_buf, cluster_bytes, false).ok();
        return build_blocked_verdict(
            trimmed,
            norm_key,
            None,
            FileSafetyClass::Protected,
            m.reason_code,
            m.badge_label,
            m.detail_reason,
            m.uninstall_guidance,
            m.installed_game,
            m.launcher_label,
            ro_probe.as_ref().filter(|p| p.exists),
        );
    }

    // 4. Reject reparse / junction / symlink ancestors before canonical handle open
    match fs_ops.verify_no_reparse_ancestors(&req_path_buf, ctx.mount_root) {
        Ok(()) => {}
        Err(CleanupFsError::ReparsePointDetected(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::Protected,
                FileSafetyReasonCode::ReparseOrSymlink,
                "Protected • Junction or symlink",
                "Files reached through NTFS junctions, mount points, or symbolic links cannot be deleted in GRAVITY.",
                None,
                None,
                None,
                None,
            );
        }
        Err(CleanupFsError::NotFound) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::NotFound,
                "Unavailable • File not found",
                "File no longer exists on disk.",
                None,
                None,
                None,
                None,
            );
        }
        Err(CleanupFsError::AccessDenied(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::Protected,
                FileSafetyReasonCode::PermissionDenied,
                "Protected • Access denied",
                "Windows denied permission to verify an ancestor folder of this file.",
                None,
                None,
                None,
                None,
            );
        }
        Err(other) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Cannot verify path",
                format!("Could not verify path ancestors ({other})."),
                None,
                None,
                None,
                None,
            );
        }
    }

    // 5. Resolve canonical long-name path (expanding 8.3 aliases like `PROGRA~1` -> `Program Files`
    //    and verifying strict containment inside `ctx.mount_root`).
    let canonical = match fs_ops.resolve_canonical_path_within_mount(&req_path_buf, ctx.mount_root)
    {
        Ok(c) => c,
        Err(CleanupFsError::NotFound) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::NotFound,
                "Unavailable • File not found",
                "File no longer exists on disk.",
                None,
                None,
                None,
                None,
            );
        }
        Err(CleanupFsError::ReparsePointDetected(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::Protected,
                FileSafetyReasonCode::ReparseOrSymlink,
                "Protected • Junction or symlink",
                "Path resolved across a junction or symbolic link.",
                None,
                None,
                None,
                None,
            );
        }
        Err(CleanupFsError::AccessDenied(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::Protected,
                FileSafetyReasonCode::PermissionDenied,
                "Protected • Access denied",
                "Windows denied permission to resolve this file's canonical identity.",
                None,
                None,
                None,
                None,
            );
        }
        Err(CleanupFsError::ProtectedOrUnsafe(msg)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::Protected,
                FileSafetyReasonCode::MalformedOrAliasPath,
                "Protected • Unsafe alias",
                msg,
                None,
                None,
                None,
                None,
            );
        }
        Err(other) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                None,
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Unverified identity",
                format!("Could not verify canonical file path ({other})."),
                None,
                None,
                None,
                None,
            );
        }
    };

    let canonical_str = canonical.mount_anchored_path.display().to_string();

    // Re-run structural protection against BOTH the expanded mount-anchored canonical path
    // AND (when `host_final_path` is directly on a real host drive) the host final path!
    if let Some(m) =
        match_structural_protection(&canonical.mount_anchored_path, ctx.mount_root, ctx)
    {
        let ro_probe = fs_ops
            .probe_entry(&canonical.mount_anchored_path, cluster_bytes, false)
            .ok();
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            m.reason_code,
            m.badge_label,
            m.detail_reason,
            m.uninstall_guidance,
            m.installed_game,
            m.launcher_label,
            ro_probe.as_ref().filter(|p| p.exists),
        );
    }

    // If `mount_root` is a real drive/volume root (`C:\` or `/`), also check `host_final_path`
    if ctx.norm_key(ctx.mount_root).len() <= 3 {
        if let Some(m) =
            match_structural_protection(&canonical.host_final_path, ctx.mount_root, ctx)
        {
            let ro_probe = fs_ops
                .probe_entry(&canonical.mount_anchored_path, cluster_bytes, false)
                .ok();
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                m.reason_code,
                m.badge_label,
                m.detail_reason,
                m.uninstall_guidance,
                m.installed_game,
                m.launcher_label,
                ro_probe.as_ref().filter(|p| p.exists),
            );
        }
    }

    // 6. Probe live entry attributes, NTFS file ID, hardlink count, and exclusive share lock
    let probe = match fs_ops.probe_entry(&canonical.mount_anchored_path, cluster_bytes, true) {
        Ok(p) => p,
        Err(CleanupFsError::AccessDenied(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                FileSafetyReasonCode::PermissionDenied,
                "Protected • Access denied",
                "Current Windows user is not permitted to inspect or remove this file.",
                None,
                None,
                None,
                None,
            );
        }
        Err(CleanupFsError::ReparsePointDetected(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                FileSafetyReasonCode::ReparseOrSymlink,
                "Protected • Junction or symlink",
                "Symbolic links and reparse points cannot be deleted in GRAVITY.",
                None,
                None,
                None,
                None,
            );
        }
        Err(other) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Metadata unavailable",
                format!("Could not read live file metadata ({other})."),
                None,
                None,
                None,
                None,
            );
        }
    };

    if !probe.exists {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::NotFound,
            "Unavailable • File not found",
            "File no longer exists on disk.",
            None,
            None,
            None,
            None,
        );
    }

    if probe.is_dir {
        if !allow_directories {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                FileSafetyReasonCode::DirectoryNotAllowed,
                "Protected • Folder",
                "Folders cannot be permanently deleted on this route in GRAVITY.",
                None,
                None,
                None,
                Some(&probe),
            );
        }
        return evaluate_live_directory_safety(
            trimmed,
            norm_key,
            canonical,
            canonical_str,
            &probe,
            ctx,
            fs_ops,
            cluster_bytes,
            max_folder_entries,
        );
    }

    if probe.is_name_surrogate_reparse || probe.is_reparse {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::ReparseOrSymlink,
            "Protected • Symbolic link or reparse file",
            "Symbolic links and NTFS reparse files are excluded from deletion.",
            None,
            None,
            None,
            Some(&probe),
        );
    }

    if probe.is_cloud_recall {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::CloudPlaceholder,
            "Protected • Cloud placeholder",
            "Cloud-only placeholder file — manage it in OneDrive or your cloud storage app.",
            None,
            None,
            None,
            Some(&probe),
        );
    }

    // System or immutable attribute protects the file unconditionally regardless of extension, size, or folder!
    if probe.is_system || probe.is_immutable {
        let (badge, detail) = if probe.is_immutable {
            (
                "Protected • Immutable file",
                format!(
                    "File carries an OS immutable or SIP protection flag on {} and cannot be modified.",
                    os_family.os_display_name()
                ),
            )
        } else {
            (
                "Protected • Windows needs this",
                "File carries the Windows SYSTEM attribute and is protected from removal.".into(),
            )
        };
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::SystemAttributeProtected,
            badge,
            detail,
            None,
            None,
            None,
            Some(&probe),
        );
    }

    // On Unix (Linux/macOS), verify file UID matches the running standard user!
    if let (Some(file_uid), Some(cur_uid)) = (probe.owner_uid, ctx.env.current_uid) {
        if file_uid != cur_uid {
            let (reason_code, badge, detail) = if file_uid == 0 || file_uid < 500 {
                (
                    FileSafetyReasonCode::PermissionDenied,
                    "Protected • System-owned file",
                    format!(
                        "File is owned by a privileged {} system account (UID {file_uid}).",
                        os_family.os_display_name()
                    ),
                )
            } else {
                (
                    FileSafetyReasonCode::OtherUserProfile,
                    "Protected • Another user's file",
                    format!(
                        "File is owned by another {} user account (UID {file_uid}).",
                        os_family.os_display_name()
                    ),
                )
            };
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                reason_code,
                badge,
                detail,
                None,
                None,
                None,
                Some(&probe),
            );
        }
    }

    // Bounded live check for standalone games or installed applications on custom data-drive folders
    // (protects BOTH binaries and non-binary data files, and fails closed on metadata probe errors!)
    match detect_live_standalone_game_or_installed_app(
        &canonical.mount_anchored_path,
        ctx.mount_root,
        os_family,
        fs_ops,
    ) {
        AncestorInstallationCheck::VerifiedNoMarkers => {}
        AncestorInstallationCheck::Protected(m) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                m.reason_code,
                m.badge_label,
                m.detail_reason,
                m.uninstall_guidance,
                m.installed_game,
                m.launcher_label,
                Some(&probe),
            );
        }
        AncestorInstallationCheck::InspectionFailed(msg) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Cannot verify folder",
                msg,
                None,
                None,
                None,
                Some(&probe),
            );
        }
    }

    // Root-level file on an OS drive (`<Vol>\Windows` exists or POSIX `/`)
    let canonical_key = ctx.norm_key(&canonical.mount_anchored_path);
    let canonical_rel_depth = strip_root_path_key(&canonical_key, &mount_key)
        .map(|r| r.split(['\\', '/']).filter(|s| !s.is_empty()).count())
        .unwrap_or(0);
    let volume_is_os = if ctx.volume_has_windows_dir || (os_family.is_unix() && mount_key == "/") {
        true
    } else if canonical_rel_depth == 1 && !os_family.is_unix() {
        match fs_ops.probe_entry(&ctx.mount_root.join("Windows"), 4096, false) {
            Ok(p) => p.exists && p.is_dir,
            Err(CleanupFsError::NotFound) => false,
            Err(err) => {
                return build_blocked_verdict(
                    trimmed,
                    norm_key,
                    Some(canonical_str),
                    FileSafetyClass::UnknownOrUnverified,
                    FileSafetyReasonCode::UnverifiedIdentityOrRole,
                    "Check required • Cannot verify volume",
                    format!(
                        "Could not verify whether volume contains a Windows installation ({err})."
                    ),
                    None,
                    None,
                    None,
                    Some(&probe),
                );
            }
        }
    } else {
        false
    };
    if canonical_rel_depth == 1 && volume_is_os {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::WindowsOsOrBoot,
            "Protected • Windows drive root",
            "Files directly at the root of a Windows OS drive are protected in GRAVITY.",
            None,
            None,
            None,
            Some(&probe),
        );
    }

    if probe.is_readonly {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::ReadOnlyAttribute,
            "Protected • Read-only",
            "File is marked read-only in Windows.",
            None,
            None,
            None,
            Some(&probe),
        );
    }

    let Some(verified_fid) = probe.file_id else {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::UnverifiedIdentityOrRole,
            "Check required • Unverified identity",
            "Stable NTFS file identity could not be verified on this volume.",
            None,
            None,
            None,
            Some(&probe),
        );
    };

    if probe.hardlink_count != 1 {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::MultipleHardLinks,
            "Protected • Multiple hard links",
            format!(
                "File has {} NTFS hard links; deleting one path is blocked and would not safely reclaim space.",
                probe.hardlink_count
            ),
            None,
            None,
            None,
            Some(&probe),
        );
    }

    if probe.is_in_use {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::LockedOrInUse,
            "Check required • File in use",
            "File is currently open in another running program.",
            None,
            None,
            None,
            Some(&probe),
        );
    }

    // 7. Verify Windows `DELETE` ACL permission for the current standard Windows user
    match fs_ops.probe_delete_permission(&canonical.mount_anchored_path) {
        Ok(()) => {}
        Err(CleanupFsError::AccessDenied(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                FileSafetyReasonCode::PermissionDenied,
                "Protected • Permission denied",
                "Your Windows user account does not have permission to delete this file.",
                None,
                None,
                None,
                Some(&probe),
            );
        }
        Err(CleanupFsError::InUse(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::LockedOrInUse,
                "Check required • File in use",
                "File is currently locked by another running process.",
                None,
                None,
                None,
                Some(&probe),
            );
        }
        Err(CleanupFsError::ProtectedOrUnsafe(msg)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                FileSafetyReasonCode::SystemAttributeProtected,
                "Protected • Windows needs this",
                msg,
                None,
                None,
                None,
                Some(&probe),
            );
        }
        Err(CleanupFsError::ReparsePointDetected(_)) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                FileSafetyReasonCode::ReparseOrSymlink,
                "Protected • Symbolic link",
                "Symbolic links and reparse points cannot be deleted.",
                None,
                None,
                None,
                Some(&probe),
            );
        }
        Err(other) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Cannot verify permissions",
                format!("Could not confirm Windows delete permission ({other})."),
                None,
                None,
                None,
                Some(&probe),
            );
        }
    }

    // 8. Temporary-directory & `.tmp`/`.temp` rule enforcement:
    //    Inside known Temp folders (or for any `.tmp`/`.temp` file), ONLY files satisfying one of
    //    GRAVITY's 6 documented `(name + location)` rules AND `>= 24h` age qualify; recent or
    //    unrecognized `.tmp` files fail closed (`UnknownOrUnverified`).
    let leaf_name = canonical
        .mount_anchored_path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sys_temp = ctx.effective_system_temp();
    let user_prof = ctx.effective_current_user_profile();
    let parent_temp_kind: Option<TempLocationKind> =
        canonical.mount_anchored_path.parent().and_then(|p| {
            classify_known_temp_directory_on_mount_for_os(
                p,
                ctx.mount_root,
                sys_temp.as_deref(),
                user_prof.as_deref(),
                os_family,
            )
        });

    if let Some(loc_kind) = parent_temp_kind {
        let min_age_secs = DEFAULT_TEMP_STALE_HOURS * 3600;
        let Some((age_secs, _)) = verified_stale_modified_age_secs(
            now_utc,
            probe.modified_time_100ns,
            probe.creation_time_100ns,
            min_age_secs,
        ) else {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Recent temp file",
                "Temporary file was modified within the last 24 hours and may still be needed by a running app.",
                None,
                None,
                None,
                Some(&probe),
            );
        };

        match classify_documented_disposable_temp_file(&leaf_name, loc_kind, "Temp", age_secs) {
            HighConfidenceTempVerdict::Eligible { short_reason, .. } => {
                let verified = VerifiedLiveFileIdentity {
                    entry_kind: CleanupEntryKind::File,
                    canonical_mount_path: canonical.mount_anchored_path,
                    canonical_host_path: canonical.host_final_path,
                    file_id: verified_fid,
                    logical_bytes: probe.logical_bytes,
                    allocated_bytes: probe.allocated_bytes,
                    item_count: 1,
                    files_count: 1,
                    dirs_count: 0,
                    modified_time_100ns: probe.modified_time_100ns,
                    creation_time_100ns: probe.creation_time_100ns,
                    hardlink_count: 1,
                };
                let (badge, headline) = if verified_destructive {
                    (
                        "Temporary file".into(),
                        ELIGIBLE_TEMP_DETAIL_HEADLINE.into(),
                    )
                } else {
                    (
                        "Temporary file • Read-only".into(),
                        format!(
                            "Read-only in GRAVITY on {} — use {}.",
                            os_family.os_display_name(),
                            os_family.reveal_action_label()
                        ),
                    )
                };
                return LiveFileSafetyVerdict {
                    item: FileSafetyInspectionItem {
                        requested_path: trimmed.to_string(),
                        normalized_path_key: norm_key,
                        canonical_path: Some(canonical_str),
                        entry_kind: CleanupEntryKind::File,
                        safety_class: FileSafetyClass::RecognizedTemporaryFile,
                        reason_code: FileSafetyReasonCode::DocumentedTempRule,
                        can_recycle: verified_destructive,
                        can_manual_delete: verified_destructive,
                        can_auto_cleanup: verified_destructive,
                        can_quarantine: verified_destructive,
                        badge_label: badge,
                        detail_headline: headline,
                        detail_reason: short_reason,
                        uninstall_guidance: None,
                        installed_game: None,
                        launcher_label: None,
                        allocated_bytes: probe.allocated_bytes,
                        logical_bytes: probe.logical_bytes,
                        hardlink_count: 1,
                        is_in_use: false,
                        is_readonly: false,
                    },
                    verified_identity: if verified_destructive {
                        Some(verified)
                    } else {
                        None
                    },
                };
            }
            HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(detail) => {
                return build_blocked_verdict(
                    trimmed,
                    norm_key,
                    Some(canonical_str),
                    FileSafetyClass::UnknownOrUnverified,
                    FileSafetyReasonCode::UnverifiedIdentityOrRole,
                    "Check required • Backup or dump",
                    detail,
                    None,
                    None,
                    None,
                    Some(&probe),
                );
            }
            HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain => {
                return build_blocked_verdict(
                    trimmed,
                    norm_key,
                    Some(canonical_str),
                    FileSafetyClass::UnknownOrUnverified,
                    FileSafetyReasonCode::UnverifiedIdentityOrRole,
                    "Check required • Unrecognized temp file",
                    "File inside temporary location does not match a documented disposable rule.",
                    None,
                    None,
                    None,
                    Some(&probe),
                );
            }
        }
    }

    if is_temp_extension(&leaf_name) {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::UnverifiedIdentityOrRole,
            "Check required • Unrecognized .tmp",
            "Unrecognized .tmp/.temp file outside documented temporary locations is kept read-only.",
            None,
            None,
            None,
            Some(&probe),
        );
    }

    // 9. Positive personal-location requirement!
    //    Drive selection, write permission, file size, extension, or absence of danger markers
    //    NEVER establishes manual-delete eligibility on its own. Require live proof that the
    //    canonical target resides strictly inside a resolved Windows Known Personal Folder for
    //    the current user (including redirected Known Folders) or an explicitly verified personal
    //    data directory!
    match verify_live_positive_personal_location(
        &canonical.mount_anchored_path,
        &canonical.host_final_path,
        ctx,
        fs_ops,
    ) {
        PersonalLocationVerdict::VerifiedApprovedRoot => {}
        PersonalLocationVerdict::UnverifiedLocation => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedPersonalLocation,
                "Check required • Unverified folder",
                format!(
                    "Folder has not been verified as a personal data location for your {} account. Visible for disk accounting and read-only.",
                    os_family.os_display_name()
                ),
                None,
                None,
                None,
                Some(&probe),
            );
        }
        PersonalLocationVerdict::InspectionFailed(msg) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Cannot verify folder",
                msg,
                None,
                None,
                None,
                Some(&probe),
            );
        }
    }

    // 10. Verified ordinary user file inside an approved personal folder!
    let verified = VerifiedLiveFileIdentity {
        entry_kind: CleanupEntryKind::File,
        canonical_mount_path: canonical.mount_anchored_path,
        canonical_host_path: canonical.host_final_path,
        file_id: verified_fid,
        logical_bytes: probe.logical_bytes,
        allocated_bytes: probe.allocated_bytes,
        item_count: 1,
        files_count: 1,
        dirs_count: 0,
        modified_time_100ns: probe.modified_time_100ns,
        creation_time_100ns: probe.creation_time_100ns,
        hardlink_count: 1,
    };

    let (badge, headline, detail) = if verified_destructive {
        (
            "User file".into(),
            ELIGIBLE_USER_DETAIL_HEADLINE.into(),
            "Verified regular file in an approved personal folder. Never suggested automatically."
                .into(),
        )
    } else {
        (
            "User file • Read-only".into(),
            format!(
                "Read-only in GRAVITY on {} — use {}.",
                os_family.os_display_name(),
                os_family.reveal_action_label()
            ),
            format!(
                "Verified regular file in an approved personal folder. Destructive actions stay fail-closed on {}; use {} to move items to {} safely.",
                os_family.os_display_name(),
                os_family.reveal_action_label(),
                os_family.trash_name()
            ),
        )
    };

    LiveFileSafetyVerdict {
        item: FileSafetyInspectionItem {
            requested_path: trimmed.to_string(),
            normalized_path_key: norm_key,
            canonical_path: Some(canonical_str),
            entry_kind: CleanupEntryKind::File,
            safety_class: FileSafetyClass::OrdinaryEligibleUserFile,
            reason_code: FileSafetyReasonCode::ApprovedUserLocation,
            can_recycle: verified_destructive,
            can_manual_delete: verified_destructive,
            can_auto_cleanup: false,
            can_quarantine: false,
            badge_label: badge,
            detail_headline: headline,
            detail_reason: detail,
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
            allocated_bytes: probe.allocated_bytes,
            logical_bytes: probe.logical_bytes,
            hardlink_count: 1,
            is_in_use: false,
            is_readonly: false,
        },
        verified_identity: if verified_destructive {
            Some(verified)
        } else {
            None
        },
    }
}

/// Checks whether a candidate folder path is an ancestor of (or identical to) any protected root,
/// registered app/game install directory, user profile root, or Known Personal Folder root itself
/// (e.g. users may delete `Downloads\OldProject`, never `Downloads` itself or `C:\Users\Alice`).
fn directory_is_ancestor_of_protected_or_known_root(
    dir_key: &str,
    mount_key: &str,
    ctx: &SafetyPolicyContext<'_>,
) -> Option<&'static str> {
    // 1. GRAVITY data / vault / install roots
    for gdir in [
        Some(ctx.app_local_data_dir),
        Some(ctx.active_quarantine_root),
        Some(ctx.default_quarantine_root),
    ]
    .into_iter()
    .flatten()
    .chain(ctx.env.gravity_install_dirs.iter().map(PathBuf::as_path))
    {
        let gkey = ctx.norm_key(gdir);
        if root_applies_to_mount(&gkey, mount_key) && is_same_or_descendant_key(&gkey, dir_key) {
            return Some(
                "Folder contains GRAVITY's own application files, database, or Quarantine Vault.",
            );
        }
    }

    // 2. OS / System / Program Files / ProgramData / extra protected roots
    for sys_dir in [
        ctx.env.windows_dir.as_deref(),
        ctx.env.system_dir.as_deref(),
        ctx.env.system_x86_dir.as_deref(),
        ctx.env.program_data_dir.as_deref(),
        ctx.env.users_root_dir.as_deref(),
        ctx.env.public_profile_dir.as_deref(),
        ctx.env.current_user_profile_dir.as_deref(),
        ctx.env.current_user_local_appdata_dir.as_deref(),
        ctx.env.current_user_roaming_appdata_dir.as_deref(),
    ]
    .into_iter()
    .flatten()
    .chain(ctx.env.program_files_dirs.iter().map(PathBuf::as_path))
    .chain(ctx.env.extra_protected_dirs.iter().map(PathBuf::as_path))
    {
        let skey = ctx.norm_key(sys_dir);
        if !skey.is_empty()
            && skey != mount_key
            && root_applies_to_mount(&skey, mount_key)
            && is_same_or_descendant_key(&skey, dir_key)
        {
            return Some(
                "Folder contains a Windows operating system, program, or user-profile root directory.",
            );
        }
    }

    // 3. Any verified registered app or managed game installation folder on this volume
    for app_dir in ctx.registered_app_install_dirs {
        let akey = ctx.norm_key(app_dir);
        if !akey.is_empty()
            && akey != mount_key
            && root_applies_to_mount(&akey, mount_key)
            && is_same_or_descendant_key(&akey, dir_key)
        {
            return Some(
                "Folder contains a registered application or managed game installation. Use Uninstall in GRAVITY instead.",
            );
        }
    }

    // 4. Never allow deleting a Known Personal Folder root itself (`Desktop`, `Documents`, `Downloads`, etc.)
    for known_root in ctx.effective_approved_personal_roots() {
        let kkey = ctx.norm_key(&known_root);
        if !kkey.is_empty()
            && kkey != mount_key
            && root_applies_to_mount(&kkey, mount_key)
            && (dir_key == kkey || is_same_or_descendant_key(&kkey, dir_key))
        {
            return Some(
                "Personal folder roots (such as Desktop, Documents, or Downloads) cannot be deleted as a whole; select subfolders or files inside them instead.",
            );
        }
    }

    None
}

fn is_disallowed_subtree_marker_name(lower_name: &str, is_dir: bool) -> Option<&'static str> {
    if is_dir {
        if matches!(
            lower_name,
            ".egstore"
                | "__installer"
                | "windows"
                | "system32"
                | "syswow64"
                | "winsxs"
                | "efi"
                | "boot"
                | "recovery"
                | "$recycle.bin"
                | "system volume information"
        ) {
            return Some("Folder contains a protected system, boot, or managed game subdirectory.");
        }
        return None;
    }

    if PAGING_AND_KERNEL_FILES.contains(&lower_name)
        || is_registry_hive_leaf(lower_name)
        || lower_name.ends_with(".sys")
        || lower_name.ends_with(".efi")
        || lower_name.ends_with(".cat")
        || lower_name.ends_with(".inf")
    {
        return Some("Folder contains a Windows driver, boot, paging, or registry file.");
    }
    if matches!(
        lower_name,
        "microsoftgame.config"
            | "gamelaunchhelper.exe"
            | ".build.info"
            | "unityplayer.dll"
            | "unitycrashhandler64.exe"
            | "steam_appid.txt"
            | "steam_api64.dll"
            | "steam_api.dll"
            | "goggame.dll"
            | ".itch.toml"
            | "appxmanifest.xml"
            | "unins000.exe"
            | "unins000.dat"
            | "uninstall.exe"
            | "uninst.exe"
            | "uninstaller.exe"
            | "app.asar"
    ) {
        return Some(
            "Folder contains an installed application or managed game marker. Use Uninstall in GRAVITY instead.",
        );
    }
    None
}

struct VerifiedSubtreeSummary {
    total_logical_bytes: u64,
    total_allocated_bytes: u64,
    item_count: u64,
    files_count: u64,
    dirs_count: u64,
    has_direct_portable_exe: bool,
}

enum SubtreeSafetyOutcome {
    Clean(VerifiedSubtreeSummary),
    Blocked {
        safety_class: FileSafetyClass,
        reason_code: FileSafetyReasonCode,
        badge: String,
        detail: String,
    },
}

/// Bounded recursive safety audit of a candidate folder subtree:
/// - Rejects ANY descendant junction, symlink, or mount point WITHOUT traversing into its target.
/// - Rejects ANY descendant protected file/directory, driver/installer/game marker, system/immutable/
///   read-only/cloud/multi-hardlink/locked file, or unreadable subdirectory.
/// - Fails closed if the subtree exceeds `max_entries` or `MAX_FOLDER_VERIFY_DEPTH`.
fn verify_directory_subtree_safety(
    root_dir: &Path,
    ctx: &SafetyPolicyContext<'_>,
    fs_ops: &dyn CleanupFsOps,
    cluster_bytes: u64,
    max_entries: usize,
) -> SubtreeSafetyOutcome {
    let mut stack: Vec<(PathBuf, usize)> = vec![(root_dir.to_path_buf(), 0)];
    let mut visited_entries: usize = 0;
    let mut files_count: u64 = 0;
    let mut dirs_count: u64 = 1; // includes root_dir itself
    let mut total_logical_bytes: u64 = 0;
    let mut total_allocated_bytes: u64 = 0;
    let mut has_direct_portable_exe = false;

    while let Some((cur_dir, depth)) = stack.pop() {
        if depth > MAX_FOLDER_VERIFY_DEPTH {
            return SubtreeSafetyOutcome::Blocked {
                safety_class: FileSafetyClass::UnknownOrUnverified,
                reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                badge: "Check required • Deeply nested folder".into(),
                detail: "Folder nesting exceeds GRAVITY's verification depth limit and cannot be verified safely.".into(),
            };
        }

        let mut children = Vec::new();
        let remaining_budget = max_entries.saturating_sub(visited_entries);
        let list_res = fs_ops.list_dir_entries(&cur_dir, &mut |entry| {
            children.push(entry);
            children.len() <= remaining_budget
        });
        if let Err(err) = list_res {
            return match err {
                CleanupFsError::AccessDenied(_) => SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::PermissionDenied,
                    badge: "Protected • Unreadable subfolder".into(),
                    detail: format!(
                        "Windows denied permission to inspect '{}'; GRAVITY leaves partially unreadable folders untouched.",
                        cur_dir.display()
                    ),
                },
                CleanupFsError::ReparsePointDetected(_) => SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                    badge: "Protected • Contains junction or link".into(),
                    detail: "Folder contains a junction, mount point, or symbolic link and cannot be removed in GRAVITY.".into(),
                },
                other => SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::UnknownOrUnverified,
                    reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                    badge: "Check required • Cannot verify contents".into(),
                    detail: format!(
                        "Could not verify all contents inside '{}' ({other}).",
                        cur_dir.display()
                    ),
                },
            };
        }

        for child in children {
            visited_entries += 1;
            if visited_entries > max_entries {
                return SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::UnknownOrUnverified,
                    reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                    badge: "Check required • Too many items to verify".into(),
                    detail: format!(
                        "Folder contains more than {max_entries} items; open the folder and select smaller subfolders or files instead."
                    ),
                };
            }

            let child_path = cur_dir.join(&child.name);
            let child_name_str = child.name.to_string_lossy();
            let lower_name = child_name_str.to_ascii_lowercase();

            // 1. NEVER traverse or delete a folder containing any junction, mount point, or symlink!
            if child.is_reparse || child.is_name_surrogate_reparse {
                return SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                    badge: "Protected • Contains junction or link".into(),
                    detail: format!(
                        "Folder contains junction, mount point, or symbolic link '{}' which could reach protected items outside this folder.",
                        child_name_str
                    ),
                };
            }

            if child.is_cloud_recall {
                return SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                    badge: "Protected • Contains cloud placeholders".into(),
                    detail: format!(
                        "Folder contains cloud-only placeholder '{}'. Manage cloud files in OneDrive or your cloud app.",
                        child_name_str
                    ),
                };
            }

            if child.is_system || child.is_readonly {
                return SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                    badge: "Protected • Contains system or read-only item".into(),
                    detail: format!(
                        "Folder contains protected system or read-only item '{}'.",
                        child_name_str
                    ),
                };
            }

            if let Some(prot) = match_structural_protection(&child_path, ctx.mount_root, ctx) {
                return SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                    badge: "Protected • Contains protected item".into(),
                    detail: format!(
                        "Folder contains protected item '{}': {}",
                        child_name_str, prot.detail_reason
                    ),
                };
            }

            if let Some(marker_msg) = is_disallowed_subtree_marker_name(&lower_name, child.is_dir) {
                return SubtreeSafetyOutcome::Blocked {
                    safety_class: FileSafetyClass::Protected,
                    reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                    badge: "Protected • Contains protected item".into(),
                    detail: format!("{marker_msg} (found '{}').", child_name_str),
                };
            }

            if child.is_dir {
                match fs_ops.probe_entry(&child_path, cluster_bytes, false) {
                    Ok(sub_probe) => {
                        if !sub_probe.exists || !sub_probe.is_dir {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::UnknownOrUnverified,
                                reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                                badge: "Check required • Subfolder changed".into(),
                                detail: format!(
                                    "Subfolder '{}' changed while GRAVITY was verifying this folder.",
                                    child_name_str
                                ),
                            };
                        }
                        if sub_probe.is_reparse
                            || sub_probe.is_name_surrogate_reparse
                            || sub_probe.is_system
                            || sub_probe.is_immutable
                            || sub_probe.is_readonly
                            || sub_probe.is_cloud_recall
                        {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::Protected,
                                reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                                badge: "Protected • Contains protected subfolder".into(),
                                detail: format!(
                                    "Subfolder '{}' is a junction, symlink, system, or read-only directory.",
                                    child_name_str
                                ),
                            };
                        }
                    }
                    Err(err) => {
                        return SubtreeSafetyOutcome::Blocked {
                            safety_class: FileSafetyClass::UnknownOrUnverified,
                            reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                            badge: "Check required • Cannot verify subfolder".into(),
                            detail: format!(
                                "Could not verify subfolder '{}' ({err}).",
                                child_name_str
                            ),
                        };
                    }
                }
                dirs_count = dirs_count.saturating_add(1);
                stack.push((child_path, depth + 1));
            } else {
                match fs_ops.probe_entry(&child_path, cluster_bytes, true) {
                    Ok(fp) => {
                        if !fp.exists || fp.is_dir {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::UnknownOrUnverified,
                                reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                                badge: "Check required • Item changed".into(),
                                detail: format!(
                                    "File '{}' changed while GRAVITY was verifying this folder.",
                                    child_name_str
                                ),
                            };
                        }
                        if fp.is_reparse
                            || fp.is_name_surrogate_reparse
                            || fp.is_system
                            || fp.is_immutable
                            || fp.is_readonly
                            || fp.is_cloud_recall
                        {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::Protected,
                                reason_code: FileSafetyReasonCode::ContainsProtectedItems,
                                badge: "Protected • Contains protected file".into(),
                                detail: format!(
                                    "Folder contains protected, system, read-only, cloud, or reparse file '{}'.",
                                    child_name_str
                                ),
                            };
                        }
                        if fp.hardlink_count != 1 {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::Protected,
                                reason_code: FileSafetyReasonCode::MultipleHardLinks,
                                badge: "Protected • Contains hard-linked file".into(),
                                detail: format!(
                                    "Folder contains file '{}' with {} NTFS hard links.",
                                    child_name_str, fp.hardlink_count
                                ),
                            };
                        }
                        if fp.is_in_use {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::UnknownOrUnverified,
                                reason_code: FileSafetyReasonCode::LockedOrInUse,
                                badge: "Check required • File in use".into(),
                                detail: format!(
                                    "File '{}' inside this folder is currently open in another program.",
                                    child_name_str
                                ),
                            };
                        }
                        if fp.file_id.is_none() {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::UnknownOrUnverified,
                                reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                                badge: "Check required • Unverified identity".into(),
                                detail: format!(
                                    "Could not verify stable file identity for '{}'.",
                                    child_name_str
                                ),
                            };
                        }
                        if let Err(err) = fs_ops.probe_delete_permission(&child_path) {
                            return SubtreeSafetyOutcome::Blocked {
                                safety_class: FileSafetyClass::Protected,
                                reason_code: FileSafetyReasonCode::PermissionDenied,
                                badge: "Protected • Permission denied".into(),
                                detail: format!(
                                    "Windows denied delete permission for '{}' inside this folder ({err}).",
                                    child_name_str
                                ),
                            };
                        }

                        files_count = files_count.saturating_add(1);
                        total_logical_bytes = total_logical_bytes.saturating_add(fp.logical_bytes);
                        total_allocated_bytes =
                            total_allocated_bytes.saturating_add(fp.allocated_bytes);
                        if depth <= 1 && lower_name.ends_with(".exe") {
                            has_direct_portable_exe = true;
                        }
                    }
                    Err(CleanupFsError::AccessDenied(_)) => {
                        return SubtreeSafetyOutcome::Blocked {
                            safety_class: FileSafetyClass::Protected,
                            reason_code: FileSafetyReasonCode::PermissionDenied,
                            badge: "Protected • Access denied".into(),
                            detail: format!(
                                "Windows denied permission to inspect '{}'.",
                                child_name_str
                            ),
                        };
                    }
                    Err(other) => {
                        return SubtreeSafetyOutcome::Blocked {
                            safety_class: FileSafetyClass::UnknownOrUnverified,
                            reason_code: FileSafetyReasonCode::UnverifiedIdentityOrRole,
                            badge: "Check required • Cannot verify file".into(),
                            detail: format!("Could not verify '{}' ({other}).", child_name_str),
                        };
                    }
                }
            }
        }
    }

    SubtreeSafetyOutcome::Clean(VerifiedSubtreeSummary {
        total_logical_bytes,
        total_allocated_bytes,
        item_count: files_count.saturating_add(dirs_count),
        files_count,
        dirs_count,
        has_direct_portable_exe,
    })
}

#[allow(clippy::too_many_arguments)]
fn evaluate_live_directory_safety(
    trimmed: &str,
    norm_key: String,
    canonical: crate::platform::ResolvedCanonicalPaths,
    canonical_str: String,
    probe: &CleanupNodeProbe,
    ctx: &SafetyPolicyContext<'_>,
    fs_ops: &dyn CleanupFsOps,
    cluster_bytes: u64,
    max_folder_entries: usize,
) -> LiveFileSafetyVerdict {
    let os_family = ctx.os_family();
    let verified_destructive = matches!(os_family, HostOsFamily::Windows);
    let mount_key = ctx.norm_key(ctx.mount_root);
    let canon_dir_key = ctx.norm_key(&canonical.mount_anchored_path);

    if probe.is_name_surrogate_reparse || probe.is_reparse {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::ReparseOrSymlink,
            "Protected • Junction or symlink",
            "Directory junctions, mount points, and symbolic links cannot be deleted in GRAVITY.",
            None,
            None,
            None,
            Some(probe),
        );
    }

    if probe.is_cloud_recall {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::CloudPlaceholder,
            "Protected • Cloud folder",
            "Cloud-backed placeholder folders must be managed in OneDrive or your cloud app.",
            None,
            None,
            None,
            Some(probe),
        );
    }

    if probe.is_system || probe.is_immutable {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::SystemAttributeProtected,
            "Protected • Windows needs this",
            "Folder carries a Windows SYSTEM or immutable attribute and cannot be removed.",
            None,
            None,
            None,
            Some(probe),
        );
    }

    if probe.is_readonly {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::ReadOnlyAttribute,
            "Protected • Read-only folder",
            "Folder is marked read-only in Windows.",
            None,
            None,
            None,
            Some(probe),
        );
    }

    if let Some(ancestor_reason) =
        directory_is_ancestor_of_protected_or_known_root(&canon_dir_key, &mount_key, ctx)
    {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::Protected,
            FileSafetyReasonCode::ContainsProtectedItems,
            "Protected • Contains protected root",
            ancestor_reason,
            None,
            None,
            None,
            Some(probe),
        );
    }

    // Check both the folder itself AND its ancestors for managed game / formal installer markers.
    let synthetic_child_probe_path = canonical
        .mount_anchored_path
        .join("__gravity_folder_probe__");
    match detect_live_standalone_game_or_installed_app(
        &synthetic_child_probe_path,
        ctx.mount_root,
        os_family,
        fs_ops,
    ) {
        AncestorInstallationCheck::VerifiedNoMarkers => {}
        AncestorInstallationCheck::Protected(m) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::Protected,
                m.reason_code,
                m.badge_label,
                m.detail_reason,
                m.uninstall_guidance,
                m.installed_game,
                m.launcher_label,
                Some(probe),
            );
        }
        AncestorInstallationCheck::InspectionFailed(msg) => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Cannot verify folder",
                msg,
                None,
                None,
                None,
                Some(probe),
            );
        }
    }

    let Some(verified_fid) = probe.file_id else {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::UnverifiedIdentityOrRole,
            "Check required • Unverified identity",
            "Stable folder identity could not be verified on this volume.",
            None,
            None,
            None,
            Some(probe),
        );
    };

    if let Err(err) = fs_ops.probe_delete_permission(&canonical.mount_anchored_path) {
        let (class, code, badge, detail) = match err {
            CleanupFsError::AccessDenied(_) => (
                FileSafetyClass::Protected,
                FileSafetyReasonCode::PermissionDenied,
                "Protected • Permission denied",
                "Your Windows user account does not have permission to remove this folder."
                    .to_string(),
            ),
            CleanupFsError::InUse(_) => (
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::LockedOrInUse,
                "Check required • Folder in use",
                "Folder is currently in use by another running process.".to_string(),
            ),
            other => (
                FileSafetyClass::UnknownOrUnverified,
                FileSafetyReasonCode::UnverifiedIdentityOrRole,
                "Check required • Cannot verify permissions",
                format!("Could not verify delete permission for this folder ({other})."),
            ),
        };
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            class,
            code,
            badge,
            detail,
            None,
            None,
            None,
            Some(probe),
        );
    }

    // Check whether the folder is inside a verified Known Personal Folder / personal root FIRST,
    // then run the full bounded recursive subtree safety check!
    let personal_verdict = verify_live_positive_personal_location(
        &canonical.mount_anchored_path,
        &canonical.host_final_path,
        ctx,
        fs_ops,
    );
    if let PersonalLocationVerdict::InspectionFailed(msg) = personal_verdict {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::UnverifiedIdentityOrRole,
            "Check required • Cannot verify folder",
            msg,
            None,
            None,
            None,
            Some(probe),
        );
    }
    let is_in_personal_root = matches!(
        personal_verdict,
        PersonalLocationVerdict::VerifiedApprovedRoot
    );

    let budget = if max_folder_entries == 0 {
        MAX_FOLDER_BROWSE_VERIFY_ENTRIES
    } else {
        max_folder_entries
    };
    let subtree = match verify_directory_subtree_safety(
        &canonical.mount_anchored_path,
        ctx,
        fs_ops,
        cluster_bytes,
        budget,
    ) {
        SubtreeSafetyOutcome::Clean(summary) => summary,
        SubtreeSafetyOutcome::Blocked {
            safety_class,
            reason_code,
            badge,
            detail,
        } => {
            return build_blocked_verdict(
                trimmed,
                norm_key,
                Some(canonical_str),
                safety_class,
                reason_code,
                badge,
                detail,
                None,
                None,
                None,
                Some(probe),
            );
        }
    };

    // Determine positive eligibility: either inside a verified personal root OR a verified
    // standalone/portable app folder on any drive (contains a direct regular user `.exe`, passed
    // all OS/app/game/driver/junction/subtree checks).
    let (reason_code, badge, headline, detail) = if is_in_personal_root {
        if verified_destructive {
            (
                FileSafetyReasonCode::ApprovedUserLocation,
                "User folder".to_string(),
                ELIGIBLE_FOLDER_DETAIL_HEADLINE.to_string(),
                format!(
                    "Verified personal folder ({} items) with no protected files or junctions. Move to Recycle Bin is default.",
                    subtree.item_count
                ),
            )
        } else {
            (
                FileSafetyReasonCode::ApprovedUserLocation,
                "User folder • Read-only".to_string(),
                format!(
                    "Read-only in GRAVITY on {} — use {}.",
                    os_family.os_display_name(),
                    os_family.reveal_action_label()
                ),
                format!(
                    "Verified personal folder. Destructive actions stay read-only on {}.",
                    os_family.os_display_name()
                ),
            )
        }
    } else if subtree.has_direct_portable_exe {
        if verified_destructive {
            (
                FileSafetyReasonCode::StandalonePortableApp,
                "Standalone app folder".to_string(),
                ELIGIBLE_STANDALONE_APP_DETAIL_HEADLINE.to_string(),
                format!(
                    "Verified standalone/portable app folder ({} items) with no system, installer, managed game, or junction targets. Move to Recycle Bin is default.",
                    subtree.item_count
                ),
            )
        } else {
            (
                FileSafetyReasonCode::StandalonePortableApp,
                "Standalone app • Read-only".to_string(),
                format!(
                    "Read-only in GRAVITY on {} — use {}.",
                    os_family.os_display_name(),
                    os_family.reveal_action_label()
                ),
                format!(
                    "Verified standalone app folder. Destructive actions stay read-only on {}.",
                    os_family.os_display_name()
                ),
            )
        }
    } else {
        return build_blocked_verdict(
            trimmed,
            norm_key,
            Some(canonical_str),
            FileSafetyClass::UnknownOrUnverified,
            FileSafetyReasonCode::UnverifiedPersonalLocation,
            "Check required • Unverified folder",
            format!(
                "Folder is outside your verified {} personal folders and is not a verified standalone/portable app folder. Visible for disk accounting and kept read-only.",
                os_family.os_display_name()
            ),
            None,
            None,
            None,
            Some(probe),
        );
    };

    let verified = VerifiedLiveFileIdentity {
        entry_kind: CleanupEntryKind::Directory,
        canonical_mount_path: canonical.mount_anchored_path,
        canonical_host_path: canonical.host_final_path,
        file_id: verified_fid,
        logical_bytes: subtree.total_logical_bytes,
        allocated_bytes: subtree.total_allocated_bytes,
        item_count: subtree.item_count,
        files_count: subtree.files_count,
        dirs_count: subtree.dirs_count,
        modified_time_100ns: probe.modified_time_100ns,
        creation_time_100ns: probe.creation_time_100ns,
        hardlink_count: 1,
    };

    LiveFileSafetyVerdict {
        item: FileSafetyInspectionItem {
            requested_path: trimmed.to_string(),
            normalized_path_key: norm_key,
            canonical_path: Some(canonical_str),
            entry_kind: CleanupEntryKind::Directory,
            safety_class: FileSafetyClass::OrdinaryEligibleUserFile,
            reason_code,
            can_recycle: verified_destructive,
            can_manual_delete: verified_destructive,
            can_auto_cleanup: false,
            can_quarantine: false,
            badge_label: badge,
            detail_headline: headline,
            detail_reason: detail,
            uninstall_guidance: None,
            installed_game: None,
            launcher_label: None,
            allocated_bytes: subtree.total_allocated_bytes,
            logical_bytes: subtree.total_logical_bytes,
            hardlink_count: 1,
            is_in_use: false,
            is_readonly: false,
        },
        verified_identity: if verified_destructive {
            Some(verified)
        } else {
            None
        },
    }
}

pub fn map_reason_code_to_manual_block_reason(
    code: FileSafetyReasonCode,
) -> ManualDeleteBlockReason {
    match code {
        FileSafetyReasonCode::GravityApplicationData => ManualDeleteBlockReason::GravityData,
        FileSafetyReasonCode::WindowsOsOrBoot
        | FileSafetyReasonCode::PagingOrHibernationFile
        | FileSafetyReasonCode::SystemVolumeMetadata
        | FileSafetyReasonCode::RegistryOrCredentialStore
        | FileSafetyReasonCode::SystemAttributeProtected => ManualDeleteBlockReason::SystemCritical,
        FileSafetyReasonCode::InstalledApplicationOrRuntime
        | FileSafetyReasonCode::ManagedGameInstallation => {
            ManualDeleteBlockReason::InstalledAppOrGame
        }
        FileSafetyReasonCode::OtherUserProfile => ManualDeleteBlockReason::OtherUserProfile,
        FileSafetyReasonCode::ReadOnlyAttribute | FileSafetyReasonCode::PermissionDenied => {
            ManualDeleteBlockReason::PermissionDenied
        }
        FileSafetyReasonCode::LockedOrInUse => ManualDeleteBlockReason::LockedOrInUse,
        FileSafetyReasonCode::MultipleHardLinks => ManualDeleteBlockReason::MultipleHardLinks,
        FileSafetyReasonCode::ReparseOrSymlink => ManualDeleteBlockReason::ReparseOrSymlink,
        FileSafetyReasonCode::CloudPlaceholder => ManualDeleteBlockReason::CloudPlaceholder,
        FileSafetyReasonCode::DirectoryNotAllowed => ManualDeleteBlockReason::DirectoryNotAllowed,
        FileSafetyReasonCode::ContainsProtectedItems => {
            ManualDeleteBlockReason::ContainsProtectedItems
        }
        FileSafetyReasonCode::MalformedOrAliasPath => ManualDeleteBlockReason::MalformedOrAliasPath,
        FileSafetyReasonCode::OutsideSelectedVolume => ManualDeleteBlockReason::OutsideVolume,
        FileSafetyReasonCode::NotFound => ManualDeleteBlockReason::NotFound,
        FileSafetyReasonCode::UnverifiedPersonalLocation => {
            ManualDeleteBlockReason::UnverifiedLocation
        }
        FileSafetyReasonCode::UnverifiedIdentityOrRole
        | FileSafetyReasonCode::VolumeUnavailableOrStale => {
            ManualDeleteBlockReason::UnverifiedIdentity
        }
        FileSafetyReasonCode::DocumentedTempRule
        | FileSafetyReasonCode::ApprovedUserLocation
        | FileSafetyReasonCode::StandalonePortableApp => {
            ManualDeleteBlockReason::UnverifiedIdentity
        }
    }
}

/// Validates a directory or target path for adding a Cleanup scope, configuring a custom
/// Quarantine Vault, or restoring a quarantined payload, enforcing the central protected-roots policy.
pub fn validate_directory_or_target_for_cleanup_route(
    candidate_path: &Path,
    mount_root: &Path,
    ctx: &SafetyPolicyContext<'_>,
    purpose: DirectoryPolicyPurpose,
) -> Result<(), String> {
    let os_family = ctx.os_family();
    let raw = candidate_path.to_string_lossy();
    validate_raw_path_hygiene_for_os(&raw, os_family)?;

    let cand_key = ctx.norm_key(candidate_path);
    let mount_key = ctx.norm_key(mount_root);
    let app_key = ctx.norm_key(ctx.app_local_data_dir);
    let quar_key = ctx.norm_key(ctx.active_quarantine_root);
    let def_quar_key = ctx.norm_key(ctx.default_quarantine_root);

    if cand_key.is_empty() || cand_key == mount_key {
        return Err("Choose a specific folder rather than an entire drive root.".into());
    }

    let Some(rel) = strip_root_path_key(&cand_key, &mount_key) else {
        return Err("Target path is outside the selected drive mount.".into());
    };

    if path_keys_overlap(&cand_key, &app_key) {
        return Err(
            "GRAVITY's own application data directory is protected and cannot be used here.".into(),
        );
    }

    for gdir in &ctx.env.gravity_install_dirs {
        let gkey = ctx.norm_key(gdir);
        if root_applies_to_mount(&gkey, &mount_key) && path_keys_overlap(&cand_key, &gkey) {
            return Err("GRAVITY's installation directory is protected.".into());
        }
    }

    if !quar_key.is_empty()
        && purpose != DirectoryPolicyPurpose::QuarantineVault
        && path_keys_overlap(&cand_key, &quar_key)
    {
        return Err("Target path overlaps with the active Quarantine Vault folder.".into());
    }
    if !def_quar_key.is_empty()
        && purpose != DirectoryPolicyPurpose::QuarantineVault
        && path_keys_overlap(&cand_key, &def_quar_key)
    {
        return Err("Target path overlaps with GRAVITY's default Quarantine Vault folder.".into());
    }

    // Block whole `Users` / `/home` or `Users\<Profile>` / `/home/<user>` roots as scope, vault, or personal-data locations
    let segs: Vec<&str> = rel.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
    let segs_lower: Vec<String> = segs.iter().map(|s| s.to_ascii_lowercase()).collect();
    if matches!(
        purpose,
        DirectoryPolicyPurpose::CleanupScope
            | DirectoryPolicyPurpose::QuarantineVault
            | DirectoryPolicyPurpose::PersonalDataRoot
    ) && segs_lower
        .first()
        .is_some_and(|s| matches!(s.as_str(), "users" | "documents and settings" | "home"))
        && segs.len() <= 2
    {
        return Err(
            "Choose a specific subfolder inside your user profile rather than the entire Users/home root.".into(),
        );
    }

    // Probe a synthetic leaf child when `candidate_path` is a directory (e.g. `AppData\Local\Temp`
    // or `/tmp` for `CleanupScope`), because `classify_current_user_appdata_protection` and
    // `/var/tmp` allow files inside temp folders while protecting parent trees!
    let check_path = match purpose {
        DirectoryPolicyPurpose::CleanupScope => candidate_path.join("__gravity_scope_probe__"),
        DirectoryPolicyPurpose::QuarantineVault => {
            if segs_lower.iter().any(|s| s == "appdata" || s == "library") {
                return Err(
                    "Choose a dedicated folder outside system AppData/Library directories for a custom Quarantine Vault."
                        .into(),
                );
            }
            candidate_path.to_path_buf()
        }
        DirectoryPolicyPurpose::PersonalDataRoot => {
            if segs_lower.iter().any(|s| s == "appdata" || s == "library") {
                return Err(
                    "Application data and Library directories cannot be verified as personal user-file folders."
                        .into(),
                );
            }
            let sys_temp = ctx.effective_system_temp();
            let user_prof = ctx.effective_current_user_profile();
            if classify_known_temp_directory_on_mount_for_os(
                candidate_path,
                mount_root,
                sys_temp.as_deref(),
                user_prof.as_deref(),
                os_family,
            )
            .is_some()
            {
                return Err(
                    "Temporary directories are managed through Cleanup rather than personal user-file folders."
                        .into(),
                );
            }
            candidate_path.to_path_buf()
        }
        DirectoryPolicyPurpose::RestoreDestination => candidate_path.to_path_buf(),
    };

    if let Some(m) = match_structural_protection(&check_path, mount_root, ctx) {
        return Err(format!("{} ({})", m.detail_reason, m.badge_label));
    }

    Ok(())
}

/// Live-verifies that `raw_dir_path` is an existing, non-reparse, non-protected directory on
/// `ctx.mount_root` with zero custom installation/game markers in its ancestor chain, returning
/// the canonically resolved mount-anchored `PathBuf` suitable for persisting as a verified
/// personal data directory.
pub fn verify_directory_eligible_as_personal_root(
    raw_dir_path: &Path,
    ctx: &SafetyPolicyContext<'_>,
    fs_ops: &dyn CleanupFsOps,
) -> Result<PathBuf, String> {
    validate_directory_or_target_for_cleanup_route(
        raw_dir_path,
        ctx.mount_root,
        ctx,
        DirectoryPolicyPurpose::PersonalDataRoot,
    )?;

    fs_ops
        .verify_no_reparse_ancestors(raw_dir_path, ctx.mount_root)
        .map_err(|e| {
            format!(
                "Cannot verify folder ancestors for '{}': {e}",
                raw_dir_path.display()
            )
        })?;

    let canon = fs_ops
        .resolve_canonical_path_within_mount(raw_dir_path, ctx.mount_root)
        .map_err(|e| {
            format!(
                "Cannot verify canonical folder path for '{}': {e}",
                raw_dir_path.display()
            )
        })?;

    validate_directory_or_target_for_cleanup_route(
        &canon.mount_anchored_path,
        ctx.mount_root,
        ctx,
        DirectoryPolicyPurpose::PersonalDataRoot,
    )?;

    let probe = fs_ops
        .probe_entry(&canon.mount_anchored_path, 4096, false)
        .map_err(|e| {
            format!(
                "Cannot inspect folder metadata for '{}': {e}",
                canon.mount_anchored_path.display()
            )
        })?;
    if !probe.exists || !probe.is_dir {
        return Err("Target personal folder does not exist or is not a directory.".into());
    }
    if probe.is_reparse || probe.is_name_surrogate_reparse {
        return Err(
            "Junctions, mount points, and symbolic links cannot be registered as personal folders."
                .into(),
        );
    }
    if probe.is_system {
        return Err("System-attributed folders cannot be registered as personal folders.".into());
    }

    let synthetic_child = canon.mount_anchored_path.join("__gravity_personal_probe__");
    match detect_live_standalone_game_or_installed_app(
        &synthetic_child,
        ctx.mount_root,
        ctx.os_family(),
        fs_ops,
    ) {
        AncestorInstallationCheck::VerifiedNoMarkers => Ok(canon.mount_anchored_path),
        AncestorInstallationCheck::Protected(m) => {
            Err(format!("{} ({})", m.detail_reason, m.badge_label))
        }
        AncestorInstallationCheck::InspectionFailed(msg) => Err(msg),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_env() -> SafetyEnvironmentSnapshot {
        SafetyEnvironmentSnapshot {
            os_family: HostOsFamily::Windows,
            current_uid: None,
            windows_dir: Some(PathBuf::from(r"C:\Windows")),
            system_dir: Some(PathBuf::from(r"C:\Windows\System32")),
            system_x86_dir: Some(PathBuf::from(r"C:\Windows\SysWOW64")),
            program_files_dirs: vec![
                PathBuf::from(r"C:\Program Files"),
                PathBuf::from(r"C:\Program Files (x86)"),
                PathBuf::from(r"D:\CustomApps"),
            ],
            program_data_dir: Some(PathBuf::from(r"C:\ProgramData")),
            users_root_dir: Some(PathBuf::from(r"C:\Users")),
            public_profile_dir: Some(PathBuf::from(r"C:\Users\Public")),
            current_user_profile_dir: Some(PathBuf::from(r"C:\Users\Alice")),
            current_user_local_appdata_dir: Some(PathBuf::from(r"C:\Users\Alice\AppData\Local")),
            current_user_roaming_appdata_dir: Some(PathBuf::from(
                r"C:\Users\Alice\AppData\Roaming",
            )),
            current_user_locallow_appdata_dir: Some(PathBuf::from(
                r"C:\Users\Alice\AppData\LocalLow",
            )),
            current_user_approved_known_dirs: vec![
                PathBuf::from(r"C:\Users\Alice\Videos"),
                PathBuf::from(r"C:\Users\Alice\Downloads"),
            ],
            system_temp_dir: Some(PathBuf::from(r"C:\Users\Alice\AppData\Local\Temp")),
            current_exe_path: Some(PathBuf::from(r"D:\PortableTools\GRAVITY\gravity.exe")),
            gravity_install_dirs: vec![PathBuf::from(r"D:\PortableTools\GRAVITY")],
            extra_protected_dirs: Vec::new(),
        }
    }

    #[test]
    fn rejects_dangerous_aliases_ads_traversal_and_device_paths() {
        for bad in [
            "",
            r"Videos\clip.mp4",
            r"C:\Users\Alice\Videos\..\..\Windows\System32\cmd.exe",
            r"C:\Users\Alice\Videos\clip.mp4:Zone.Identifier",
            r"C:\Users\Alice\Videos\trailing_dot.txt.",
            r"C:\Users\Alice\Videos\trailing_space.txt ",
            r"C:\Users\Alice\Videos\CON.mp4",
            r"C:\Users\Alice\NUL",
            r"\\.\PhysicalDrive0",
            r"\\?\GLOBALROOT\Device\HarddiskVolumeShadowCopy1\Windows\System32\config\SAM",
            r"\\fileserver\share\archive.zip",
        ] {
            assert!(
                validate_raw_path_hygiene_for_os(bad, HostOsFamily::Windows).is_err(),
                "expected hygiene rejection for '{bad}'"
            );
        }

        assert!(validate_raw_path_hygiene_for_os(
            r"C:\Users\Alice\Videos\family_trip.mp4",
            HostOsFamily::Windows
        )
        .is_ok());
    }

    #[test]
    fn splits_structural_windows_paths_cross_platform_while_preserving_posix_semantics() {
        let (win_parent, win_leaf) = split_structural_parent_and_leaf_for_os(
            Path::new(r"C:\Users\Alice\AppData\Local\Temp\MSI8f21.tmp"),
            HostOsFamily::Windows,
        );
        assert_eq!(
            win_parent.as_deref(),
            Some(Path::new(r"C:\Users\Alice\AppData\Local\Temp"))
        );
        assert_eq!(win_leaf, "MSI8f21.tmp");

        let (root_parent, root_leaf) = split_structural_parent_and_leaf_for_os(
            Path::new(r"C:\pagefile.sys"),
            HostOsFamily::Windows,
        );
        assert_eq!(root_parent.as_deref(), Some(Path::new(r"C:\")));
        assert_eq!(root_leaf, "pagefile.sys");

        let (posix_parent, posix_leaf) = split_structural_parent_and_leaf_for_os(
            Path::new("/home/alice/Videos/KeepCase.TMP"),
            HostOsFamily::Linux,
        );
        assert_eq!(
            posix_parent.as_deref(),
            Some(Path::new("/home/alice/Videos"))
        );
        assert_eq!(posix_leaf, "KeepCase.TMP");

        #[cfg(unix)]
        {
            let (lit_parent, lit_leaf) = split_structural_parent_and_leaf_for_os(
                Path::new(r"/home/alice/Videos/Keep\LiteralCase.TMP"),
                HostOsFamily::Linux,
            );
            assert_eq!(lit_parent.as_deref(), Some(Path::new("/home/alice/Videos")));
            assert_eq!(lit_leaf, r"Keep\LiteralCase.TMP");
        }
    }

    #[test]
    fn protects_paging_os_boot_registry_installed_apps_games_other_profiles_and_gravity_across_volumes(
    ) {
        let env = synthetic_env();
        let app_data = PathBuf::from(r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective");
        let default_vault = app_data.join("quarantine");
        let custom_vault_d = PathBuf::from(r"D:\GravityCustomVault");

        let verified_d_roots = vec![PathBuf::from(r"D:\MediaArchive")];

        let ctx_c = SafetyPolicyContext {
            expected_volume_id: "vol:{c}",
            mount_root: Path::new(r"C:\"),
            app_local_data_dir: &app_data,
            active_quarantine_root: &default_vault,
            default_quarantine_root: &default_vault,
            env: &env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: true,
        };

        let ctx_d = SafetyPolicyContext {
            expected_volume_id: "vol:{d}",
            mount_root: Path::new(r"D:\"),
            app_local_data_dir: &app_data,
            active_quarantine_root: &custom_vault_d,
            default_quarantine_root: &default_vault,
            env: &env,
            verified_personal_roots: &verified_d_roots,
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: false,
        };

        // 1. Paging, hibernation, and swap files on C: and secondary D:
        for (ctx, mount, p) in [
            (&ctx_c, Path::new(r"C:\"), r"C:\pagefile.sys"),
            (&ctx_c, Path::new(r"C:\"), r"C:\hiberfil.sys"),
            (&ctx_c, Path::new(r"C:\"), r"C:\swapfile.sys"),
            (&ctx_d, Path::new(r"D:\"), r"D:\pagefile.sys"),
            (&ctx_d, Path::new(r"D:\"), r"D:\hiberfil.sys"),
            (&ctx_d, Path::new(r"D:\"), r"D:\swapfile.sys"),
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), mount, ctx);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "{p}");
            assert_eq!(
                hint.reason_code,
                FileSafetyReasonCode::PagingOrHibernationFile,
                "{p}"
            );
            assert!(hint.is_structurally_protected, "{p}");
        }

        // 2. Windows OS, System32, WinSxS, discovered custom non-C: Windows root, Boot/EFI/Recovery, SVI
        for (ctx, mount, p) in [
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Windows\System32\ntoskrnl.exe",
            ),
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Windows\WinSxS\amd64_base\payload.dll",
            ),
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\EFI\Microsoft\Boot\bootmgfw.efi",
            ),
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Recovery\WindowsRE\winre.wim",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\Windows\System32\drivers\ntfs.sys",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\CustomWin11\System32\kernel32.dll",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\System Volume Information\WPSettings.dat",
            ),
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), mount, ctx);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "{p}");
            assert!(hint.is_structurally_protected, "{p}");
        }

        // 3. Registry hives and cryptographic / credential stores
        for p in [
            r"C:\Users\Alice\NTUSER.DAT",
            r"C:\Users\Alice\ntuser.dat.LOG1",
            r"C:\Users\Alice\AppData\Local\Microsoft\Windows\UsrClass.dat",
            r"C:\Users\Alice\AppData\Roaming\Microsoft\Protect\S-1-5-21-1001\masterkey",
            r"C:\Users\Alice\AppData\Roaming\Microsoft\Crypto\RSA\S-1-5-21\keyblob",
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), Path::new(r"C:\"), &ctx_c);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "{p}");
            assert_eq!(
                hint.reason_code,
                FileSafetyReasonCode::RegistryOrCredentialStore,
                "{p}"
            );
        }

        // 4. Huge ordinary-looking `.mp4` inside detected Program Files or custom installed app root,
        //    plus AppData packages / WSL virtual disks
        for (ctx, mount, p) in [
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Program Files\CreativeSuite\tutorial_4k.mp4",
            ),
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\ProgramData\Package Cache\{guid}\setup_payload.zip",
            ),
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Users\Alice\AppData\Local\Packages\Canonical.Ubuntu\LocalState\ext4.vhdx",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\CustomApps\StudioPro\assets_bundle.mp4",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\WindowsApps\Publisher.App_1.0_x64\runtime.dll",
            ),
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), mount, ctx);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "{p}");
            assert_eq!(
                hint.reason_code,
                FileSafetyReasonCode::InstalledApplicationOrRuntime,
                "{p}"
            );
        }

        // 5. Managed game installations across Xbox, Steam, and Epic launchers
        let xbox_hint = classify_scanned_tree_path(
            Path::new(r"D:\XboxGames\Call of Duty\Content\base_content.xpak"),
            Path::new(r"D:\"),
            &ctx_d,
        );
        assert_eq!(xbox_hint.safety_class, FileSafetyClass::Protected);
        assert_eq!(
            xbox_hint.reason_code,
            FileSafetyReasonCode::ManagedGameInstallation
        );
        assert_eq!(xbox_hint.badge_label, "Protected • Uninstall through Xbox");
        assert_eq!(xbox_hint.installed_game.as_deref(), Some("Call of Duty"));

        let steam_hint = classify_scanned_tree_path(
            Path::new(r"D:\SteamLibrary\steamapps\common\SpaceOdyssey\world_assets.pak"),
            Path::new(r"D:\"),
            &ctx_d,
        );
        assert_eq!(steam_hint.safety_class, FileSafetyClass::Protected);
        assert_eq!(
            steam_hint.badge_label,
            "Protected • Uninstall through Steam"
        );

        // 6. Other user's private profile & Public profile
        for p in [
            r"C:\Users\Bob\Videos\private_recording.mp4",
            r"C:\Users\Public\Videos\shared_clip.mp4",
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), Path::new(r"C:\"), &ctx_c);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "{p}");
            assert_eq!(
                hint.reason_code,
                FileSafetyReasonCode::OtherUserProfile,
                "{p}"
            );
        }

        // 7. GRAVITY's own executable, install directory, database, and custom Quarantine Vault
        for (ctx, mount, p) in [
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\gravity.db",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\PortableTools\GRAVITY\gravity.exe",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\GravityCustomVault\qitem-1\payload",
            ),
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), mount, ctx);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "{p}");
            assert_eq!(
                hint.reason_code,
                FileSafetyReasonCode::GravityApplicationData,
                "{p}"
            );
        }

        // 8. Ordinary personal user files in approved user-controlled folders (`C:\Users\Alice\Videos`
        //    Known Folder and explicitly verified `D:\MediaArchive`) map to `PersonalCandidate`,
        //    never showing `"User file"` before live approval, while unverified writable folders
        //    (`D:\UnknownScratch`) map to `CheckRequired` (`UnverifiedPersonalLocation`)!
        for (ctx, mount, p) in [
            (
                &ctx_c,
                Path::new(r"C:\"),
                r"C:\Users\Alice\Videos\family_trip_4k.mp4",
            ),
            (
                &ctx_d,
                Path::new(r"D:\"),
                r"D:\MediaArchive\project_export.zip",
            ),
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), mount, ctx);
            assert!(!hint.is_structurally_protected, "{p}");
            assert_eq!(hint.group, ScannedFileGroup::PersonalCandidate, "{p}");
            assert_eq!(hint.badge_label, "Check required", "{p}");
            assert_eq!(
                hint.safety_class,
                FileSafetyClass::UnknownOrUnverified,
                "{p}"
            );
            assert_eq!(
                hint.reason_code,
                FileSafetyReasonCode::ApprovedUserLocation,
                "{p}"
            );
        }

        let unverified_d = classify_scanned_tree_path(
            Path::new(r"D:\UnknownScratch\mystery_bundle.zip"),
            Path::new(r"D:\"),
            &ctx_d,
        );
        assert!(!unverified_d.is_structurally_protected);
        assert_eq!(unverified_d.group, ScannedFileGroup::CheckRequired);
        assert_eq!(
            unverified_d.reason_code,
            FileSafetyReasonCode::UnverifiedPersonalLocation
        );

        // 9. Temp files (`TemporaryCandidate`) and unrecognized `.tmp` files (`CheckRequired`)
        //    stay excluded from BOTH `Large user files` AND `System & protected`!
        let doc_temp = classify_scanned_tree_path(
            Path::new(r"C:\Users\Alice\AppData\Local\Temp\MSI8f21.tmp"),
            Path::new(r"C:\"),
            &ctx_c,
        );
        assert!(!doc_temp.is_structurally_protected);
        assert_eq!(doc_temp.group, ScannedFileGroup::TemporaryCandidate);
        assert_eq!(
            doc_temp.reason_code,
            FileSafetyReasonCode::DocumentedTempRule
        );

        let unknown_tmp = classify_scanned_tree_path(
            Path::new(r"C:\Users\Alice\Videos\unrecognized_cache.tmp"),
            Path::new(r"C:\"),
            &ctx_c,
        );
        assert!(!unknown_tmp.is_structurally_protected);
        assert_eq!(unknown_tmp.group, ScannedFileGroup::CheckRequired);
        assert_eq!(
            unknown_tmp.reason_code,
            FileSafetyReasonCode::UnverifiedIdentityOrRole
        );
    }

    #[test]
    fn validates_cleanup_scopes_quarantine_vaults_and_restore_destinations() {
        let env = synthetic_env();
        let app_data = PathBuf::from(r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective");
        let default_vault = app_data.join("quarantine");
        let ctx_c = SafetyPolicyContext {
            expected_volume_id: "vol:{c}",
            mount_root: Path::new(r"C:\"),
            app_local_data_dir: &app_data,
            active_quarantine_root: &default_vault,
            default_quarantine_root: &default_vault,
            env: &env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: true,
        };

        // Protected directories rejected for CleanupScope, QuarantineVault, and RestoreDestination
        for bad_dir in [
            r"C:\",
            r"C:\Windows\System32",
            r"C:\Program Files\VendorApp",
            r"C:\Users",
            r"C:\Users\Alice",
            r"C:\Users\Bob\Downloads",
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective",
        ] {
            assert!(
                validate_directory_or_target_for_cleanup_route(
                    Path::new(bad_dir),
                    Path::new(r"C:\"),
                    &ctx_c,
                    DirectoryPolicyPurpose::CleanupScope
                )
                .is_err(),
                "scope should reject {bad_dir}"
            );
            assert!(
                validate_directory_or_target_for_cleanup_route(
                    Path::new(bad_dir),
                    Path::new(r"C:\"),
                    &ctx_c,
                    DirectoryPolicyPurpose::QuarantineVault
                )
                .is_err(),
                "vault should reject {bad_dir}"
            );
        }

        // `AppData\Local\Temp` is allowed as a CleanupScope, NOT as a QuarantineVault
        assert!(validate_directory_or_target_for_cleanup_route(
            Path::new(r"C:\Users\Alice\AppData\Local\Temp"),
            Path::new(r"C:\"),
            &ctx_c,
            DirectoryPolicyPurpose::CleanupScope
        )
        .is_ok());
        assert!(validate_directory_or_target_for_cleanup_route(
            Path::new(r"C:\Users\Alice\AppData\Local\Temp\MyVault"),
            Path::new(r"C:\"),
            &ctx_c,
            DirectoryPolicyPurpose::QuarantineVault
        )
        .is_err());

        // Approved user subfolders succeed for all three purposes
        assert!(validate_directory_or_target_for_cleanup_route(
            Path::new(r"C:\Users\Alice\Projects\RustWorkspace"),
            Path::new(r"C:\"),
            &ctx_c,
            DirectoryPolicyPurpose::CleanupScope
        )
        .is_ok());
        assert!(validate_directory_or_target_for_cleanup_route(
            Path::new(r"C:\Users\Alice\GravityVault"),
            Path::new(r"C:\"),
            &ctx_c,
            DirectoryPolicyPurpose::QuarantineVault
        )
        .is_ok());
        assert!(validate_directory_or_target_for_cleanup_route(
            Path::new(r"C:\Users\Alice\RestoredFiles"),
            Path::new(r"C:\"),
            &ctx_c,
            DirectoryPolicyPurpose::RestoreDestination
        )
        .is_ok());
    }

    #[test]
    fn protects_linux_and_macos_system_package_bundle_library_and_credential_trees_case_accurately()
    {
        // 1. Linux (case-sensitive!)
        let linux_app_data = PathBuf::from("/home/alice/.local/share/com.gravity.storagedetective");
        let linux_vault = linux_app_data.join("quarantine");
        let linux_env = SafetyEnvironmentSnapshot {
            os_family: HostOsFamily::Linux,
            current_uid: Some(1000),
            users_root_dir: Some(PathBuf::from("/home")),
            current_user_profile_dir: Some(PathBuf::from("/home/alice")),
            current_user_approved_known_dirs: vec![
                PathBuf::from("/home/alice/Videos"),
                PathBuf::from("/home/alice/Downloads"),
            ],
            system_temp_dir: Some(PathBuf::from("/tmp")),
            current_exe_path: Some(PathBuf::from("/usr/bin/gravity")),
            gravity_install_dirs: Vec::new(),
            ..Default::default()
        };
        let ctx_linux = SafetyPolicyContext {
            expected_volume_id: "linux-uuid:root",
            mount_root: Path::new("/"),
            app_local_data_dir: &linux_app_data,
            active_quarantine_root: &linux_vault,
            default_quarantine_root: &linux_vault,
            env: &linux_env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: false,
        };

        for p in [
            "/boot/vmlinuz-6.8.0-generic",
            "/etc/passwd",
            "/usr/lib/x86_64-linux-gnu/libc.so.6",
            "/bin/bash",
            "/var/lib/dpkg/status",
            "/var/lib/flatpak/repo/objects/ab/1234.file",
            "/opt/google/chrome/chrome",
            "/snap/core22/current/bin/sh",
            "/proc/kcore",
            "/sys/firmware/acpi/tables/DSDT",
            "/dev/nvme0n1",
            "/swapfile",
            "/lost+found/#12345",
            "/home/bob/Videos/private.mp4",
            "/home/alice/.ssh/id_ed25519",
            "/home/alice/.gnupg/private-keys-v1.d/key.key",
            "/home/alice/.config/user-dirs.dirs",
            "/home/alice/.var/app/org.blender.Blender/data/cache.bin",
            "/home/alice/.local/share/Steam/steamapps/common/Portal 2/portal2.sh",
            "/home/alice/.local/share/com.gravity.storagedetective/gravity.db",
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), Path::new("/"), &ctx_linux);
            assert_eq!(
                hint.safety_class,
                FileSafetyClass::Protected,
                "Linux path {p}"
            );
            assert!(hint.is_structurally_protected, "Linux path {p}");
        }

        // Case-sensitivity check on Linux: `/home/alice/Videos` is approved, `/home/alice/videos` is NOT!
        let linux_approved = classify_scanned_tree_path(
            Path::new("/home/alice/Videos/demo_reel:2026.mkv"),
            Path::new("/"),
            &ctx_linux,
        );
        assert_eq!(linux_approved.group, ScannedFileGroup::PersonalCandidate);
        assert!(!linux_approved.is_structurally_protected);

        let linux_lowercase_unverified = classify_scanned_tree_path(
            Path::new("/home/alice/videos/demo_reel.mkv"),
            Path::new("/"),
            &ctx_linux,
        );
        assert_eq!(
            linux_lowercase_unverified.group,
            ScannedFileGroup::CheckRequired
        );
        assert_eq!(
            linux_lowercase_unverified.reason_code,
            FileSafetyReasonCode::UnverifiedPersonalLocation
        );

        // Recognized `mktemp` scratch file in `/tmp`
        let linux_mktemp = classify_scanned_tree_path(
            Path::new("/tmp/tmp.A9xK2LmQ1p"),
            Path::new("/"),
            &ctx_linux,
        );
        assert_eq!(linux_mktemp.group, ScannedFileGroup::TemporaryCandidate);
        assert!(!linux_mktemp.is_structurally_protected);

        // 2. macOS
        let mac_app_data =
            PathBuf::from("/Users/alice/Library/Application Support/com.gravity.storagedetective");
        let mac_vault = mac_app_data.join("quarantine");
        let mac_env = SafetyEnvironmentSnapshot {
            os_family: HostOsFamily::Macos,
            current_uid: Some(501),
            users_root_dir: Some(PathBuf::from("/Users")),
            current_user_profile_dir: Some(PathBuf::from("/Users/alice")),
            current_user_approved_known_dirs: vec![
                PathBuf::from("/Users/alice/Movies"),
                PathBuf::from("/Users/alice/Downloads"),
            ],
            system_temp_dir: Some(PathBuf::from("/private/var/folders/zz/abc/T")),
            current_exe_path: Some(PathBuf::from(
                "/Applications/GRAVITY.app/Contents/MacOS/gravity",
            )),
            gravity_install_dirs: vec![PathBuf::from("/Applications/GRAVITY.app")],
            ..Default::default()
        };
        let ctx_mac = SafetyPolicyContext {
            expected_volume_id: "macos-uuid:root",
            mount_root: Path::new("/"),
            app_local_data_dir: &mac_app_data,
            active_quarantine_root: &mac_vault,
            default_quarantine_root: &mac_vault,
            env: &mac_env,
            verified_personal_roots: &[],
            registered_app_install_dirs: &[],
            current_user_profile_override: None,
            system_temp_override: None,
            volume_has_windows_dir: false,
        };

        for p in [
            "/System/Library/CoreServices/Finder.app/Contents/MacOS/Finder",
            "/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang",
            "/Users/alice/Downloads/Blender.app/Contents/MacOS/Blender",
            "/private/var/vm/sleepimage",
            "/private/var/db/dslocal/nodes/Default/users/root.plist",
            "/Library/Application Support/Apple/AssetCache/Data/Asset.bin",
            "/Users/alice/Library/Keychains/login.keychain-db",
            "/Users/alice/Library/Caches/com.apple.Safari/Cache.db",
            "/Users/bob/Movies/private.mov",
            "/Users/Shared/Relocated Items/config.plist",
            "/.Spotlight-V100/Store-V2/indexState",
            "/Backups.backupdb/MacBook/Latest/Macintosh HD/file.dat",
        ] {
            let hint = classify_scanned_tree_path(Path::new(p), Path::new("/"), &ctx_mac);
            assert_eq!(hint.safety_class, FileSafetyClass::Protected, "macOS path {p}");
            assert!(hint.is_structurally_protected, "macOS path {p}");
        }

        let mac_movie = classify_scanned_tree_path(
            Path::new("/Users/alice/Movies/final_cut_export.mov"),
            Path::new("/"),
            &ctx_mac,
        );
        assert_eq!(mac_movie.group, ScannedFileGroup::PersonalCandidate);
        assert!(!mac_movie.is_structurally_protected);
    }
}
