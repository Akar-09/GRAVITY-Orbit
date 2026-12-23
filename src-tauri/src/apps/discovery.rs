#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{SecondsFormat, Utc};

use crate::cleanup::safety_policy::validate_raw_path_hygiene_for_os;
use crate::domain::drive::VolumeInfo;
use crate::domain::installed_apps::{
    build_allowlisted_handoff_uri, is_valid_msi_product_guid, AppLauncherKind, InstalledAppEntry,
    InstalledAppsDiscoveryResponse, InstalledEntryKind, UninstallRouteKind,
};
use crate::domain::platform::{
    is_same_or_descendant_key, normalize_path_key_for_os, strip_root_path_key, HostOsFamily,
};
use crate::platform::{
    DirectUninstallPlan, InstalledAppProvider, ProtocolHandlerStatus, RawInstalledInventory,
    RawLauncherGameRecord, RawRegistryUninstallRecord, SafetyEnvironmentSnapshot,
};
use crate::scanner::ScanTreeIndex;

const MAX_DISCOVERED_ENTRIES: usize = 500;

const DISALLOWED_UNINSTALL_BINARIES: &[&str] = &[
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

/// Internal resolved entry retaining the validated direct uninstall plan needed for authoritative
/// backend execution (never sent as an executable command from client IPC).
#[derive(Debug, Clone)]
pub struct ResolvedCatalogEntry {
    pub entry: InstalledAppEntry,
    pub steam_app_id: Option<String>,
    pub uninstall_plan: Option<DirectUninstallPlan>,
}

#[derive(Debug, Clone)]
pub struct BuiltCatalog {
    pub response: InstalledAppsDiscoveryResponse,
    pub by_id: HashMap<String, ResolvedCatalogEntry>,
    /// All verified non-overbroad install directories discovered from Windows Uninstall keys and
    /// game launchers so the file-safety policy keeps managed apps out of raw file/folder deletion.
    pub verified_install_dirs: Vec<PathBuf>,
}

fn format_drive_label(vol: &VolumeInfo) -> String {
    if let Some(ref letter) = vol.drive_letter {
        let upper = letter.to_ascii_uppercase();
        if let Some(ref lbl) = vol.label {
            let t = lbl.trim();
            if !t.is_empty() {
                if t.to_ascii_uppercase().contains(&format!("({upper}:)")) {
                    return t.to_string();
                }
                return format!("{t} ({upper}:)");
            }
        }
        if vol.display_name.contains(&format!("({upper}:)")) {
            return vol.display_name.clone();
        }
        return format!("{} ({upper}:)", vol.display_name);
    }
    vol.display_name.clone()
}

fn sanitize_id_token(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(96));
    for ch in raw.chars().take(96) {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "entry".to_string()
    } else {
        trimmed.to_string()
    }
}

fn launcher_slug(launcher: AppLauncherKind) -> &'static str {
    match launcher {
        AppLauncherKind::WindowsApp => "win",
        AppLauncherKind::Xbox => "xbox",
        AppLauncherKind::Steam => "steam",
        AppLauncherKind::EpicGames => "epic",
        AppLauncherKind::GogGalaxy => "gog",
        AppLauncherKind::EaApp => "ea",
        AppLauncherKind::UbisoftConnect => "ubisoft",
        AppLauncherKind::BattleNet => "battlenet",
        AppLauncherKind::RiotClient => "riot",
    }
}

fn is_kb_update_name(lower: &str) -> bool {
    let bytes = lower.as_bytes();
    for i in 0..bytes.len().saturating_sub(6) {
        if bytes[i] == b'k' && bytes[i + 1] == b'b' {
            let prev_ok = i == 0 || !bytes[i - 1].is_ascii_alphanumeric();
            if prev_ok {
                let mut digits = 0usize;
                while i + 2 + digits < bytes.len() && bytes[i + 2 + digits].is_ascii_digit() {
                    digits += 1;
                }
                if digits >= 5 {
                    return true;
                }
            }
        }
    }
    false
}

