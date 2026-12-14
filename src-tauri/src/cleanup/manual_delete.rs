#![forbid(unsafe_code)]

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::domain::cleanup::{
    is_same_or_descendant_path_key, normalize_win_path_key, ManualDeleteBlockReason,
    ManualDeleteInspectionSummary, ManualDeleteTargetInspection,
};
use crate::platform::{CleanupFsError, CleanupFsOps};

pub const MAX_MANUAL_DELETE_TARGETS: usize = 500;
pub const MAX_STORED_MANUAL_SESSIONS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ManualPolicyViolation {
    OutsideVolume(String),
    GravityData(String),
    SystemCritical(String),
}

#[derive(Debug, Clone)]
pub struct ManualPolicyContext<'a> {
    pub mount_root: &'a Path,
    pub app_local_data_dir: &'a Path,
    pub quarantine_root: &'a Path,
    pub default_quarantine_root: &'a Path,
    pub current_exe_path: Option<&'a Path>,
    pub gravity_install_dir: Option<&'a Path>,
}

const SYSTEM_CRITICAL_TOP_DIRS: &[&str] = &[
    "windows",
    "boot",
    "efi",
    "recovery",
    "system volume information",
    "$recycle.bin",
    "$winreagent",
    "$windows.~bt",
    "$windows.~ws",
    "$sysreset",
    "config.msi",
    "msocache",
    "documents and settings",
];

const SYSTEM_CRITICAL_ROOT_FILES: &[&str] = &[
    "bootmgr",
    "bootnxt",
    "bootsect.bak",
    "ntldr",
    "ntdetect.com",
    "boot.ini",
    "io.sys",
    "msdos.sys",
    "pagefile.sys",
    "hiberfil.sys",
    "swapfile.sys",
    "dumpstack.log",
    "dumpstack.log.tmp",
];

const SYSTEM_CRITICAL_PROGRAM_SUBTREES: &[&str] = &[
    r"program files\windowsapps",
    r"program files\windows defender",
    r"program files\windows defender advanced threat protection",
    r"program files\windows security",
    r"program files\windows nt",
    r"program files\windows mail",
    r"program files\windows media player",
    r"program files\windows photo viewer",
    r"program files\windows portable devices",
    r"program files\windowspowershell",
    r"program files\powershell",
    r"program files\common files\microsoft shared",
    r"program files\common files\system",
    r"program files\microsoft\edgewebview",
    r"program files (x86)\windows defender",
    r"program files (x86)\windows defender advanced threat protection",
    r"program files (x86)\windows nt",
    r"program files (x86)\windowspowershell",
    r"program files (x86)\common files\microsoft shared",
    r"program files (x86)\common files\system",
    r"program files (x86)\microsoft\edgewebview",
    r"programdata\microsoft\windows",
    r"programdata\microsoft\windows defender",
    r"programdata\microsoft\crypto",
    r"programdata\microsoft\protect",
    r"programdata\packages",
];

const USER_PROFILE_HIVE_PREFIXES: &[&str] =
    &["ntuser.dat", "ntuser.ini", "ntuser.pol", "ntuser.man"];

const USER_APPDATA_CRITICAL_SUBTREES: &[&str] = &[
    r"appdata\roaming\microsoft\protect",
    r"appdata\local\microsoft\protect",
    r"appdata\roaming\microsoft\crypto",
    r"appdata\local\microsoft\crypto",
    r"appdata\roaming\microsoft\credentials",
    r"appdata\local\microsoft\credentials",
    r"appdata\roaming\microsoft\vault",
    r"appdata\local\microsoft\vault",
    r"appdata\roaming\microsoft\systemcertificates",
    r"appdata\local\microsoft\ngc",
    r"appdata\local\microsoft\windows\explorer",
    r"appdata\local\microsoft\windows\shell",
];

