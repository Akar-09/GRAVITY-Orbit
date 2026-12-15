use std::path::Path;

/// Encodes an absolute POSIX path as an RFC-3986 `file:///...` URI without shell metacharacters,
/// suitable for passing directly as an `argv` item to `org.freedesktop.FileManager1.ShowItems`.
pub fn encode_posix_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut uri = String::with_capacity(raw.len() + 16);
    uri.push_str("file://");
    for b in raw.as_bytes() {
        let ch = *b;
        let is_unreserved =
            ch.is_ascii_alphanumeric() || matches!(ch, b'/' | b'-' | b'_' | b'.' | b'~');
        if is_unreserved {
            uri.push(ch as char);
        } else {
            uri.push_str(&format!("%{ch:02X}"));
        }
    }
    uri
}

#[cfg(unix)]
#[allow(clippy::unnecessary_cast)] // POSIX `libc::stat` field widths vary across Linux and macOS targets
mod imp {
    use std::ffi::{CStr, CString, OsString};
    use std::io::Read;
    use std::os::unix::ffi::{OsStrExt, OsStringExt};
    use std::os::unix::io::FromRawFd;
    use std::path::{Component, Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::sync::Arc;

    #[cfg(not(target_os = "macos"))]
    use super::encode_posix_file_uri;
    use crate::domain::platform::{
        has_non_utf8_placeholder_marker, is_same_or_descendant_key, normalize_path_key_for_os,
        unix_timespec_to_filetime_100ns, HostOsFamily,
    };
    use crate::platform::cleanup_fs::{
        CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe, ResolvedCanonicalPaths,
        VerifiedMoveOutcome, VerifiedMoveTarget, VerifiedRegularFileTarget,
    };
    use crate::platform::unix_fs::{
        compute_posix_allocated_bytes, is_macos_dataless_flag, is_macos_immutable_flag,
    };
    use crate::platform::DriveProvider;

    pub struct UnixCleanupFs {
        drives: Arc<dyn DriveProvider>,
    }

    impl UnixCleanupFs {
        pub fn new(drives: Arc<dyn DriveProvider>) -> Self {
            Self { drives }
        }

        fn lstat_raw(path: &Path) -> Result<libc::stat, CleanupFsError> {
            let c_path = CString::new(path.as_os_str().as_bytes())
                .map_err(|_| CleanupFsError::ProtectedOrUnsafe("Path contains NUL byte.".into()))?;
            // SAFETY: `st` is zero-initialized and `c_path` is NUL-terminated.
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            let rc = unsafe { libc::lstat(c_path.as_ptr(), &mut st) };
            if rc != 0 {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                return Err(match errno {
                    libc::ENOENT | libc::ENOTDIR => CleanupFsError::NotFound,
                    libc::EACCES | libc::EPERM => CleanupFsError::AccessDenied(format!(
                        "Permission denied inspecting '{}'.",
                        path.display()
                    )),
                    _ => CleanupFsError::Io(format!(
                        "lstat failed on '{}' (errno {errno}).",
                        path.display()
                    )),
                });
            }
            Ok(st)
        }

        #[cfg(target_os = "linux")]
        fn stat_mtime_ctime_100ns(st: &libc::stat) -> (u64, u64) {
            let mtime = unix_timespec_to_filetime_100ns(st.st_mtime, st.st_mtime_nsec);
            (mtime, 0)
        }

        #[cfg(target_os = "macos")]
        fn stat_mtime_ctime_100ns(st: &libc::stat) -> (u64, u64) {
            let mtime = unix_timespec_to_filetime_100ns(st.st_mtime, st.st_mtime_nsec);
            let btime = unix_timespec_to_filetime_100ns(st.st_birthtime, st.st_birthtime_nsec);
            (mtime, btime)
        }

        #[cfg(target_os = "macos")]
        fn stat_macos_flags(st: &libc::stat) -> u32 {
            st.st_flags
        }

        #[cfg(not(target_os = "macos"))]
        fn stat_macos_flags(_st: &libc::stat) -> u32 {
            0
        }
    }

    struct DirGuard(*mut libc::DIR);

    impl Drop for DirGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    libc::closedir(self.0);
                }
            }
        }
    }

    impl CleanupFsOps for UnixCleanupFs {
        fn resolve_volume_for_path(
            &self,
            path: &Path,
        ) -> Result<(String, PathBuf), CleanupFsError> {
            if !path.is_absolute() {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "Path must be an absolute POSIX path.".into(),
                ));
            }
            let os_family = HostOsFamily::current();
            let path_key = normalize_path_key_for_os(path, os_family);
            let vols = self
                .drives
                .list_volumes()
                .map_err(|e| CleanupFsError::Io(e.to_string()))?;

            let mut best: Option<(usize, String, PathBuf)> = None;
            for v in vols {
                let mp = PathBuf::from(&v.mount_point);
                let mk = normalize_path_key_for_os(&mp, os_family);
                if is_same_or_descendant_key(&path_key, &mk) {
                    let score = mk.len();
                    let take_candidate = match best.as_ref() {
                        None => true,
                        Some((best_len, _, _)) => score >= *best_len,
                    };
                    if take_candidate {
                        best = Some((score, v.volume_id, mp));
                    }
                }
            }

            best.map(|(_, vid, mp)| (vid, mp)).ok_or_else(|| {
                CleanupFsError::Io(format!(
                    "Could not match '{}' to any mounted local volume.",
                    path.display()
                ))
            })
        }

        fn verify_no_reparse_ancestors(
            &self,
            path: &Path,
            stop_at_mount: &Path,
        ) -> Result<(), CleanupFsError> {
            use std::os::fd::OwnedFd;

            let path_str = path.to_string_lossy();
            if has_non_utf8_placeholder_marker(&path_str) {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "Path contains non-UTF-8 placeholders and cannot be verified safely.".into(),
                ));
            }
            let os_family = HostOsFamily::current();
            let mount_key = normalize_path_key_for_os(stop_at_mount, os_family);
            let path_key = normalize_path_key_for_os(path, os_family);
            if !is_same_or_descendant_key(&path_key, &mount_key) {
                return Err(CleanupFsError::CrossVolumeNotAllowed);
            }
            let rel = path
                .strip_prefix(stop_at_mount)
                .map_err(|_| CleanupFsError::CrossVolumeNotAllowed)?;

            // Anchor traversal at `stop_at_mount` and walk every intermediate component with
            // `openat(..., O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)` so concurrent ancestor
            // symlink replacement cannot redirect resolution outside `stop_at_mount`.
            let c_mount = CString::new(stop_at_mount.as_os_str().as_bytes()).map_err(|_| {
                CleanupFsError::ProtectedOrUnsafe("Mount path contains NUL byte.".into())
            })?;
            let root_raw = unsafe {
                libc::open(
                    c_mount.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
                )
            };
            if root_raw < 0 {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                return Err(match errno {
                    libc::ENOENT | libc::ENOTDIR => CleanupFsError::NotFound,
                    libc::EACCES | libc::EPERM => {
                        CleanupFsError::AccessDenied(stop_at_mount.display().to_string())
                    }
                    _ => CleanupFsError::Io(format!(
                        "Failed opening mount root '{}' (errno {errno}).",
                        stop_at_mount.display()
                    )),
                });
            }
            // SAFETY: `root_raw` is a freshly opened owned file descriptor.
            let mut cur_fd = unsafe { OwnedFd::from_raw_fd(root_raw) };
            let mut cur_path = stop_at_mount.to_path_buf();

            let comps: Vec<Component<'_>> = rel.components().collect();
            for (idx, comp) in comps.iter().enumerate() {
                let seg = match comp {
                    Component::Normal(s) => *s,
                    Component::RootDir => continue,
                    Component::CurDir | Component::ParentDir | Component::Prefix(_) => {
                        return Err(CleanupFsError::ProtectedOrUnsafe(
                            "Relative or prefix path components are not permitted.".into(),
                        ));
                    }
                };
                cur_path.push(seg);
                let c_seg = CString::new(seg.as_bytes()).map_err(|_| {
                    CleanupFsError::ProtectedOrUnsafe("Path component contains NUL byte.".into())
                })?;

                let is_last = idx + 1 == comps.len();
                if is_last {
                    let mut st: libc::stat = unsafe { std::mem::zeroed() };
                    let rc = unsafe {
                        libc::fstatat(
                            std::os::fd::AsRawFd::as_raw_fd(&cur_fd),
                            c_seg.as_ptr(),
                            &mut st,
                            libc::AT_SYMLINK_NOFOLLOW,
                        )
                    };
                    if rc != 0 {
                        let errno = std::io::Error::last_os_error()
                            .raw_os_error()
                            .unwrap_or(libc::EIO);
                        return match errno {
                            libc::ENOENT | libc::ENOTDIR => Ok(()),
                            libc::EACCES | libc::EPERM => {
                                Err(CleanupFsError::AccessDenied(cur_path.display().to_string()))
                            }
                            _ => Err(CleanupFsError::Io(format!(
                                "fstatat failed on '{}' (errno {errno}).",
                                cur_path.display()
                            ))),
                        };
                    }
                    if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                        return Err(CleanupFsError::ReparsePointDetected(
                            cur_path.display().to_string(),
                        ));
                    }
                } else {
                    let next_raw = unsafe {
                        libc::openat(
                            std::os::fd::AsRawFd::as_raw_fd(&cur_fd),
                            c_seg.as_ptr(),
                            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                        )
                    };
                    if next_raw < 0 {
                        let errno = std::io::Error::last_os_error()
                            .raw_os_error()
                            .unwrap_or(libc::EIO);
                        return Err(match errno {
                            libc::ELOOP => {
                                CleanupFsError::ReparsePointDetected(cur_path.display().to_string())
                            }
                            libc::ENOTDIR => {
                                let mut probe_st: libc::stat = unsafe { std::mem::zeroed() };
                                let probe_rc = unsafe {
                                    libc::fstatat(
                                        std::os::fd::AsRawFd::as_raw_fd(&cur_fd),
                                        c_seg.as_ptr(),
                                        &mut probe_st,
                                        libc::AT_SYMLINK_NOFOLLOW,
                                    )
                                };
                                if probe_rc == 0
                                    && (probe_st.st_mode & libc::S_IFMT) == libc::S_IFLNK
                                {
                                    CleanupFsError::ReparsePointDetected(
                                        cur_path.display().to_string(),
                                    )
                                } else {
                                    CleanupFsError::NotFound
                                }
                            }
                            libc::ENOENT => CleanupFsError::NotFound,
                            libc::EACCES | libc::EPERM => {
                                CleanupFsError::AccessDenied(cur_path.display().to_string())
                            }
                            _ => CleanupFsError::Io(format!(
                                "openat failed on ancestor '{}' (errno {errno}).",
                                cur_path.display()
                            )),
                        });
                    }
                    // SAFETY: `next_raw` is a freshly opened owned file descriptor.
                    cur_fd = unsafe { OwnedFd::from_raw_fd(next_raw) };
                }
            }
            Ok(())
        }

        fn resolve_canonical_path_within_mount(
            &self,
            path: &Path,
            mount_root: &Path,
        ) -> Result<ResolvedCanonicalPaths, CleanupFsError> {
            self.verify_no_reparse_ancestors(path, mount_root)?;
            let st = Self::lstat_raw(path)?;
            if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                return Err(CleanupFsError::ReparsePointDetected(
                    path.display().to_string(),
                ));
            }

            let canonical = std::fs::canonicalize(path).map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => CleanupFsError::NotFound,
                std::io::ErrorKind::PermissionDenied => CleanupFsError::AccessDenied(e.to_string()),
                _ => CleanupFsError::Io(e.to_string()),
            })?;

            // On macOS, `/tmp` -> `/private/tmp` and `/Users` firmlink canonicalizes cleanly;
            // verify the canonical target still belongs to the same mounted volume!
            let (orig_vid, _) = self.resolve_volume_for_path(mount_root)?;
            let (canon_vid, _) = self.resolve_volume_for_path(&canonical)?;
            if canon_vid != orig_vid {
                return Err(CleanupFsError::CrossVolumeNotAllowed);
            }

            Ok(ResolvedCanonicalPaths {
                mount_anchored_path: canonical.clone(),
                host_final_path: canonical,
            })
        }

        fn probe_entry(
            &self,
            path: &Path,
            _cluster_bytes: u64,
            _check_exclusive: bool,
        ) -> Result<CleanupNodeProbe, CleanupFsError> {
            let st = match Self::lstat_raw(path) {
                Ok(s) => s,
                Err(CleanupFsError::NotFound) => {
                    return Ok(CleanupNodeProbe {
                        exists: false,
                        is_dir: false,
                        is_reparse: false,
                        is_name_surrogate_reparse: false,
                        is_cloud_recall: false,
                        is_system: false,
                        is_readonly: false,
                        is_immutable: false,
                        is_in_use: false,
                        logical_bytes: 0,
                        allocated_bytes: 0,
                        modified_time_100ns: 0,
                        creation_time_100ns: 0,
                        file_id: None,
                        hardlink_count: 0,
                        owner_uid: None,
                    });
                }
                Err(err) => return Err(err),
            };

            let mode_type = st.st_mode & libc::S_IFMT;
            let is_symlink = mode_type == libc::S_IFLNK;
            let is_dir = mode_type == libc::S_IFDIR;
            let is_special = !is_symlink && !is_dir && mode_type != libc::S_IFREG;
            let flags = Self::stat_macos_flags(&st);
            let is_cloud_recall = is_macos_dataless_flag(flags);
            let is_immutable = is_macos_immutable_flag(flags);
            let (mtime_100ns, ctime_100ns) = Self::stat_mtime_ctime_100ns(&st);
            let logical_bytes = if is_dir { 0 } else { st.st_size.max(0) as u64 };
            let allocated_bytes = if is_dir || is_cloud_recall {
                0
            } else {
                compute_posix_allocated_bytes(st.st_blocks as i64)
            };

            Ok(CleanupNodeProbe {
                exists: true,
                is_dir,
                is_reparse: is_symlink,
                is_name_surrogate_reparse: is_symlink,
                is_cloud_recall,
                is_system: is_special,
                is_readonly: (st.st_mode & 0o222) == 0,
                is_immutable,
                is_in_use: false,
                logical_bytes,
                allocated_bytes,
                modified_time_100ns: mtime_100ns,
                creation_time_100ns: ctime_100ns,
                file_id: Some((st.st_dev as u64, st.st_ino as u64)),
                hardlink_count: (st.st_nlink as u64).min(u32::MAX as u64) as u32,
                owner_uid: Some(st.st_uid),
            })
        }

        fn probe_delete_permission(&self, path: &Path) -> Result<(), CleanupFsError> {
            let st = Self::lstat_raw(path)?;
            if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                return Err(CleanupFsError::ReparsePointDetected(
                    path.display().to_string(),
                ));
            }
            let euid = unsafe { libc::geteuid() };
            if st.st_uid != euid {
                return Err(CleanupFsError::AccessDenied(
                    "File is owned by a different user account.".into(),
                ));
            }
            let Some(parent) = path.parent() else {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "Root path cannot be removed.".into(),
                ));
            };
            let c_parent = CString::new(parent.as_os_str().as_bytes())
                .map_err(|_| CleanupFsError::ProtectedOrUnsafe("Invalid parent path.".into()))?;
            // SAFETY: `c_parent` is NUL-terminated; `W_OK | X_OK` checks directory unlink permission.
            let rc = unsafe { libc::access(c_parent.as_ptr(), libc::W_OK | libc::X_OK) };
            if rc != 0 {
                return Err(CleanupFsError::AccessDenied(
                    "Current user does not have write permission on parent directory.".into(),
                ));
            }
            Ok(())
        }

        fn list_dir_entries(
            &self,
            dir: &Path,
            on_entry: &mut dyn FnMut(CleanupChildEntry) -> bool,
        ) -> Result<(), CleanupFsError> {
            let c_dir = CString::new(dir.as_os_str().as_bytes())
                .map_err(|_| CleanupFsError::ProtectedOrUnsafe("NUL byte in path.".into()))?;
            let fd = unsafe {
                libc::open(
                    c_dir.as_ptr(),
                    libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                let errno = std::io::Error::last_os_error()
                    .raw_os_error()
                    .unwrap_or(libc::EIO);
                return Err(match errno {
                    libc::ENOENT | libc::ENOTDIR => CleanupFsError::NotFound,
                    libc::EACCES | libc::EPERM => {
                        CleanupFsError::AccessDenied(dir.display().to_string())
                    }
                    libc::ELOOP => CleanupFsError::ReparsePointDetected(dir.display().to_string()),
                    _ => CleanupFsError::Io(format!(
                        "Failed opening directory '{}' (errno {errno}).",
                        dir.display()
                    )),
                });
            }

            let dir_ptr = unsafe { libc::fdopendir(fd) };
            if dir_ptr.is_null() {
                unsafe {
                    libc::close(fd);
                }
                return Err(CleanupFsError::Io(format!(
                    "fdopendir failed on '{}'.",
                    dir.display()
                )));
            }
            let guard = DirGuard(dir_ptr);
            let dfd = unsafe { libc::dirfd(guard.0) };

            loop {
                let ent_ptr = unsafe { libc::readdir(guard.0) };
                if ent_ptr.is_null() {
                    break;
                }
                let c_name = unsafe { CStr::from_ptr((*ent_ptr).d_name.as_ptr()) };
                let name_bytes = c_name.to_bytes();
                if name_bytes == b"." || name_bytes == b".." {
                    continue;
                }

                let mut st: libc::stat = unsafe { std::mem::zeroed() };
                if unsafe {
                    libc::fstatat(dfd, c_name.as_ptr(), &mut st, libc::AT_SYMLINK_NOFOLLOW)
                } != 0
                {
                    continue;
                }

                let mode_type = st.st_mode & libc::S_IFMT;
                let is_symlink = mode_type == libc::S_IFLNK;
                let is_dir = mode_type == libc::S_IFDIR;
                let is_special = !is_symlink && !is_dir && mode_type != libc::S_IFREG;
                let flags = Self::stat_macos_flags(&st);
                let (mtime_100ns, ctime_100ns) = Self::stat_mtime_ctime_100ns(&st);

                let child = CleanupChildEntry {
                    name: OsString::from_vec(name_bytes.to_vec()),
                    is_dir,
                    is_reparse: is_symlink,
                    is_name_surrogate_reparse: is_symlink,
                    is_cloud_recall: is_macos_dataless_flag(flags),
                    is_system: is_special || is_macos_immutable_flag(flags),
                    is_readonly: (st.st_mode & 0o222) == 0,
                    needs_compressed_size_probe: false,
                    logical_bytes: if is_dir { 0 } else { st.st_size.max(0) as u64 },
                    modified_time_100ns: mtime_100ns,
                    creation_time_100ns: ctime_100ns,
                };
                if !on_entry(child) {
                    break;
                }
            }
            Ok(())
        }

        fn query_compressed_file_bytes(&self, file_path: &Path) -> Option<u64> {
            let st = Self::lstat_raw(file_path).ok()?;
            Some(compute_posix_allocated_bytes(st.st_blocks as i64))
        }

        fn read_small_text_prefix(&self, file_path: &Path, max_bytes: usize) -> Option<String> {
            let cap = max_bytes.min(65_536);
            let c_path = CString::new(file_path.as_os_str().as_bytes()).ok()?;
            let fd = unsafe {
                libc::open(
                    c_path.as_ptr(),
                    libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            if fd < 0 {
                return None;
            }
            // SAFETY: `fd` is freshly opened and owned exclusively by `file`.
            let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
            let meta = file.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mut buf = Vec::with_capacity(cap.min(4096));
            file.by_ref().take(cap as u64).read_to_end(&mut buf).ok()?;
            Some(String::from_utf8_lossy(&buf).into_owned())
        }

        fn ensure_plain_dir_all(
            &self,
            _dir: &Path,
            _stop_at_mount: &Path,
        ) -> Result<(), CleanupFsError> {
            Err(CleanupFsError::ProtectedOrUnsafe(
                "Quarantine directory creation is disabled in fail-closed read-only mode on Unix targets."
                    .into(),
            ))
        }

        fn move_verified_entry_same_volume(
            &self,
            _src: &Path,
            _dst: &Path,
            _expected: &VerifiedMoveTarget,
        ) -> Result<VerifiedMoveOutcome, CleanupFsError> {
            Err(CleanupFsError::ProtectedOrUnsafe(
                "Quarantine file moves are disabled in fail-closed read-only mode on Unix targets."
                    .into(),
            ))
        }

        fn delete_verified_regular_file(
            &self,
            _path: &Path,
            _expected: &VerifiedRegularFileTarget,
        ) -> Result<(), CleanupFsError> {
            Err(CleanupFsError::ProtectedOrUnsafe(
                "In-app permanent file deletion is disabled in fail-closed read-only mode on Unix targets."
                    .into(),
            ))
        }

        fn pick_folder_dialog(&self, title: &str) -> Option<PathBuf> {
            let clean_title = if title.trim().is_empty() {
                "Select Folder"
            } else {
                title.trim()
            };

            #[cfg(target_os = "macos")]
            {
                // Pass prompt via environment variable so `clean_title` is NEVER interpolated into AppleScript source.
                let out = Command::new("/usr/bin/osascript")
                    .env("GRAVITY_PICKER_PROMPT", clean_title)
                    .arg("-e")
                    .arg("POSIX path of (choose folder with prompt (system attribute \"GRAVITY_PICKER_PROMPT\"))")
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                    .ok()?;
                if !out.status.success() {
                    return None;
                }
                let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
                if picked.starts_with('/') {
                    return Some(PathBuf::from(picked));
                }
                None
            }

            #[cfg(not(target_os = "macos"))]
            {
                if let Ok(out) = Command::new("zenity")
                    .arg("--file-selection")
                    .arg("--directory")
                    .arg(format!("--title={clean_title}"))
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                {
                    if out.status.success() {
                        let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if picked.starts_with('/') {
                            return Some(PathBuf::from(picked));
                        }
                    }
                }
                if let Ok(out) = Command::new("kdialog")
                    .arg("--getexistingdirectory")
                    .arg(".")
                    .arg("--title")
                    .arg(clean_title)
                    .stdin(Stdio::null())
                    .stderr(Stdio::null())
                    .output()
                {
                    if out.status.success() {
                        let picked = String::from_utf8_lossy(&out.stdout).trim().to_string();
                        if picked.starts_with('/') {
                            return Some(PathBuf::from(picked));
                        }
                    }
                }
                None
            }
        }

        fn reveal_in_file_explorer(
            &self,
            path: &Path,
            select_item: bool,
        ) -> Result<(), CleanupFsError> {
            if has_non_utf8_placeholder_marker(&path.to_string_lossy()) {
                return Err(CleanupFsError::ProtectedOrUnsafe(
                    "Cannot reveal a path containing non-UTF-8 display placeholders.".into(),
                ));
            }
            let st = Self::lstat_raw(path)?;
            if (st.st_mode & libc::S_IFMT) == libc::S_IFLNK {
                return Err(CleanupFsError::ReparsePointDetected(
                    path.display().to_string(),
                ));
            }
            let is_dir = (st.st_mode & libc::S_IFMT) == libc::S_IFDIR;

            #[cfg(target_os = "macos")]
            {
                let mut cmd = Command::new("/usr/bin/open");
                if select_item && !is_dir {
                    cmd.arg("-R").arg(path);
                } else if !select_item && !is_dir {
                    let parent = path.parent().unwrap_or(Path::new("/"));
                    cmd.arg(parent);
                } else {
                    cmd.arg(path);
                }
                cmd.stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| {
                        CleanupFsError::Io(format!("Failed launching Finder reveal: {e}"))
                    })?;
                Ok(())
            }

            #[cfg(not(target_os = "macos"))]
            {
                if select_item && !is_dir {
                    let uri = encode_posix_file_uri(path);
                    let array_arg = format!("['{uri}']");
                    if let Ok(status) = Command::new("gdbus")
                        .args([
                            "call",
                            "--session",
                            "--dest",
                            "org.freedesktop.FileManager1",
                            "--object-path",
                            "/org/freedesktop/FileManager1",
                            "--method",
                            "org.freedesktop.FileManager1.ShowItems",
                            &array_arg,
                            "",
                        ])
                        .stdin(Stdio::null())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .status()
                    {
                        if status.success() {
                            return Ok(());
                        }
                    }
                }

                let open_dir = if is_dir {
                    path
                } else {
                    path.parent().unwrap_or(Path::new("/"))
                };
                Command::new("xdg-open")
                    .arg(open_dir)
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| {
                        CleanupFsError::Io(format!(
                            "Failed launching Linux File Manager via xdg-open: {e}"
                        ))
                    })?;
                Ok(())
            }
        }
    }
}