fn contains_ascii_word(haystack: &str, word: &str) -> bool {
    if word.is_empty() || haystack.len() < word.len() {
        return false;
    }
    let hb = haystack.as_bytes();
    let wb = word.as_bytes();
    let mut offset = 0usize;
    while let Some(pos) = haystack[offset..].find(word) {
        let start = offset + pos;
        let end = start + wb.len();
        let before_ok = start == 0 || !hb[start - 1].is_ascii_alphanumeric();
        let after_ok = end == hb.len() || !hb[end].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

/// Conservative exclusion check rejecting Windows OS components, updates, drivers, shared runtimes,
/// kernel/hardware services, system prerequisites, and GRAVITY itself from the actionable uninstall list.
pub fn is_protected_or_system_app_name(
    display_name: &str,
    publisher: Option<&str>,
    release_type: Option<&str>,
) -> bool {
    let name_l = display_name.trim().to_ascii_lowercase();
    let pub_l = publisher.unwrap_or("").trim().to_ascii_lowercase();
    let rel_l = release_type.unwrap_or("").trim().to_ascii_lowercase();

    if name_l.is_empty() {
        return true;
    }

    if matches!(
        rel_l.as_str(),
        "update" | "security update" | "hotfix" | "servicepack" | "service pack" | "update rollup"
    ) || rel_l.contains("update")
        || rel_l.contains("hotfix")
    {
        return true;
    }

    // Protect GRAVITY itself from self-uninstall via its own UI
    if name_l == "gravity"
        || name_l.starts_with("gravity ")
        || name_l.starts_with("gravity —")
        || name_l.starts_with("gravity -")
        || name_l.contains("gravity storage detective")
    {
        return true;
    }

    if is_kb_update_name(&name_l) {
        return true;
    }

    // Visual Studio internal MSI sub-packages (`vs_CoreEditorFonts`, `vs_minshell*`, etc.)
    if name_l.starts_with("vs_") {
        return true;
    }

    // Standalone driver / runtime / hardware / firmware keywords (word-boundary matched).
    const PROTECTED_WORDS: &[&str] = &[
        "driver",
        "drivers",
        "runtime",
        "runtimes",
        "redistributable",
        "redistributables",
        "vcredist",
        "ucrt",
        "firmware",
        "chipset",
        "bluetooth",
        "wlan",
        "ethernet",
        "nvme",
        "ahci",
        "smbus",
        "gpio",
        "acpi",
        "tpm",
        "odbc",
        "oledb",
        "npcap",
        "winpcap",
        "usbpcap",
        "wintun",
        "wireguardnt",
        "vigembus",
        "hidhide",
        "jre",
        "msxml",
    ];
    if PROTECTED_WORDS
        .iter()
        .any(|word| contains_ascii_word(&name_l, word))
    {
        return true;
    }

    const EXCLUDED_NAME_SUBSTRINGS: &[&str] = &[
        "visual c++",
        "vc_redist",
        "c++ redistributable",
        "universal crt",
        "microsoft .net",
        ".net runtime",
        ".net desktop",
        ".net core",
        ".net framework",
        ".net sdk",
        "asp.net",
        "windows desktop runtime",
        "windows app runtime",
        "windowsappsdk",
        "webview2",
        "edge webview2",
        "microsoft edge update",
        "directx",
        "vulkan",
        "openal",
        "opencl",
        "opengl",
        "oneapi level zero",
        "level zero",
        "physx",
        "microsoft xna",
        "microsoft gameinput",
        "microsoft silverlight",
        "java 8 update",
        "java runtime",
        "java(tm) se runtime",
        "openjdk runtime",
        "python launcher",
        "gaming services",
        "xbox service",
        "xbox identity provider",
        "xbox game bar",
        "xbox live in-game",
        "microsoft.vclibs",
        "microsoft.ui.xaml",
        "windows driver package",
        "driver package",
        "driver & support",
        "chipset device software",
        "chipset software",
        "graphics software",
        "graphics driver",
        "display driver",
        "hd audio",
        "audio driver",
        "network driver",
        "wireless driver",
        "wireless bluetooth",
        "wi-fi",
        "wifi driver",
        "bluetooth driver",
        "lan driver",
        "tap-windows",
        "management engine",
        "rapid storage technology",
        "computing improvement program",
        "serial io",
        "dynamic tuning",
        "thunderbolt",
        "proset",
        "realtek",
        "qualcomm",
        "atheros",
        "broadcom",
        "mediatek",
        "synaptics",
        "elan touchpad",
        "elan fingerprint",
        "goodix",
        "focaltech",
        "killer networking",
        "killer wireless",
        "killer performance",
        "dolby audio",
        "dolby atmos",
        "dolby access",
        "nahimic",
        "waves maxxaudio",
        "nvidia app",
        "nvidia frameview",
        "nvidia usbc",
        "nvidia hd audio",
        "nvidia physx",
        "nvidia graphics",
        "nvidia display",
        "nvidia nview",
        "nvidia cuda",
        "amd software",
        "amd radeon",
        "amd psp",
        "ole db",
        "vss writer",
        "browser for sql server",
        "sql server native client",
        "sql server system clr",
        "shared management objects",
        "application compatibility",
        "fix database",
        "compatibility pack",
        "security update for",
        "update for microsoft windows",
        "update for windows",
        "hotfix for",
        "microsoft update health tools",
        "windows security",
        "windows defender",
        "microsoft defender",
        "windows software development kit",
        "windows sdk",
        "windows kits",
        "windows assessment and deployment",
        "care center service",
        "nitrosense",
        "predatorsense",
        "armoury crate",
        "supportassist",
        "steamworks common redistributables",
        "epic online services",
        "easyanticheat",
        "battleye",
        "vanguard",
    ];

    if EXCLUDED_NAME_SUBSTRINGS
        .iter()
        .any(|needle| name_l.contains(needle))
    {
        return true;
    }

    // Protect OS / hardware / OEM vendor system services and driver suites.
    const SYSTEM_OR_OEM_PUBLISHERS: &[&str] = &[
        "microsoft corporation",
        "intel",
        "amd",
        "advanced micro devices",
        "nvidia",
        "realtek",
        "qualcomm",
        "broadcom",
        "mediatek",
        "acer",
        "asus",
        "asustek",
        "dell",
        "hp inc",
        "hewlett-packard",
        "lenovo",
        "synaptics",
        "elan",
        "rivet networks",
        "ulic",
        "dolby",
        "dts",
        "nahimic",
    ];
    let is_system_or_oem_pub = SYSTEM_OR_OEM_PUBLISHERS.iter().any(|p| pub_l.contains(p));

    if is_system_or_oem_pub
        && (name_l.ends_with(" service")
            || name_l.ends_with(" services")
            || name_l.contains("telemetry")
            || name_l.contains("diagnostic")
            || name_l.contains("update assistant")
            || name_l.contains("support assistant"))
    {
        return true;
    }

    // Protect generic Microsoft Windows/system/runtime/setup components.
    if pub_l.contains("microsoft corporation")
        && (name_l.starts_with("windows ")
            || name_l.starts_with("microsoft windows")
            || name_l.contains("redistributable")
            || name_l.contains("runtime")
            || name_l.contains("setup (")
            || name_l.contains("language pack")
            || name_l.contains("mui"))
    {
        return true;
    }

    false
}

/// Narrower protection check for verified launcher games (avoids false positives on game titles
/// that contain generic hardware words like "Driver", while still blocking OS/runtime/platform items).
fn is_protected_launcher_game_name(display_name: &str) -> bool {
    let name_l = display_name.trim().to_ascii_lowercase();
    if name_l.is_empty() {
        return true;
    }
    if name_l == "gravity"
        || name_l.starts_with("gravity ")
        || name_l.contains("gravity storage detective")
    {
        return true;
    }
    const PROTECTED_GAME_PLATFORM_NAMES: &[&str] = &[
        "steamworks common redistributables",
        "epic online services",
        "gaming services",
        "xbox identity provider",
        "xbox game bar",
        "xbox live in-game",
        "xbox service",
        "microsoft gameinput",
        "directx",
        "visual c++",
        "vcredist",
        "easyanticheat",
        "battleye",
        "vanguard",
    ];
    PROTECTED_GAME_PLATFORM_NAMES
        .iter()
        .any(|needle| name_l.contains(needle))
}

/// Checks if a canonical Windows path points into a protected OS/system directory, GRAVITY's own
/// data/install directory, or a broad shared root that must never be attributed to one app.
fn windows_parent_path_key(path: &Path) -> Option<String> {
    let key = normalize_path_key_for_os(path, HostOsFamily::Windows);
    let (parent, _) = key.rsplit_once('\\')?;
    (!parent.is_empty()).then(|| parent.to_string())
}

fn is_protected_or_overbroad_install_dir(
    path: &Path,
    mount_root: &Path,
    env: &SafetyEnvironmentSnapshot,
    app_local_data_dir: &Path,
) -> (bool, bool) {
    // Returns `(is_hard_protected_os_or_gravity, is_overbroad_shared_root)`
    let key = normalize_path_key_for_os(path, HostOsFamily::Windows);
    let mount_key = normalize_path_key_for_os(mount_root, HostOsFamily::Windows);
    if key.is_empty() || mount_key.is_empty() {
        return (true, true);
    }
    if key == mount_key {
        return (false, true);
    }

    // Hard-protected: GRAVITY's own executable, install dir, or app local data dir
    if let Some(ref exe) = env.current_exe_path {
        if let Some(pkey) = windows_parent_path_key(exe) {
            if pkey != mount_key && (key == pkey || is_same_or_descendant_key(&key, &pkey)) {
                return (true, false);
            }
        }
    }
    for gdir in std::iter::once(app_local_data_dir)
        .chain(env.gravity_install_dirs.iter().map(PathBuf::as_path))
    {
        let gkey = normalize_path_key_for_os(gdir, HostOsFamily::Windows);
        if !gkey.is_empty() && is_same_or_descendant_key(&key, &gkey) {
            return (true, false);
        }
    }

    // Hard-protected: discovered Windows OS/system directories
    for os_dir in [
        env.windows_dir.as_deref(),
        env.system_dir.as_deref(),
        env.system_x86_dir.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let okey = normalize_path_key_for_os(os_dir, HostOsFamily::Windows);
        if !okey.is_empty() && is_same_or_descendant_key(&key, &okey) {
            return (true, false);
        }
    }

    let Some(rel) = strip_root_path_key(&key, &mount_key) else {
        return (true, true);
    };
    let segs: Vec<&str> = rel.split('\\').filter(|s| !s.is_empty()).collect();
    if segs.is_empty() {
        return (false, true);
    }

    let first = segs[0];
    if matches!(
        first,
        "windows"
            | "windows.old"
            | "winnt"
            | "boot"
            | "efi"
            | "recovery"
            | "system volume information"
            | "$recycle.bin"
            | "$windows.~bt"
            | "$windows.~ws"
            | "$winreagent"
            | "config.msi"
            | "perflogs"
    ) {
        return (true, false);
    }
    if segs.len() >= 2
        && matches!(
            segs[1],
            "system32" | "syswow64" | "winsxs" | "servicing" | "systemapps" | "driverstore"
        )
    {
        return (true, false);
    }

    // Reject overbroad shared roots (e.g. `C:\Program Files`, `D:\XboxGames`, `D:\SteamLibrary\steamapps\common`, `C:\Users\Alice\AppData\Local\Programs`)
    if segs.len() == 1
        && matches!(
            first,
            "program files"
                | "program files (x86)"
                | "programdata"
                | "windowsapps"
                | "users"
                | "xboxgames"
                | "modifiablewindowsapps"
                | "steamlibrary"
                | "epic games"
                | "gog games"
                | "ea games"
                | "origin games"
                | "games"
                | "installed games"
        )
    {
        return (false, true);
    }
    if segs.len() == 2 && matches!(first, "users") {
        return (false, true);
    }
    if segs.len() >= 2
        && first == "users"
        && ((segs.len() == 3 && segs[2] == "appdata")
            || (segs.len() == 4
                && segs[2] == "appdata"
                && matches!(segs[3], "local" | "roaming" | "locallow"))
            || (segs.len() == 5
                && segs[2] == "appdata"
                && segs[3] == "local"
                && segs[4] == "programs"))
    {
        return (false, true);
    }
    if matches!(segs.last().copied(), Some("steamapps" | "common")) {
        return (false, true);
    }

    (false, false)
}

fn match_volume_for_path<'a>(path: &Path, volumes: &'a [VolumeInfo]) -> Option<&'a VolumeInfo> {
    let path_key = normalize_path_key_for_os(path, HostOsFamily::Windows);
    if path_key.is_empty() {
        return None;
    }
    let mut best: Option<(usize, &'a VolumeInfo)> = None;
    for vol in volumes {
        let mount_key =
            normalize_path_key_for_os(Path::new(&vol.mount_point), HostOsFamily::Windows);
        if mount_key.is_empty() {
            continue;
        }
        if is_same_or_descendant_key(&path_key, &mount_key) {
            let score = mount_key.len();
            let replace = match best {
                None => true,
                Some((best_len, _)) => score > best_len,
            };
            if replace {
                best = Some((score, vol));
            }
        }
    }
    best.map(|(_, v)| v)
}

fn resolve_verified_location_and_size(
    raw_path: &Path,
    provider: &dyn InstalledAppProvider,
    volumes: &[VolumeInfo],
    scan_trees_by_volume: &HashMap<String, Arc<ScanTreeIndex>>,
    env: &SafetyEnvironmentSnapshot,
    app_local_data_dir: &Path,
) -> LocationResolution {
    let raw_str = raw_path.to_string_lossy();
    let cleaned = raw_str
        .trim()
        .trim_matches('"')
        .trim_end_matches(';')
        .trim();
    if cleaned.is_empty() {
        return LocationResolution::Unknown(
            "Location unknown — Windows did not register an install folder.".into(),
        );
    }
    if validate_raw_path_hygiene_for_os(cleaned, HostOsFamily::Windows).is_err() {
        return LocationResolution::Unknown(
            "Location unknown — registered install path failed safety validation.".into(),
        );
    }

    let Some(canon_dir) = provider.verify_existing_directory(Path::new(cleaned)) else {
        return LocationResolution::Unknown(
            "Location unknown — registered install folder was not found on disk.".into(),
        );
    };

    let Some(vol) = match_volume_for_path(&canon_dir, volumes) else {
        return LocationResolution::Unknown(
            "Location unknown — install folder does not map to a mounted local drive.".into(),
        );
    };

    let mount_root = Path::new(&vol.mount_point);
    let (hard_protected, overbroad) =
        is_protected_or_overbroad_install_dir(&canon_dir, mount_root, env, app_local_data_dir);
    if hard_protected {
        return LocationResolution::HardProtected;
    }
    if overbroad {
        return LocationResolution::Unknown(
            "Location unknown — registered folder points to a shared parent directory.".into(),
        );
    }

    let canon_display = canon_dir
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .unwrap_or(&canon_dir.to_string_lossy())
        .trim_end_matches(['\\', '/'])
        .to_string();
    let drive_label = format_drive_label(vol);

    // Look up exact scanned on-disk allocated bytes ONLY from the volume's verified scan tree.
    let mut estimated_on_disk_bytes = None;
    let mut size_scan_id = None;
    let mut location_note = None;

    if let Some(tree) = scan_trees_by_volume.get(&vol.volume_id) {
        let canon_key = normalize_path_key_for_os(&canon_dir, HostOsFamily::Windows);
        let mount_key = normalize_path_key_for_os(mount_root, HostOsFamily::Windows);
        if let Some(rel) = strip_root_path_key(&canon_key, &mount_key) {
            let segs: Vec<&str> = rel.split('\\').filter(|s| !s.is_empty()).collect();
            if let Some(bytes) = tree.lookup_dir_allocated_bytes(&segs, true) {
                estimated_on_disk_bytes = Some(bytes);
                size_scan_id = Some(tree.scan_id.clone());
            } else {
                location_note = Some(format!(
                    "Size unavailable — rescan {drive_label} to measure this install folder."
                ));
            }
        }
    } else {
        location_note = Some(format!(
            "Size unavailable — scan {drive_label} to estimate on-disk size."
        ));
    }

    LocationResolution::Verified {
        canonical_path: canon_display,
        volume_id: vol.volume_id.clone(),
        drive_label,
        estimated_on_disk_bytes,
        size_scan_id,
        location_note,
    }
}

enum LocationResolution {
    Verified {
        canonical_path: String,
        volume_id: String,
        drive_label: String,
        estimated_on_disk_bytes: Option<u64>,
        size_scan_id: Option<String>,
        location_note: Option<String>,
    },
    Unknown(String),
    HardProtected,
}

struct ResolvedDirectRoute {
    route_kind: UninstallRouteKind,
    action_label: String,
    route_summary: String,
    can_uninstall: bool,
    uninstall_unavailable_reason: Option<String>,
    launcher_available: bool,
    handoff_instructions: String,
    plan: Option<DirectUninstallPlan>,
}

fn contains_shell_metacharacters(raw: &str) -> bool {
    raw.chars()
        .any(|c| c.is_control() || matches!(c, '&' | '|' | ';' | '<' | '>' | '^' | '%' | '!' | '`'))
}

fn is_forbidden_silent_or_data_wipe_flag(arg: &str) -> bool {
    let lower = arg.trim().to_ascii_lowercase();
    matches!(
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
            | "--delete-profile"
            | "--delete-user-data"
            | "--remove-user-data"
            | "--purge"
    )
}

/// Tokenizes arguments strictly without shell expansion. Returns `None` on unbalanced quotes,
/// control/shell metacharacters, excessive token count, or silent/data-wipe flags.
fn tokenize_safe_uninstaller_args(raw_rest: &str) -> Option<Vec<String>> {
    let rest = raw_rest.trim();
    if rest.is_empty() {
        return Some(Vec::new());
    }
    if contains_shell_metacharacters(rest) {
        return None;
    }

    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in rest.chars() {
        if ch == '"' {
            in_quotes = !in_quotes;
        } else if ch.is_ascii_whitespace() && !in_quotes {
            if !current.is_empty() {
                args.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if in_quotes {
        return None;
    }
    if !current.is_empty() {
        args.push(current);
    }
    if args.len() > 8 {
        return None;
    }
    for a in &args {
        if a.len() > 260 || is_forbidden_silent_or_data_wipe_flag(a) {
            return None;
        }
    }
    Some(args)
}

/// Extracts a verified MSI product GUID from an `msiexec` uninstall string if and only if
/// the command invokes `msiexec(.exe)` with `/X` or `/I` and a valid `{GUID}` and zero metacharacters.
pub(crate) fn extract_msi_product_guid_from_uninstall_string(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || contains_shell_metacharacters(trimmed) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let invokes_msiexec = lower.starts_with("msiexec ")
        || lower.starts_with("msiexec.exe ")
        || lower.starts_with("\"msiexec.exe\"")
        || lower.contains("\\system32\\msiexec.exe")
        || lower.contains("\\syswow64\\msiexec.exe");
    if !invokes_msiexec {
        return None;
    }

    // Look for `/X` or `/I` (or `-X` / `-I`) followed by a strict 38-char GUID `{...}`.
    let bytes = trimmed.as_bytes();
    for i in 0..bytes.len() {
        if (bytes[i] == b'/' || bytes[i] == b'-') && i + 1 < bytes.len() {
            let flag = bytes[i + 1].to_ascii_lowercase();
            if flag == b'x' || flag == b'i' {
                let tail = trimmed[i + 2..].trim_start();
                let candidate = tail
                    .split(|c: char| c.is_ascii_whitespace() || c == '"')
                    .find(|tok| !tok.is_empty())?;
                if is_valid_msi_product_guid(candidate) {
                    return Some(candidate.to_string());
                }
            }
        }
    }
    None
}

/// Extracts `(executable_path_str, rest_args_str)` from an untrusted Windows `UninstallString`
/// without invoking any shell or environment variable expansion.
fn split_untrusted_exe_and_args(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || contains_shell_metacharacters(trimmed) {
        return None;
    }
    if let Some(after_quote) = trimmed.strip_prefix('"') {
        let end_quote = after_quote.find('"')?;
        let exe = after_quote[..end_quote].trim();
        let rest = after_quote[end_quote + 1..].trim();
        return Some((exe, rest));
    }

    let lower = trimmed.to_ascii_lowercase();
    let exe_pos = lower.find(".exe")?;
    let after_exe = exe_pos + 4;
    if let Some(next_ch) = trimmed[after_exe..].chars().next() {
        if !next_ch.is_ascii_whitespace() {
            return None;
        }
    }
    let exe = trimmed[..after_exe].trim();
    let rest = trimmed[after_exe..].trim();
    Some((exe, rest))
}

fn is_path_inside_trusted_installer_cache(exe_key: &str, env: &SafetyEnvironmentSnapshot) -> bool {
    if let Some(ref pd) = env.program_data_dir {
        let pd_key = normalize_path_key_for_os(pd, HostOsFamily::Windows);
        if !pd_key.is_empty() {
            let pkg_cache = format!(r"{pd_key}\package cache");
            if is_same_or_descendant_key(exe_key, &pkg_cache) {
                return true;
            }
        }
    }
    if let Some(ref win) = env.windows_dir {
        let win_key = normalize_path_key_for_os(win, HostOsFamily::Windows);
        if !win_key.is_empty() {
            let win_installer = format!(r"{win_key}\installer");
            if is_same_or_descendant_key(exe_key, &win_installer) {
                return true;
            }
        }
    }
    // Also recognize default canonical cache prefixes in fixture/snapshot environments
    exe_key.contains(r":\programdata\package cache\") || exe_key.contains(r":\windows\installer\")
}

fn is_path_in_disallowed_uninstaller_location(
    exe_path: &Path,
    exe_key: &str,
    volumes: &[VolumeInfo],
    env: &SafetyEnvironmentSnapshot,
    app_local_data_dir: &Path,
) -> bool {
    // Reject GRAVITY's own executable / data / install dirs
    if let Some(ref cur_exe) = env.current_exe_path {
        if let Some(pkey) = windows_parent_path_key(cur_exe) {
            if is_same_or_descendant_key(exe_key, &pkey) {
                return true;
            }
        }
    }
    for gdir in std::iter::once(app_local_data_dir)
        .chain(env.gravity_install_dirs.iter().map(PathBuf::as_path))
    {
        let gkey = normalize_path_key_for_os(gdir, HostOsFamily::Windows);
        if !gkey.is_empty() && is_same_or_descendant_key(exe_key, &gkey) {
            return true;
        }
    }

    // Reject Windows System32/SysWOW64/WinSxS/Temp/Downloads/Desktop
    for bad_dir in [
        env.system_dir.as_deref(),
        env.system_x86_dir.as_deref(),
        env.system_temp_dir.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        let bkey = normalize_path_key_for_os(bad_dir, HostOsFamily::Windows);
        if !bkey.is_empty() && is_same_or_descendant_key(exe_key, &bkey) {
            return true;
        }
    }

    if let Some(vol) = match_volume_for_path(exe_path, volumes) {
        let mount_key =
            normalize_path_key_for_os(Path::new(&vol.mount_point), HostOsFamily::Windows);
        if let Some(rel) = strip_root_path_key(exe_key, &mount_key) {
            let segs: Vec<&str> = rel.split('\\').filter(|s| !s.is_empty()).collect();
            if segs.len() < 2 {
                // Reject root-level executables like `C:\uninstall.exe`
                return true;
            }
            if segs[0] == "windows" && !matches!(segs.get(1).copied(), Some("installer")) {
                return true;
            }
            if segs.iter().any(|s| {
                matches!(
                    *s,
                    "temp" | "tmp" | "downloads" | "desktop" | "$recycle.bin"
                )
            }) {
                return true;
            }
        }
    }
    false
}

fn is_path_in_standard_app_install_root(
    exe_key: &str,
    volumes: &[VolumeInfo],
    exe_path: &Path,
) -> bool {
    let Some(vol) = match_volume_for_path(exe_path, volumes) else {
        return false;
    };
    let mount_key = normalize_path_key_for_os(Path::new(&vol.mount_point), HostOsFamily::Windows);
    let Some(rel) = strip_root_path_key(exe_key, &mount_key) else {
        return false;
    };
    let segs: Vec<&str> = rel.split('\\').filter(|s| !s.is_empty()).collect();
    if segs.len() >= 3 && matches!(segs[0], "program files" | "program files (x86)") {
        return true;
    }
    if segs.len() >= 5
        && segs[0] == "users"
        && segs[2] == "appdata"
        && matches!(segs[3], "local" | "roaming")
    {
        return true;
    }
    false
}

fn is_windows_store_or_xbox_package_path(raw: &str) -> bool {
    let lower = raw.replace('/', "\\").to_ascii_lowercase();
    lower.contains(r"\windowsapps\")
        || lower.ends_with(r"\windowsapps")
        || lower.contains(r"\modifiablewindowsapps\")
        || lower.ends_with(r"\modifiablewindowsapps")
        || lower.contains(r"\xboxgames\")
        || lower.ends_with(r"\xboxgames")
}

/// Authoritatively parses and validates an untrusted Windows Uninstall registry entry into a
/// direct verified uninstall route (`MsiUninstall` or `VerifiedVendorUninstaller`) or
/// `UnsupportedRoute` with an honest explanation. Never falls back to Windows Settings or a shell.
#[allow(clippy::too_many_arguments)]
fn resolve_registry_app_direct_route(
    rec: &RawRegistryUninstallRecord,
    display_name: &str,
    verified_install_location: Option<&str>,
    provider: &dyn InstalledAppProvider,
    volumes: &[VolumeInfo],
    handlers: ProtocolHandlerStatus,
    env: &SafetyEnvironmentSnapshot,
    app_local_data_dir: &Path,
) -> ResolvedDirectRoute {
    // 0. Microsoft Store / MSIX / Xbox package folders must never be removed via unverified
    //    package-wipe routes because Windows removes local package AppData (`%LOCALAPPDATA%\Packages\...`)
    //    and restricts `PreserveApplicationData` to development-mode packages.
    if verified_install_location.is_some_and(is_windows_store_or_xbox_package_path)
        || rec
            .raw_uninstall_string
            .as_deref()
            .is_some_and(is_windows_store_or_xbox_package_path)
    {
        let reason = format!(
            "Direct uninstall is disabled for Microsoft Store and Xbox packages like \"{display_name}\" because Windows package removal deletes local package AppData (%LOCALAPPDATA%\\Packages\\...) and cannot be verified to preserve local saves or personal data. Remove this item in the Xbox app or Microsoft Store; GRAVITY keeps its folder protected from raw file deletion."
        );
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(reason.clone()),
            launcher_available: false,
            handoff_instructions: reason,
            plan: None,
        };
    }

    // 1. Official Windows Installer (MSI) via validated `{GUID}`
    let msi_guid = if rec.windows_installer && is_valid_msi_product_guid(&rec.key_name) {
        Some(rec.key_name.trim().to_string())
    } else {
        rec.raw_uninstall_string
            .as_deref()
            .and_then(extract_msi_product_guid_from_uninstall_string)
    };

    if let Some(product_guid) = msi_guid {
        if handlers.msiexec_available {
            return ResolvedDirectRoute {
                route_kind: UninstallRouteKind::MsiUninstall,
                action_label: "Uninstall".to_string(),
                route_summary: UninstallRouteKind::MsiUninstall.summary_label().to_string(),
                can_uninstall: true,
                uninstall_unavailable_reason: None,
                launcher_available: true,
                handoff_instructions: format!(
                    "GRAVITY will start the official Windows Installer (MSI) uninstall flow for \"{display_name}\". Confirm in the Windows Installer prompt; GRAVITY will verify removal and rescan the drive afterward."
                ),
                plan: Some(DirectUninstallPlan::MsiProductGuid { product_guid }),
            };
        }
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Windows Installer (msiexec.exe) could not be verified in System32 on this PC."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is unavailable for \"{display_name}\" because Windows Installer could not be verified."
            ),
            plan: None,
        };
    }

    // 2. Strictly validated vendor uninstaller `.exe` from `UninstallString`
    let Some(raw_cmd) = rec
        .raw_uninstall_string
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Windows did not register an interactive uninstaller command for this app."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is unavailable for \"{display_name}\" because no verified uninstaller is registered."
            ),
            plan: None,
        };
    };

    let Some((exe_str, rest_args)) = split_untrusted_exe_and_args(raw_cmd) else {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Registered uninstall command uses unsupported shell syntax, environment expansion, or a non-.exe script target."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is disabled for \"{display_name}\" because its registered uninstall command could not be safely verified as a standalone .exe."
            ),
            plan: None,
        };
    };

    if validate_raw_path_hygiene_for_os(exe_str, HostOsFamily::Windows).is_err() {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Registered uninstaller path failed Windows path safety validation.".to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is disabled for \"{display_name}\" because its uninstaller path failed safety validation."
            ),
            plan: None,
        };
    }

    let exe_path = Path::new(exe_str);
    let leaf = exe_str
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if !leaf.ends_with(".exe")
        || DISALLOWED_UNINSTALL_BINARIES.contains(&leaf.as_str())
        || leaf == "msiexec.exe"
    {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Registered uninstall command delegates to a shell interpreter or script host, which GRAVITY refuses to execute."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is disabled for \"{display_name}\" because GRAVITY refuses to run shell or script-host uninstall commands."
            ),
            plan: None,
        };
    }

    let Some(args) = tokenize_safe_uninstaller_args(rest_args) else {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Registered uninstall arguments include silent/unattended flags or unsafe characters that GRAVITY refuses to invoke."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is disabled for \"{display_name}\" because its uninstall arguments could not be verified as interactive and safe."
            ),
            plan: None,
        };
    };

    let Some(canon_exe) = provider.verify_existing_regular_exe(exe_path) else {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Registered uninstaller executable was not found as a regular non-reparse file on disk."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is unavailable for \"{display_name}\" because its uninstaller executable is missing or redirected."
            ),
            plan: None,
        };
    };

    let exe_key = normalize_path_key_for_os(&canon_exe, HostOsFamily::Windows);
    if is_path_in_disallowed_uninstaller_location(
        &canon_exe,
        &exe_key,
        volumes,
        env,
        app_local_data_dir,
    ) {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Registered uninstaller lives in a protected system, temp, or untrusted directory."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is disabled for \"{display_name}\" because its uninstaller location could not be trusted."
            ),
            plan: None,
        };
    }

    let in_trusted_cache = is_path_inside_trusted_installer_cache(&exe_key, env);
    let expected_install_location = if let Some(loc_str) = verified_install_location {
        let loc_key = normalize_path_key_for_os(Path::new(loc_str), HostOsFamily::Windows);
        if is_same_or_descendant_key(&exe_key, &loc_key) {
            Some(PathBuf::from(loc_str))
        } else if in_trusted_cache {
            None
        } else {
            return ResolvedDirectRoute {
                route_kind: UninstallRouteKind::UnsupportedRoute,
                action_label: "Uninstall unavailable".to_string(),
                route_summary: UninstallRouteKind::UnsupportedRoute
                    .summary_label()
                    .to_string(),
                can_uninstall: false,
                uninstall_unavailable_reason: Some(
                    "Registered uninstaller executable lies outside the app's verified install directory and Windows installer cache."
                        .to_string(),
                ),
                launcher_available: false,
                handoff_instructions: format!(
                    "Direct uninstall is disabled for \"{display_name}\" because its uninstaller is outside its verified install folder."
                ),
                plan: None,
            };
        }
    } else if in_trusted_cache
        || is_path_in_standard_app_install_root(&exe_key, volumes, &canon_exe)
    {
        None
    } else {
        return ResolvedDirectRoute {
            route_kind: UninstallRouteKind::UnsupportedRoute,
            action_label: "Uninstall unavailable".to_string(),
            route_summary: UninstallRouteKind::UnsupportedRoute
                .summary_label()
                .to_string(),
            can_uninstall: false,
            uninstall_unavailable_reason: Some(
                "Install location is unknown and the uninstaller is not in a standard app install root or Windows installer cache."
                    .to_string(),
            ),
            launcher_available: false,
            handoff_instructions: format!(
                "Direct uninstall is unavailable for \"{display_name}\" because its install folder could not be verified."
            ),
            plan: None,
        };
    };

    ResolvedDirectRoute {
        route_kind: UninstallRouteKind::VerifiedVendorUninstaller,
        action_label: "Uninstall".to_string(),
        route_summary: UninstallRouteKind::VerifiedVendorUninstaller
            .summary_label()
            .to_string(),
        can_uninstall: true,
        uninstall_unavailable_reason: None,
        launcher_available: true,
        handoff_instructions: format!(
            "GRAVITY will run \"{display_name}\"'s verified official uninstaller directly. Complete any confirmation shown by the app's uninstaller; GRAVITY will verify removal and rescan the drive afterward."
        ),
        plan: Some(DirectUninstallPlan::VerifiedVendorExe {
            executable_path: canon_exe,
            args,
            expected_install_location,
        }),
    }
}

