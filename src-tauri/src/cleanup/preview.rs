#![forbid(unsafe_code)]

use std::cmp::Ordering as CmpOrdering;
use std::collections::BinaryHeap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use chrono::{DateTime, Duration, SecondsFormat, TimeZone, Utc};

use crate::cleanup::safety_policy::{
    evaluate_live_file_safety, validate_directory_or_target_for_cleanup_route,
    DirectoryPolicyPurpose, SafetyPolicyContext,
};
use crate::domain::cleanup::{
    CandidateFingerprint, CleanupCandidate, CleanupCategory, CleanupEntryKind, CleanupRuleId,
    CleanupSafetyLevel, CleanupScopeRoot, CleanupSkipReason, CleanupSkippedSample,
    MoveItemSkipReason, DEFAULT_TEMP_STALE_HOURS,
};
use crate::domain::platform::{
    is_same_or_descendant_key, normalize_path_key_for_os, path_keys_overlap, strip_root_path_key,
    HostOsFamily,
};
use crate::domain::scan::align_to_cluster_bytes;
use crate::platform::{
    CleanupChildEntry, CleanupFsError, CleanupFsOps, VerifiedMoveEntryKind, VerifiedMoveTarget,
};

const WINDOWS_EPOCH_UNIX_DIFF_SECS: u64 = 11_644_473_600;
pub const MAX_CANDIDATES_PER_PREVIEW: usize = 2_000;
const MAX_TEMP_SUBDIR_DEPTH: usize = 6;
const MAX_SCOPE_SEARCH_DEPTH: usize = 6;
const MAX_SKIPPED_SAMPLES: usize = 25;
const MAX_ELIGIBLE_ROOTS_SUMMARY: usize = 32;

/// Canonical largest-first ordering for cleanup candidates:
/// 1. Largest `allocated_bytes` first
/// 2. Largest `logical_bytes` first
/// 3. Lexicographically smallest `path` first (deterministic tie-breaker)
pub fn compare_candidates_largest_first(a: &CleanupCandidate, b: &CleanupCandidate) -> CmpOrdering {
    b.allocated_bytes
        .cmp(&a.allocated_bytes)
        .then_with(|| b.logical_bytes.cmp(&a.logical_bytes))
        .then_with(|| a.path.cmp(&b.path))
}

#[derive(Debug)]
struct MinHeapCandidate(VerifiedPreviewCandidate);

impl PartialEq for MinHeapCandidate {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == CmpOrdering::Equal
    }
}

impl Eq for MinHeapCandidate {}

impl PartialOrd for MinHeapCandidate {
    fn partial_cmp(&self, other: &Self) -> Option<CmpOrdering> {
        Some(self.cmp(other))
    }
}

impl Ord for MinHeapCandidate {
    fn cmp(&self, other: &Self) -> CmpOrdering {
        // `BinaryHeap` pops/peeks the `Ord::max` item. Since `compare_candidates_largest_first(a, b)`
        // returns `Greater` when `a` ranks AFTER `b` (i.e. `a` is smaller/worse than `b`),
        // `heap.peek()` is always the smallest/worst candidate currently retained.
        compare_candidates_largest_first(&self.0.candidate, &other.0.candidate)
    }
}

/// Strictly bounded Top-K (`K <= MAX_CANDIDATES_PER_PREVIEW`) min-heap retaining only the largest
/// `cap` verified candidates across an arbitrarily large cleanup scan without growing past `cap` items.
struct BoundedTopCandidates {
    cap: usize,
    heap: BinaryHeap<MinHeapCandidate>,
    total_seen: u64,
}

impl BoundedTopCandidates {
    fn new(cap: usize) -> Self {
        let effective_cap = cap.max(1);
        Self {
            cap: effective_cap,
            heap: BinaryHeap::with_capacity(effective_cap),
            total_seen: 0,
        }
    }

    fn insert(&mut self, item: VerifiedPreviewCandidate) {
        self.total_seen = self.total_seen.saturating_add(1);
        if self.heap.len() < self.cap {
            self.heap.push(MinHeapCandidate(item));
            return;
        }
        let should_replace = self.heap.peek().is_some_and(|worst| {
            compare_candidates_largest_first(&item.candidate, &worst.0.candidate)
                == CmpOrdering::Less
        });
        if should_replace {
            let _ = self.heap.pop();
            self.heap.push(MinHeapCandidate(item));
        }
    }

    fn total_seen(&self) -> u64 {
        self.total_seen
    }

    fn into_sorted_vec(self) -> Vec<VerifiedPreviewCandidate> {
        let mut items: Vec<VerifiedPreviewCandidate> =
            self.heap.into_iter().map(|entry| entry.0).collect();
        items.sort_by(|a, b| compare_candidates_largest_first(&a.candidate, &b.candidate));
        items
    }
}

#[derive(Debug, Clone)]
pub struct VerifiedPreviewCandidate {
    pub candidate: CleanupCandidate,
    pub mount_root: PathBuf,
    pub cluster_bytes: u64,
    pub fingerprint: CandidateFingerprint,
}

#[derive(Debug, Default)]
pub struct ScopeScanStats {
    pub candidates: Vec<VerifiedPreviewCandidate>,
    pub skipped_reparse_count: u64,
    pub skipped_access_denied_count: u64,
    pub skipped_in_use_or_cloud_count: u64,
    pub skipped_hardlink_count: u64,
    pub skipped_protected_count: u64,
    pub skipped_samples: Vec<CleanupSkippedSample>,
    pub was_cancelled: bool,
}