/// Verifies that `target_path` resides inside `ctx.mount_root` and is neither GRAVITY's own
/// application data / Quarantine Vault / executable nor a Windows system-critical file.
/// Unlike automatic Cleanup (`verify_regular_file_delete_policy`), manual user selection allows
/// regular files of any extension, age, or user folder provided Windows permissions allow removal.
pub fn verify_manual_file_delete_policy(
    target_path: &Path,
    ctx: &ManualPolicyContext<'_>,
) -> Result<(), ManualPolicyViolation> {
    let cand_key = normalize_win_path_key(target_path);
    let mount_key = normalize_win_path_key(ctx.mount_root);

    let mount_prefix = format!("{mount_key}\\");
    let Some(rel_after_mount) = cand_key.strip_prefix(&mount_prefix) else {
        return Err(ManualPolicyViolation::OutsideVolume(format!(
            "'{}' is outside target drive '{}'.",
            target_path.display(),
            ctx.mount_root.display()
        )));
    };
    if rel_after_mount.is_empty() {
        return Err(ManualPolicyViolation::OutsideVolume(
            "Drive root cannot be targeted for file deletion.".into(),
        ));
    }

    // 1. Protect GRAVITY's own application data, Quarantine Vaults, and running executable/install dir.
    let app_key = normalize_win_path_key(ctx.app_local_data_dir);
    let quar_key = normalize_win_path_key(ctx.quarantine_root);
    let def_quar_key = normalize_win_path_key(ctx.default_quarantine_root);

    if is_same_or_descendant_path_key(&cand_key, &app_key)
        || is_same_or_descendant_path_key(&cand_key, &quar_key)
        || is_same_or_descendant_path_key(&cand_key, &def_quar_key)
        || rel_after_mount
            .split('\\')
            .any(|seg| seg == ".gravity-quarantine" || seg == "com.gravity.storagedetective")
    {
        return Err(ManualPolicyViolation::GravityData(
            "Protected GRAVITY application data or Quarantine Vault.".into(),
        ));
    }

    if let Some(exe_path) = ctx.current_exe_path {
        let exe_key = normalize_win_path_key(exe_path);
        if !exe_key.is_empty() && cand_key == exe_key {
            return Err(ManualPolicyViolation::GravityData(
                "GRAVITY's running executable cannot be deleted.".into(),
            ));
        }
    }
    if let Some(install_dir) = ctx.gravity_install_dir {
        let inst_key = normalize_win_path_key(install_dir);
        if !inst_key.is_empty() && is_same_or_descendant_path_key(&cand_key, &inst_key) {
            return Err(ManualPolicyViolation::GravityData(
                "Protected GRAVITY application installation file.".into(),
            ));
        }
    }

    // 2. Protect Windows OS, boot, paging, runtime, registry-hive, and security-credential files.
    let segs: Vec<&str> = rel_after_mount
        .split('\\')
        .filter(|s| !s.is_empty())
        .collect();
    if segs.is_empty() {
        return Err(ManualPolicyViolation::OutsideVolume(
            "Invalid target file path.".into(),
        ));
    }

    if segs.len() == 1 {
        let root_file = segs[0];
        if SYSTEM_CRITICAL_ROOT_FILES.contains(&root_file) {
            return Err(ManualPolicyViolation::SystemCritical(format!(
                "Protected Windows boot or paging file ('{root_file}')."
            )));
        }
    }

    let first_seg = segs[0];
    if SYSTEM_CRITICAL_TOP_DIRS.contains(&first_seg) {
        return Err(ManualPolicyViolation::SystemCritical(format!(
            "Protected Windows system location ('{first_seg}')."
        )));
    }

    for &protected_sub in SYSTEM_CRITICAL_PROGRAM_SUBTREES {
        if is_same_or_descendant_path_key(rel_after_mount, protected_sub) {
            return Err(ManualPolicyViolation::SystemCritical(
                "Protected Windows system or WebView2 runtime component.".into(),
            ));
        }
    }

    // User-profile registry hives (`NTUSER.DAT*`, `UsrClass.dat*`) and DPAPI/Crypto/Credential stores.
    if first_seg == "users" && segs.len() >= 3 {
        let rel_in_profile = segs[2..].join("\\");
        if segs.len() == 3 {
            let leaf = segs[2];
            if USER_PROFILE_HIVE_PREFIXES
                .iter()
                .any(|p| leaf == *p || leaf.starts_with(&format!("{p}.")))
            {
                return Err(ManualPolicyViolation::SystemCritical(
                    "Protected Windows user registry hive (NTUSER).".into(),
                ));
            }
        }
        if rel_in_profile.starts_with(r"appdata\local\microsoft\windows\usrclass.dat") {
            return Err(ManualPolicyViolation::SystemCritical(
                "Protected Windows user class registry hive (UsrClass.dat).".into(),
            ));
        }
        for &crit_appdata in USER_APPDATA_CRITICAL_SUBTREES {
            if is_same_or_descendant_path_key(&rel_in_profile, crit_appdata) {
                return Err(ManualPolicyViolation::SystemCritical(
                    "Protected Windows user security, credential, or shell store.".into(),
                ));
            }
        }
    }

    Ok(())
}

const NON_GAME_ANCESTOR_NAMES: &[&str] = &[
    "users",
    "appdata",
    "local",
    "locallow",
    "roaming",
    "temp",
    "tmp",
    "downloads",
    "documents",
    "desktop",
    "pictures",
    "videos",
    "music",
    "program files",
    "program files (x86)",
    "programdata",
    "windows",
];

