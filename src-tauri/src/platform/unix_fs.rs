use std::collections::HashSet;
use std::path::Path;

use crate::domain::platform::HostOsFamily;
use crate::platform::linux_drives::parse_linux_mountinfo;

/// macOS `st_flags` bit marking an evicted / dataless cloud placeholder (`SF_DATALESS`, e.g. iCloud Drive).
/// Opening or reading such a file would trigger transparent cloud hydration; GRAVITY checks this flag via
/// `fstatat(AT_SYMLINK_NOFOLLOW)` / `lstat` and treats physical local allocation as `0` bytes without opening!
pub const MACOS_SF_DATALESS: u32 = 0x4000_0000;
pub const MACOS_UF_IMMUTABLE: u32 = 0x0000_0002;
pub const MACOS_SF_IMMUTABLE: u32 = 0x0002_0000;

/// POSIX `stat.st_blocks` is always reported in 512-byte blocks across Linux and macOS (regardless of
/// `st_blksize` or `statvfs.f_frsize`), accurately reflecting sparse files and allocated extents.
pub const fn compute_posix_allocated_bytes(st_blocks_512: i64) -> u64 {
    if st_blocks_512 <= 0 {
        0
    } else {
        (st_blocks_512 as u64).saturating_mul(512)
    }
}

pub const fn is_macos_dataless_flag(st_flags: u32) -> bool {
    (st_flags & MACOS_SF_DATALESS) != 0
}