fn resolve_launcher_game_direct_route(
    rec: &RawLauncherGameRecord,
    display_name: &str,
    canonical_install_dir: &str,
    drive_label: &str,
    steam_app_id: Option<&str>,
    provider: &dyn InstalledAppProvider,
    handlers: ProtocolHandlerStatus,
) -> ResolvedDirectRoute {
    match rec.launcher {
        AppLauncherKind::Xbox => {
            // Microsoft Learn documents that `PackageManager::RemovePackageAsync` deletes local
            // package `ApplicationData` (`%LOCALAPPDATA%\Packages\<PFN>\LocalState` and
            // `SystemAppData\wgs`, where Xbox/GDK local game saves live), and that
            // `RemovalOptions::PreserveApplicationData` is restricted to `DevelopmentMode`
            // packages (returning `E_INVALIDARG` for retail Store/Xbox games). Because GRAVITY
            // cannot verify save/personal-data preservation via a direct Store/Xbox removal API,
            // this route stays disabled while keeping drive/size discovery and managed-folder
            // raw-delete protection active.
            let reason = format!(
                "Direct uninstall is disabled for Xbox and Microsoft Store games to protect local game saves and personal data: Windows Package Manager (RemovePackageAsync) deletes local package AppData (%LOCALAPPDATA%\\Packages\\...) and restricts PreserveApplicationData to development-mode packages. Uninstall \"{display_name}\" inside the Xbox app instead; GRAVITY still tracks its drive ({drive_label}) and size and keeps its managed folder protected from raw file deletion."
            );
            ResolvedDirectRoute {
                route_kind: UninstallRouteKind::UnsupportedRoute,
                action_label: "Uninstall unavailable".to_string(),
                route_summary: UninstallRouteKind::UnsupportedRoute
                    .summary_label()
                    .to_string(),
                can_uninstall: false,
                uninstall_unavailable_reason: Some(reason.clone()),
                launcher_available: false,
                handoff_instructions: reason,
                plan: None,
            }
        }
        AppLauncherKind::Steam => {
            if handlers.steam {
                if let Some(uri) =
                    build_allowlisted_handoff_uri(UninstallRouteKind::SteamUninstall, steam_app_id)
                {
                    return ResolvedDirectRoute {
                        route_kind: UninstallRouteKind::SteamUninstall,
                        action_label: "Uninstall through Steam".to_string(),
                        route_summary: UninstallRouteKind::SteamUninstall
                            .summary_label()
                            .to_string(),
                        can_uninstall: true,
                        uninstall_unavailable_reason: None,
                        launcher_available: true,
                        handoff_instructions: format!(
                            "GRAVITY will open Steam's official uninstall confirmation dialog directly for \"{display_name}\". Confirm removal in Steam, then click Done · Rescan and check space."
                        ),
                        plan: Some(DirectUninstallPlan::SteamUninstallUri { uri }),
                    };
                }
            }
            let reason = if !handlers.steam {
                "Steam's verified protocol handler was not found on this PC, so GRAVITY cannot open Steam's official uninstall dialog.".to_string()
            } else {
                "This Steam title did not provide a valid numeric Steam App ID for direct uninstall."
                    .to_string()
            };
            ResolvedDirectRoute {
                route_kind: UninstallRouteKind::UnsupportedRoute,
                action_label: "Uninstall unavailable".to_string(),
                route_summary: UninstallRouteKind::UnsupportedRoute
                    .summary_label()
                    .to_string(),
                can_uninstall: false,
                uninstall_unavailable_reason: Some(reason.clone()),
                launcher_available: false,
                handoff_instructions: reason,
                plan: None,
            }
        }
        AppLauncherKind::GogGalaxy => {
            if let Some(ref raw_exe) = rec.vendor_uninstaller_path {
                if let Some(canon_exe) = provider.verify_existing_regular_exe(raw_exe) {
                    let exe_key = normalize_path_key_for_os(&canon_exe, HostOsFamily::Windows);
                    let dir_key = normalize_path_key_for_os(
                        Path::new(canonical_install_dir),
                        HostOsFamily::Windows,
                    );
                    if is_same_or_descendant_key(&exe_key, &dir_key) {
                        return ResolvedDirectRoute {
                            route_kind: UninstallRouteKind::VerifiedVendorUninstaller,
                            action_label: "Uninstall".to_string(),
                            route_summary: "Official GOG game uninstaller".to_string(),
                            can_uninstall: true,
                            uninstall_unavailable_reason: None,
                            launcher_available: true,
                            handoff_instructions: format!(
                                "GRAVITY will launch the verified GOG uninstaller inside \"{display_name}\"'s install folder. Complete the uninstaller confirmation; GRAVITY will verify removal and rescan {drive_label}."
                            ),
                            plan: Some(DirectUninstallPlan::VerifiedVendorExe {
                                executable_path: canon_exe,
                                args: Vec::new(),
                                expected_install_location: Some(PathBuf::from(
                                    canonical_install_dir,
                                )),
                            }),
                        };
                    }
                }
            }
            let reason = "No verified uninstaller executable was found inside this GOG game's install folder. Uninstall it through GOG Galaxy; GRAVITY keeps managed game folders out of raw file deletion.".to_string();
            ResolvedDirectRoute {
                route_kind: UninstallRouteKind::UnsupportedRoute,
                action_label: "Uninstall unavailable".to_string(),
                route_summary: UninstallRouteKind::UnsupportedRoute
                    .summary_label()
                    .to_string(),
                can_uninstall: false,
                uninstall_unavailable_reason: Some(reason.clone()),
                launcher_available: false,
                handoff_instructions: reason,
                plan: None,
            }
        }
        AppLauncherKind::EpicGames
        | AppLauncherKind::EaApp
        | AppLauncherKind::UbisoftConnect
        | AppLauncherKind::BattleNet
        | AppLauncherKind::RiotClient
        | AppLauncherKind::WindowsApp => {
            let reason = format!(
                "{} does not expose a documented, verified direct per-game uninstall route that GRAVITY can launch safely. Managed game folders stay protected from raw file deletion; remove this game inside {}.",
                rec.launcher.display_name(),
                rec.launcher.display_name()
            );
            ResolvedDirectRoute {
                route_kind: UninstallRouteKind::UnsupportedRoute,
                action_label: "Uninstall unavailable".to_string(),
                route_summary: UninstallRouteKind::UnsupportedRoute
                    .summary_label()
                    .to_string(),
                can_uninstall: false,
                uninstall_unavailable_reason: Some(reason.clone()),
                launcher_available: false,
                handoff_instructions: reason,
                plan: None,
            }
        }
    }
}

