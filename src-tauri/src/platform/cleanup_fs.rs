#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use crate::domain::platform::FileObjectId;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupNodeProbe {
    pub exists: bool,
    pub is_dir: bool,
    pub is_reparse: bool,
    pub is_name_surrogate_reparse: bool,
    pub is_system: bool,
    pub is_readonly: bool,
    pub is_cloud_recall: bool,
    pub logical_bytes: u64,
    pub allocated_bytes: u64,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
    pub file_id: Option<FileObjectId>,
    pub hardlink_count: u32,
    pub is_in_use: bool,
    pub owner_uid: Option<u32>,
    pub is_immutable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CleanupChildEntry {
    pub name: OsString,
    pub is_dir: bool,
    pub is_reparse: bool,
    pub is_name_surrogate_reparse: bool,
    pub is_system: bool,
    pub is_readonly: bool,
    pub is_cloud_recall: bool,
    pub logical_bytes: u64,
    pub needs_compressed_size_probe: bool,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedCanonicalPaths {
    /// Canonical long-name path re-anchored under `mount_root` (expands 8.3 aliases while
    /// preserving logical volume mount root on real drives, secondary volumes, and `subst` mounts).
    pub mount_anchored_path: PathBuf,
    /// Underlying Win32 `GetFinalPathNameByHandleW` DOS path on the host filesystem.
    pub host_final_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedRegularFileTarget {
    pub volume_id: String,
    pub mount_root: PathBuf,
    pub logical_bytes: u64,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
    pub file_id: FileObjectId,
    pub require_single_hardlink: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifiedMoveEntryKind {
    RegularFile {
        logical_bytes: u64,
        modified_time_100ns: u64,
        creation_time_100ns: u64,
        file_id: FileObjectId,
        require_single_hardlink: bool,
    },
    Directory {
        root_creation_time_100ns: u64,
        root_file_id: FileObjectId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedMoveTarget {
    pub volume_id: String,
    pub mount_root: PathBuf,
    pub kind: VerifiedMoveEntryKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifiedMoveOutcome {
    /// `SetFileInformationByHandle(..., FileRenameInfo)` committed in the OS kernel and post-rename
    /// handle verification confirmed the open handle's canonical DOS path matches `dst`.
    CommittedVerified,
    /// `SetFileInformationByHandle(..., FileRenameInfo)` committed in the OS kernel (the open
    /// handle's target was renamed), but the subsequent post-rename path verification query failed
    /// or returned an unexpected path. Callers must preserve manifests and recovery records and
    /// must never report the source as intact at `src` or the payload as remaining in the vault.
    CommittedNeedsReconciliation { warning: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDirectoryTarget {
    pub volume_id: String,
    pub mount_root: PathBuf,
    pub root_creation_time_100ns: u64,
    pub root_file_id: FileObjectId,
    pub expected_files_count: u64,
    pub expected_dirs_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifiedRecycleTarget {
    RegularFile(VerifiedRegularFileTarget),
    Directory(VerifiedDirectoryTarget),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanupFsError {
    NotFound,
    AlreadyExists,
    AccessDenied(String),
    InUse(String),
    ReparsePointDetected(String),
    MultipleHardLinks(u32),
    IdentityMismatch(String),
    ProtectedOrUnsafe(String),
    RecycleBinUnavailable(String),
    CrossVolumeNotAllowed,
    Cancelled,
    Io(String),
}

impl std::fmt::Display for CleanupFsError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => write!(f, "Path no longer exists on disk."),
            Self::AlreadyExists => write!(f, "Destination path already exists."),
            Self::AccessDenied(msg) => write!(f, "Access denied: {msg}"),
            Self::InUse(msg) => write!(f, "Item is currently open in another process: {msg}"),
            Self::ReparsePointDetected(msg) => {
                write!(f, "Junction, mount point, or symlink detected: {msg}")
            }
            Self::MultipleHardLinks(count) => write!(
                f,
                "File has multiple NTFS hard links (nNumberOfLinks = {count}); permanent deletion skipped."
            ),
            Self::IdentityMismatch(msg) => write!(f, "File changed or failed identity check: {msg}"),
            Self::ProtectedOrUnsafe(msg) => write!(f, "Protected or unsafe target: {msg}"),
            Self::RecycleBinUnavailable(msg) => write!(f, "Recycle Bin unavailable: {msg}"),
            Self::CrossVolumeNotAllowed => {
                write!(
                    f,
                    "Atomic rename requires source and destination on the same volume."
                )
            }
            Self::Cancelled => write!(f, "Operation was cancelled."),
            Self::Io(msg) => write!(f, "Filesystem I/O error: {msg}"),
        }
    }
}

/// Safe cross-platform filesystem abstraction for read-only cleanup preview, drive cleanup scan,
/// pre-action TOCTOU verification, handle-verified regular-file deletion, reversible Quarantine moves,
/// and conflict-safe Restore.
pub trait CleanupFsOps: Send + Sync {
    fn resolve_volume_for_path(&self, path: &Path) -> Result<(String, PathBuf), CleanupFsError>;

    fn verify_no_reparse_ancestors(
        &self,
        path: &Path,
        stop_at_mount: &Path,
    ) -> Result<(), CleanupFsError>;

    /// Resolves `path` to its canonical long-name path (expanding 8.3 short names and verifying
    /// strict containment inside `mount_root`) without opening file data streams or hydrating
    /// cloud placeholders.
    fn resolve_canonical_path_within_mount(
        &self,
        path: &Path,
        mount_root: &Path,
    ) -> Result<ResolvedCanonicalPaths, CleanupFsError>;

    fn probe_entry(
        &self,
        path: &Path,
        cluster_bytes: u64,
        check_exclusive: bool,
    ) -> Result<CleanupNodeProbe, CleanupFsError>;

    /// Verifies (read-only, zero disk writes) whether the current Windows user account has
    /// OS permission and compatible file attributes to delete `path` as a regular file.
    fn probe_delete_permission(&self, path: &Path) -> Result<(), CleanupFsError>;

    fn list_dir_entries(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(CleanupChildEntry) -> bool,
    ) -> Result<(), CleanupFsError>;

    fn query_compressed_file_bytes(&self, file_path: &Path) -> Option<u64>;

    fn read_small_text_prefix(&self, file_path: &Path, max_bytes: usize) -> Option<String>;

    fn ensure_plain_dir_all(&self, dir: &Path, stop_at_mount: &Path) -> Result<(), CleanupFsError>;

    /// Opens an exclusive Win32 `HANDLE` to `src` (`dwShareMode = 0`, `FILE_FLAG_OPEN_REPARSE_POINT`),
    /// verifies canonical containment, attributes, link count, timestamps, size, and NTFS
    /// `(volume_serial, file_index)` identity directly on THAT open handle, opens and pins the
    /// destination parent directory handle with `FILE_SHARE_READ | FILE_SHARE_WRITE` (omitting
    /// `FILE_SHARE_DELETE`, which Windows NTFS requires for `SetFileInformationByHandle` while
    /// blocking directory deletion, directory rename, and ancestor rename), and renames the open
    /// source handle via
    /// `SetFileInformationByHandle(..., FileRenameInfo)` with `FILE_RENAME_INFO.RootDirectory = NULL`,
    /// `ReplaceIfExists = FALSE`, and the extended-length canonical absolute destination path derived
    /// from `GetFinalPathNameByHandleW` on the pinned destination parent handle (never overwriting
    /// existing targets and never falling back to path-based `MoveFileExW` or deletion).
    ///
    /// Returns `Err(CleanupFsError)` strictly for confirmed pre-mutation failures (before
    /// `SetFileInformationByHandle` commits), `Ok(VerifiedMoveOutcome::CommittedVerified)` when
    /// both the kernel rename and post-rename handle path check succeed, and
    /// `Ok(VerifiedMoveOutcome::CommittedNeedsReconciliation)` if the kernel rename succeeded
    /// before a post-rename path query failure or mismatch.
    fn move_verified_entry_same_volume(
        &self,
        src: &Path,
        dst: &Path,
        expected: &VerifiedMoveTarget,
    ) -> Result<VerifiedMoveOutcome, CleanupFsError>;

    /// Rechecks drive, ancestor chain, attributes, exclusive share state (`dwShareMode = 0`),
    /// single hard-link count (`nNumberOfLinks == 1`), canonical handle path, timestamps, size,
    /// and NTFS `(volume_serial, file_index)` identity on ONE open Win32 `HANDLE`, then deletes
    /// the file through that exact verified handle.
    fn delete_verified_regular_file(
        &self,
        path: &Path,
        expected: &VerifiedRegularFileTarget,
    ) -> Result<(), CleanupFsError>;

    /// Moves a verified regular file or verified directory subtree to the OS Recycle Bin without
    /// ever silently falling back to permanent deletion. When Recycle Bin is disabled, unsupported
    /// on the target volume, or cannot fit the item, returns `Err(CleanupFsError::RecycleBinUnavailable)`
    /// leaving the target untouched.
    fn recycle_verified_target(
        &self,
        _path: &Path,
        _expected: &VerifiedRecycleTarget,
    ) -> Result<(), CleanupFsError> {
        Err(CleanupFsError::RecycleBinUnavailable(
            "Recycle Bin removal is not supported on this platform.".into(),
        ))
    }

    /// Permanently deletes a verified, reparse-free directory subtree bottom-up using verified
    /// exclusive handles (regular files via handle-bound single-hardlink unlink and directories via
    /// exclusive non-reparse directory handles). Aborts cleanly if any item changed, became locked,
    /// or was replaced with a reparse point/junction.
    fn delete_verified_directory_tree(
        &self,
        _path: &Path,
        _expected: &VerifiedDirectoryTarget,
    ) -> Result<(), CleanupFsError> {
        Err(CleanupFsError::ProtectedOrUnsafe(
            "Permanent directory deletion is not supported on this platform.".into(),
        ))
    }

    /// Removes `slot_dir/manifest.json` and calls non-recursive `remove_dir` on `slot_dir`
    /// (and its parent batch folder if also empty) ONLY when `payload` and `payload.staging`
    /// are positively confirmed absent and `list_dir_entries` confirms no other entries exist.
    /// Never deletes `payload` or `payload.staging`, and preserves `manifest.json` whenever any
    /// probe or directory listing fails (uncertain status).
    fn cleanup_empty_quarantine_slot(&self, slot_dir: &Path) {
        let Ok(slot_probe) = self.probe_entry(slot_dir, 4096, false) else {
            return;
        };
        if !slot_probe.exists || !slot_probe.is_dir || slot_probe.is_name_surrogate_reparse {
            return;
        }

        let is_confirmed_absent = |res: Result<CleanupNodeProbe, CleanupFsError>| -> bool {
            match res {
                Ok(p) => !p.exists,
                Err(CleanupFsError::NotFound) => true,
                Err(_) => false,
            }
        };

        if !is_confirmed_absent(self.probe_entry(&slot_dir.join("payload"), 4096, false))
            || !is_confirmed_absent(self.probe_entry(
                &slot_dir.join("payload.staging"),
                4096,
                false,
            ))
        {
            return;
        }

        let mut has_non_manifest_entry = false;
        let list_res = self.list_dir_entries(slot_dir, &mut |entry| {
            if !entry
                .name
                .to_string_lossy()
                .eq_ignore_ascii_case("manifest.json")
            {
                has_non_manifest_entry = true;
                return false;
            }
            true
        });
        if list_res.is_err() || has_non_manifest_entry {
            return;
        }

        let manifest_path = slot_dir.join("manifest.json");
        if let Ok(m_probe) = self.probe_entry(&manifest_path, 4096, false) {
            if m_probe.exists && !m_probe.is_dir && !m_probe.is_name_surrogate_reparse {
                let _ = std::fs::remove_file(&manifest_path);
            }
        }

        if std::fs::remove_dir(slot_dir).is_ok() {
            if let Some(batch_dir) = slot_dir.parent() {
                let _ = std::fs::remove_dir(batch_dir);
            }
        }
    }

    fn pick_folder_dialog(&self, title: &str) -> Option<PathBuf>;

    fn reveal_in_file_explorer(
        &self,
        _path: &Path,
        _select_item: bool,
    ) -> Result<(), CleanupFsError> {
        Ok(())
    }
}