#[cfg(unix)]
pub use imp::UnixCleanupFs;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encodes_posix_file_uris_safely_without_unescaped_quotes_or_spaces() {
        let p = Path::new("/home/alice/Videos/My Clip '2026' #1.mp4");
        assert_eq!(
            encode_posix_file_uri(p),
            "file:///home/alice/Videos/My%20Clip%20%272026%27%20%231.mp4"
        );
    }

    #[cfg(unix)]
    #[test]
    fn native_unix_cleanup_fs_rejects_ancestor_symlink_and_refuses_destructive_mutations_fail_closed(
    ) {
        use std::fs;
        use std::os::unix::fs::symlink;
        use std::sync::Arc;

        use crate::domain::drive::{DriveType, StableIdKind, VolumeInfo, VolumeStatus};
        use crate::platform::cleanup_fs::{
            CleanupFsError, CleanupFsOps, VerifiedMoveEntryKind, VerifiedMoveTarget,
            VerifiedRegularFileTarget,
        };
        use crate::platform::provider::mock::MockDriveProvider;
        use crate::platform::DriveProvider;

        let tmp = tempfile::tempdir().expect("tempdir");
        let mount_root = tmp.path().join("vol_root");
        let outside = tmp.path().join("outside");
        fs::create_dir_all(mount_root.join("safe/nested")).expect("mkdir safe");
        fs::create_dir_all(&outside).expect("mkdir outside");
        let target_file = mount_root.join("safe/nested/keep.dat");
        fs::write(&target_file, b"precious-bytes").expect("write target");
        fs::write(outside.join("outside.dat"), b"outside").expect("write outside");

        let vol = VolumeInfo {
            volume_id: "mount:unix-cleanup-test".into(),
            stable_id_kind: StableIdKind::MountFallback,
            is_stable_id: false,
            drive_letter: None,
            mount_point: mount_root.to_string_lossy().into_owned(),
            label: Some("TestVol".into()),
            display_name: "TestVol".into(),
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
        };
        let drives: Arc<dyn DriveProvider> = Arc::new(MockDriveProvider::new(vec![vol]));
        let ops = UnixCleanupFs::new(drives);

        // 1. Clean ancestor chain passes anchored `openat(..., O_NOFOLLOW)` verification
        ops.verify_no_reparse_ancestors(&target_file, &mount_root)
            .expect("clean chain passes");

        // 2. Destructive calls ALWAYS fail closed on Unix and leave target bytes intact!
        let del_err = ops
            .delete_verified_regular_file(
                &target_file,
                &VerifiedRegularFileTarget {
                    volume_id: "mount:unix-cleanup-test".into(),
                    mount_root: mount_root.clone(),
                    logical_bytes: 14,
                    modified_time_100ns: 1,
                    creation_time_100ns: 0,
                    file_id: (1, 1),
                    require_single_hardlink: true,
                },
            )
            .expect_err("delete must fail closed on Unix");
        assert!(matches!(del_err, CleanupFsError::ProtectedOrUnsafe(_)));

        let move_err = ops
            .move_verified_entry_same_volume(
                &target_file,
                &mount_root.join("vault_dst"),
                &VerifiedMoveTarget {
                    volume_id: "mount:unix-cleanup-test".into(),
                    mount_root: mount_root.clone(),
                    kind: VerifiedMoveEntryKind::RegularFile {
                        logical_bytes: 14,
                        modified_time_100ns: 1,
                        creation_time_100ns: 0,
                        file_id: (1, 1),
                        require_single_hardlink: true,
                    },
                },
            )
            .expect_err("move must fail closed on Unix");
        assert!(matches!(move_err, CleanupFsError::ProtectedOrUnsafe(_)));
        assert_eq!(
            fs::read(&target_file).expect("read intact"),
            b"precious-bytes"
        );

        // 3. Swapping intermediate ancestor `safe/nested` to a symlink pointing outside triggers ReparsePointDetected
        fs::remove_dir_all(mount_root.join("safe/nested")).expect("remove nested");
        symlink(&outside, mount_root.join("safe/nested")).expect("swap ancestor to symlink");
        let rep_err = ops
            .verify_no_reparse_ancestors(&mount_root.join("safe/nested/outside.dat"), &mount_root)
            .expect_err("swapped ancestor symlink must be rejected");
        assert!(matches!(rep_err, CleanupFsError::ReparsePointDetected(_)));
    }
}