fn build_launcher_game_entry(
    rec: &RawLauncherGameRecord,
    provider: &dyn InstalledAppProvider,
    volumes: &[VolumeInfo],
    scan_trees_by_volume: &HashMap<String, Arc<ScanTreeIndex>>,
    env: &SafetyEnvironmentSnapshot,
    app_local_data_dir: &Path,
    handlers: ProtocolHandlerStatus,
) -> Option<ResolvedCatalogEntry> {
    let display_name = rec.display_name.trim();
    if display_name.is_empty() || is_protected_launcher_game_name(display_name) {
        return None;
    }

    let loc = resolve_verified_location_and_size(
        &rec.install_location,
        provider,
        volumes,
        scan_trees_by_volume,
        env,
        app_local_data_dir,
    );

    // Launcher games MUST resolve to a verified non-protected install folder on a local volume.
    let LocationResolution::Verified {
        canonical_path,
        volume_id,
        drive_label,
        estimated_on_disk_bytes,
        size_scan_id,
        location_note,
    } = loc
    else {
        return None;
    };

    // Preserve separate drives for launcher vs. game when the launcher lives on a different volume!
    let launcher_drive_label = rec
        .launcher_install_location
        .as_deref()
        .and_then(|lp| match_volume_for_path(lp, volumes))
        .filter(|lvol| lvol.volume_id != volume_id)
        .map(format_drive_label);

    let steam_app_id = if rec.launcher == AppLauncherKind::Steam {
        Some(rec.external_id.trim().to_string())
    } else {
        None
    };

    let resolved_route = resolve_launcher_game_direct_route(
        rec,
        display_name,
        &canonical_path,
        &drive_label,
        steam_app_id.as_deref(),
        provider,
        handlers,
    );

    let app_id = format!(
        "game:{}:{}",
        launcher_slug(rec.launcher),
        sanitize_id_token(&rec.external_id)
    );
    let stable_external_id = match rec.launcher {
        AppLauncherKind::Xbox => rec
            .appx_package_full_name
            .clone()
            .or_else(|| rec.store_id.clone())
            .or_else(|| Some(rec.external_id.clone())),
        _ => Some(rec.external_id.clone()),
    };

    Some(ResolvedCatalogEntry {
        entry: InstalledAppEntry {
            app_id,
            display_name: display_name.to_string(),
            publisher: rec.publisher.clone(),
            display_version: rec.display_version.clone(),
            kind: InstalledEntryKind::ManagedGame,
            launcher: rec.launcher,
            launcher_display_name: rec.launcher.display_name().to_string(),
            action_label: resolved_route.action_label,
            route_kind: resolved_route.route_kind,
            route_summary: resolved_route.route_summary,
            can_uninstall: resolved_route.can_uninstall,
            uninstall_unavailable_reason: resolved_route.uninstall_unavailable_reason,
            launcher_available: resolved_route.launcher_available,
            handoff_instructions: resolved_route.handoff_instructions,
            install_location: Some(canonical_path),
            volume_id: Some(volume_id),
            drive_label: Some(drive_label),
            launcher_drive_label,
            estimated_on_disk_bytes,
            size_scan_id,
            stable_external_id,
            location_note,
        },
        steam_app_id,
        uninstall_plan: resolved_route.plan,
    })
}