pub const fn is_macos_immutable_flag(st_flags: u32) -> bool {
    (st_flags & (MACOS_UF_IMMUTABLE | MACOS_SF_IMMUTABLE)) != 0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnixDirBoundaryDecision {
    Traverse,
    SkipPseudoOrHelperMount,
    SkipNestedMountPoint,
    SkipDifferentDevice,
}

fn normalize_mount_bytes_for_boundary(raw: &[u8]) -> Vec<u8> {
    if raw == b"/" {
        return b"/".to_vec();
    }
    let mut end = raw.len();
    while end > 1 && raw[end - 1] == b'/' {
        end -= 1;
    }
    raw[..end].to_vec()
}

fn is_strict_descendant_posix_bytes(candidate: &[u8], root: &[u8]) -> bool {
    if candidate.is_empty() || root.is_empty() || candidate == root {
        return false;
    }
    if root == b"/" {
        return candidate.starts_with(b"/");
    }
    candidate.starts_with(root) && candidate.get(root.len()) == Some(&b'/')
}

/// Extracts all mounted descendant paths strictly beneath `scan_mount_root` from a Linux
/// `/proc/self/mountinfo` snapshot — including **same-device bind mounts**, Btrfs subvolumes,
/// overlay mounts, and nested filesystems — so the scanner can check nested mount boundaries in
/// $O(1)$ per subdirectory without re-reading `/proc/self/mountinfo` on every directory.
pub fn extract_descendant_mounts_from_linux_mountinfo(
    raw_mountinfo: &str,
    scan_mount_root: &Path,
) -> HashSet<Vec<u8>> {
    let root_bytes =
        normalize_mount_bytes_for_boundary(scan_mount_root.to_string_lossy().as_bytes());
    let mut nested = HashSet::new();
    for entry in parse_linux_mountinfo(raw_mountinfo) {
        let mp_bytes = normalize_mount_bytes_for_boundary(entry.mount_point.as_bytes());
        if is_strict_descendant_posix_bytes(&mp_bytes, &root_bytes) {
            nested.insert(mp_bytes);
        }
    }
    nested
}

/// Pure boundary policy preventing cross-mount traversal, same-device bind-mount duplication,
/// nested Btrfs subvolume double-counting, pseudo-filesystem reads, and macOS APFS double-counting,
/// while allowing root APFS firmlinks (`/Users`, `/Applications`, `/Library`, `/private`) between
/// `/` (`dev_system`) and `/System/Volumes/Data` (`dev_data`) when scanning `/` on macOS.
pub fn evaluate_unix_subdir_boundary_with_mounts(
    os_family: HostOsFamily,
    scan_mount_root: &Path,
    child_path: &Path,
    child_path_bytes: &[u8],
    child_st_dev: u64,
    allowed_st_devs: &[u64],
    nested_mount_paths: &HashSet<Vec<u8>>,
) -> UnixDirBoundaryDecision {
    let raw_child = child_path.to_string_lossy();
    let clean_child = raw_child.trim_end_matches('/');

    match os_family {
        HostOsFamily::Linux => {
            if matches!(clean_child, "/proc" | "/sys" | "/dev" | "/run")
                || clean_child.starts_with("/proc/")
                || clean_child.starts_with("/sys/")
                || clean_child.starts_with("/dev/")
            {
                return UnixDirBoundaryDecision::SkipPseudoOrHelperMount;
            }
        }
        HostOsFamily::Macos => {
            if matches!(clean_child, "/dev" | "/.vol") || clean_child.starts_with("/dev/") {
                return UnixDirBoundaryDecision::SkipPseudoOrHelperMount;
            }
            if scan_mount_root == Path::new("/") {
                // Never traverse `/System/Volumes` (which contains `/System/Volumes/Data`, `VM`,
                // `Preboot`, `Update`, `Recovery` — `/Users` and `/Applications` are already reached
                // once via root APFS firmlinks!) or `/Volumes` (mounted external/secondary volumes).
                if clean_child == "/System/Volumes"
                    || clean_child.starts_with("/System/Volumes/")
                    || clean_child == "/Volumes"
                    || clean_child.starts_with("/Volumes/")
                {
                    return UnixDirBoundaryDecision::SkipDifferentDevice;
                }
            }
        }
        HostOsFamily::Windows => {}
    }

    if !nested_mount_paths.is_empty() {
        let norm_child = normalize_mount_bytes_for_boundary(child_path_bytes);
        if nested_mount_paths.contains(&norm_child) {
            return UnixDirBoundaryDecision::SkipNestedMountPoint;
        }
    }

    if !allowed_st_devs.is_empty() && !allowed_st_devs.contains(&child_st_dev) {
        return UnixDirBoundaryDecision::SkipDifferentDevice;
    }

    UnixDirBoundaryDecision::Traverse
}

/// Convenience wrapper for callers/tests without a mount-table snapshot.
pub fn evaluate_unix_subdir_boundary(
    os_family: HostOsFamily,
    scan_mount_root: &Path,
    child_path: &Path,
    child_st_dev: u64,
    allowed_st_devs: &[u64],
) -> UnixDirBoundaryDecision {
    let empty = HashSet::new();
    evaluate_unix_subdir_boundary_with_mounts(
        os_family,
        scan_mount_root,
        child_path,
        child_path.to_string_lossy().as_bytes(),
        child_st_dev,
        allowed_st_devs,
        &empty,
    )
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // POSIX `libc::stat`/`statvfs` integer widths vary across Linux x86_64, Linux ARM, and macOS Darwin
mod imp {
    use std::collections::HashSet;
    use std::ffi::{CStr, CString, OsStr, OsString};
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd, OwnedFd};
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::path::{Component, Path, PathBuf};
    use std::sync::{Arc, Mutex};

    #[cfg(target_os = "linux")]
    use super::extract_descendant_mounts_from_linux_mountinfo;
    use super::{
        compute_posix_allocated_bytes, evaluate_unix_subdir_boundary_with_mounts,
        is_macos_dataless_flag, UnixDirBoundaryDecision,
    };
    #[cfg(target_os = "macos")]
    use super::{is_strict_descendant_posix_bytes, normalize_mount_bytes_for_boundary};
    use crate::domain::platform::HostOsFamily;
    use crate::domain::scan::SkipReason;
    use crate::platform::fs_reader::{
        DirReadError, FileAllocError, FileSizingStrategy, FsEntryReader, RawDirEntry,
        ScannedNodeKind,
    };
    use crate::platform::DriveProvider;

    struct DirHandle(*mut libc::DIR);

    impl Drop for DirHandle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was returned by `libc::fdopendir` and not yet closed.
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
    }

    fn lstat_path(path: &Path) -> Result<libc::stat, i32> {
        let c_path = CString::new(path.as_os_str().as_bytes()).map_err(|_| libc::EINVAL)?;
        // SAFETY: `st` is zero-initialized and `c_path` is NUL-terminated.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::lstat(c_path.as_ptr(), &mut st) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO));
        }
        Ok(st)
    }

    fn fstat_fd(fd: libc::c_int) -> Result<libc::stat, i32> {
        // SAFETY: `st` is zero-initialized and `fd` is a valid open descriptor.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::fstat(fd, &mut st) };
        if rc != 0 {
            return Err(std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO));
        }
        Ok(st)
    }

    #[cfg(target_os = "macos")]
    fn extract_macos_flags(st: &libc::stat) -> u32 {
        st.st_flags
    }

    #[cfg(not(target_os = "macos"))]
    fn extract_macos_flags(_st: &libc::stat) -> u32 {
        0
    }

    fn snapshot_nested_mounts_once(scan_mount_root: &Path) -> HashSet<Vec<u8>> {
        #[cfg(target_os = "linux")]
        {
            if let Ok(raw) = std::fs::read_to_string("/proc/self/mountinfo") {
                return extract_descendant_mounts_from_linux_mountinfo(&raw, scan_mount_root);
            }
            HashSet::new()
        }
        #[cfg(target_os = "macos")]
        {
            let root_bytes =
                normalize_mount_bytes_for_boundary(scan_mount_root.as_os_str().as_bytes());
            let mut nested = HashSet::new();
            // SAFETY: Passing null/0 queries mounted filesystem count.
            let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
            if count <= 0 {
                return nested;
            }
            let cap = (count as usize).saturating_add(8);
            let mut raw_mounts: Vec<libc::statfs> = vec![unsafe { std::mem::zeroed() }; cap];
            let buf_bytes = (cap * std::mem::size_of::<libc::statfs>()) as libc::c_int;
            let filled =
                unsafe { libc::getfsstat(raw_mounts.as_mut_ptr(), buf_bytes, libc::MNT_NOWAIT) };
            if filled <= 0 {
                return nested;
            }
            for st in raw_mounts.iter().take(filled as usize) {
                let bytes: &[u8] = unsafe {
                    std::slice::from_raw_parts(
                        st.f_mntonname.as_ptr() as *const u8,
                        st.f_mntonname.len(),
                    )
                };
                let nul_pos = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
                let mp_bytes = normalize_mount_bytes_for_boundary(&bytes[..nul_pos]);
                if is_strict_descendant_posix_bytes(&mp_bytes, &root_bytes) {
                    nested.insert(mp_bytes);
                }
            }
            nested
        }
        #[cfg(not(any(target_os = "linux", target_os = "macos")))]
        {
            let _ = scan_mount_root;
            HashSet::new()
        }
    }

    fn compute_allowed_devs_for_root(scan_mount_root: &Path, root_st_dev: u64) -> Vec<u64> {
        #[cfg(target_os = "macos")]
        {
            let mut devs = vec![root_st_dev];
            if scan_mount_root == Path::new("/") {
                if let Ok(st_data) = lstat_path(Path::new("/System/Volumes/Data")) {
                    let d = st_data.st_dev as u64;
                    if !devs.contains(&d) {
                        devs.push(d);
                    }
                }
            }
            devs
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = scan_mount_root;
            vec![root_st_dev]
        }
    }

    fn map_open_errno(errno: i32, dir: &Path, scan_mount_root: &Path) -> DirReadError {
        match errno {
            libc::EACCES | libc::EPERM => DirReadError::AccessDenied(format!(
                "Permission denied reading '{}' (errno {errno}).",
                dir.display()
            )),
            libc::ENOENT | libc::ENOTDIR => DirReadError::Vanished,
            libc::ELOOP => DirReadError::IoError(format!(
                "Refused traversing symbolic link along '{}'.",
                dir.display()
            )),
            libc::ENXIO => DirReadError::VolumeDisconnected(format!(
                "Device backing '{}' was disconnected.",
                dir.display()
            )),
            _ => {
                if dir == scan_mount_root && lstat_path(scan_mount_root).is_err() {
                    DirReadError::VolumeDisconnected(format!(
                        "Volume '{}' is no longer mounted.",
                        scan_mount_root.display()
                    ))
                } else {
                    DirReadError::IoError(format!(
                        "Failed opening '{}' (errno {errno}).",
                        dir.display()
                    ))
                }
            }
        }
    }

    /// Scan-scoped Unix reader anchored to an open directory descriptor (`root_fd`) for `mount_root`.
    ///
    /// Guarantees:
    /// 1. Snapshots mount boundaries (`nested_mount_paths`, including same-device bind mounts and
    ///    Btrfs subvolumes) **once** at scan start — zero per-directory mount enumeration.
    /// 2. Opens every subdirectory relative to `root_fd` by stepping component-by-component with
    ///    `openat(cur_fd, seg, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` and checking
    ///    `fstat` at every intermediate hop so concurrent ancestor symlink substitution fails closed
    ///    (`ELOOP`) and cannot escape `mount_root`.
    /// 3. Tracks visited `(st_dev, st_ino)` directory identities to prevent dynamic bind-mount cycles.
    pub struct UnixScanSessionReader {
        drives: Arc<dyn DriveProvider>,
        mount_root: PathBuf,
        root_fd: OwnedFd,
        allowed_devs: Vec<u64>,
        nested_mount_paths: HashSet<Vec<u8>>,
        visited_dir_ids: Mutex<HashSet<(u64, u64)>>,
    }

    impl UnixScanSessionReader {
        pub fn open_for_root(
            drives: Arc<dyn DriveProvider>,
            mount_root: &Path,
            nested_mount_override: Option<HashSet<Vec<u8>>>,
        ) -> Result<Self, DirReadError> {
            let c_root = CString::new(mount_root.as_os_str().as_bytes()).map_err(|_| {
                DirReadError::IoError("Scan root path contains interior NUL byte.".into())
            })?;
            // SAFETY: `c_root` is NUL-terminated; `O_NOFOLLOW` prevents following a symlink scan root.
            let raw_fd = unsafe {
                libc::open(
                    c_root.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if raw_fd < 0 {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                return Err(map_open_errno(errno, mount_root, mount_root));
            }
            // SAFETY: `raw_fd` is newly opened and owned exclusively by `root_fd`.
            let root_fd = unsafe { OwnedFd::from_raw_fd(raw_fd) };
            let root_st = fstat_fd(root_fd.as_raw_fd())
                .map_err(|errno| map_open_errno(errno, mount_root, mount_root))?;
            let allowed_devs = compute_allowed_devs_for_root(mount_root, root_st.st_dev as u64);
            let nested_mount_paths =
                nested_mount_override.unwrap_or_else(|| snapshot_nested_mounts_once(mount_root));

            Ok(Self {
                drives,
                mount_root: mount_root.to_path_buf(),
                root_fd,
                allowed_devs,
                nested_mount_paths,
                visited_dir_ids: Mutex::new(HashSet::new()),
            })
        }

        /// Walks component-by-component from `self.root_fd` using `openat(..., O_NOFOLLOW | O_DIRECTORY | O_CLOEXEC)`,
        /// validating `fstat` device & mount boundaries at EVERY intermediate hop so an ancestor swapped
        /// to a symlink or nested mount can never redirect traversal outside `self.mount_root`.
        fn open_anchored_subdir_fd(
            &self,
            dir: &Path,
        ) -> Result<(OwnedFd, libc::stat), DirReadError> {
            let rel = dir.strip_prefix(&self.mount_root).map_err(|_| {
                DirReadError::IoError(format!(
                    "Refused reading '{}' outside anchored scan root '{}'.",
                    dir.display(),
                    self.mount_root.display()
                ))
            })?;

            // Start from a fresh descriptor referencing `self.root_fd` (`.` relative to `root_fd`).
            // SAFETY: `"."` is static NUL-terminated C string; `self.root_fd` is open.
            let start_raw = unsafe {
                libc::openat(
                    self.root_fd.as_raw_fd(),
                    c".".as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if start_raw < 0 {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                return Err(map_open_errno(errno, &self.mount_root, &self.mount_root));
            }
            let mut cur_fd = unsafe { OwnedFd::from_raw_fd(start_raw) };
            let mut cur_st = fstat_fd(cur_fd.as_raw_fd())
                .map_err(|errno| map_open_errno(errno, &self.mount_root, &self.mount_root))?;
            let mut cur_path = self.mount_root.clone();
            let os_family = HostOsFamily::current();

            for comp in rel.components() {
                let seg = match comp {
                    Component::Normal(s) => s,
                    Component::CurDir | Component::RootDir => continue,
                    Component::ParentDir | Component::Prefix(_) => {
                        return Err(DirReadError::IoError(format!(
                            "Refused non-canonical traversal component in '{}'.",
                            dir.display()
                        )));
                    }
                };
                cur_path.push(seg);

                let c_seg = CString::new(seg.as_bytes()).map_err(|_| {
                    DirReadError::IoError("Directory component contains interior NUL byte.".into())
                })?;

                // SAFETY: `cur_fd` is an open directory descriptor; `O_NOFOLLOW` guarantees that if
                // ANY ancestor or final component was swapped with a symlink, `openat` returns `ELOOP`.
                let next_raw = unsafe {
                    libc::openat(
                        cur_fd.as_raw_fd(),
                        c_seg.as_ptr(),
                        libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                    )
                };
                if next_raw < 0 {
                    let errno = std::io::Error::last_os_error()
                        .raw_os_error()
                        .unwrap_or(libc::EIO);
                    if errno == libc::ENOTDIR {
                        let mut probe_st: libc::stat = unsafe { std::mem::zeroed() };
                        let probe_rc = unsafe {
                            libc::fstatat(
                                cur_fd.as_raw_fd(),
                                c_seg.as_ptr(),
                                &mut probe_st,
                                libc::AT_SYMLINK_NOFOLLOW,
                            )
                        };
                        if probe_rc == 0 && (probe_st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                            return Err(map_open_errno(libc::ELOOP, &cur_path, &self.mount_root));
                        }
                    }
                    return Err(map_open_errno(errno, &cur_path, &self.mount_root));
                }
                let next_fd = unsafe { OwnedFd::from_raw_fd(next_raw) };
                let next_st = fstat_fd(next_fd.as_raw_fd())
                    .map_err(|errno| map_open_errno(errno, &cur_path, &self.mount_root))?;

                if evaluate_unix_subdir_boundary_with_mounts(
                    os_family,
                    &self.mount_root,
                    &cur_path,
                    cur_path.as_os_str().as_bytes(),
                    next_st.st_dev as u64,
                    &self.allowed_devs,
                    &self.nested_mount_paths,
                ) != UnixDirBoundaryDecision::Traverse
                {
                    return Err(DirReadError::IoError(format!(
                        "Refused crossing mount or helper boundary at '{}'.",
                        cur_path.display()
                    )));
                }

                cur_fd = next_fd;
                cur_st = next_st;
            }

            Ok((cur_fd, cur_st))
        }
    }

    impl FsEntryReader for UnixScanSessionReader {
        fn query_cluster_bytes(&self, mount_root: &Path) -> u64 {
            query_unix_cluster_bytes(mount_root)
        }

        fn verify_volume_mounted(&self, mount_root: &Path, expected_volume_id: &str) -> bool {
            verify_unix_volume_mounted(self.drives.as_ref(), mount_root, expected_volume_id)
        }

        fn read_directory(
            &self,
            dir: &Path,
            on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
        ) -> Result<(), DirReadError> {
            let os_family = HostOsFamily::current();
            let (dir_fd, dir_st) = self.open_anchored_subdir_fd(dir)?;

            // Guard against dynamic same-device bind-mount cycles by checking `(st_dev, st_ino)`.
            let dir_identity = (dir_st.st_dev as u64, dir_st.st_ino as u64);
            if let Ok(mut seen) = self.visited_dir_ids.lock() {
                if !seen.insert(dir_identity) {
                    return Ok(());
                }
            }

            let raw_fd = dir_fd.into_raw_fd();
            // SAFETY: `fdopendir` takes ownership of `raw_fd` on success.
            let dir_ptr = unsafe { libc::fdopendir(raw_fd) };
            if dir_ptr.is_null() {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                unsafe {
                    libc::close(raw_fd);
                }
                return Err(DirReadError::IoError(format!(
                    "fdopendir failed on '{}' (errno {errno}).",
                    dir.display()
                )));
            }
            let dir_guard = DirHandle(dir_ptr);
            let dfd = unsafe { libc::dirfd(dir_guard.0) };

            loop {
                // Clear `errno` before `readdir` to distinguish EOF from directory read failure.
                #[cfg(target_os = "linux")]
                unsafe {
                    *libc::__errno_location() = 0;
                }
                #[cfg(target_os = "macos")]
                unsafe {
                    *libc::__error() = 0;
                }

                // SAFETY: `dir_guard.0` is an active `DIR*` exclusively owned by this stack frame.
                let ent_ptr = unsafe { libc::readdir(dir_guard.0) };
                if ent_ptr.is_null() {
                    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    if errno == 0 {
                        break;
                    }
                    return Err(match errno {
                        libc::EACCES | libc::EPERM => DirReadError::AccessDenied(format!(
                            "Permission denied enumerating '{}' (errno {errno}).",
                            dir.display()
                        )),
                        libc::ENXIO => DirReadError::VolumeDisconnected(format!(
                            "Volume disconnected while reading '{}'.",
                            dir.display()
                        )),
                        _ => DirReadError::IoError(format!(
                            "readdir error on '{}' (errno {errno}).",
                            dir.display()
                        )),
                    });
                }

                // SAFETY: `d_name` in `dirent` is NUL-terminated by libc.
                let c_name = unsafe { CStr::from_ptr((*ent_ptr).d_name.as_ptr()) };
                let name_bytes = c_name.to_bytes();
                if name_bytes == b"." || name_bytes == b".." {
                    continue;
                }

                // Stat relative to `dfd` with `AT_SYMLINK_NOFOLLOW` so symlinks are never followed
                // and cloud placeholders are never opened.
                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                let st_rc = unsafe {
                    libc::fstatat(dfd, c_name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW)
                };
                if st_rc != 0 {
                    // Entry vanished or was restricted between `readdir` and `fstatat`; continue safely.
                    continue;
                }

                let name = OsString::from_vec(name_bytes.to_vec());
                let mode_type = st.st_mode & libc::S_IFMT;

                if mode_type == libc::S_IFLNK {
                    if !on_entry(RawDirEntry {
                        name,
                        kind: ScannedNodeKind::SkippedReparse {
                            reason: SkipReason::Symlink,
                            is_directory: false,
                        },
                    }) {
                        break;
                    }
                    continue;
                }

                if mode_type == libc::S_IFDIR {
                    let child_path = dir.join(OsStr::from_bytes(name_bytes));
                    match evaluate_unix_subdir_boundary_with_mounts(
                        os_family,
                        &self.mount_root,
                        &child_path,
                        child_path.as_os_str().as_bytes(),
                        st.st_dev as u64,
                        &self.allowed_devs,
                        &self.nested_mount_paths,
                    ) {
                        UnixDirBoundaryDecision::Traverse => {
                            if !on_entry(RawDirEntry {
                                name,
                                kind: ScannedNodeKind::Directory,
                            }) {
                                break;
                            }
                        }
                        UnixDirBoundaryDecision::SkipDifferentDevice
                        | UnixDirBoundaryDecision::SkipNestedMountPoint
                        | UnixDirBoundaryDecision::SkipPseudoOrHelperMount => {
                            if !on_entry(RawDirEntry {
                                name,
                                kind: ScannedNodeKind::SkippedReparse {
                                    reason: SkipReason::JunctionOrMountPoint,
                                    is_directory: true,
                                },
                            }) {
                                break;
                            }
                        }
                    }
                    continue;
                }

                if mode_type == libc::S_IFREG {
                    let logical_bytes = st.st_size.max(0) as u64;
                    let flags = extract_macos_flags(&st);
                    let sizing = if is_macos_dataless_flag(flags) {
                        FileSizingStrategy::ZeroLocalRecallOnOpen
                    } else {
                        FileSizingStrategy::PrecomputedAllocated {
                            allocated_bytes: compute_posix_allocated_bytes(st.st_blocks as i64),
                        }
                    };

                    if !on_entry(RawDirEntry {
                        name,
                        kind: ScannedNodeKind::RegularFile {
                            logical_bytes,
                            sizing,
                        },
                    }) {
                        break;
                    }
                    continue;
                }

                // Special nodes (`S_IFIFO`, `S_IFSOCK`, `S_IFCHR`, `S_IFBLK`): never open or block on them.
            }

            Ok(())
        }

        fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError> {
            query_unix_allocated_bytes(file_path)
        }
    }

    fn query_unix_cluster_bytes(mount_root: &Path) -> u64 {
        let Ok(c_path) = CString::new(mount_root.as_os_str().as_bytes()) else {
            return 4096;
        };
        // SAFETY: `vfs` is zero-initialized and `c_path` is valid.
        let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut vfs) };
        if rc == 0 {
            let fr = vfs.f_frsize as u64;
            let bs = vfs.f_bsize as u64;
            let unit = if fr > 0 { fr } else { bs };
            unit.clamp(512, 1024 * 1024)
        } else {
            4096
        }
    }

    fn verify_unix_volume_mounted(
        drives: &dyn DriveProvider,
        mount_root: &Path,
        expected_volume_id: &str,
    ) -> bool {
        let Ok(vol) = drives.get_volume(expected_volume_id) else {
            return false;
        };
        Path::new(&vol.mount_point) == mount_root && lstat_path(mount_root).is_ok()
    }

    fn query_unix_allocated_bytes(file_path: &Path) -> Result<u64, FileAllocError> {
        match lstat_path(file_path) {
            Ok(st) => {
                let flags = extract_macos_flags(&st);
                if is_macos_dataless_flag(flags) {
                    Ok(0)
                } else {
                    Ok(compute_posix_allocated_bytes(st.st_blocks as i64))
                }
            }
            Err(errno) if errno == libc::ENOENT => Err(FileAllocError::Vanished),
            Err(errno) if errno == libc::EACCES || errno == libc::EPERM => {
                Err(FileAllocError::AccessDenied)
            }
            Err(errno) if errno == libc::ENXIO => Err(FileAllocError::VolumeDisconnected),
            Err(_) => Err(FileAllocError::IoError),
        }
    }

    pub struct UnixFsEntryReader {
        drives: Arc<dyn DriveProvider>,
    }

    impl UnixFsEntryReader {
        pub fn new(drives: Arc<dyn DriveProvider>) -> Self {
            Self { drives }
        }
    }

    impl FsEntryReader for UnixFsEntryReader {
        fn begin_scan_session(&self, mount_root: &Path) -> Option<Arc<dyn FsEntryReader>> {
            UnixScanSessionReader::open_for_root(Arc::clone(&self.drives), mount_root, None)
                .ok()
                .map(|session| Arc::new(session) as Arc<dyn FsEntryReader>)
        }

        fn query_cluster_bytes(&self, mount_root: &Path) -> u64 {
            query_unix_cluster_bytes(mount_root)
        }

        fn verify_volume_mounted(&self, mount_root: &Path, expected_volume_id: &str) -> bool {
            verify_unix_volume_mounted(self.drives.as_ref(), mount_root, expected_volume_id)
        }

        fn read_directory(
            &self,
            dir: &Path,
            on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
        ) -> Result<(), DirReadError> {
            // Single-directory fallback anchors directly to `dir` itself.
            let session =
                UnixScanSessionReader::open_for_root(Arc::clone(&self.drives), dir, None)?;
            session.read_directory(dir, on_entry)
        }

        fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError> {
            query_unix_allocated_bytes(file_path)
        }
    }
}

#[cfg(unix)]
pub use imp::{UnixFsEntryReader, UnixScanSessionReader};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_posix_allocated_bytes_for_sparse_and_dataless_files_and_enforces_mount_and_firmlink_boundaries(
    ) {
        // 1. Sparse file: 10 GiB apparent size with only 8 allocated 512-byte blocks = 4096 physical bytes!
        assert_eq!(compute_posix_allocated_bytes(8), 4096);
        assert_eq!(compute_posix_allocated_bytes(0), 0);
        assert_eq!(compute_posix_allocated_bytes(-1), 0);

        // 2. macOS `SF_DATALESS` iCloud placeholder flag detection
        assert!(is_macos_dataless_flag(MACOS_SF_DATALESS));
        assert!(!is_macos_dataless_flag(0));
        assert!(is_macos_immutable_flag(MACOS_UF_IMMUTABLE));
        assert!(is_macos_immutable_flag(MACOS_SF_IMMUTABLE));

        // 3. Linux pseudo-filesystem, same-device bind mount, Btrfs subvolume & cross-device boundaries
        let sample_mountinfo = r#"
29 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
95 29 259:2 /home/alice/Shared /srv/shared-bind rw,relatime - ext4 /dev/nvme0n1p2 rw
32 29 0:37 /@home /home rw,relatime shared:2 - btrfs /dev/nvme0n1p3 rw,subvolid=257,subvol=/@home
"#;
        let nested =
            extract_descendant_mounts_from_linux_mountinfo(sample_mountinfo, Path::new("/"));
        assert!(nested.contains(b"/srv/shared-bind".as_slice()));
        assert!(nested.contains(b"/home".as_slice()));
        assert!(!nested.contains(b"/".as_slice()));

        // Same-device bind mount (identical `st_dev = 10`) is STILL skipped via scan-start mount snapshot!
        assert_eq!(
            evaluate_unix_subdir_boundary_with_mounts(
                HostOsFamily::Linux,
                Path::new("/"),
                Path::new("/srv/shared-bind"),
                b"/srv/shared-bind",
                10,
                &[10],
                &nested,
            ),
            UnixDirBoundaryDecision::SkipNestedMountPoint
        );
        // Distinct mounted Btrfs subvolume `/home` is skipped when scanning `/`
        assert_eq!(
            evaluate_unix_subdir_boundary_with_mounts(
                HostOsFamily::Linux,
                Path::new("/"),
                Path::new("/home"),
                b"/home",
                10,
                &[10],
                &nested,
            ),
            UnixDirBoundaryDecision::SkipNestedMountPoint
        );

        assert_eq!(
            evaluate_unix_subdir_boundary(
                HostOsFamily::Linux,
                Path::new("/"),
                Path::new("/proc"),
                10,
                &[10],
            ),
            UnixDirBoundaryDecision::SkipPseudoOrHelperMount
        );
        assert_eq!(
            evaluate_unix_subdir_boundary(
                HostOsFamily::Linux,
                Path::new("/"),
                Path::new("/mnt/usb"),
                99,
                &[10],
            ),
            UnixDirBoundaryDecision::SkipDifferentDevice
        );
        assert_eq!(
            evaluate_unix_subdir_boundary(
                HostOsFamily::Linux,
                Path::new("/"),
                Path::new("/var/tmp"),
                10,
                &[10],
            ),
            UnixDirBoundaryDecision::Traverse
        );

        // 4. macOS APFS firmlink allowance (`/` dev 1 + Data dev 2) while blocking `/System/Volumes` and `/Volumes`
        assert_eq!(
            evaluate_unix_subdir_boundary(
                HostOsFamily::Macos,
                Path::new("/"),
                Path::new("/Users"),
                2,
                &[1, 2],
            ),
            UnixDirBoundaryDecision::Traverse
        );
        assert_eq!(
            evaluate_unix_subdir_boundary(
                HostOsFamily::Macos,
                Path::new("/"),
                Path::new("/System/Volumes"),
                1,
                &[1, 2],
            ),
            UnixDirBoundaryDecision::SkipDifferentDevice
        );
        assert_eq!(
            evaluate_unix_subdir_boundary(
                HostOsFamily::Macos,
                Path::new("/"),
                Path::new("/Volumes/ExternalSSD"),
                5,
                &[1, 2],
            ),
            UnixDirBoundaryDecision::SkipDifferentDevice
        );
    }

    #[cfg(unix)]
    mod native_unix_tests {
        use std::collections::HashSet;
        use std::fs::{self, File};
        use std::io::{Seek, SeekFrom, Write};
        use std::os::unix::ffi::OsStrExt;
        use std::os::unix::fs::symlink;
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Arc;

        use super::super::{UnixFsEntryReader, UnixScanSessionReader};
        use crate::domain::drive::{DriveType, StableIdKind, VolumeInfo, VolumeStatus};
        use crate::domain::error::AppResult;
        #[cfg(target_os = "linux")]
        use crate::domain::platform::HostOsFamily;
        use crate::platform::fs_reader::{DirReadError, FsEntryReader, ScannedNodeKind};
        use crate::platform::DriveProvider;
        use crate::scanner::worker::{execute_volume_scan, ScanJobConfig};

        struct CountingSingleVolumeProvider {
            mount_root: PathBuf,
            volume_id: String,
            list_calls: AtomicUsize,
        }

        impl CountingSingleVolumeProvider {
            fn make_vol(&self) -> VolumeInfo {
                VolumeInfo {
                    volume_id: self.volume_id.clone(),
                    stable_id_kind: StableIdKind::MountFallback,
                    is_stable_id: false,
                    drive_letter: None,
                    mount_point: self.mount_root.to_string_lossy().into_owned(),
                    label: Some("DisposableFixture".into()),
                    display_name: format!("DisposableFixture ({})", self.mount_root.display()),
                    file_system: Some("tmpfs".into()),
                    drive_type: DriveType::Fixed,
                    is_removable: false,
                    status: VolumeStatus::Ready,
                    capacity: None,
                    caller_available_free_bytes: None,
                    unavailable_reason: None,
                    status_message: None,
                    observed_at: "2026-12-15T18:00:00Z".into(),
                    container_id: None,
                    capacity_note: None,
                    is_case_sensitive: Some(true),
                }
            }
        }

        impl DriveProvider for CountingSingleVolumeProvider {
            fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>> {
                self.list_calls.fetch_add(1, Ordering::Relaxed);
                Ok(vec![self.make_vol()])
            }
        }

        #[test]
        fn native_anchored_unix_scan_blocks_ancestor_symlink_substitution_nested_mount_and_counts_sparse_files(
        ) {
            let tmp = tempfile::tempdir().expect("tempdir");
            let scan_root = tmp.path().join("scan_root");
            let outside = tmp.path().join("outside_secret");
            fs::create_dir_all(scan_root.join("alpha/beta/gamma")).expect("mkdir tree");
            fs::create_dir_all(scan_root.join("nested_bind_mount")).expect("mkdir bind");
            fs::create_dir_all(&outside).expect("mkdir outside");

            fs::write(outside.join("secret.bin"), vec![0xAA; 8192]).expect("write outside");
            fs::write(
                scan_root.join("nested_bind_mount/dup.bin"),
                vec![0xBB; 4096],
            )
            .expect("write bind");
            fs::write(scan_root.join("alpha/beta/gamma/ok.txt"), b"hello").expect("write ok");

            // Create a real sparse file: 1 MiB logical size with a huge hole (only final byte written)
            let sparse_path = scan_root.join("sparse.img");
            {
                let mut f = File::create(&sparse_path).expect("create sparse");
                f.seek(SeekFrom::Start(1_048_575)).expect("seek sparse");
                f.write_all(&[1u8]).expect("write sparse tail");
            }

            // Create a deep symlink pointing outside `scan_root`
            symlink(&outside, scan_root.join("alpha/escape_link")).expect("create deep symlink");

            let drives = Arc::new(CountingSingleVolumeProvider {
                mount_root: scan_root.clone(),
                volume_id: "mount:disposable-test".into(),
                list_calls: AtomicUsize::new(0),
            });

            // Simulate a same-device bind mount recorded in the scan-start mount snapshot
            let mut nested_mounts = HashSet::new();
            nested_mounts.insert(
                scan_root
                    .join("nested_bind_mount")
                    .as_os_str()
                    .as_bytes()
                    .to_vec(),
            );

            let session = Arc::new(
                UnixScanSessionReader::open_for_root(
                    Arc::clone(&drives) as Arc<dyn DriveProvider>,
                    &scan_root,
                    Some(nested_mounts),
                )
                .expect("open anchored scan session"),
            );

            // 1. Run full bounded scan: deep symlink AND same-device nested mount must be skipped,
            //    outside bytes must NOT be counted, and sparse file logical size must be exact (1 MiB)
            //    while allocated bytes reflect kernel blocks (< 1 MiB on sparse-capable filesystems).
            let out = execute_volume_scan(
                ScanJobConfig {
                    scan_id: "unix-native-scan-1".into(),
                    volume_id: "mount:disposable-test".into(),
                    mount_point: scan_root.clone(),
                    is_removable: false,
                    worker_threads_override: Some(2),
                },
                Arc::clone(&session) as Arc<dyn FsEntryReader>,
                Arc::new(AtomicBool::new(false)),
                || None,
                |_| {},
            );
            assert_eq!(
                out.summary.files_count, 2,
                "only ok.txt and sparse.img should be scanned"
            );
            assert_eq!(out.summary.scanned_logical_bytes, 1_048_576 + 5);
            assert!(
                out.summary.skipped_reparse_count >= 2,
                "both deep symlink and same-device nested mount must be recorded as skipped boundaries"
            );
            assert!(
                drives.list_calls.load(Ordering::Relaxed) <= 2,
                "scan must NOT re-enumerate mounts per directory"
            );

            // 2. Concurrent ancestor symlink substitution test:
            //    Replace `alpha/beta` (an intermediate ancestor of `alpha/beta/gamma`) with a symlink
            //    pointing to `outside_secret` (creating `outside_secret/gamma/secret.bin` too), and
            //    verify anchored `openat(..., O_NOFOLLOW)` refuses BOTH `alpha/beta` AND `alpha/beta/gamma`!
            fs::create_dir_all(outside.join("gamma")).expect("mkdir outside/gamma");
            fs::write(outside.join("gamma/escape.bin"), vec![0xCC; 2048]).expect("write escape");
            fs::remove_dir_all(scan_root.join("alpha/beta")).expect("remove real beta");
            symlink(&outside, scan_root.join("alpha/beta")).expect("swap beta to outside symlink");

            let mut leaked_entries = Vec::new();
            let ancestor_err = session
                .read_directory(&scan_root.join("alpha/beta/gamma"), &mut |ent| {
                    leaked_entries.push(ent.name);
                    true
                })
                .expect_err("anchored openat must refuse swapped intermediate ancestor symlink");
            assert!(matches!(ancestor_err, DirReadError::IoError(_)));
            assert!(
                leaked_entries.is_empty(),
                "must read zero entries through swapped ancestor symlink"
            );

            let leaf_err = session
                .read_directory(&scan_root.join("alpha/beta"), &mut |ent| {
                    leaked_entries.push(ent.name);
                    true
                })
                .expect_err("anchored openat must refuse swapped leaf symlink");
            assert!(matches!(leaf_err, DirReadError::IoError(_)));
            assert!(leaked_entries.is_empty());

            // Also verify direct reader refuses escape outside `scan_root`
            let mut outside_entries = Vec::new();
            let outside_err = session
                .read_directory(&outside, &mut |ent| {
                    outside_entries.push(ent.name);
                    true
                })
                .expect_err("anchored reader must reject path outside scan_root");
            assert!(matches!(outside_err, DirReadError::IoError(_)));
            assert!(outside_entries.is_empty());

            // 3. Verify `UnixFsEntryReader::begin_scan_session` returns a live anchored session
            let reader = UnixFsEntryReader::new(drives as Arc<dyn DriveProvider>);
            let auto_session = reader.begin_scan_session(&scan_root);
            assert!(auto_session.is_some());
            let mut saw_sparse = false;
            auto_session
                .unwrap()
                .read_directory(&scan_root, &mut |ent| {
                    if ent.name == "sparse.img" {
                        if let ScannedNodeKind::RegularFile { logical_bytes, .. } = ent.kind {
                            assert_eq!(logical_bytes, 1_048_576);
                            saw_sparse = true;
                        }
                    }
                    true
                })
                .expect("read root via auto session");
            assert!(saw_sparse);
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn native_linux_scan_preserves_distinct_case_sensitive_and_non_utf8_filenames_without_collision(
        ) {
            use std::ffi::OsStr;

            let tmp = tempfile::tempdir().expect("tempdir");
            let root = tmp.path().join("linux_names");
            fs::create_dir_all(&root).expect("mkdir");

            // Case-sensitive siblings on Linux
            fs::write(root.join("Report.tar"), vec![1u8; 2048]).expect("write Report.tar");
            fs::write(root.join("report.tar"), vec![2u8; 1024]).expect("write report.tar");

            // Distinct non-UTF-8 Linux filenames that would collide under naive `to_string_lossy()`!
            let non_utf8_a = root.join(OsStr::from_bytes(b"raw_\x80_file.dat"));
            let non_utf8_b = root.join(OsStr::from_bytes(b"raw_\xff_file.dat"));
            fs::write(&non_utf8_a, vec![3u8; 4096]).expect("write non-utf8 A");
            fs::write(&non_utf8_b, vec![4u8; 8192]).expect("write non-utf8 B");

            let drives = Arc::new(CountingSingleVolumeProvider {
                mount_root: root.clone(),
                volume_id: "mount:linux-names".into(),
                list_calls: AtomicUsize::new(0),
            });
            let reader = Arc::new(UnixFsEntryReader::new(drives as Arc<dyn DriveProvider>));

            let out = execute_volume_scan(
                ScanJobConfig {
                    scan_id: "linux-names-scan".into(),
                    volume_id: "mount:linux-names".into(),
                    mount_point: root.clone(),
                    is_removable: false,
                    worker_threads_override: Some(1),
                },
                reader,
                Arc::new(AtomicBool::new(false)),
                || None,
                |_| {},
            );

            assert_eq!(out.summary.files_count, 4);
            assert_eq!(out.summary.scanned_logical_bytes, 2048 + 1024 + 4096 + 8192);

            let tree = out.tree_index.expect("tree index");
            let file_names: Vec<&str> = tree.dirs[0]
                .direct_files
                .iter()
                .map(|f| f.name.as_str())
                .collect();
            assert_eq!(
                file_names.len(),
                4,
                "all 4 files must remain distinct entries"
            );
            assert!(file_names.contains(&"Report.tar"));
            assert!(file_names.contains(&"report.tar"));

            let non_utf8_entries: Vec<&&str> = file_names
                .iter()
                .filter(|n| n.contains("[non-utf8:"))
                .collect();
            assert_eq!(
                non_utf8_entries.len(),
                2,
                "both non-UTF-8 filenames must carry distinct lossless hex tags"
            );
            assert_ne!(non_utf8_entries[0], non_utf8_entries[1]);

            // Safety policy must fail closed on non-UTF-8 placeholder paths!
            let fake_placeholder_path = format!("/home/tester/{}", non_utf8_entries[0]);
            assert!(
                crate::cleanup::safety_policy::validate_raw_path_hygiene_for_os(
                    &fake_placeholder_path,
                    HostOsFamily::Linux
                )
                .is_err()
            );
        }
    }
}
