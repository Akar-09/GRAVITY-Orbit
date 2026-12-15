use std::ffi::OsString;
use std::path::Path;
use std::sync::Arc;

use crate::domain::scan::SkipReason;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileSizingStrategy {
    ClusterAligned,
    ProbeCompressedSize,
    ZeroLocalRecallOnOpen,
    /// Used by Unix/macOS `lstat` / `fstatat(AT_SYMLINK_NOFOLLOW)` where `st_blocks * 512`
    /// already provides exact kernel-allocated bytes (accounting for sparse holes and compression).
    PrecomputedAllocated {
        allocated_bytes: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScannedNodeKind {
    Directory,
    RegularFile {
        logical_bytes: u64,
        sizing: FileSizingStrategy,
    },
    SkippedReparse {
        reason: SkipReason,
        is_directory: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawDirEntry {
    pub name: OsString,
    pub kind: ScannedNodeKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DirReadError {
    AccessDenied(String),
    Vanished,
    VolumeDisconnected(String),
    IoError(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAllocError {
    Vanished,
    AccessDenied,
    VolumeDisconnected,
    IoError,
}

/// Read-only filesystem entry reader used by the bounded storage scanner.
pub trait FsEntryReader: Send + Sync {
    /// Optionally opens a scan-scoped reader anchored to `mount_root` so Unix implementations can
    /// hold an open root descriptor, snapshot nested mounts once per scan (zero per-directory mount
    /// enumeration), and traverse component-by-component with `openat(..., O_NOFOLLOW)`.
    fn begin_scan_session(&self, _mount_root: &Path) -> Option<Arc<dyn FsEntryReader>> {
        None
    }

    fn query_cluster_bytes(&self, mount_root: &Path) -> u64;

    fn verify_volume_mounted(&self, mount_root: &Path, expected_volume_id: &str) -> bool;

    fn read_directory(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
    ) -> Result<(), DirReadError>;

    fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError>;
}