fn parse_steam_registry_key_appid(key_name: &str) -> Option<&str> {
    let rest = key_name.strip_prefix("Steam App ")?.trim();
    if !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()) {
        Some(rest)
    } else {
        None
    }
}

fn is_registry_record_eligible(rec: &RawRegistryUninstallRecord) -> bool {
    if rec.system_component || rec.no_remove || rec.has_parent_key {
        return false;
    }
    if !rec.has_uninstall_command && !rec.windows_installer {
        return false;
    }
    if is_protected_or_system_app_name(
        &rec.display_name,
        rec.publisher.as_deref(),
        rec.release_type.as_deref(),
    ) {
        return false;
    }
    true
}

/// Pure, deterministic catalog builder turning untrusted raw Windows registry/launcher snapshots
/// into verified, deduplicated, volume-attributed entries.
pub fn build_installed_apps_catalog(
    raw: &RawInstalledInventory,
    provider: &dyn InstalledAppProvider,
    volumes: &[VolumeInfo],
    scan_trees_by_volume: &HashMap<String, Arc<ScanTreeIndex>>,
    env: &SafetyEnvironmentSnapshot,
    app_local_data_dir: &Path,
) -> BuiltCatalog {
    let generated_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);

    if !provider.is_supported() {
        return BuiltCatalog {
            response: InstalledAppsDiscoveryResponse {
                supported: false,
                unsupported_reason: Some(
                    "Direct app and game uninstall is currently available on Windows only. On Linux and macOS, GRAVITY remains read-only for storage inspection."
                        .into(),
                ),
                generated_at,
                entries: Vec::new(),
                protected_or_filtered_count: 0,
                warnings: Vec::new(),
            },
            by_id: HashMap::new(),
            verified_install_dirs: Vec::new(),
        };
    }

    let mut protected_or_filtered_count = 0usize;
    let mut resolved_list: Vec<ResolvedCatalogEntry> = Vec::new();
    let mut seen_app_ids: HashSet<String> = HashSet::new();
    let mut claimed_install_keys: HashSet<String> = HashSet::new();
    let mut claimed_steam_appids: HashSet<String> = HashSet::new();
    let mut verified_install_dirs: Vec<PathBuf> = Vec::new();
    let mut seen_verified_dirs: HashSet<String> = HashSet::new();

    // 1. Verified managed games first (Xbox, Steam, Epic, GOG, etc.)
    for rec in &raw.launcher_games {
        match build_launcher_game_entry(
            rec,
            provider,
            volumes,
            scan_trees_by_volume,
            env,
            app_local_data_dir,
            raw.protocol_handlers,
        ) {
            Some(resolved) => {
                if !seen_app_ids.insert(resolved.entry.app_id.clone()) {
                    continue;
                }
                if let Some(ref sid) = resolved.steam_app_id {
                    claimed_steam_appids.insert(sid.clone());
                }
                if let Some(ref loc) = resolved.entry.install_location {
                    let k = normalize_path_key_for_os(Path::new(loc), HostOsFamily::Windows);
                    claimed_install_keys.insert(k.clone());
                    if seen_verified_dirs.insert(k) {
                        verified_install_dirs.push(PathBuf::from(loc));
                    }
                }
                resolved_list.push(resolved);
            }
            None => {
                protected_or_filtered_count += 1;
            }
        }
    }

    // 2. Registered Windows applications (Uninstall registry keys), deduplicated by stable key/location
    let mut seen_reg_keys: HashMap<String, usize> = HashMap::new();
    for rec in &raw.registry_apps {
        if !is_registry_record_eligible(rec) {
            // Even when an OS component, driver, or shared runtime is excluded from uninstall,
            // preserve its verified non-overbroad install directory in `verified_install_dirs` so
            // Storage Explorer also keeps it protected from raw file/folder deletion!
            if let Some(raw_loc) = rec.install_location.as_deref() {
                if let LocationResolution::Verified { canonical_path, .. } =
                    resolve_verified_location_and_size(
                        Path::new(raw_loc),
                        provider,
                        volumes,
                        scan_trees_by_volume,
                        env,
                        app_local_data_dir,
                    )
                {
                    let k = normalize_path_key_for_os(
                        Path::new(&canonical_path),
                        HostOsFamily::Windows,
                    );
                    if seen_verified_dirs.insert(k) {
                        verified_install_dirs.push(PathBuf::from(canonical_path));
                    }
                }
            }
            protected_or_filtered_count += 1;
            continue;
        }

        // Skip Steam registry shadows when already represented by verified Steam `.acf` metadata
        // (and reject unverified Steam App registry stubs without an `.acf` manifest).
        if let Some(steam_id) = parse_steam_registry_key_appid(&rec.key_name) {
            if claimed_steam_appids.contains(steam_id) {
                continue;
            }
            protected_or_filtered_count += 1;
            continue;
        }

        let loc_res = match rec.install_location.as_deref() {
            Some(raw_loc) => resolve_verified_location_and_size(
                Path::new(raw_loc),
                provider,
                volumes,
                scan_trees_by_volume,
                env,
                app_local_data_dir,
            ),
            None => LocationResolution::Unknown(
                "Location unknown — Windows did not register an install folder.".into(),
            ),
        };

        let (
            install_location,
            volume_id,
            drive_label,
            estimated_on_disk_bytes,
            size_scan_id,
            location_note,
        ) = match loc_res {
            LocationResolution::HardProtected => {
                protected_or_filtered_count += 1;
                continue;
            }
            LocationResolution::Verified {
                canonical_path,
                volume_id,
                drive_label,
                estimated_on_disk_bytes,
                size_scan_id,
                location_note,
            } => {
                // If the verified install directory contains root-level kernel driver binaries
                // (`.sys`) or driver package tools (`dpinst*.exe` / `.inf`+`.cat`), classify this
                // entry as a protected driver component and keep it out of actionable uninstall!
                if provider.directory_contains_driver_artifacts(Path::new(&canonical_path)) {
                    let k = normalize_path_key_for_os(
                        Path::new(&canonical_path),
                        HostOsFamily::Windows,
                    );
                    if seen_verified_dirs.insert(k) {
                        verified_install_dirs.push(PathBuf::from(canonical_path));
                    }
                    protected_or_filtered_count += 1;
                    continue;
                }
                let loc_key =
                    normalize_path_key_for_os(Path::new(&canonical_path), HostOsFamily::Windows);
                if claimed_install_keys.contains(&loc_key) {
                    continue;
                }
                (
                    Some(canonical_path),
                    Some(volume_id),
                    Some(drive_label),
                    estimated_on_disk_bytes,
                    size_scan_id,
                    location_note,
                )
            }
            LocationResolution::Unknown(note) => (None, None, None, None, None, Some(note)),
        };

        let dedupe_reg_key = rec.key_name.trim().to_ascii_lowercase();
        let display_name = rec.display_name.trim().to_string();
        let resolved_route = resolve_registry_app_direct_route(
            rec,
            &display_name,
            install_location.as_deref(),
            provider,
            volumes,
            raw.protocol_handlers,
            env,
            app_local_data_dir,
        );
        let app_id = format!(
            "winapp:{}:{}",
            sanitize_id_token(&rec.hive_tag),
            sanitize_id_token(&rec.key_name)
        );
        if !seen_app_ids.insert(app_id.clone()) {
            continue;
        }

        let resolved = ResolvedCatalogEntry {
            entry: InstalledAppEntry {
                app_id,
                display_name,
                publisher: rec.publisher.clone(),
                display_version: rec.display_version.clone(),
                kind: InstalledEntryKind::WindowsApp,
                launcher: AppLauncherKind::WindowsApp,
                launcher_display_name: AppLauncherKind::WindowsApp.display_name().to_string(),
                action_label: resolved_route.action_label,
                route_kind: resolved_route.route_kind,
                route_summary: resolved_route.route_summary,
                can_uninstall: resolved_route.can_uninstall,
                uninstall_unavailable_reason: resolved_route.uninstall_unavailable_reason,
                launcher_available: resolved_route.launcher_available,
                handoff_instructions: resolved_route.handoff_instructions,
                install_location: install_location.clone(),
                volume_id,
                drive_label,
                launcher_drive_label: None,
                estimated_on_disk_bytes,
                size_scan_id,
                stable_external_id: Some(rec.key_name.clone()),
                location_note,
            },
            steam_app_id: None,
            uninstall_plan: resolved_route.plan,
        };

        // If the exact same Uninstall registry subkey appears in both 64-bit and 32-bit/HKCU hives,
        // prefer the record with a verified direct route / install location.
        if let Some(&existing_idx) = seen_reg_keys.get(&dedupe_reg_key) {
            let existing_has_loc = resolved_list[existing_idx].entry.install_location.is_some();
            let existing_can = resolved_list[existing_idx].entry.can_uninstall;
            let new_has_loc = resolved.entry.install_location.is_some();
            let new_can = resolved.entry.can_uninstall;
            if (!existing_can && new_can)
                || (existing_can == new_can && !existing_has_loc && new_has_loc)
            {
                if let Some(ref loc) = resolved.entry.install_location {
                    let k = normalize_path_key_for_os(Path::new(loc), HostOsFamily::Windows);
                    claimed_install_keys.insert(k.clone());
                    if seen_verified_dirs.insert(k) {
                        verified_install_dirs.push(PathBuf::from(loc));
                    }
                }
                resolved_list[existing_idx] = resolved;
            }
            continue;
        }

        if let Some(ref loc) = install_location {
            let k = normalize_path_key_for_os(Path::new(loc), HostOsFamily::Windows);
            claimed_install_keys.insert(k.clone());
            if seen_verified_dirs.insert(k) {
                verified_install_dirs.push(PathBuf::from(loc));
            }
        }
        let idx = resolved_list.len();
        seen_reg_keys.insert(dedupe_reg_key, idx);
        resolved_list.push(resolved);
    }

    // Sort: largest verified on-disk size first, then unknown sizes alphabetically by name.
    resolved_list.sort_by(|a, b| {
        let a_known = a.entry.estimated_on_disk_bytes.is_some();
        let b_known = b.entry.estimated_on_disk_bytes.is_some();
        b_known
            .cmp(&a_known)
            .then_with(|| {
                b.entry
                    .estimated_on_disk_bytes
                    .unwrap_or(0)
                    .cmp(&a.entry.estimated_on_disk_bytes.unwrap_or(0))
            })
            .then_with(|| {
                a.entry
                    .display_name
                    .to_ascii_lowercase()
                    .cmp(&b.entry.display_name.to_ascii_lowercase())
            })
            .then_with(|| a.entry.app_id.cmp(&b.entry.app_id))
    });

    if resolved_list.len() > MAX_DISCOVERED_ENTRIES {
        resolved_list.truncate(MAX_DISCOVERED_ENTRIES);
    }

    let mut by_id = HashMap::with_capacity(resolved_list.len());
    let mut entries = Vec::with_capacity(resolved_list.len());
    for item in resolved_list {
        entries.push(item.entry.clone());
        by_id.insert(item.entry.app_id.clone(), item);
    }

    BuiltCatalog {
        response: InstalledAppsDiscoveryResponse {
            supported: true,
            unsupported_reason: None,
            generated_at,
            entries,
            protected_or_filtered_count,
            warnings: raw.warnings.clone(),
        },
        by_id,
        verified_install_dirs,
    }
}