const GENERIC_BINARY_SUBDIR_NAMES: &[&str] = &[
    "binaries", "win64", "win32", "x64", "x86", "bin", "shipping", "retail", "game",
];

fn extract_raw_segments_after_mount(file_path: &Path, mount_root: &Path) -> Option<Vec<String>> {
    let raw_file = file_path.to_string_lossy();
    let clean_file = raw_file
        .strip_prefix(r"\\?\")
        .unwrap_or(&raw_file)
        .replace('/', "\\");
    let raw_mount = mount_root.to_string_lossy();
    let clean_mount = raw_mount
        .strip_prefix(r"\\?\")
        .unwrap_or(&raw_mount)
        .replace('/', "\\");
    let mount_trimmed = clean_mount.trim_end_matches('\\');

    if clean_file.len() <= mount_trimmed.len() {
        return None;
    }
    if !clean_file[..mount_trimmed.len()].eq_ignore_ascii_case(mount_trimmed) {
        return None;
    }
    let rest = clean_file[mount_trimmed.len()..].trim_start_matches('\\');
    if rest.is_empty() {
        return None;
    }
    Some(
        rest.split('\\')
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
    )
}

fn detect_game_from_path_segments(raw_segs: &[String]) -> Option<String> {
    if raw_segs.len() < 2 {
        return None;
    }
    let dir_segs = &raw_segs[..raw_segs.len() - 1];
    let lower: Vec<String> = dir_segs.iter().map(|s| s.to_ascii_lowercase()).collect();

    // 1. Steam (`...\steamapps\common\<GameName>\...`, workshop, shadercache, compatdata)
    for idx in 0..lower.len() {
        if lower[idx] == "steamapps" && idx + 2 < lower.len() {
            match lower[idx + 1].as_str() {
                "common" => return Some(dir_segs[idx + 2].clone()),
                "shadercache" | "compatdata" => {
                    return Some(format!("Steam Game ({})", dir_segs[idx + 2]));
                }
                "workshop" if idx + 3 < lower.len() && lower[idx + 2] == "content" => {
                    return Some(format!("Steam Workshop ({})", dir_segs[idx + 3]));
                }
                _ => {}
            }
        }

        // 2. Epic Games (`...\Epic Games\<GameName>\...`)
        if lower[idx] == "epic games" && idx + 1 < lower.len() {
            let candidate = lower[idx + 1].as_str();
            if !matches!(
                candidate,
                "launcher" | "directxredist" | "epiconlineservices"
            ) {
                return Some(dir_segs[idx + 1].clone());
            }
        }

        // 3. Xbox / PC Game Pass (`...\XboxGames\<GameName>\...`, `...\ModifiableWindowsApps\<GameName>\...`)
        if matches!(lower[idx].as_str(), "xboxgames" | "modifiablewindowsapps")
            && idx + 1 < lower.len()
        {
            return Some(dir_segs[idx + 1].clone());
        }

        // 4. GOG (`...\GOG Galaxy\Games\<GameName>\...` or `...\GOG Games\<GameName>\...`)
        if lower[idx] == "gog games" && idx + 1 < lower.len() {
            return Some(dir_segs[idx + 1].clone());
        }
        if lower[idx] == "gog galaxy" && idx + 2 < lower.len() && lower[idx + 1] == "games" {
            return Some(dir_segs[idx + 2].clone());
        }

        // 5. EA App / Origin (`...\EA Games\<GameName>\...` or `...\Origin Games\<GameName>\...`)
        if matches!(lower[idx].as_str(), "ea games" | "origin games") && idx + 1 < lower.len() {
            return Some(dir_segs[idx + 1].clone());
        }

        // 6. Ubisoft Connect (`...\Ubisoft Game Launcher\games\<GameName>\...`)
        if lower[idx] == "ubisoft game launcher"
            && idx + 2 < lower.len()
            && lower[idx + 1] == "games"
        {
            return Some(dir_segs[idx + 2].clone());
        }

        // 7. Battle.net (`...\Battle.net\Games\<GameName>\...`)
        if lower[idx] == "battle.net" && idx + 2 < lower.len() && lower[idx + 1] == "games" {
            return Some(dir_segs[idx + 2].clone());
        }

        // 8. Riot Games (`...\Riot Games\<GameName>\...`)
        if lower[idx] == "riot games" && idx + 1 < lower.len() && lower[idx + 1] != "riot client" {
            return Some(dir_segs[idx + 1].clone());
        }

        // 9. Amazon Games (`...\Amazon Games\Library\<GameName>\...`)
        if lower[idx] == "amazon games" && idx + 2 < lower.len() && lower[idx + 1] == "library" {
            return Some(dir_segs[idx + 2].clone());
        }

        // 10. Rockstar Games (`...\Rockstar Games\<GameName>\...`)
        if lower[idx] == "rockstar games"
            && idx + 1 < lower.len()
            && !matches!(lower[idx + 1].as_str(), "launcher" | "social club")
        {
            return Some(dir_segs[idx + 1].clone());
        }

        // 11. itch.io (`...\itch\apps\<GameName>\...`)
        if lower[idx] == "itch" && idx + 2 < lower.len() && lower[idx + 1] == "apps" {
            return Some(dir_segs[idx + 2].clone());
        }
    }

    // 12. Top-level `<Drive>\Games\<GameName>\...`, `<Drive>\Installed Games\<GameName>\...`,
    //     or `<Drive>\Users\<User>\Games\<GameName>\...`
    if matches!(lower[0].as_str(), "games" | "installed games") && dir_segs.len() >= 2 {
        return Some(dir_segs[1].clone());
    }
    if lower.len() >= 4 && lower[0] == "users" && lower[2] == "games" {
        return Some(dir_segs[3].clone());
    }

    None
}

fn friendly_game_title_from_ancestor(ancestor: &Path, mount_root: &Path) -> String {
    let mount_key = normalize_win_path_key(mount_root);
    let mut cursor = Some(ancestor);
    while let Some(dir) = cursor {
        if normalize_win_path_key(dir) == mount_key {
            break;
        }
        if let Some(name) = dir.file_name().map(|n| n.to_string_lossy().into_owned()) {
            let low = name.to_ascii_lowercase();
            if !GENERIC_BINARY_SUBDIR_NAMES.contains(&low.as_str()) {
                return name;
            }
        }
        cursor = dir.parent();
    }
    ancestor
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Installed Game".to_string())
}

/// Checks whether `file_path` belongs to an installed PC game (via launcher library layouts or
/// per-game manifest / Unity / Unreal / Steamworks / EOS markers in ancestor folders).
pub fn detect_installed_game_for_path(
    file_path: &Path,
    mount_root: &Path,
    fs_ops: &dyn CleanupFsOps,
) -> Option<String> {
    if let Some(raw_segs) = extract_raw_segments_after_mount(file_path, mount_root) {
        if let Some(by_path) = detect_game_from_path_segments(&raw_segs) {
            return Some(by_path);
        }
    }

    let mount_key = normalize_win_path_key(mount_root);
    let mut ancestor_opt = file_path.parent();
    let mut depth = 0usize;

    while let Some(ancestor) = ancestor_opt {
        if depth >= 6 {
            break;
        }
        let anc_key = normalize_win_path_key(ancestor);
        if anc_key.is_empty() || anc_key == mount_key || !anc_key.starts_with(&mount_key) {
            break;
        }

        let dir_name = ancestor
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let dir_lower = dir_name.to_ascii_lowercase();
        if NON_GAME_ANCESTOR_NAMES.contains(&dir_lower.as_str()) {
            break;
        }

        // Unity `<Game>_Data` directory paired with `<Game>.exe` or `UnityPlayer.dll` in parent
        if let Some(stem) = dir_lower.strip_suffix("_data") {
            if !stem.is_empty() {
                if let Some(parent_root) = ancestor.parent() {
                    let orig_stem = &dir_name[..dir_name.len().saturating_sub(5)];
                    let unity_dll = parent_root.join("UnityPlayer.dll");
                    let game_exe = parent_root.join(format!("{orig_stem}.exe"));
                    if fs_ops
                        .probe_entry(&unity_dll, 4096, false)
                        .is_ok_and(|p| p.exists)
                        || fs_ops
                            .probe_entry(&game_exe, 4096, false)
                            .is_ok_and(|p| p.exists)
                    {
                        return Some(friendly_game_title_from_ancestor(parent_root, mount_root));
                    }
                }
            }
        }

        // Unreal Engine `<Project>\Content\Paks` directory next to `<GameRoot>\Engine`
        if dir_lower == "paks" {
            if let Some(content_dir) = ancestor.parent() {
                if content_dir
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("content"))
                {
                    if let Some(proj_dir) = content_dir.parent() {
                        if let Some(unreal_root) = proj_dir.parent() {
                            if normalize_win_path_key(unreal_root) != mount_key
                                && fs_ops
                                    .probe_entry(&unreal_root.join("Engine"), 4096, false)
                                    .is_ok_and(|p| p.exists && p.is_dir)
                            {
                                return Some(friendly_game_title_from_ancestor(
                                    unreal_root,
                                    mount_root,
                                ));
                            }
                        }
                    }
                }
            }
        }

        // Direct per-game launcher manifests & game engine runtime DLLs
        const GAME_ROOT_MARKERS: &[&str] = &[
            ".egstore",
            "MicrosoftGame.config",
            r"__Installer\installerdata.xml",
            "uplay_install.state",
            "uplay_install.manifest",
            ".build.info",
            ".itch",
            "UnityPlayer.dll",
            "Manifest_NonUFSFiles_Win64.txt",
            "Manifest_UFSFiles_Win64.txt",
            "steam_api64.dll",
            "steam_api.dll",
            "EOSSDK-Win64-Shipping.dll",
            "Galaxy64.dll",
        ];
        for marker in GAME_ROOT_MARKERS {
            if fs_ops
                .probe_entry(&ancestor.join(marker), 4096, false)
                .is_ok_and(|p| p.exists)
            {
                return Some(friendly_game_title_from_ancestor(ancestor, mount_root));
            }
        }

        // Check for GOG `goggame-<id>.info` manifest in this ancestor directory
        let mut found_gog_manifest = false;
        let _ = fs_ops.list_dir_entries(ancestor, &mut |entry| {
            if !entry.is_dir {
                let ename = entry.name.to_string_lossy().to_ascii_lowercase();
                if ename.starts_with("goggame-") && ename.ends_with(".info") {
                    found_gog_manifest = true;
                    return false;
                }
            }
            true
        });
        if found_gog_manifest {
            return Some(friendly_game_title_from_ancestor(ancestor, mount_root));
        }

        ancestor_opt = ancestor.parent();
        depth += 1;
    }

    None
}

#[derive(Debug, Clone)]
pub struct VerifiedManualTargetEntry {
    pub inspection: ManualDeleteTargetInspection,
    pub verified_identity: Option<ManualVerifiedIdentity>,
}

#[derive(Debug, Clone)]
pub struct ManualVerifiedIdentity {
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
    pub file_id: (u32, u64),
}

#[derive(Debug, Clone)]
pub struct StoredManualDeleteSession {
    pub session_id: String,
    pub volume_id: String,
    pub mount_root: PathBuf,
    pub entries: Vec<VerifiedManualTargetEntry>,
}

pub struct InspectManualBatchParams<'a> {
    pub session_id: String,
    pub volume_id: &'a str,
    pub drive_display_name: &'a str,
    pub mount_point: &'a str,
    pub mount_root: &'a Path,
    pub cluster_bytes: u64,
    pub raw_paths: &'a [String],
    pub fs_ops: &'a dyn CleanupFsOps,
    pub policy_ctx: ManualPolicyContext<'a>,
}

