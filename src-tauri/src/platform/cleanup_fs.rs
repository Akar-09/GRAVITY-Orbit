#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::path::{Path, PathBuf};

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
    pub file_id: Option<(u32, u64)>,
    pub hardlink_count: u32,
    pub is_in_use: bool,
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
pub struct VerifiedRegularFileTarget {
    pub volume_id: String,
    pub mount_root: PathBuf,
    pub logical_bytes: u64,
    pub modified_time_100ns: u64,
    pub creation_time_100ns: u64,
    pub file_id: (u32, u64),
    pub require_single_hardlink: bool,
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

    fn atomic_move_same_volume(&self, src: &Path, dst: &Path) -> Result<(), CleanupFsError>;

    /// Rechecks drive, ancestor chain, attributes, exclusive share state (`dwShareMode = 0`),
    /// single hard-link count (`nNumberOfLinks == 1`), canonical handle path, timestamps, size,
    /// and NTFS `(volume_serial, file_index)` identity on ONE open Win32 `HANDLE`, then deletes
    /// the file through that exact verified handle.
    fn delete_verified_regular_file(
        &self,
        path: &Path,
        expected: &VerifiedRegularFileTarget,
    ) -> Result<(), CleanupFsError>;

    /// Removes `slot_dir/manifest.json` and calls non-recursive `remove_dir` on `slot_dir`
    /// (and its parent batch folder if also empty). Never deletes `payload` or `payload.staging`.
    fn cleanup_empty_quarantine_slot(&self, slot_dir: &Path);

    fn pick_folder_dialog(&self, title: &str) -> Option<PathBuf>;

    fn reveal_in_file_explorer(
        &self,
        _path: &Path,
        _select_item: bool,
    ) -> Result<(), CleanupFsError> {
        Ok(())
    }
}
