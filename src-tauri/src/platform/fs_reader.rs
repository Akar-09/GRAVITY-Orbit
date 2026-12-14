use std::ffi::OsString;
use std::path::Path;

use crate::domain::scan::SkipReason;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileSizingStrategy {
    ClusterAligned,
    ProbeCompressedSize,
    ZeroLocalRecallOnOpen,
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
    fn query_cluster_bytes(&self, mount_root: &Path) -> u64;

    fn verify_volume_mounted(&self, mount_root: &Path, expected_volume_id: &str) -> bool;

    fn read_directory(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
    ) -> Result<(), DirReadError>;

    fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError>;
}