pub fn inspect_manual_delete_batch(
    params: InspectManualBatchParams<'_>,
) -> (ManualDeleteInspectionSummary, StoredManualDeleteSession) {
    let mut seen_keys: HashSet<String> = HashSet::new();
    let mut targets: Vec<ManualDeleteTargetInspection> = Vec::new();
    let mut entries: Vec<VerifiedManualTargetEntry> = Vec::new();
    let mut removable_count = 0usize;
    let mut blocked_count = 0usize;
    let mut total_estimated_bytes = 0u64;
    let mut affected_games_seen: HashSet<String> = HashSet::new();
    let mut affected_games: Vec<String> = Vec::new();

    for (idx, raw) in params.raw_paths.iter().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path_buf = PathBuf::from(trimmed);
        let norm_key = normalize_win_path_key(&path_buf);
        if norm_key.is_empty() || !seen_keys.insert(norm_key) {
            continue;
        }

        let target_id = format!("mtarget-{}", idx + 1);
        let display_path = path_buf.display().to_string();
        let file_name = path_buf
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| display_path.clone());

        let record_blocked = |reason: ManualDeleteBlockReason,
                              msg: String,
                              logical: u64,
                              alloc: u64,
                              game: Option<String>| {
            ManualDeleteTargetInspection {
                target_id: target_id.clone(),
                name: file_name.clone(),
                path: display_path.clone(),
                logical_bytes: logical,
                allocated_bytes: alloc,
                can_remove: false,
                is_currently_in_use: false,
                has_multiple_hardlinks: false,
                block_reason: Some(reason),
                block_message: Some(msg),
                installed_game: game,
            }
        };

        // 1. Check GRAVITY data & Windows system-critical policy first (before opening any file handle).
        if let Err(violation) = verify_manual_file_delete_policy(&path_buf, &params.policy_ctx) {
            let (reason, msg) = match violation {
                ManualPolicyViolation::GravityData(m) => (ManualDeleteBlockReason::GravityData, m),
                ManualPolicyViolation::SystemCritical(m) => {
                    (ManualDeleteBlockReason::SystemCritical, m)
                }
                ManualPolicyViolation::OutsideVolume(m) => {
                    (ManualDeleteBlockReason::OutsideVolume, m)
                }
            };
            let insp = record_blocked(reason, msg, 0, 0, None);
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        // 2. Verify no ancestor between `mount_root` and `path_buf` is a junction or symlink.
        if let Err(rep_err) = params
            .fs_ops
            .verify_no_reparse_ancestors(&path_buf, params.mount_root)
        {
            let (reason, msg) = match rep_err {
                CleanupFsError::ReparsePointDetected(p) => (
                    ManualDeleteBlockReason::ReparseOrSymlink,
                    format!("Path traverses a junction or symbolic link ('{p}')."),
                ),
                CleanupFsError::AccessDenied(m) => (ManualDeleteBlockReason::PermissionDenied, m),
                other => (ManualDeleteBlockReason::IoError, other.to_string()),
            };
            let insp = record_blocked(reason, msg, 0, 0, None);
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        // 3. Probe live file attributes, size, timestamps, NTFS `(volume_serial, file_index)` identity, and open-handle state.
        let probe = match params
            .fs_ops
            .probe_entry(&path_buf, params.cluster_bytes, true)
        {
            Ok(p) => p,
            Err(CleanupFsError::AccessDenied(m)) => {
                let insp = record_blocked(ManualDeleteBlockReason::PermissionDenied, m, 0, 0, None);
                blocked_count += 1;
                targets.push(insp.clone());
                entries.push(VerifiedManualTargetEntry {
                    inspection: insp,
                    verified_identity: None,
                });
                continue;
            }
            Err(CleanupFsError::ReparsePointDetected(m)) => {
                let insp = record_blocked(ManualDeleteBlockReason::ReparseOrSymlink, m, 0, 0, None);
                blocked_count += 1;
                targets.push(insp.clone());
                entries.push(VerifiedManualTargetEntry {
                    inspection: insp,
                    verified_identity: None,
                });
                continue;
            }
            Err(other) => {
                let insp = record_blocked(
                    ManualDeleteBlockReason::IoError,
                    other.to_string(),
                    0,
                    0,
                    None,
                );
                blocked_count += 1;
                targets.push(insp.clone());
                entries.push(VerifiedManualTargetEntry {
                    inspection: insp,
                    verified_identity: None,
                });
                continue;
            }
        };

        if !probe.exists {
            let insp = record_blocked(
                ManualDeleteBlockReason::NotFound,
                "File no longer exists on disk.".into(),
                0,
                0,
                None,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        if probe.is_dir {
            let insp = record_blocked(
                ManualDeleteBlockReason::DirectoryNotAllowed,
                "Folders cannot be permanently deleted from the file menu.".into(),
                0,
                0,
                None,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        if probe.is_name_surrogate_reparse || probe.is_reparse {
            let insp = record_blocked(
                ManualDeleteBlockReason::ReparseOrSymlink,
                "Symbolic links and reparse points are not deleted.".into(),
                probe.logical_bytes,
                probe.allocated_bytes,
                None,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        if probe.is_cloud_recall {
            let insp = record_blocked(
                ManualDeleteBlockReason::CloudPlaceholder,
                "Cloud placeholder file cannot be removed safely while unpinned.".into(),
                probe.logical_bytes,
                probe.allocated_bytes,
                None,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        if probe.is_system {
            let insp = record_blocked(
                ManualDeleteBlockReason::SystemCritical,
                "Protected Windows system-attribute file.".into(),
                probe.logical_bytes,
                probe.allocated_bytes,
                None,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        let installed_game =
            detect_installed_game_for_path(&path_buf, params.mount_root, params.fs_ops);

        // 4. Verify that the current Windows user account has OS permission to delete this file.
        if let Err(perm_err) = params.fs_ops.probe_delete_permission(&path_buf) {
            let (reason, msg) = match perm_err {
                CleanupFsError::AccessDenied(_) => (
                    ManualDeleteBlockReason::PermissionDenied,
                    if probe.is_readonly {
                        "File is marked read-only; current Windows permissions do not allow deleting it."
                            .to_string()
                    } else {
                        "Current Windows user does not have permission to delete this file."
                            .to_string()
                    },
                ),
                CleanupFsError::ProtectedOrUnsafe(m) => {
                    (ManualDeleteBlockReason::SystemCritical, m)
                }
                CleanupFsError::ReparsePointDetected(m) => {
                    (ManualDeleteBlockReason::ReparseOrSymlink, m)
                }
                CleanupFsError::NotFound => (
                    ManualDeleteBlockReason::NotFound,
                    "File no longer exists on disk.".into(),
                ),
                other => (ManualDeleteBlockReason::IoError, other.to_string()),
            };
            let insp = record_blocked(
                reason,
                msg,
                probe.logical_bytes,
                probe.allocated_bytes,
                installed_game,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        }

        let Some(verified_fid) = probe.file_id else {
            let insp = record_blocked(
                ManualDeleteBlockReason::UnverifiedIdentity,
                "Could not verify stable NTFS file identity.".into(),
                probe.logical_bytes,
                probe.allocated_bytes,
                installed_game,
            );
            blocked_count += 1;
            targets.push(insp.clone());
            entries.push(VerifiedManualTargetEntry {
                inspection: insp,
                verified_identity: None,
            });
            continue;
        };

        if let Some(ref game_title) = installed_game {
            let g_low = game_title.to_ascii_lowercase();
            if affected_games_seen.insert(g_low) {
                affected_games.push(game_title.clone());
            }
        }

        removable_count += 1;
        total_estimated_bytes = total_estimated_bytes.saturating_add(probe.allocated_bytes);

        let insp = ManualDeleteTargetInspection {
            target_id,
            name: file_name,
            path: display_path,
            logical_bytes: probe.logical_bytes,
            allocated_bytes: probe.allocated_bytes,
            can_remove: true,
            is_currently_in_use: probe.is_in_use,
            has_multiple_hardlinks: probe.hardlink_count > 1,
            block_reason: None,
            block_message: None,
            installed_game,
        };
        targets.push(insp.clone());
        entries.push(VerifiedManualTargetEntry {
            inspection: insp,
            verified_identity: Some(ManualVerifiedIdentity {
                logical_bytes: probe.logical_bytes,
                allocated_bytes: probe.allocated_bytes,
                modified_time_100ns: probe.modified_time_100ns,
                creation_time_100ns: probe.creation_time_100ns,
                file_id: verified_fid,
            }),
        });
    }

    let summary = ManualDeleteInspectionSummary {
        session_id: params.session_id.clone(),
        volume_id: params.volume_id.to_string(),
        drive_display_name: params.drive_display_name.to_string(),
        mount_point: params.mount_point.to_string(),
        targets,
        removable_count,
        blocked_count,
        total_estimated_bytes,
        has_installed_game_files: !affected_games.is_empty(),
        affected_games,
    };

    let stored = StoredManualDeleteSession {
        session_id: params.session_id,
        volume_id: params.volume_id.to_string(),
        mount_root: params.mount_root.to_path_buf(),
        entries,
    };

    (summary, stored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::WindowsCleanupFs;

    #[test]
    fn protects_system_critical_and_gravity_paths_while_allowing_arbitrary_user_files() {
        let mount = Path::new(r"C:\");
        let app_data = Path::new(r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective");
        let quar = Path::new(r"C:\CustomGravityVault");
        let def_quar =
            Path::new(r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\quarantine");
        let exe = Path::new(r"C:\Users\Alice\AppData\Local\GRAVITY\gravity.exe");
        let inst = Path::new(r"C:\Users\Alice\AppData\Local\GRAVITY");

        let ctx = ManualPolicyContext {
            mount_root: mount,
            app_local_data_dir: app_data,
            quarantine_root: quar,
            default_quarantine_root: def_quar,
            current_exe_path: Some(exe),
            gravity_install_dir: Some(inst),
        };

        // 1. GRAVITY's own data, vaults, and installed files must be protected
        for gravity_file in [
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\gravity.db",
            r"C:\Users\Alice\AppData\Local\com.gravity.storagedetective\logs\gravity.log",
            r"C:\CustomGravityVault\batch-1\slot-1\payload",
            r"C:\Users\Alice\AppData\Local\GRAVITY\gravity.exe",
            r"C:\Users\Alice\AppData\Local\GRAVITY\uninstall.exe",
        ] {
            assert!(matches!(
                verify_manual_file_delete_policy(Path::new(gravity_file), &ctx),
                Err(ManualPolicyViolation::GravityData(_))
            ));
        }

        // 2. System-critical OS, boot, paging, runtime, and user registry/security files must be protected
        for sys_file in [
            r"C:\Windows\System32\kernel32.dll",
            r"C:\Boot\BCD",
            r"C:\EFI\Microsoft\Boot\bootmgfw.efi",
            r"C:\Recovery\WindowsRE\winre.wim",
            r"C:\pagefile.sys",
            r"C:\hiberfil.sys",
            r"C:\bootmgr",
            r"C:\Program Files (x86)\Microsoft\EdgeWebView\Application\msedgewebview2.exe",
            r"C:\Program Files\Windows Defender\MpCmdRun.exe",
            r"C:\Users\Alice\NTUSER.DAT",
            r"C:\Users\Alice\NTUSER.DAT.LOG1",
            r"C:\Users\Alice\AppData\Local\Microsoft\Windows\UsrClass.dat",
            r"C:\Users\Alice\AppData\Roaming\Microsoft\Protect\S-1-5-21\masterkey",
            r"C:\Users\Alice\AppData\Local\Microsoft\Ngc\pin.dat",
        ] {
            assert!(
                matches!(
                    verify_manual_file_delete_policy(Path::new(sys_file), &ctx),
                    Err(ManualPolicyViolation::SystemCritical(_))
                ),
                "expected SystemCritical for '{sys_file}'"
            );
        }

        // 3. Arbitrary user files (any type, age, or folder, including game libraries) are allowed by policy
        for allowed_file in [
            r"C:\Users\Alice\Downloads\ubuntu-24.04.iso",
            r"C:\Users\Alice\Videos\recording_2026.mp4",
            r"C:\Users\Alice\Documents\old_draft.docx",
            r"C:\Projects\demo\target\debug\demo.exe",
            r"C:\Program Files (x86)\Steam\steamapps\common\Hades\Content\Packages\Game.pkg",
            r"C:\Games\StarRunner\data.pak",
            r"C:\root_notes.txt",
        ] {
            assert_eq!(
                verify_manual_file_delete_policy(Path::new(allowed_file), &ctx),
                Ok(()),
                "expected allowed for '{allowed_file}'"
            );
        }
    }

    #[test]
    fn detects_installed_games_across_launchers_and_engine_signatures_without_false_positives() {
        let temp = tempfile::tempdir().expect("tempdir");
        let mount = temp.path().join("GameDriveD");
        std::fs::create_dir_all(&mount).unwrap();
        let fs_ops = WindowsCleanupFs::new();

        // Launcher path layouts
        assert_eq!(
            detect_installed_game_for_path(
                &mount
                    .join(r"SteamLibrary\steamapps\common\Cyberpunk 2077\archive\pc\base.archive"),
                &mount,
                &fs_ops
            ),
            Some("Cyberpunk 2077".to_string())
        );
        assert_eq!(
            detect_installed_game_for_path(
                &mount.join(r"Program Files (x86)\Steam\steamapps\common\Hades\x64\Hades.exe"),
                &mount,
                &fs_ops
            ),
            Some("Hades".to_string())
        );
        assert_eq!(
            detect_installed_game_for_path(
                &mount.join(r"Epic Games\AlanWake2\data\pack01.rmdp"),
                &mount,
                &fs_ops
            ),
            Some("AlanWake2".to_string())
        );
        assert_eq!(
            detect_installed_game_for_path(
                &mount.join(r"XboxGames\Starfield\Content\Starfield.exe"),
                &mount,
                &fs_ops
            ),
            Some("Starfield".to_string())
        );
        assert_eq!(
            detect_installed_game_for_path(
                &mount.join(r"Games\SpaceOdyssey\levels\world01.pak"),
                &mount,
                &fs_ops
            ),
            Some("SpaceOdyssey".to_string())
        );

        // Custom folder with Unity engine signature (`UnityPlayer.dll` + `<Title>_Data`)
        let custom_unity = mount.join("CustomLibrary").join("HollowKnight");
        std::fs::create_dir_all(custom_unity.join("HollowKnight_Data")).unwrap();
        std::fs::write(custom_unity.join("UnityPlayer.dll"), b"MZ").unwrap();
        let unity_asset = custom_unity
            .join("HollowKnight_Data")
            .join("sharedassets0.assets");
        std::fs::write(&unity_asset, b"ASSET").unwrap();
        assert_eq!(
            detect_installed_game_for_path(&unity_asset, &mount, &fs_ops),
            Some("HollowKnight".to_string())
        );

        // Normal non-game files must return None
        let normal_download = mount.join(r"Users\Alice\Downloads\archive.zip");
        std::fs::create_dir_all(normal_download.parent().unwrap()).unwrap();
        std::fs::write(&normal_download, b"PK").unwrap();
        assert_eq!(
            detect_installed_game_for_path(&normal_download, &mount, &fs_ops),
            None
        );
        assert_eq!(
            detect_installed_game_for_path(
                &mount.join(r"Epic Games\Launcher\Portal\Binaries\Win64\EpicGamesLauncher.exe"),
                &mount,
                &fs_ops
            ),
            None
        );
    }
}