impl ScopeScanStats {
    fn push_sample(&mut self, path: &Path, reason: CleanupSkipReason, detail: impl Into<String>) {
        if self.skipped_samples.len() < MAX_SKIPPED_SAMPLES {
            self.skipped_samples.push(CleanupSkippedSample {
                path: path.display().to_string(),
                reason,
                detail: detail.into(),
            });
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct SubtreeMetrics {
    files_count: u64,
    dirs_count: u64,
    total_logical_bytes: u64,
    total_allocated_bytes: u64,
    max_modified_time_100ns: u64,
}

enum SubtreeVerdict {
    Clean(SubtreeMetrics),
    ExcludedReparse,
    ExcludedAccessDenied,
    ExcludedCloudOrSystemOrLocked,
    Cancelled,
}

pub fn filetime_100ns_to_utc(ticks_100ns: u64) -> Option<DateTime<Utc>> {
    if ticks_100ns == 0 {
        return None;
    }
    let total_secs = ticks_100ns / 10_000_000;
    if total_secs < WINDOWS_EPOCH_UNIX_DIFF_SECS {
        return None;
    }
    let unix_secs = i64::try_from(total_secs - WINDOWS_EPOCH_UNIX_DIFF_SECS).ok()?;
    let nanos = u32::try_from((ticks_100ns % 10_000_000) * 100).unwrap_or(0);
    Utc.timestamp_opt(unix_secs, nanos).single()
}

/// Verifies that a file is genuinely non-recent (`>= min_age_secs` old) by checking BOTH its last
/// modification timestamp AND (when reported by the filesystem) its creation timestamp, rejecting
/// missing, zero, or future timestamps so newly extracted archive files with old `mtime`s are
/// never misclassified as old. Returns `(last_modified_age_secs, last_modified_rfc3339)`.
pub(crate) fn verified_stale_modified_age_secs(
    now_utc: DateTime<Utc>,
    modified_100ns: u64,
    creation_100ns: u64,
    min_age_secs: u64,
) -> Option<(u64, String)> {
    let future_guard = now_utc + Duration::minutes(5);
    let mod_dt = filetime_100ns_to_utc(modified_100ns)?;
    if mod_dt > future_guard {
        return None;
    }
    let mod_age = now_utc.signed_duration_since(mod_dt).num_seconds().max(0) as u64;
    if mod_age < min_age_secs {
        return None;
    }

    if creation_100ns > 0 {
        let crt_dt = filetime_100ns_to_utc(creation_100ns)?;
        if crt_dt > future_guard {
            return None;
        }
        let crt_age = now_utc.signed_duration_since(crt_dt).num_seconds().max(0) as u64;
        if crt_age < min_age_secs {
            return None;
        }
    }

    Some((mod_age, mod_dt.to_rfc3339_opts(SecondsFormat::Millis, true)))
}

pub fn format_last_modified_days_ago(modified_age_secs: u64) -> String {
    let days = (modified_age_secs / 86_400).max(1);
    if days == 1 {
        "last modified 1 day ago".to_string()
    } else {
        format!("last modified {days} days ago")
    }
}

/// Known, documented Windows and application temporary location categories.
/// Every cleanup rule requires BOTH a specific `TempLocationKind` AND a documented filename format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TempLocationKind {
    /// `<current_user>\AppData\Local\Temp` or active `%TEMP%` on the selected drive.
    WindowsUserTemp,
    /// Standard top-level `<drive>\Temp` or `<drive>\Tmp` scratch directory.
    DriveTempFolder,
    /// `<current_user>\AppData\Local\SquirrelTemp` (Squirrel.Windows desktop updater staging dir).
    SquirrelUpdaterTemp,
    /// `<current_user>\AppData\Local\Packages\<PackageFamilyName>\TempState` or `AC\Temp`.
    PackagedAppTempState,
    /// `<current_user>\AppData\Local\<App>\Temp` (`Tmp`), `<drive>\SteamLibrary\steamapps\temp`,
    /// or an explicit `Temp`/`Tmp` folder inside a user-configured Cleanup scope.
    ApplicationTempFolder,
    /// POSIX `/tmp`, `/private/tmp`, `/var/tmp`, `/private/var/tmp`, `$TMPDIR`, or `~/.cache/tmp`.
    PosixSystemOrUserTemp,
}

const KNOWN_TEMP_DIR_NAMES: &[&str] = &["temp", "tmp", "tempstate", "squirreltemp"];

const EXCLUDED_CRASH_DUMP_DIR_NAMES: &[&str] = &[
    "crashdumps",
    "crashdump",
    "crash_dumps",
    "crashes",
    "minidump",
    "minidumps",
    "dumps",
    "wer",
    "livekernelreports",
    "elevateddiagnostics",
];

const EXCLUDED_BACKUP_DIR_NAMES: &[&str] = &[
    "backup",
    "backups",
    "bak",
    "autorecover",
    "autosave",
    "recovery",
    "restore",
    "restorepoints",
];

const SKIP_APPDATA_SUBTREES: &[&str] = &[
    "windows",
    "credentials",
    "vault",
    "protect",
    "crypto",
    "ngc",
    "identitycache",
    "oneauth",
    "tokenbroker",
    "connecteddevicesplatform",
    "comms",
    "publishers",
    "virtualstore",
    "application data",
    "history",
    "temporary internet files",
    "user data",
    "profiles",
    "cache",
    "code cache",
    "gpucache",
    "local storage",
    "indexeddb",
    "databases",
    "localstate",
    "roamingstate",
    "settings",
    "systemappdata",
    "localcache",
    "wsl",
    "node_modules",
];

fn is_known_temp_dir_name(dir_name_lower: &str) -> bool {
    KNOWN_TEMP_DIR_NAMES.contains(&dir_name_lower)
}

fn classify_excluded_backup_or_crash_dir(dir_name_lower: &str) -> Option<&'static str> {
    if EXCLUDED_CRASH_DUMP_DIR_NAMES.contains(&dir_name_lower)
        || dir_name_lower.contains("crashdump")
        || dir_name_lower.contains("minidump")
    {
        return Some("Excluded crash dump directory.");
    }
    if EXCLUDED_BACKUP_DIR_NAMES.contains(&dir_name_lower)
        || dir_name_lower.contains("backup")
        || dir_name_lower.contains("autorecover")
        || dir_name_lower.contains("autosave")
    {
        return Some("Excluded backup or recovery directory.");
    }
    None
}

#[derive(Debug, PartialEq, Eq)]
pub enum HighConfidenceTempVerdict {
    Eligible {
        rule_id: CleanupRuleId,
        short_reason: String,
    },
    ExcludedBackupOrCrashDump(&'static str),
    ExcludedUnrecognizedOrUncertain,
}

const BACKUP_EXTENSION_SEGMENTS: &[&str] = &[
    "bak",
    "backup",
    "backups",
    "bkp",
    "orig",
    "old",
    "wbk",
    "xlk",
    "asd",
    "save",
    "autosave",
    "autorecover",
    "recovery",
    "restore",
    "swp",
    "swo",
    "swn",
    "chk",
    "sav",
];

const BACKUP_WORD_TOKENS: &[&str] = &[
    "bak",
    "backup",
    "backups",
    "bkp",
    "orig",
    "wbk",
    "xlk",
    "asd",
    "autosave",
    "autorecover",
    "recovery",
    "restore",
    "restorepoint",
    "swp",
    "swo",
    "swn",
];

const CRASH_EXTENSION_SEGMENTS: &[&str] = &[
    "dmp",
    "mdmp",
    "hdmp",
    "kdmp",
    "core",
    "cvr",
    "wer",
    "crash",
    "crashdump",
    "crashdumps",
    "minidump",
    "minidumps",
    "dump",
    "dumps",
];

const CRASH_WORD_TOKENS: &[&str] = &[
    "dmp",
    "mdmp",
    "hdmp",
    "kdmp",
    "cvr",
    "wer",
    "werfault",
    "crash",
    "crashes",
    "crashdump",
    "crashdumps",
    "minidump",
    "minidumps",
    "dump",
    "dumps",
    "heapdump",
];

const LOCK_OR_PARTIAL_TOKENS: &[&str] = &[
    "lock",
    "lck",
    "lockfile",
    "pid",
    "sock",
    "wal",
    "shm",
    "journal",
    "part",
    "partial",
    "crdownload",
    "download",
];

fn is_canonical_guid_hex(raw_stem: &str) -> bool {
    let trimmed = raw_stem
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or(raw_stem);
    if trimmed.len() != 36 {
        return false;
    }
    let parts: Vec<&str> = trimmed.split('-').collect();
    if parts.len() != 5 {
        return false;
    }
    let expected_lens = [8usize, 4, 4, 4, 12];
    parts
        .iter()
        .zip(expected_lens.iter())
        .all(|(seg, &len)| seg.len() == len && seg.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Evaluates a file strictly against GRAVITY's 6 documented `(name + location)` rules for
/// disposable temporary files, with ZERO generic `.tmp` or `.temp` fallback:
///
/// 1. **`WindowsInstallerTemp`** (`WindowsUserTemp` | `DriveTempFolder`):
///    `MSI<4..12 hex>.tmp` or `Cab<4..12 hex>.tmp` (Microsoft Windows Installer / Cabinet scratch).
/// 2. **`Win32TempFileName`** (`WindowsUserTemp` | `DriveTempFolder` | `PackagedAppTempState` | `ApplicationTempFolder`):
///    `tmp<3..8 hex>.tmp` (Win32 `GetTempFileNameW` / `.NET Path.GetTempFileName`) or `rad<5 hex>.tmp` (Windows Scripting `GetTempName`).
/// 3. **`WindowsOleScratchTemp`** (`WindowsUserTemp` | `DriveTempFolder` | `PackagedAppTempState` | `ApplicationTempFolder`):
///    `~DF<4..20 hex>.tmp` (Windows COM / OLE Structured Storage `StgCreateDocfile` scratch file).
/// 4. **`InstallerUnpackTemp`** (`WindowsUserTemp` | `DriveTempFolder`):
///    `ns<2..6 hex>.tmp` / `ns<letter><2..5 hex with digit>.tmp` (NSIS installer unpack) or `is-<5..12 alnum with digit>.tmp` (Inno Setup unpack).
/// 5. **`SquirrelUpdaterTemp`** (`SquirrelUpdaterTemp` = `AppData\Local\SquirrelTemp` ONLY):
///    `temp<1..8 alnum>.tmp` (Squirrel.Windows desktop app updater staging file).
/// 6. **`GuidScratchTemp`** (`WindowsUserTemp` | `DriveTempFolder` | `PackagedAppTempState` | `ApplicationTempFolder`):
///    `<8-4-4-4-12 hex GUID>.tmp` or `{<8-4-4-4-12 hex GUID>}.tmp` (WinRT / UWP / .NET GUID scratch file).
///
/// All other files — including unrecognized `.tmp` and `.temp` files — return
/// `ExcludedUnrecognizedOrUncertain` (or `ExcludedBackupOrCrashDump`) and are left out of the list.
pub fn classify_documented_disposable_temp_file(
    file_name: &str,
    loc_kind: TempLocationKind,
    temp_location_label: &str,
    modified_age_secs: u64,
) -> HighConfidenceTempVerdict {
    let trimmed_orig = file_name.trim();
    let lower = trimmed_orig.to_ascii_lowercase();
    if lower.is_empty() {
        return HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain;
    }

    let is_chromium_posix_scratch = loc_kind == TempLocationKind::PosixSystemOrUserTemp
        && trimmed_orig
            .strip_prefix(".org.chromium.Chromium.")
            .is_some_and(|tail| {
                (6..=16).contains(&tail.len()) && tail.chars().all(|c| c.is_ascii_alphanumeric())
            });

    // 1. Office / LibreOffice owner-lock files and hidden dot-files are never suggested
    //    (except narrowly documented `.org.chromium.Chromium.<alnum>` scratch files in POSIX temp).
    if lower.starts_with("~$")
        || lower.starts_with(".~")
        || (lower.starts_with('.') && !is_chromium_posix_scratch)
    {
        return HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain;
    }

    // 2. Explicit backup/recovery and crash-dump exclusion checks (reported transparently in skip stats).
    if lower.ends_with('~') {
        return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(
            "Excluded backup or editor recovery file.",
        );
    }

    let dot_parts: Vec<&str> = lower.split('.').collect();
    if dot_parts.len() > 1 {
        for &seg in &dot_parts[1..] {
            if CRASH_EXTENSION_SEGMENTS.contains(&seg) {
                return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(
                    "Excluded crash dump file.",
                );
            }
            if BACKUP_EXTENSION_SEGMENTS.contains(&seg) {
                return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(
                    "Excluded backup or recovery file.",
                );
            }
        }
    }

    for token in lower.split(['.', '_', '-', ' ']) {
        if token.is_empty() {
            continue;
        }
        if CRASH_WORD_TOKENS.contains(&token) {
            return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(
                "Excluded crash dump file.",
            );
        }
        if BACKUP_WORD_TOKENS.contains(&token) {
            return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(
                "Excluded backup or recovery file.",
            );
        }
        if LOCK_OR_PARTIAL_TOKENS.contains(&token) {
            return HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain;
        }
    }

    if lower.contains("backup") || lower.contains("autorecover") || lower.contains("autosave") {
        return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(
            "Excluded backup or recovery file.",
        );
    }
    if lower.contains("crash") || lower.contains("minidump") || lower.contains("werfault") {
        return HighConfidenceTempVerdict::ExcludedBackupOrCrashDump("Excluded crash dump file.");
    }

    let mod_phrase = format_last_modified_days_ago(modified_age_secs);

    // POSIX temporary-file rules (`PosixSystemOrUserTemp` ONLY — read-only inspection on Linux/macOS):
    if loc_kind == TempLocationKind::PosixSystemOrUserTemp {
        if is_chromium_posix_scratch {
            return HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::PosixBrowserScratchTemp,
                short_reason: format!(
                    "Chromium temporary scratch file (.org.chromium.Chromium.*) in {temp_location_label} · {mod_phrase}"
                ),
            };
        }
        if let Some(digits) = lower.strip_prefix("mozilla-temp-") {
            if (3..=16).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::PosixBrowserScratchTemp,
                    short_reason: format!(
                        "Mozilla temporary scratch file (mozilla-temp-*) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
        if let Some(token) = trimmed_orig.strip_prefix("tmp.") {
            let has_entropy = token.chars().any(|c| c.is_ascii_digit())
                || (token.chars().any(|c| c.is_ascii_uppercase())
                    && token.chars().any(|c| c.is_ascii_lowercase()));
            if (6..=16).contains(&token.len())
                && token.chars().all(|c| c.is_ascii_alphanumeric())
                && has_entropy
            {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::PosixMktempFile,
                    short_reason: format!(
                        "POSIX mktemp scratch file (tmp.*) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
        if let Some(stem_lower) = lower.strip_suffix(".tmp") {
            if !stem_lower.is_empty()
                && !stem_lower.contains('.')
                && is_canonical_guid_hex(stem_lower)
            {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::GuidScratchTemp,
                    short_reason: format!(
                        "GUID scratch temp file in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
        return HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain;
    }

    // 3. Every documented Windows/runtime rule below uses a single `.tmp` suffix with no inner dots.
    //    There is NO generic `.tmp` or `.temp` fallback.
    let Some(stem_lower) = lower.strip_suffix(".tmp") else {
        return HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain;
    };
    if stem_lower.is_empty() || stem_lower.contains('.') {
        return HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain;
    }

    // Rule 1: Microsoft Windows Installer (`MSI<hex>.tmp`) & Cabinet (`Cab<hex>.tmp`)
    if matches!(
        loc_kind,
        TempLocationKind::WindowsUserTemp | TempLocationKind::DriveTempFolder
    ) {
        if let Some(hex) = stem_lower.strip_prefix("msi") {
            if (4..=12).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::WindowsInstallerTemp,
                    short_reason: format!(
                        "Windows Installer temp file (MSI*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
        if let Some(hex) = stem_lower.strip_prefix("cab") {
            if (4..=12).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::WindowsInstallerTemp,
                    short_reason: format!(
                        "Windows Cabinet temp file (Cab*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
    }

    // Rule 2: Win32 `GetTempFileNameW` / `.NET Path.GetTempFileName` (`tmp<hex>.tmp`) & Scripting `rad<hex>.tmp`
    if matches!(
        loc_kind,
        TempLocationKind::WindowsUserTemp
            | TempLocationKind::DriveTempFolder
            | TempLocationKind::PackagedAppTempState
            | TempLocationKind::ApplicationTempFolder
    ) {
        if let Some(hex) = stem_lower.strip_prefix("tmp") {
            if (3..=8).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::Win32TempFileName,
                    short_reason: format!(
                        "Win32 GetTempFileName file (tmp*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
        if let Some(hex) = stem_lower.strip_prefix("rad") {
            if hex.len() == 5 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::Win32TempFileName,
                    short_reason: format!(
                        "Windows Scripting temp file (rad*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
    }

    // Rule 3: Windows COM / OLE Structured Storage scratch file (`~DF<hex>.TMP`)
    if matches!(
        loc_kind,
        TempLocationKind::WindowsUserTemp
            | TempLocationKind::DriveTempFolder
            | TempLocationKind::PackagedAppTempState
            | TempLocationKind::ApplicationTempFolder
    ) {
        if let Some(hex) = stem_lower.strip_prefix("~df") {
            if (4..=20).contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::WindowsOleScratchTemp,
                    short_reason: format!(
                        "Windows OLE scratch file (~DF*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
    }

    // Rule 4: NSIS (`ns<hex>.tmp`) and Inno Setup (`is-<id>.tmp`) installer unpack temp files
    if matches!(
        loc_kind,
        TempLocationKind::WindowsUserTemp | TempLocationKind::DriveTempFolder
    ) {
        if let Some(tail) = stem_lower.strip_prefix("ns") {
            let pure_hex = (2..=6).contains(&tail.len())
                && tail.chars().all(|c| c.is_ascii_hexdigit())
                && tail.chars().any(|c| c.is_ascii_digit());
            let letter_plus_hex = (3..=6).contains(&tail.len())
                && tail.as_bytes()[0].is_ascii_alphabetic()
                && tail[1..].chars().all(|c| c.is_ascii_hexdigit())
                && tail[1..].chars().any(|c| c.is_ascii_digit());
            if pure_hex || letter_plus_hex {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::InstallerUnpackTemp,
                    short_reason: format!(
                        "NSIS installer temp file (ns*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
        if let Some(code) = stem_lower.strip_prefix("is-") {
            if (5..=12).contains(&code.len())
                && code.chars().all(|c| c.is_ascii_alphanumeric())
                && code.chars().any(|c| c.is_ascii_digit())
            {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::InstallerUnpackTemp,
                    short_reason: format!(
                        "Inno Setup temp file (is-*.tmp) in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
    }

    // Rule 5: Squirrel.Windows updater staging temp file (`AppData\Local\SquirrelTemp\temp<id>.tmp`)
    if loc_kind == TempLocationKind::SquirrelUpdaterTemp {
        if let Some(id) = stem_lower.strip_prefix("temp") {
            if !id.is_empty() && id.len() <= 8 && id.chars().all(|c| c.is_ascii_alphanumeric()) {
                return HighConfidenceTempVerdict::Eligible {
                    rule_id: CleanupRuleId::SquirrelUpdaterTemp,
                    short_reason: format!(
                        "Squirrel updater temp file in {temp_location_label} · {mod_phrase}"
                    ),
                };
            }
        }
    }

    // Rule 6: Canonical RFC-4122 GUID temporary scratch file (`<8-4-4-4-12 hex>.tmp`)
    if matches!(
        loc_kind,
        TempLocationKind::WindowsUserTemp
            | TempLocationKind::DriveTempFolder
            | TempLocationKind::PackagedAppTempState
            | TempLocationKind::ApplicationTempFolder
    ) && is_canonical_guid_hex(stem_lower)
    {
        return HighConfidenceTempVerdict::Eligible {
            rule_id: CleanupRuleId::GuidScratchTemp,
            short_reason: format!("GUID scratch temp file in {temp_location_label} · {mod_phrase}"),
        };
    }

    // Unrecognized file: leave out of Cleanup candidates (no generic `.tmp`/`.temp` fallback).
    HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain
}

fn measure_plain_directory_subtree(
    fs_ops: &dyn CleanupFsOps,
    dir_path: &Path,
    root_mtime_100ns: u64,
    cluster_bytes: u64,
    check_exclusive_locks: bool,
    cancel: &AtomicBool,
) -> SubtreeVerdict {
    let mut stack: Vec<PathBuf> = vec![dir_path.to_path_buf()];
    let mut metrics = SubtreeMetrics {
        files_count: 0,
        dirs_count: 0,
        total_logical_bytes: 0,
        total_allocated_bytes: 0,
        max_modified_time_100ns: root_mtime_100ns,
    };

    while let Some(cur_dir) = stack.pop() {
        if cancel.load(Ordering::Relaxed) {
            return SubtreeVerdict::Cancelled;
        }

        let mut entries: Vec<CleanupChildEntry> = Vec::new();
        match fs_ops.list_dir_entries(&cur_dir, &mut |entry| {
            entries.push(entry);
            !cancel.load(Ordering::Relaxed)
        }) {
            Ok(()) => {}
            Err(CleanupFsError::AccessDenied(_)) => return SubtreeVerdict::ExcludedAccessDenied,
            Err(CleanupFsError::ReparsePointDetected(_)) => return SubtreeVerdict::ExcludedReparse,
            Err(_) => return SubtreeVerdict::ExcludedCloudOrSystemOrLocked,
        }

        for entry in entries {
            if cancel.load(Ordering::Relaxed) {
                return SubtreeVerdict::Cancelled;
            }
            if entry.is_name_surrogate_reparse {
                return SubtreeVerdict::ExcludedReparse;
            }
            if entry.is_cloud_recall || entry.is_system {
                return SubtreeVerdict::ExcludedCloudOrSystemOrLocked;
            }
            if entry.modified_time_100ns > metrics.max_modified_time_100ns {
                metrics.max_modified_time_100ns = entry.modified_time_100ns;
            }

            let child_path = cur_dir.join(&entry.name);
            if entry.is_dir {
                let child_lower = entry.name.to_string_lossy().to_ascii_lowercase();
                if child_lower == ".gravity-quarantine" {
                    return SubtreeVerdict::ExcludedCloudOrSystemOrLocked;
                }
                metrics.dirs_count += 1;
                stack.push(child_path);
            } else {
                if check_exclusive_locks {
                    match fs_ops.probe_entry(&child_path, cluster_bytes, true) {
                        Ok(p) if !p.exists || p.is_in_use => {
                            return SubtreeVerdict::ExcludedCloudOrSystemOrLocked;
                        }
                        Err(_) => return SubtreeVerdict::ExcludedCloudOrSystemOrLocked,
                        Ok(_) => {}
                    }
                }
                metrics.files_count += 1;
                metrics.total_logical_bytes = metrics
                    .total_logical_bytes
                    .saturating_add(entry.logical_bytes);
                let alloc = if entry.needs_compressed_size_probe {
                    fs_ops
                        .query_compressed_file_bytes(&child_path)
                        .unwrap_or_else(|| {
                            align_to_cluster_bytes(entry.logical_bytes, cluster_bytes)
                        })
                } else {
                    align_to_cluster_bytes(entry.logical_bytes, cluster_bytes)
                };
                metrics.total_allocated_bytes = metrics.total_allocated_bytes.saturating_add(alloc);
            }
        }
    }

    SubtreeVerdict::Clean(metrics)
}

pub(crate) fn classify_known_temp_directory_on_mount_for_os(
    dir_path: &Path,
    mount_root: &Path,
    system_temp_dir: Option<&Path>,
    current_user_profile: Option<&Path>,
    os_family: HostOsFamily,
) -> Option<TempLocationKind> {
    let key = normalize_path_key_for_os(dir_path, os_family);
    let mount_key = normalize_path_key_for_os(mount_root, os_family);
    if key.is_empty() || mount_key.is_empty() {
        return None;
    }

    if os_family.is_unix() {
        if !is_same_or_descendant_key(&key, &mount_key) || key == mount_key {
            return None;
        }
        if let Some(sys_tmp) = system_temp_dir {
            let tk = normalize_path_key_for_os(sys_tmp, os_family);
            if !tk.is_empty()
                && tk != mount_key
                && is_same_or_descendant_key(&tk, &mount_key)
                && is_same_or_descendant_key(&key, &tk)
            {
                return Some(TempLocationKind::PosixSystemOrUserTemp);
            }
        }
        if let Some(prof) = current_user_profile {
            let cache_tmp = prof.join(".cache").join("tmp");
            let ctk = normalize_path_key_for_os(&cache_tmp, os_family);
            if !ctk.is_empty()
                && is_same_or_descendant_key(&ctk, &mount_key)
                && is_same_or_descendant_key(&key, &ctk)
            {
                return Some(TempLocationKind::PosixSystemOrUserTemp);
            }
        }
        let rel = strip_root_path_key(&key, &mount_key)?;
        if mount_key == "/" {
            for posix_tmp_root in ["tmp", "private/tmp", "var/tmp", "private/var/tmp"] {
                if rel == posix_tmp_root || rel.starts_with(&format!("{posix_tmp_root}/")) {
                    return Some(TempLocationKind::PosixSystemOrUserTemp);
                }
            }
        } else {
            let first = rel.split('/').find(|s| !s.is_empty());
            if matches!(first, Some("tmp" | "Temp" | "temp")) {
                return Some(TempLocationKind::PosixSystemOrUserTemp);
            }
        }
        return None;
    }

    if let Some(sys_tmp) = system_temp_dir {
        let tk = normalize_path_key_for_os(sys_tmp, os_family);
        if !tk.is_empty()
            && tk != mount_key
            && is_same_or_descendant_key(&tk, &mount_key)
            && is_same_or_descendant_key(&key, &tk)
        {
            return Some(TempLocationKind::WindowsUserTemp);
        }
    }

    let rel_after_mount = strip_root_path_key(&key, &mount_key)?;
    let segs: Vec<&str> = rel_after_mount
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    if segs.is_empty() {
        return None;
    }

    if rel_after_mount.contains(r"\appdata\local\temp") || rel_after_mount == r"appdata\local\temp"
    {
        return Some(TempLocationKind::WindowsUserTemp);
    }
    if segs.contains(&"squirreltemp") {
        return Some(TempLocationKind::SquirrelUpdaterTemp);
    }
    if segs.contains(&"tempstate")
        || (segs.contains(&"packages")
            && segs
                .windows(2)
                .any(|w| w[0] == "ac" && matches!(w[1], "temp" | "tmp")))
    {
        return Some(TempLocationKind::PackagedAppTempState);
    }
    if matches!(segs.first().copied(), Some("temp" | "tmp")) {
        return Some(TempLocationKind::DriveTempFolder);
    }
    if segs.iter().copied().any(is_known_temp_dir_name) {
        return Some(TempLocationKind::ApplicationTempFolder);
    }
    None
}

fn format_scope_temp_label(
    scope_label: &str,
    scope_path: &Path,
    loc_kind: TempLocationKind,
) -> String {
    match loc_kind {
        TempLocationKind::WindowsUserTemp => "Windows User Temp".to_string(),
        TempLocationKind::SquirrelUpdaterTemp => "SquirrelTemp".to_string(),
        TempLocationKind::DriveTempFolder | TempLocationKind::PosixSystemOrUserTemp => {
            scope_path.display().to_string()
        }
        TempLocationKind::PackagedAppTempState => {
            let lower = scope_label.to_ascii_lowercase();
            if lower.ends_with("tempstate") || lower.ends_with("temp") {
                scope_label.to_string()
            } else {
                format!("{scope_label} TempState")
            }
        }
        TempLocationKind::ApplicationTempFolder => {
            let lower = scope_label.to_ascii_lowercase();
            if lower.ends_with("temp") || lower.ends_with("tmp") {
                scope_label.to_string()
            } else {
                format!("{scope_label} Temp")
            }
        }
    }
}

pub struct ScopePreviewParams<'a> {
    pub fs_ops: &'a dyn CleanupFsOps,
    pub scope: &'a CleanupScopeRoot,
    pub mount_root: &'a Path,
    pub cluster_bytes: u64,
    pub app_local_data_dir: &'a Path,
    pub quarantine_root: &'a Path,
    pub default_quarantine_root: &'a Path,
    pub current_user_profile: Option<&'a Path>,
    pub system_temp_dir: Option<&'a Path>,
    pub os_family: HostOsFamily,
    pub current_uid: Option<u32>,
    pub now_utc: DateTime<Utc>,
    pub id_counter: &'a mut u64,
    pub cancel: &'a AtomicBool,
}

#[derive(Debug, Clone)]
enum ScopeWalkMode {
    SearchForTempSubdirs {
        depth: usize,
    },
    ActiveTemp {
        loc_kind: TempLocationKind,
        loc_label: String,
        rel_depth: usize,
    },
}

pub fn scan_scope_read_only(params: ScopePreviewParams<'_>) -> ScopeScanStats {
    let mut stats = ScopeScanStats::default();
    let scope_path = PathBuf::from(&params.scope.root_path);

    if params
        .fs_ops
        .verify_no_reparse_ancestors(&scope_path, params.mount_root)
        .is_err()
    {
        stats.skipped_reparse_count += 1;
        return stats;
    }

    let os_family = params.os_family;
    let can_permanent_delete = matches!(os_family, HostOsFamily::Windows);
    let app_key = normalize_path_key_for_os(params.app_local_data_dir, os_family);
    let quar_key = normalize_path_key_for_os(params.quarantine_root, os_family);
    let def_quar_key = normalize_path_key_for_os(params.default_quarantine_root, os_family);
    let temp_min_age_secs = DEFAULT_TEMP_STALE_HOURS * 3_600;

    let initial_mode = if let Some(loc_kind) = classify_known_temp_directory_on_mount_for_os(
        &scope_path,
        params.mount_root,
        params.system_temp_dir,
        params.current_user_profile,
        os_family,
    ) {
        let loc_label = format_scope_temp_label(&params.scope.label, &scope_path, loc_kind);
        ScopeWalkMode::ActiveTemp {
            loc_kind,
            loc_label,
            rel_depth: 0,
        }
    } else {
        ScopeWalkMode::SearchForTempSubdirs { depth: 0 }
    };

    let mut top_candidates = BoundedTopCandidates::new(MAX_CANDIDATES_PER_PREVIEW);
    let mut dir_queue: Vec<(PathBuf, ScopeWalkMode)> = vec![(scope_path, initial_mode)];

    while let Some((cur_dir, walk_mode)) = dir_queue.pop() {
        if params.cancel.load(Ordering::Relaxed) {
            stats.was_cancelled = true;
            stats.candidates = top_candidates.into_sorted_vec();
            return stats;
        }

        let cur_key = normalize_path_key_for_os(&cur_dir, os_family);
        if is_same_or_descendant_key(&cur_key, &app_key)
            || is_same_or_descendant_key(&cur_key, &quar_key)
            || is_same_or_descendant_key(&cur_key, &def_quar_key)
        {
            stats.skipped_protected_count += 1;
            stats.push_sample(
                &cur_dir,
                CleanupSkipReason::GravityDataOrVault,
                "Excluded GRAVITY application data or Quarantine Vault.",
            );
            continue;
        }

        let mut child_dirs: Vec<CleanupChildEntry> = Vec::new();
        let mut cancelled_in_dir = false;

        let list_res = params.fs_ops.list_dir_entries(&cur_dir, &mut |entry| {
            if params.cancel.load(Ordering::Relaxed) {
                cancelled_in_dir = true;
                return false;
            }
            if entry.is_dir {
                child_dirs.push(entry);
                return true;
            }

            let ScopeWalkMode::ActiveTemp {
                loc_kind,
                ref loc_label,
                ..
            } = walk_mode
            else {
                return true;
            };

            let entry_name = entry.name.to_string_lossy().into_owned();
            let entry_name_lower = entry_name.to_ascii_lowercase();
            let entry_path = cur_dir.join(&entry.name);
            let entry_key = normalize_path_key_for_os(&entry_path, os_family);

            if entry_name_lower == ".gravity-quarantine"
                || is_same_or_descendant_key(&entry_key, &app_key)
                || is_same_or_descendant_key(&entry_key, &quar_key)
                || is_same_or_descendant_key(&entry_key, &def_quar_key)
            {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::GravityDataOrVault,
                    "Excluded GRAVITY application data or Quarantine Vault.",
                );
                return true;
            }
            if entry.is_name_surrogate_reparse || entry.is_reparse {
                stats.skipped_reparse_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReparseOrJunction,
                    "Skipped junction or symbolic link.",
                );
                return true;
            }
            if entry.is_cloud_recall {
                stats.skipped_in_use_or_cloud_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::CloudPlaceholder,
                    "Skipped cloud placeholder file.",
                );
                return true;
            }
            if entry.logical_bytes == 0 {
                return true;
            }

            // Evaluate documented `(name + location)` rule before opening any file handle.
            match classify_documented_disposable_temp_file(
                &entry_name,
                loc_kind,
                loc_label,
                temp_min_age_secs,
            ) {
                HighConfidenceTempVerdict::Eligible { .. } => {}
                HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(detail) => {
                    stats.skipped_protected_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::BackupOrCrashDump, detail);
                    return true;
                }
                HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain => {
                    return true;
                }
            }

            if verified_stale_modified_age_secs(
                params.now_utc,
                entry.modified_time_100ns,
                0,
                temp_min_age_secs,
            )
            .is_none()
            {
                return true;
            }

            if entry.is_system || entry.is_readonly {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReadOnlyOrSystemFile,
                    "Excluded system or read-only file.",
                );
                return true;
            }

            let probe = match params
                .fs_ops
                .probe_entry(&entry_path, params.cluster_bytes, true)
            {
                Ok(p) if p.exists && !p.is_dir => p,
                Ok(_) => return true,
                Err(CleanupFsError::AccessDenied(msg)) => {
                    stats.skipped_access_denied_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::AccessDenied, msg);
                    return true;
                }
                Err(CleanupFsError::InUse(msg)) => {
                    stats.skipped_in_use_or_cloud_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::LockedOrInUse, msg);
                    return true;
                }
                Err(CleanupFsError::ReparsePointDetected(msg)) => {
                    stats.skipped_reparse_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::ReparseOrJunction, msg);
                    return true;
                }
                Err(_) => return true,
            };

            if probe.is_name_surrogate_reparse || probe.is_reparse {
                stats.skipped_reparse_count += 1;
                return true;
            }
            if probe.is_cloud_recall {
                stats.skipped_in_use_or_cloud_count += 1;
                return true;
            }
            if probe.is_system || probe.is_readonly || probe.is_immutable {
                stats.skipped_protected_count += 1;
                return true;
            }
            if let (Some(file_uid), Some(cur_uid)) = (probe.owner_uid, params.current_uid) {
                if file_uid != cur_uid {
                    stats.skipped_protected_count += 1;
                    return true;
                }
            }
            if probe.is_in_use {
                stats.skipped_in_use_or_cloud_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::LockedOrInUse,
                    "Excluded open or locked file.",
                );
                return true;
            }
            if probe.hardlink_count > 1 {
                stats.skipped_hardlink_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::MultipleHardLinks,
                    format!(
                        "Excluded file with {} NTFS hard links.",
                        probe.hardlink_count
                    ),
                );
                return true;
            }
            let Some(verified_file_id) = probe.file_id else {
                stats.skipped_protected_count += 1;
                return true;
            };
            if probe.logical_bytes == 0 {
                return true;
            }

            let Some((probed_mod_age_secs, probed_mod_iso)) = verified_stale_modified_age_secs(
                params.now_utc,
                probe.modified_time_100ns,
                probe.creation_time_100ns,
                temp_min_age_secs,
            ) else {
                return true;
            };

            if verify_regular_file_delete_policy_for_os(
                &entry_path,
                params.mount_root,
                params.app_local_data_dir,
                params.quarantine_root,
                params.default_quarantine_root,
                params.current_user_profile,
                params.system_temp_dir,
                os_family,
            )
            .is_err()
            {
                stats.skipped_protected_count += 1;
                return true;
            }

            let HighConfidenceTempVerdict::Eligible {
                rule_id,
                short_reason,
            } = classify_documented_disposable_temp_file(
                &entry_name,
                loc_kind,
                loc_label,
                probed_mod_age_secs,
            )
            else {
                return true;
            };

            *params.id_counter += 1;
            let cid = format!("cand-{}", *params.id_counter);
            top_candidates.insert(VerifiedPreviewCandidate {
                candidate: CleanupCandidate {
                    candidate_id: cid,
                    volume_id: params.scope.volume_id.clone(),
                    scope_id: params.scope.scope_id.clone(),
                    scope_label: params.scope.label.clone(),
                    path: entry_path.display().to_string(),
                    name: entry_name,
                    entry_kind: CleanupEntryKind::File,
                    category: CleanupCategory::TemporaryFile,
                    safety_level: CleanupSafetyLevel::SafeTemp,
                    rule_id,
                    reason: short_reason,
                    logical_bytes: probe.logical_bytes,
                    allocated_bytes: probe.allocated_bytes,
                    files_count: 1,
                    last_modified_at: probed_mod_iso,
                    age_secs: probed_mod_age_secs,
                    has_shared_hardlinks: false,
                    can_permanent_delete,
                },
                mount_root: params.mount_root.to_path_buf(),
                cluster_bytes: params.cluster_bytes,
                fingerprint: CandidateFingerprint::File {
                    logical_bytes: probe.logical_bytes,
                    modified_time_100ns: probe.modified_time_100ns,
                    creation_time_100ns: probe.creation_time_100ns,
                    file_id: Some(verified_file_id),
                    hardlink_count: 1,
                },
            });
            true
        });

        if cancelled_in_dir || params.cancel.load(Ordering::Relaxed) {
            stats.was_cancelled = true;
            stats.candidates = top_candidates.into_sorted_vec();
            return stats;
        }

        match list_res {
            Ok(()) => {}
            Err(CleanupFsError::AccessDenied(_)) => {
                stats.skipped_access_denied_count += 1;
                continue;
            }
            Err(CleanupFsError::ReparsePointDetected(_)) => {
                stats.skipped_reparse_count += 1;
                continue;
            }
            Err(_) => continue,
        }

        for entry in child_dirs {
            if params.cancel.load(Ordering::Relaxed) {
                stats.was_cancelled = true;
                stats.candidates = top_candidates.into_sorted_vec();
                return stats;
            }

            let entry_name = entry.name.to_string_lossy().into_owned();
            let entry_name_lower = entry_name.to_ascii_lowercase();
            let entry_path = cur_dir.join(&entry.name);
            let entry_key = normalize_path_key_for_os(&entry_path, os_family);

            if entry_name_lower == ".gravity-quarantine"
                || is_same_or_descendant_key(&entry_key, &app_key)
                || is_same_or_descendant_key(&entry_key, &quar_key)
                || is_same_or_descendant_key(&entry_key, &def_quar_key)
            {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::GravityDataOrVault,
                    "Excluded GRAVITY application data or Quarantine Vault.",
                );
                continue;
            }
            if let Some(detail) = classify_excluded_backup_or_crash_dir(&entry_name_lower) {
                stats.skipped_protected_count += 1;
                stats.push_sample(&entry_path, CleanupSkipReason::BackupOrCrashDump, detail);
                continue;
            }
            if entry.is_name_surrogate_reparse || entry.is_reparse {
                stats.skipped_reparse_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReparseOrJunction,
                    "Skipped junction or symbolic link without traversing its target.",
                );
                continue;
            }
            if entry.is_cloud_recall || entry.is_system {
                stats.skipped_in_use_or_cloud_count += 1;
                continue;
            }
            if matches!(
                entry_name_lower.as_str(),
                ".git" | ".hg" | ".svn" | "node_modules" | ".venv" | "venv"
            ) {
                continue;
            }

            match walk_mode {
                ScopeWalkMode::ActiveTemp {
                    loc_kind,
                    ref loc_label,
                    rel_depth,
                } => {
                    if rel_depth < MAX_TEMP_SUBDIR_DEPTH {
                        dir_queue.push((
                            entry_path,
                            ScopeWalkMode::ActiveTemp {
                                loc_kind,
                                loc_label: loc_label.clone(),
                                rel_depth: rel_depth + 1,
                            },
                        ));
                    }
                }
                ScopeWalkMode::SearchForTempSubdirs { depth } => {
                    if let Some(loc_kind) = classify_known_temp_directory_on_mount_for_os(
                        &entry_path,
                        params.mount_root,
                        params.system_temp_dir,
                        params.current_user_profile,
                        os_family,
                    ) {
                        let parent_label = cur_dir
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(&params.scope.label);
                        let loc_label =
                            format_scope_temp_label(parent_label, &entry_path, loc_kind);
                        dir_queue.push((
                            entry_path,
                            ScopeWalkMode::ActiveTemp {
                                loc_kind,
                                loc_label,
                                rel_depth: 0,
                            },
                        ));
                    } else if depth < MAX_SCOPE_SEARCH_DEPTH {
                        dir_queue.push((
                            entry_path,
                            ScopeWalkMode::SearchForTempSubdirs { depth: depth + 1 },
                        ));
                    }
                }
            }
        }
    }

    stats.candidates = top_candidates.into_sorted_vec();
    stats
}

/// Deduplicates overlapping candidates across multiple user-chosen scopes so a nested candidate
/// is never acted upon twice.
pub fn deduplicate_verified_candidates(
    mut list: Vec<VerifiedPreviewCandidate>,
) -> Vec<VerifiedPreviewCandidate> {
    let os_family = HostOsFamily::current();
    list.sort_by(|a, b| {
        let ka = normalize_path_key_for_os(Path::new(&a.candidate.path), os_family);
        let kb = normalize_path_key_for_os(Path::new(&b.candidate.path), os_family);
        ka.len().cmp(&kb.len()).then_with(|| ka.cmp(&kb))
    });

    let mut accepted_keys: Vec<String> = Vec::new();
    let mut result: Vec<VerifiedPreviewCandidate> = Vec::new();

    for item in list {
        let key = normalize_path_key_for_os(Path::new(&item.candidate.path), os_family);
        if accepted_keys
            .iter()
            .any(|existing| path_keys_overlap(existing, &key))
        {
            continue;
        }
        accepted_keys.push(key);
        result.push(item);
    }

    result.sort_by(|a, b| compare_candidates_largest_first(&a.candidate, &b.candidate));
    result
}

/// Re-verifies a candidate immediately before moving it to Quarantine (TOCTOU guard),
/// enforcing the central file-safety policy on both raw and canonical paths and returning
/// a `VerifiedMoveTarget` bound to the verified NTFS `(volume_serial, file_index)` identity.
pub fn recheck_candidate_before_move(
    fs_ops: &dyn CleanupFsOps,
    verified: &VerifiedPreviewCandidate,
    policy_ctx: &SafetyPolicyContext<'_>,
    cancel: &AtomicBool,
) -> Result<VerifiedMoveTarget, (MoveItemSkipReason, String)> {
    let target_path = Path::new(&verified.candidate.path);

    if let Err(msg) = validate_directory_or_target_for_cleanup_route(
        target_path,
        &verified.mount_root,
        policy_ctx,
        DirectoryPolicyPurpose::CleanupScope,
    ) {
        return Err((MoveItemSkipReason::ProtectedOrInvalidPath, msg));
    }

    match fs_ops.verify_no_reparse_ancestors(target_path, &verified.mount_root) {
        Ok(()) => {}
        Err(CleanupFsError::ReparsePointDetected(msg)) => {
            return Err((
                MoveItemSkipReason::ReparsePointDetected,
                format!("Skipped because path or ancestor became a junction/symlink ({msg})."),
            ));
        }
        Err(CleanupFsError::NotFound) => {
            return Err((
                MoveItemSkipReason::VanishedBeforeMove,
                "Item no longer exists on disk.".into(),
            ));
        }
        Err(other) => {
            return Err((MoveItemSkipReason::IoError, other.to_string()));
        }
    }

    let canonical =
        match fs_ops.resolve_canonical_path_within_mount(target_path, &verified.mount_root) {
            Ok(c) => c,
            Err(CleanupFsError::NotFound) => {
                return Err((
                    MoveItemSkipReason::VanishedBeforeMove,
                    "Item no longer exists on disk.".into(),
                ));
            }
            Err(CleanupFsError::ReparsePointDetected(msg)) => {
                return Err((MoveItemSkipReason::ReparsePointDetected, msg));
            }
            Err(CleanupFsError::AccessDenied(msg) | CleanupFsError::ProtectedOrUnsafe(msg)) => {
                return Err((MoveItemSkipReason::ProtectedOrInvalidPath, msg));
            }
            Err(other) => {
                return Err((MoveItemSkipReason::IoError, other.to_string()));
            }
        };

    if let Err(msg) = validate_directory_or_target_for_cleanup_route(
        &canonical.mount_anchored_path,
        &verified.mount_root,
        policy_ctx,
        DirectoryPolicyPurpose::CleanupScope,
    ) {
        return Err((MoveItemSkipReason::ProtectedOrInvalidPath, msg));
    }

    let probe =
        match fs_ops.probe_entry(&canonical.mount_anchored_path, verified.cluster_bytes, true) {
            Ok(p) => p,
            Err(CleanupFsError::ReparsePointDetected(msg)) => {
                return Err((MoveItemSkipReason::ReparsePointDetected, msg));
            }
            Err(CleanupFsError::InUse(msg)) => {
                return Err((MoveItemSkipReason::InUseByAnotherProcess, msg));
            }
            Err(CleanupFsError::AccessDenied(msg) | CleanupFsError::ProtectedOrUnsafe(msg)) => {
                return Err((MoveItemSkipReason::ProtectedOrInvalidPath, msg));
            }
            Err(other) => {
                return Err((MoveItemSkipReason::IoError, other.to_string()));
            }
        };

    if !probe.exists {
        return Err((
            MoveItemSkipReason::VanishedBeforeMove,
            "Item was removed before cleanup ran.".into(),
        ));
    }
    if probe.is_name_surrogate_reparse || probe.is_reparse || probe.is_cloud_recall {
        return Err((
            MoveItemSkipReason::ReparsePointDetected,
            "Item is a reparse point or cloud-recall file and will not be moved.".into(),
        ));
    }
    if probe.is_system || probe.is_readonly {
        return Err((
            MoveItemSkipReason::ProtectedOrInvalidPath,
            "System-attributed or read-only item is protected from quarantine moves.".into(),
        ));
    }
    if probe.is_in_use {
        return Err((
            MoveItemSkipReason::InUseByAnotherProcess,
            "File is currently open in another process.".into(),
        ));
    }

    match &verified.fingerprint {
        CandidateFingerprint::File {
            logical_bytes,
            modified_time_100ns,
            creation_time_100ns,
            file_id,
            ..
        } => {
            if probe.hardlink_count != 1 {
                return Err((
                    MoveItemSkipReason::ProtectedOrInvalidPath,
                    format!(
                        "File has {} NTFS hard links and cannot be moved to Quarantine.",
                        probe.hardlink_count
                    ),
                ));
            }
            let Some(expected_fid) = *file_id else {
                return Err((
                    MoveItemSkipReason::ProtectedOrInvalidPath,
                    "Stable NTFS file identity is missing; refusing unsafe move.".into(),
                ));
            };
            if probe.is_dir
                || probe.file_id != Some(expected_fid)
                || probe.logical_bytes != *logical_bytes
                || probe.modified_time_100ns != *modified_time_100ns
                || probe.creation_time_100ns != *creation_time_100ns
            {
                return Err((
                    MoveItemSkipReason::ChangedSincePreview,
                    "File size, timestamp, or NTFS file identity changed after preview.".into(),
                ));
            }

            // Re-apply full route-specific live file-safety policy (`can_quarantine == true`)!
            let live_verdict = evaluate_live_file_safety(
                &canonical.mount_anchored_path.display().to_string(),
                policy_ctx,
                fs_ops,
                verified.cluster_bytes,
                Utc::now(),
            );
            if !live_verdict.item.can_quarantine {
                return Err((
                    MoveItemSkipReason::ProtectedOrInvalidPath,
                    format!(
                        "{} ({})",
                        live_verdict.item.detail_reason, live_verdict.item.badge_label
                    ),
                ));
            }

            Ok(VerifiedMoveTarget {
                volume_id: policy_ctx.expected_volume_id.to_string(),
                mount_root: verified.mount_root.clone(),
                kind: VerifiedMoveEntryKind::RegularFile {
                    logical_bytes: *logical_bytes,
                    modified_time_100ns: *modified_time_100ns,
                    creation_time_100ns: *creation_time_100ns,
                    file_id: expected_fid,
                    require_single_hardlink: true,
                },
            })
        }
        CandidateFingerprint::Directory {
            files_count,
            dirs_count,
            total_logical_bytes,
            max_modified_time_100ns,
            root_creation_time_100ns,
            root_file_id,
        } => {
            let Some(expected_dir_fid) = *root_file_id else {
                return Err((
                    MoveItemSkipReason::ProtectedOrInvalidPath,
                    "Stable NTFS directory identity is missing; refusing unsafe directory move."
                        .into(),
                ));
            };
            if !probe.is_dir
                || probe.creation_time_100ns != *root_creation_time_100ns
                || probe.file_id != Some(expected_dir_fid)
            {
                return Err((
                    MoveItemSkipReason::ChangedSincePreview,
                    "Directory identity changed after preview.".into(),
                ));
            }

            match measure_plain_directory_subtree(
                fs_ops,
                &canonical.mount_anchored_path,
                probe.modified_time_100ns,
                verified.cluster_bytes,
                true,
                cancel,
            ) {
                SubtreeVerdict::Clean(live) => {
                    if live.files_count != *files_count
                        || live.dirs_count != *dirs_count
                        || live.total_logical_bytes != *total_logical_bytes
                        || live.max_modified_time_100ns != *max_modified_time_100ns
                    {
                        Err((
                            MoveItemSkipReason::ChangedSincePreview,
                            "Directory contents or timestamps changed after preview.".into(),
                        ))
                    } else {
                        Ok(VerifiedMoveTarget {
                            volume_id: policy_ctx.expected_volume_id.to_string(),
                            mount_root: verified.mount_root.clone(),
                            kind: VerifiedMoveEntryKind::Directory {
                                root_creation_time_100ns: *root_creation_time_100ns,
                                root_file_id: expected_dir_fid,
                            },
                        })
                    }
                }
                SubtreeVerdict::ExcludedReparse => Err((
                    MoveItemSkipReason::ReparsePointDetected,
                    "A junction or symlink appeared inside the directory after preview.".into(),
                )),
                SubtreeVerdict::ExcludedCloudOrSystemOrLocked => Err((
                    MoveItemSkipReason::InUseByAnotherProcess,
                    "A file inside the directory is currently open or locked.".into(),
                )),
                SubtreeVerdict::ExcludedAccessDenied => Err((
                    MoveItemSkipReason::ProtectedOrInvalidPath,
                    "Access denied while rechecking directory contents.".into(),
                )),
                SubtreeVerdict::Cancelled => Err((
                    MoveItemSkipReason::Cancelled,
                    "Cleanup batch was cancelled.".into(),
                )),
            }
        }
    }
}

const PROTECTED_DRIVE_TOP_DIRS: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "$recycle.bin",
    "system volume information",
    "recovery",
    "perflogs",
    "boot",
    "efi",
    "$winreagent",
    "$windows.~bt",
    "$windows.~ws",
    "config.msi",
    "msocache",
    "documents and settings",
];

const PERSONAL_PROFILE_EXCLUDED_DIRS: &[&str] = &[
    "documents",
    "my documents",
    "pictures",
    "my pictures",
    "videos",
    "my videos",
    "music",
    "my music",
    "desktop",
    "favorites",
    "contacts",
    "links",
    "saved games",
    "searches",
    "3d objects",
    "onedrive",
    "dropbox",
    "google drive",
    "iclouddrive",
];

#[derive(Debug, Default)]
pub struct DriveScanStats {
    pub candidates: Vec<VerifiedPreviewCandidate>,
    pub total_eligible_candidates_found: u64,
    pub omitted_smaller_candidates_count: u64,
    pub eligible_roots_summary: Vec<String>,
    pub eligible_roots_total_count: usize,
    pub skipped_reparse_count: u64,
    pub skipped_access_denied_count: u64,
    pub skipped_in_use_or_cloud_count: u64,
    pub skipped_hardlink_count: u64,
    pub skipped_protected_count: u64,
    pub skipped_samples: Vec<CleanupSkippedSample>,
    pub had_partial_warning: bool,
    pub reached_candidate_cap: bool,
    pub was_cancelled: bool,
}

impl DriveScanStats {
    fn push_sample(&mut self, path: &Path, reason: CleanupSkipReason, detail: impl Into<String>) {
        if self.skipped_samples.len() < MAX_SKIPPED_SAMPLES {
            self.skipped_samples.push(CleanupSkippedSample {
                path: path.display().to_string(),
                reason,
                detail: detail.into(),
            });
        }
    }

    fn record_eligible_root(&mut self, path: &Path) {
        self.eligible_roots_total_count = self.eligible_roots_total_count.saturating_add(1);
        if self.eligible_roots_summary.len() < MAX_ELIGIBLE_ROOTS_SUMMARY {
            self.eligible_roots_summary.push(path.display().to_string());
        }
    }

    fn finalize_from_heap(&mut self, top_candidates: BoundedTopCandidates, was_cancelled: bool) {
        let total_seen = top_candidates.total_seen();
        let sorted = top_candidates.into_sorted_vec();
        let omitted = total_seen.saturating_sub(sorted.len() as u64);
        self.total_eligible_candidates_found = total_seen;
        self.omitted_smaller_candidates_count = omitted;
        self.reached_candidate_cap = omitted > 0;
        self.was_cancelled = was_cancelled;
        self.candidates = sorted;
    }
}

pub struct DriveScanParams<'a> {
    pub fs_ops: &'a dyn CleanupFsOps,
    pub volume_id: &'a str,
    pub drive_display_name: &'a str,
    pub mount_root: &'a Path,
    pub cluster_bytes: u64,
    pub app_local_data_dir: &'a Path,
    pub quarantine_root: &'a Path,
    pub default_quarantine_root: &'a Path,
    pub current_user_profile: Option<&'a Path>,
    pub system_temp_dir: Option<&'a Path>,
    pub os_family: HostOsFamily,
    pub current_uid: Option<u32>,
    pub now_utc: DateTime<Utc>,
    pub id_counter: &'a mut u64,
    pub cancel: &'a AtomicBool,
}

/// Defense-in-depth path and documented `(name + location)` temporary-file rule check run BOTH
/// during cleanup scans AND immediately before permanent deletion.
pub fn verify_regular_file_delete_policy(
    candidate_path: &Path,
    mount_root: &Path,
    app_local_data_dir: &Path,
    quarantine_root: &Path,
    default_quarantine_root: &Path,
    current_user_profile: Option<&Path>,
    system_temp_dir: Option<&Path>,
) -> Result<(), String> {
    verify_regular_file_delete_policy_for_os(
        candidate_path,
        mount_root,
        app_local_data_dir,
        quarantine_root,
        default_quarantine_root,
        current_user_profile,
        system_temp_dir,
        HostOsFamily::current(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn verify_regular_file_delete_policy_for_os(
    candidate_path: &Path,
    mount_root: &Path,
    app_local_data_dir: &Path,
    quarantine_root: &Path,
    default_quarantine_root: &Path,
    current_user_profile: Option<&Path>,
    system_temp_dir: Option<&Path>,
    os_family: HostOsFamily,
) -> Result<(), String> {
    let cand_key = normalize_path_key_for_os(candidate_path, os_family);
    let mount_key = normalize_path_key_for_os(mount_root, os_family);
    let app_key = normalize_path_key_for_os(app_local_data_dir, os_family);
    let quar_key = normalize_path_key_for_os(quarantine_root, os_family);
    let def_quar_key = normalize_path_key_for_os(default_quarantine_root, os_family);

    let Some(rel_after_mount) = strip_root_path_key(&cand_key, &mount_key) else {
        return Err(format!(
            "'{}' is outside target drive mount '{}'.",
            candidate_path.display(),
            mount_root.display()
        ));
    };
    if rel_after_mount.is_empty() {
        return Err("Drive root cannot be targeted for deletion.".into());
    }

    if is_same_or_descendant_key(&cand_key, &app_key)
        || is_same_or_descendant_key(&cand_key, &quar_key)
        || is_same_or_descendant_key(&cand_key, &def_quar_key)
        || rel_after_mount
            .split(['\\', '/'])
            .any(|seg| seg.eq_ignore_ascii_case(".gravity-quarantine"))
    {
        return Err(
            "GRAVITY's own application data and Quarantine Vault are protected from deletion."
                .into(),
        );
    }

    let segs: Vec<&str> = rel_after_mount
        .split(['\\', '/'])
        .filter(|s| !s.is_empty())
        .collect();
    if segs.len() < 2 {
        return Err("Files at the drive root are outside known temporary folders.".into());
    }

    let dir_segs = &segs[..segs.len() - 1];
    for &dseg in dir_segs {
        let dseg_lower = dseg.to_ascii_lowercase();
        if classify_excluded_backup_or_crash_dir(&dseg_lower).is_some() {
            return Err(
                "Backups and crash-dump directories are excluded from automatic cleanup.".into(),
            );
        }
    }

    if !os_family.is_unix() {
        if let Some(&first_seg) = segs.first() {
            if PROTECTED_DRIVE_TOP_DIRS.contains(&first_seg) {
                return Err(format!(
                    "Protected Windows/system location ('{first_seg}') is excluded from cleanup."
                ));
            }
            if first_seg == "users" {
                let Some(profile_path) = current_user_profile else {
                    return Err(
                        "User profile path could not be verified; refusing deletion inside Users."
                            .into(),
                    );
                };
                let profile_key = normalize_path_key_for_os(profile_path, os_family);
                let Some(rel_in_profile) = strip_root_path_key(&cand_key, &profile_key) else {
                    return Err(
                        "Files inside another user's or shared Windows profile are excluded from cleanup."
                            .into(),
                    );
                };
                let prof_segs: Vec<&str> = rel_in_profile
                    .split('\\')
                    .filter(|s| !s.is_empty())
                    .collect();
                if let Some(&top_prof) = prof_segs.first() {
                    if PERSONAL_PROFILE_EXCLUDED_DIRS.contains(&top_prof) {
                        return Err(format!(
                            "Personal library folder ('{top_prof}') is excluded from cleanup."
                        ));
                    }
                }
            }
        }
    }

    let Some(parent_dir) = candidate_path.parent() else {
        return Err("File parent folder could not be verified.".into());
    };
    let Some(loc_kind) = classify_known_temp_directory_on_mount_for_os(
        parent_dir,
        mount_root,
        system_temp_dir,
        current_user_profile,
        os_family,
    ) else {
        return Err("File is outside known temporary folders.".into());
    };

    let Some(fname) = candidate_path.file_name().and_then(|n| n.to_str()) else {
        return Err("File name could not be verified.".into());
    };
    match classify_documented_disposable_temp_file(
        fname,
        loc_kind,
        "Temp",
        DEFAULT_TEMP_STALE_HOURS * 3_600,
    ) {
        HighConfidenceTempVerdict::Eligible { .. } => Ok(()),
        HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(msg) => Err(msg.into()),
        HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain => Err(
            "Unrecognized file name or location does not match a documented disposable temporary-file rule."
                .into(),
        ),
    }
}

fn shorten_package_family_name(pkg_folder_name: &str) -> String {
    let base = pkg_folder_name
        .split('_')
        .next()
        .unwrap_or(pkg_folder_name)
        .trim();
    let concise = base.rsplit('.').next().unwrap_or(base).trim();
    let chosen = if concise.len() >= 3 { concise } else { base };
    if chosen.chars().count() > 28 {
        let truncated: String = chosen.chars().take(28).collect();
        format!("{truncated}…")
    } else {
        chosen.to_string()
    }
}

#[derive(Debug, Clone)]
enum DriveWalkNode {
    MountRoot,
    UsersRoot,
    CurrentUserProfile,
    CurrentUserAppData,
    CurrentUserAppDataLocal,
    AppDataPackagesRoot,
    AppDataPackageDir {
        pkg_short: String,
    },
    AppDataPackageAcDir {
        pkg_short: String,
    },
    AppDataLocalVendorOrApp {
        label: String,
        vendor_depth: usize,
    },
    SteamLibraryStep {
        step: usize,
    },
    SysTempAncestor,
    ActiveTemp {
        loc_kind: TempLocationKind,
        loc_label: String,
        rel_depth: usize,
    },
}

/// Scans known Windows and application temporary locations on a selected drive, suggesting ONLY
/// files whose name and location match one of GRAVITY's 6 documented disposable temporary-file
/// rules (`>= 24h` last modified and created, unlocked, single hard link). Unrecognized files,
/// recent files, open/locked files, backups, and crash dumps are left out of the list.
pub fn scan_drive_read_only(params: DriveScanParams<'_>) -> DriveScanStats {
    let mut stats = DriveScanStats::default();
    let os_family = params.os_family;
    let can_permanent_delete = matches!(os_family, HostOsFamily::Windows);
    let mount_key = normalize_path_key_for_os(params.mount_root, os_family);
    let app_key = normalize_path_key_for_os(params.app_local_data_dir, os_family);
    let quar_key = normalize_path_key_for_os(params.quarantine_root, os_family);
    let def_quar_key = normalize_path_key_for_os(params.default_quarantine_root, os_family);

    let profile_key_opt = params
        .current_user_profile
        .map(|p| normalize_path_key_for_os(p, os_family));
    let profile_temp_key_opt = profile_key_opt
        .as_ref()
        .map(|pk| format!(r"{pk}\appdata\local\temp"));
    let sys_temp_key_opt = params
        .system_temp_dir
        .map(|p| normalize_path_key_for_os(p, os_family))
        .filter(|k| !k.is_empty());

    let mount_display = params
        .mount_root
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_string();
    let temp_min_age_secs = DEFAULT_TEMP_STALE_HOURS * 3_600;

    let mut top_candidates = BoundedTopCandidates::new(MAX_CANDIDATES_PER_PREVIEW);
    let mut dir_queue: Vec<(PathBuf, DriveWalkNode)> = Vec::new();
    if os_family.is_unix() {
        let mut candidate_roots: Vec<PathBuf> = Vec::new();
        if mount_key == "/" {
            for r in ["/tmp", "/var/tmp", "/private/tmp", "/private/var/tmp"] {
                candidate_roots.push(PathBuf::from(r));
            }
        } else {
            candidate_roots.push(params.mount_root.join("tmp"));
        }
        if let Some(sys_tmp) = params.system_temp_dir {
            candidate_roots.push(sys_tmp.to_path_buf());
        }
        if let Some(prof) = params.current_user_profile {
            candidate_roots.push(prof.join(".cache").join("tmp"));
        }
        let mut seen_root_keys = Vec::new();
        for root_dir in candidate_roots {
            let rk = normalize_path_key_for_os(&root_dir, os_family);
            if rk.is_empty()
                || rk == mount_key
                || !is_same_or_descendant_key(&rk, &mount_key)
                || seen_root_keys
                    .iter()
                    .any(|existing: &String| path_keys_overlap(existing, &rk))
            {
                continue;
            }
            if params
                .fs_ops
                .verify_no_reparse_ancestors(&root_dir, params.mount_root)
                .is_err()
            {
                continue;
            }
            let Ok((resolved_vid, _)) = params.fs_ops.resolve_volume_for_path(&root_dir) else {
                continue;
            };
            if resolved_vid != params.volume_id {
                continue;
            }
            let Ok(probe) = params.fs_ops.probe_entry(&root_dir, 4096, false) else {
                continue;
            };
            if !probe.exists || !probe.is_dir || probe.is_reparse || probe.is_name_surrogate_reparse
            {
                continue;
            }
            seen_root_keys.push(rk);
            stats.record_eligible_root(&root_dir);
            let label = root_dir.display().to_string();
            dir_queue.push((
                root_dir,
                DriveWalkNode::ActiveTemp {
                    loc_kind: TempLocationKind::PosixSystemOrUserTemp,
                    loc_label: label,
                    rel_depth: 0,
                },
            ));
        }
    } else {
        dir_queue.push((params.mount_root.to_path_buf(), DriveWalkNode::MountRoot));
    }

    while let Some((cur_dir, walk_node)) = dir_queue.pop() {
        if params.cancel.load(Ordering::Relaxed) {
            stats.finalize_from_heap(top_candidates, true);
            return stats;
        }

        let cur_key = normalize_path_key_for_os(&cur_dir, os_family);
        if cur_key != mount_key
            && (is_same_or_descendant_key(&cur_key, &app_key)
                || is_same_or_descendant_key(&cur_key, &quar_key)
                || is_same_or_descendant_key(&cur_key, &def_quar_key))
        {
            stats.skipped_protected_count += 1;
            stats.push_sample(
                &cur_dir,
                CleanupSkipReason::GravityDataOrVault,
                "Excluded GRAVITY application data or Quarantine Vault directory.",
            );
            continue;
        }

        let mut child_dirs: Vec<CleanupChildEntry> = Vec::new();
        let mut cancelled_in_dir = false;

        let list_res = params.fs_ops.list_dir_entries(&cur_dir, &mut |entry| {
            if params.cancel.load(Ordering::Relaxed) {
                cancelled_in_dir = true;
                return false;
            }

            if entry.is_dir {
                child_dirs.push(entry);
                return true;
            }

            let DriveWalkNode::ActiveTemp {
                loc_kind,
                ref loc_label,
                ..
            } = walk_node
            else {
                return true;
            };

            let entry_name = entry.name.to_string_lossy().into_owned();
            let entry_name_lower = entry_name.to_ascii_lowercase();
            let entry_path = cur_dir.join(&entry.name);
            let entry_key = normalize_path_key_for_os(&entry_path, os_family);

            if entry_name_lower == ".gravity-quarantine"
                || is_same_or_descendant_key(&entry_key, &app_key)
                || is_same_or_descendant_key(&entry_key, &quar_key)
                || is_same_or_descendant_key(&entry_key, &def_quar_key)
            {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::GravityDataOrVault,
                    "Excluded GRAVITY application data or Quarantine Vault.",
                );
                return true;
            }

            if entry.is_name_surrogate_reparse || entry.is_reparse {
                stats.skipped_reparse_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReparseOrJunction,
                    "Skipped NTFS junction, mount point, or symbolic link.",
                );
                return true;
            }

            if entry.is_cloud_recall {
                stats.skipped_in_use_or_cloud_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::CloudPlaceholder,
                    "Skipped cloud placeholder / offline file.",
                );
                return true;
            }

            if entry.logical_bytes == 0 {
                return true;
            }

            // Require a specific, documented `(name + location)` temporary-file rule match BEFORE
            // opening any file handle. Unrecognized files (including arbitrary `.tmp`/`.temp`) are left out.
            match classify_documented_disposable_temp_file(
                &entry_name,
                loc_kind,
                loc_label,
                temp_min_age_secs,
            ) {
                HighConfidenceTempVerdict::Eligible { .. } => {}
                HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(detail) => {
                    stats.skipped_protected_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::BackupOrCrashDump, detail);
                    return true;
                }
                HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain => {
                    return true;
                }
            }

            if verified_stale_modified_age_secs(
                params.now_utc,
                entry.modified_time_100ns,
                0,
                temp_min_age_secs,
            )
            .is_none()
            {
                return true;
            }

            if entry.is_system || entry.is_readonly {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReadOnlyOrSystemFile,
                    "Excluded system or read-only file.",
                );
                return true;
            }

            let probe = match params
                .fs_ops
                .probe_entry(&entry_path, params.cluster_bytes, true)
            {
                Ok(p) => p,
                Err(CleanupFsError::AccessDenied(msg)) => {
                    stats.skipped_access_denied_count += 1;
                    stats.had_partial_warning = true;
                    stats.push_sample(&entry_path, CleanupSkipReason::AccessDenied, msg);
                    return true;
                }
                Err(CleanupFsError::InUse(msg)) => {
                    stats.skipped_in_use_or_cloud_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::LockedOrInUse, msg);
                    return true;
                }
                Err(CleanupFsError::ReparsePointDetected(msg)) => {
                    stats.skipped_reparse_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::ReparseOrJunction, msg);
                    return true;
                }
                Err(other) => {
                    stats.had_partial_warning = true;
                    stats.push_sample(&entry_path, CleanupSkipReason::IoError, other.to_string());
                    return true;
                }
            };

            if !probe.exists || probe.is_dir || probe.logical_bytes == 0 {
                return true;
            }
            if probe.is_name_surrogate_reparse || probe.is_reparse {
                stats.skipped_reparse_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReparseOrJunction,
                    "Skipped file with reparse point attribute.",
                );
                return true;
            }
            if probe.is_cloud_recall {
                stats.skipped_in_use_or_cloud_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::CloudPlaceholder,
                    "Skipped cloud placeholder file.",
                );
                return true;
            }
            if probe.is_system || probe.is_readonly || probe.is_immutable {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReadOnlyOrSystemFile,
                    "Excluded system, immutable, or read-only file.",
                );
                return true;
            }
            if let (Some(file_uid), Some(cur_uid)) = (probe.owner_uid, params.current_uid) {
                if file_uid != cur_uid {
                    stats.skipped_protected_count += 1;
                    stats.push_sample(
                        &entry_path,
                        CleanupSkipReason::OtherUserProfile,
                        "Excluded file owned by another user or system UID.",
                    );
                    return true;
                }
            }
            if probe.is_in_use {
                stats.skipped_in_use_or_cloud_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::LockedOrInUse,
                    "File is currently open or locked by another process.",
                );
                return true;
            }
            if probe.hardlink_count > 1 {
                stats.skipped_hardlink_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::MultipleHardLinks,
                    format!(
                        "Excluded file with {} NTFS hard links so linked paths are never affected.",
                        probe.hardlink_count
                    ),
                );
                return true;
            }
            let Some(verified_file_id) = probe.file_id else {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::IoError,
                    "Could not verify stable NTFS file identity.",
                );
                return true;
            };

            let Some((probed_mod_age_secs, probed_mod_iso)) = verified_stale_modified_age_secs(
                params.now_utc,
                probe.modified_time_100ns,
                probe.creation_time_100ns,
                temp_min_age_secs,
            ) else {
                return true;
            };

            if verify_regular_file_delete_policy_for_os(
                &entry_path,
                params.mount_root,
                params.app_local_data_dir,
                params.quarantine_root,
                params.default_quarantine_root,
                params.current_user_profile,
                params.system_temp_dir,
                os_family,
            )
            .is_err()
            {
                stats.skipped_protected_count += 1;
                return true;
            }

            let HighConfidenceTempVerdict::Eligible {
                rule_id,
                short_reason,
            } = classify_documented_disposable_temp_file(
                &entry_name,
                loc_kind,
                loc_label,
                probed_mod_age_secs,
            )
            else {
                return true;
            };

            *params.id_counter += 1;
            let cid = format!("dcand-{}", *params.id_counter);
            top_candidates.insert(VerifiedPreviewCandidate {
                candidate: CleanupCandidate {
                    candidate_id: cid,
                    volume_id: params.volume_id.to_string(),
                    scope_id: format!("drive-scan:{}", params.volume_id),
                    scope_label: loc_label.clone(),
                    path: entry_path.display().to_string(),
                    name: entry_name,
                    entry_kind: CleanupEntryKind::File,
                    category: CleanupCategory::TemporaryFile,
                    safety_level: CleanupSafetyLevel::SafeTemp,
                    rule_id,
                    reason: short_reason,
                    logical_bytes: probe.logical_bytes,
                    allocated_bytes: probe.allocated_bytes,
                    files_count: 1,
                    last_modified_at: probed_mod_iso,
                    age_secs: probed_mod_age_secs,
                    has_shared_hardlinks: false,
                    can_permanent_delete,
                },
                mount_root: params.mount_root.to_path_buf(),
                cluster_bytes: params.cluster_bytes,
                fingerprint: CandidateFingerprint::File {
                    logical_bytes: probe.logical_bytes,
                    modified_time_100ns: probe.modified_time_100ns,
                    creation_time_100ns: probe.creation_time_100ns,
                    file_id: Some(verified_file_id),
                    hardlink_count: 1,
                },
            });
            true
        });

        if cancelled_in_dir || params.cancel.load(Ordering::Relaxed) {
            stats.finalize_from_heap(top_candidates, true);
            return stats;
        }

        match list_res {
            Ok(()) => {}
            Err(CleanupFsError::AccessDenied(msg)) => {
                stats.skipped_access_denied_count += 1;
                stats.had_partial_warning = true;
                stats.push_sample(&cur_dir, CleanupSkipReason::AccessDenied, msg);
                continue;
            }
            Err(CleanupFsError::ReparsePointDetected(msg)) => {
                stats.skipped_reparse_count += 1;
                stats.push_sample(&cur_dir, CleanupSkipReason::ReparseOrJunction, msg);
                continue;
            }
            Err(other) => {
                stats.had_partial_warning = true;
                stats.push_sample(&cur_dir, CleanupSkipReason::IoError, other.to_string());
                continue;
            }
        }

        for entry in child_dirs {
            if params.cancel.load(Ordering::Relaxed) {
                stats.finalize_from_heap(top_candidates, true);
                return stats;
            }

            let entry_name = entry.name.to_string_lossy().into_owned();
            let entry_name_lower = entry_name.to_ascii_lowercase();
            let entry_path = cur_dir.join(&entry.name);
            let entry_key = normalize_path_key_for_os(&entry_path, os_family);

            // 1. Always exclude GRAVITY's own data & Quarantine Vault directories themselves
            if entry_name_lower == ".gravity-quarantine"
                || is_same_or_descendant_key(&entry_key, &app_key)
                || is_same_or_descendant_key(&entry_key, &quar_key)
                || is_same_or_descendant_key(&entry_key, &def_quar_key)
            {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::GravityDataOrVault,
                    "Excluded GRAVITY application data or Quarantine Vault.",
                );
                continue;
            }

            // 2. Top-level protected Windows/OS locations on the drive
            if matches!(walk_node, DriveWalkNode::MountRoot)
                && PROTECTED_DRIVE_TOP_DIRS.contains(&entry_name_lower.as_str())
            {
                stats.skipped_protected_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ProtectedSystemLocation,
                    "Excluded protected Windows or system directory.",
                );
                continue;
            }

            // 3. Multi-user profile isolation under `<mount>\Users`
            if matches!(walk_node, DriveWalkNode::UsersRoot) {
                let is_current_user = profile_key_opt
                    .as_ref()
                    .is_some_and(|pk| !pk.is_empty() && entry_key == *pk);
                if !is_current_user {
                    stats.skipped_protected_count += 1;
                    stats.push_sample(
                        &entry_path,
                        CleanupSkipReason::OtherUserProfile,
                        "Excluded another user's or shared Windows profile.",
                    );
                    continue;
                }
            }

            // 4. Exclude backup & crash-dump directories everywhere
            if let Some(detail) = classify_excluded_backup_or_crash_dir(&entry_name_lower) {
                if matches!(
                    walk_node,
                    DriveWalkNode::CurrentUserAppDataLocal
                        | DriveWalkNode::ActiveTemp { .. }
                        | DriveWalkNode::MountRoot
                ) {
                    stats.skipped_protected_count += 1;
                    stats.push_sample(&entry_path, CleanupSkipReason::BackupOrCrashDump, detail);
                }
                continue;
            }

            // 5. Traverse ONLY toward known Windows and application temporary locations
            let is_exact_sys_temp = sys_temp_key_opt.as_ref().is_some_and(|tk| entry_key == *tk);
            let is_sys_temp_strict_ancestor = sys_temp_key_opt
                .as_ref()
                .is_some_and(|tk| entry_key != *tk && is_same_or_descendant_key(tk, &entry_key));

            let next_node: Option<(DriveWalkNode, bool)> = match &walk_node {
                DriveWalkNode::MountRoot => {
                    if entry_name_lower == "users" {
                        Some((DriveWalkNode::UsersRoot, false))
                    } else if matches!(entry_name_lower.as_str(), "temp" | "tmp") {
                        let label = format!("{mount_display}\\{entry_name}");
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::DriveTempFolder,
                                loc_label: label,
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if is_exact_sys_temp {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::WindowsUserTemp,
                                loc_label: "Windows %TEMP%".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if entry_name_lower == "steamlibrary" {
                        Some((DriveWalkNode::SteamLibraryStep { step: 0 }, false))
                    } else if is_sys_temp_strict_ancestor {
                        Some((DriveWalkNode::SysTempAncestor, false))
                    } else {
                        None
                    }
                }
                DriveWalkNode::UsersRoot => Some((DriveWalkNode::CurrentUserProfile, false)),
                DriveWalkNode::CurrentUserProfile => {
                    if PERSONAL_PROFILE_EXCLUDED_DIRS.contains(&entry_name_lower.as_str())
                        || entry_name_lower.starts_with('.')
                    {
                        None
                    } else if entry_name_lower == "appdata" {
                        Some((DriveWalkNode::CurrentUserAppData, false))
                    } else if is_exact_sys_temp {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::WindowsUserTemp,
                                loc_label: "Windows %TEMP%".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if is_sys_temp_strict_ancestor {
                        Some((DriveWalkNode::SysTempAncestor, false))
                    } else {
                        None
                    }
                }
                DriveWalkNode::CurrentUserAppData => {
                    if entry_name_lower == "local" {
                        Some((DriveWalkNode::CurrentUserAppDataLocal, false))
                    } else if is_exact_sys_temp {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::WindowsUserTemp,
                                loc_label: "Windows %TEMP%".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if is_sys_temp_strict_ancestor {
                        Some((DriveWalkNode::SysTempAncestor, false))
                    } else {
                        None
                    }
                }
                DriveWalkNode::CurrentUserAppDataLocal => {
                    let is_user_temp = profile_temp_key_opt
                        .as_ref()
                        .is_some_and(|tk| entry_key == *tk)
                        || entry_name_lower == "temp"
                        || entry_name_lower == "tmp"
                        || is_exact_sys_temp;
                    if is_user_temp {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::WindowsUserTemp,
                                loc_label: "Windows User Temp".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if entry_name_lower == "squirreltemp" {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::SquirrelUpdaterTemp,
                                loc_label: "SquirrelTemp".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if entry_name_lower == "packages" {
                        Some((DriveWalkNode::AppDataPackagesRoot, false))
                    } else if SKIP_APPDATA_SUBTREES.contains(&entry_name_lower.as_str())
                        || entry_name_lower.starts_with('.')
                    {
                        None
                    } else {
                        Some((
                            DriveWalkNode::AppDataLocalVendorOrApp {
                                label: entry_name.clone(),
                                vendor_depth: 0,
                            },
                            false,
                        ))
                    }
                }
                DriveWalkNode::AppDataPackagesRoot => {
                    let pkg_short = shorten_package_family_name(&entry_name);
                    Some((DriveWalkNode::AppDataPackageDir { pkg_short }, false))
                }
                DriveWalkNode::AppDataPackageDir { pkg_short } => {
                    if entry_name_lower == "tempstate" {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::PackagedAppTempState,
                                loc_label: format!("{pkg_short} TempState"),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if entry_name_lower == "ac" {
                        Some((
                            DriveWalkNode::AppDataPackageAcDir {
                                pkg_short: pkg_short.clone(),
                            },
                            false,
                        ))
                    } else {
                        None
                    }
                }
                DriveWalkNode::AppDataPackageAcDir { pkg_short } => {
                    if matches!(entry_name_lower.as_str(), "temp" | "tmp") {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::PackagedAppTempState,
                                loc_label: format!("{pkg_short} App Temp"),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else {
                        None
                    }
                }
                DriveWalkNode::AppDataLocalVendorOrApp {
                    label,
                    vendor_depth,
                } => {
                    if matches!(entry_name_lower.as_str(), "temp" | "tmp") {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::ApplicationTempFolder,
                                loc_label: format!("{label} Temp"),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if is_exact_sys_temp {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::WindowsUserTemp,
                                loc_label: "Windows %TEMP%".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if *vendor_depth == 0
                        && !SKIP_APPDATA_SUBTREES.contains(&entry_name_lower.as_str())
                        && !entry_name_lower.starts_with('.')
                    {
                        Some((
                            DriveWalkNode::AppDataLocalVendorOrApp {
                                label: entry_name.clone(),
                                vendor_depth: 1,
                            },
                            false,
                        ))
                    } else if is_sys_temp_strict_ancestor {
                        Some((DriveWalkNode::SysTempAncestor, false))
                    } else {
                        None
                    }
                }
                DriveWalkNode::SteamLibraryStep { step } => {
                    if *step == 0 && entry_name_lower == "steamapps" {
                        Some((DriveWalkNode::SteamLibraryStep { step: 1 }, false))
                    } else if *step == 1 && matches!(entry_name_lower.as_str(), "temp" | "tmp") {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::ApplicationTempFolder,
                                loc_label: "Steam app temp".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else {
                        None
                    }
                }
                DriveWalkNode::SysTempAncestor => {
                    if is_exact_sys_temp {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: TempLocationKind::WindowsUserTemp,
                                loc_label: "Windows %TEMP%".to_string(),
                                rel_depth: 0,
                            },
                            true,
                        ))
                    } else if is_sys_temp_strict_ancestor {
                        Some((DriveWalkNode::SysTempAncestor, false))
                    } else {
                        None
                    }
                }
                DriveWalkNode::ActiveTemp {
                    loc_kind,
                    loc_label,
                    rel_depth,
                } => {
                    if *rel_depth >= MAX_TEMP_SUBDIR_DEPTH
                        || matches!(
                            entry_name_lower.as_str(),
                            ".git" | ".hg" | ".svn" | "node_modules" | ".venv" | "venv"
                        )
                    {
                        None
                    } else {
                        Some((
                            DriveWalkNode::ActiveTemp {
                                loc_kind: *loc_kind,
                                loc_label: loc_label.clone(),
                                rel_depth: rel_depth + 1,
                            },
                            false,
                        ))
                    }
                }
            };

            let Some((target_walk_node, is_new_temp_root)) = next_node else {
                continue;
            };

            // 6. Never follow junctions, mount points, or symlinks
            if entry.is_name_surrogate_reparse || entry.is_reparse {
                stats.skipped_reparse_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::ReparseOrJunction,
                    "Skipped NTFS junction, mount point, or symbolic link without traversing its target.",
                );
                continue;
            }

            // 7. Never traverse offline cloud placeholder directories or system directories
            if entry.is_cloud_recall {
                stats.skipped_in_use_or_cloud_count += 1;
                stats.push_sample(
                    &entry_path,
                    CleanupSkipReason::CloudPlaceholder,
                    "Skipped cloud placeholder / offline directory.",
                );
                continue;
            }
            if entry.is_system {
                stats.skipped_protected_count += 1;
                continue;
            }

            if is_new_temp_root {
                stats.record_eligible_root(&entry_path);
            }
            dir_queue.push((entry_path, target_walk_node));
        }
    }

    stats.finalize_from_heap(top_candidates, false);
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documented_temp_rules_match_exact_name_and_location_pairs_with_last_modified_wording_and_reject_generic_tmp_or_temp(
    ) {
        // 1. Specific documented rules match ONLY in their allowed temp location categories
        //    and format reasons with "last modified X days ago" (never "unused").
        assert_eq!(
            classify_documented_disposable_temp_file(
                "MSI8f42.tmp",
                TempLocationKind::WindowsUserTemp,
                "Windows User Temp",
                12 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::WindowsInstallerTemp,
                short_reason: "Windows Installer temp file (MSI*.tmp) in Windows User Temp · last modified 12 days ago".into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "Cab3a10.tmp",
                TempLocationKind::DriveTempFolder,
                r"Z:\Temp",
                86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::WindowsInstallerTemp,
                short_reason:
                    r"Windows Cabinet temp file (Cab*.tmp) in Z:\Temp · last modified 1 day ago"
                        .into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "tmp9A1C.tmp",
                TempLocationKind::ApplicationTempFolder,
                "ContosoApp Temp",
                5 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::Win32TempFileName,
                short_reason: "Win32 GetTempFileName file (tmp*.tmp) in ContosoApp Temp · last modified 5 days ago".into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "rad4A2B1.tmp",
                TempLocationKind::WindowsUserTemp,
                "Windows User Temp",
                3 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::Win32TempFileName,
                short_reason: "Windows Scripting temp file (rad*.tmp) in Windows User Temp · last modified 3 days ago".into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "~DF8A12.TMP",
                TempLocationKind::WindowsUserTemp,
                "Windows User Temp",
                4 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::WindowsOleScratchTemp,
                short_reason: "Windows OLE scratch file (~DF*.tmp) in Windows User Temp · last modified 4 days ago".into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "nsB4F2.tmp",
                TempLocationKind::DriveTempFolder,
                r"Z:\Temp",
                6 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::InstallerUnpackTemp,
                short_reason:
                    r"NSIS installer temp file (ns*.tmp) in Z:\Temp · last modified 6 days ago"
                        .into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "is-9K2LM.tmp",
                TempLocationKind::WindowsUserTemp,
                "Windows User Temp",
                7 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::InstallerUnpackTemp,
                short_reason: "Inno Setup temp file (is-*.tmp) in Windows User Temp · last modified 7 days ago".into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "tempa1.tmp",
                TempLocationKind::SquirrelUpdaterTemp,
                "SquirrelTemp",
                9 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::SquirrelUpdaterTemp,
                short_reason:
                    "Squirrel updater temp file in SquirrelTemp · last modified 9 days ago".into(),
            }
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "3f2504e0-4f89-11d3-9a0c-0305e82c3301.tmp",
                TempLocationKind::PackagedAppTempState,
                "WindowsCalculator TempState",
                8 * 86_400,
            ),
            HighConfidenceTempVerdict::Eligible {
                rule_id: CleanupRuleId::GuidScratchTemp,
                short_reason: "GUID scratch temp file in WindowsCalculator TempState · last modified 8 days ago".into(),
            }
        );

        // 2. Location mismatch rejections: a rule valid in one temp location must NOT match in an incompatible temp location!
        assert_eq!(
            classify_documented_disposable_temp_file(
                "tempa1.tmp",
                TempLocationKind::WindowsUserTemp,
                "Windows User Temp",
                9 * 86_400,
            ),
            HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain,
            "Squirrel tempa1.tmp pattern must NOT match outside SquirrelTemp"
        );
        assert_eq!(
            classify_documented_disposable_temp_file(
                "MSI8f42.tmp",
                TempLocationKind::SquirrelUpdaterTemp,
                "SquirrelTemp",
                12 * 86_400,
            ),
            HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain,
            "Windows Installer MSI*.tmp rule is restricted to WindowsUserTemp / DriveTempFolder"
        );

        // 3. NO generic `.tmp` or `.temp` fallback: unrecognized `.tmp` and `.temp` names MUST be left out!
        for unrecognized_tmp in [
            "old_bundle_extract.tmp",
            "render_spool.temp",
            "build_spool_selected.temp",
            "keep_unselected_stale.tmp",
            "my_project_draft.tmp",
            "important_scratch.temp",
            "v8_compile.0.tmp",
            "tmp_user_notes.tmp",
            "MSI_custom_notes.tmp",
            "is-important.tmp",
            "nsnotes.tmp",
            "Contract.docx.tmp",
            "Database.sqlite.tmp",
            "untyped_blob.bin",
            "installer.exe",
            "archive.zip",
        ] {
            assert_eq!(
                classify_documented_disposable_temp_file(
                    unrecognized_tmp,
                    TempLocationKind::WindowsUserTemp,
                    "Windows User Temp",
                    14 * 86_400,
                ),
                HighConfidenceTempVerdict::ExcludedUnrecognizedOrUncertain,
                "unrecognized file '{unrecognized_tmp}' must be excluded (no generic .tmp/.temp fallback)"
            );
        }

        // 4. Backups & crash dumps remain explicitly excluded
        for excluded_backup_or_crash in [
            "renderer_crash.dmp",
            "app_hang.mdmp",
            "notes.bak",
            "notes.bak~",
            "service.log.old",
            "Document1.asd",
            "db_backup_2026.tmp",
            "minidump_2026.tmp",
        ] {
            assert!(
                matches!(
                    classify_documented_disposable_temp_file(
                        excluded_backup_or_crash,
                        TempLocationKind::WindowsUserTemp,
                        "Windows User Temp",
                        14 * 86_400,
                    ),
                    HighConfidenceTempVerdict::ExcludedBackupOrCrashDump(_)
                ),
                "backup/crash file '{excluded_backup_or_crash}' must be excluded"
            );
        }
    }
}
