use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::domain::drive::{
    compute_volume_wide_capacity, format_unix_volume_display_name, DriveType, StableIdKind,
    UnavailableReason, VolumeCapacity, VolumeInfo, VolumeStatus,
};
use crate::domain::platform::HostOsFamily;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedLinuxMountEntry {
    pub mount_id: u64,
    pub parent_id: u64,
    pub major: u32,
    pub minor: u32,
    pub root: String,
    pub mount_point: String,
    pub mount_options: Vec<String>,
    pub fs_type: String,
    pub mount_source: String,
    pub super_options: Vec<String>,
}

/// Unescapes octal sequences (`\040` space, `\011` tab, `\012` newline, `\134` backslash)
/// in `/proc/self/mountinfo` and `/dev/disk/by-label/*` strings.
pub fn unescape_mountinfo_field(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && i + 3 < bytes.len()
            && (b'0'..=b'3').contains(&bytes[i + 1])
            && (b'0'..=b'7').contains(&bytes[i + 2])
            && (b'0'..=b'7').contains(&bytes[i + 3])
        {
            let oct =
                ((bytes[i + 1] - b'0') << 6) | ((bytes[i + 2] - b'0') << 3) | (bytes[i + 3] - b'0');
            out.push(oct);
            i += 4;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn parse_linux_mountinfo_line(line: &str) -> Option<ParsedLinuxMountEntry> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    // Minimum 10 tokens: id parent major:minor root mount_point opts - fstype source super_opts
    let sep_pos = tokens.iter().position(|&t| t == "-")?;
    if sep_pos < 6 || sep_pos + 3 > tokens.len() {
        return None;
    }

    let mount_id = tokens[0].parse::<u64>().ok()?;
    let parent_id = tokens[1].parse::<u64>().ok()?;
    let (maj_s, min_s) = tokens[2].split_once(':')?;
    let major = maj_s.parse::<u32>().ok()?;
    let minor = min_s.parse::<u32>().ok()?;

    let root = unescape_mountinfo_field(tokens[3]);
    let mount_point = unescape_mountinfo_field(tokens[4]);
    let mount_options = tokens[5]
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    let fs_type = unescape_mountinfo_field(tokens[sep_pos + 1]);
    let mount_source = unescape_mountinfo_field(tokens[sep_pos + 2]);
    let super_options = tokens
        .get(sep_pos + 3)
        .copied()
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();

    Some(ParsedLinuxMountEntry {
        mount_id,
        parent_id,
        major,
        minor,
        root,
        mount_point,
        mount_options,
        fs_type,
        mount_source,
        super_options,
    })
}

pub fn parse_linux_mountinfo(contents: &str) -> Vec<ParsedLinuxMountEntry> {
    contents
        .lines()
        .filter_map(parse_linux_mountinfo_line)
        .collect()
}

const PSEUDO_OR_VIRTUAL_FS_TYPES: &[&str] = &[
    "autofs",
    "aufs",
    "binfmt_misc",
    "bpf",
    "cgroup",
    "cgroup2",
    "configfs",
    "debugfs",
    "devfs",
    "devpts",
    "devtmpfs",
    "efivarfs",
    "erofs",
    "fuse.gvfsd-fuse",
    "fuse.lxcfs",
    "fuse.portal",
    "fusectl",
    "gvfsd-fuse",
    "hugetlbfs",
    "mqueue",
    "nsfs",
    "overlay",
    "portal",
    "proc",
    "pstore",
    "ramfs",
    "rpc_pipefs",
    "securityfs",
    "squashfs",
    "sysfs",
    "tmpfs",
    "tracefs",
];

const NETWORK_FS_TYPES: &[&str] = &[
    "9p",
    "afs",
    "ceph",
    "cifs",
    "davfs",
    "fuse.rclone",
    "fuse.sshfs",
    "glusterfs",
    "lustre",
    "ncpfs",
    "nfs",
    "nfs4",
    "smb3",
    "smbfs",
    "vboxsf",
    "vmhgfs-fuse",
];

pub fn is_eligible_local_linux_mount(entry: &ParsedLinuxMountEntry) -> bool {
    let fstype_lower = entry.fs_type.to_ascii_lowercase();
    if PSEUDO_OR_VIRTUAL_FS_TYPES.contains(&fstype_lower.as_str())
        || NETWORK_FS_TYPES.contains(&fstype_lower.as_str())
    {
        return false;
    }

    let mp = entry.mount_point.as_str();
    if !mp.starts_with('/') {
        return false;
    }

    // Exclude virtual/runtime/container/snap/EFI sub-mounts while keeping `/run/media/<user>/<vol>`.
    if mp == "/proc"
        || mp.starts_with("/proc/")
        || mp == "/sys"
        || mp.starts_with("/sys/")
        || mp == "/dev"
        || mp.starts_with("/dev/")
        || mp == "/boot/efi"
        || mp == "/efi"
        || mp == "/snap"
        || mp.starts_with("/snap/")
        || mp.starts_with("/var/snap/")
        || mp.starts_with("/var/lib/docker/")
        || mp.starts_with("/var/lib/containers/")
        || mp.starts_with("/var/lib/flatpak/")
        || mp.starts_with("/var/lib/snapd/")
    {
        return false;
    }

    if mp == "/run" || (mp.starts_with("/run/") && !mp.starts_with("/run/media/")) {
        return false;
    }

    // Loopback mounts (`/dev/loop*`) are read-only snap/ISO images rather than user storage drives.
    if entry.mount_source.starts_with("/dev/loop") {
        return false;
    }

    // Require either the root mount `/` or a block/zfs/fuseblk local device source.
    if mp != "/"
        && !entry.mount_source.starts_with("/dev/")
        && fstype_lower != "zfs"
        && fstype_lower != "bcachefs"
    {
        return false;
    }

    true
}

/// Filters and deduplicates `/proc/self/mountinfo` entries so bind mounts and duplicate views
/// are never double-counted:
/// - Bind mounts sharing the exact same `(major, minor)` kernel device number keep only the
///   canonical primary mount (`"/"` first, then `root == "/"`, then shortest `mount_point`, then
///   lowest `mount_id`).
/// - Btrfs subvolumes mounted from the same underlying `mount_source` with distinct `(major, minor)`
///   keep top-level subvolumes (e.g. `/` and `/home`) while dropping duplicate `subvolid=` bind mounts.
pub fn filter_and_deduplicate_linux_mounts(
    entries: &[ParsedLinuxMountEntry],
) -> Vec<ParsedLinuxMountEntry> {
    let mut eligible: Vec<ParsedLinuxMountEntry> = entries
        .iter()
        .filter(|e| is_eligible_local_linux_mount(e))
        .cloned()
        .collect();

    // Sort so the canonical primary mount for any `(major, minor)` comes first.
    eligible.sort_by(|a, b| {
        let a_is_root_mp = a.mount_point == "/";
        let b_is_root_mp = b.mount_point == "/";
        let a_is_fs_root = a.root == "/";
        let b_is_fs_root = b.root == "/";
        b_is_root_mp
            .cmp(&a_is_root_mp)
            .then_with(|| b_is_fs_root.cmp(&a_is_fs_root))
            .then_with(|| a.mount_point.len().cmp(&b.mount_point.len()))
            .then_with(|| a.mount_id.cmp(&b.mount_id))
    });

    let mut seen_dev_numbers: HashSet<(u32, u32)> = HashSet::new();
    let mut seen_non_btrfs_sources: HashSet<String> = HashSet::new();
    let mut seen_btrfs_subvols: HashSet<(String, String)> = HashSet::new();
    let mut deduped: Vec<ParsedLinuxMountEntry> = Vec::new();

    for entry in eligible {
        if !seen_dev_numbers.insert((entry.major, entry.minor)) {
            continue;
        }
        let fstype_lower = entry.fs_type.to_ascii_lowercase();
        if fstype_lower == "btrfs" {
            let subvol_tag = entry
                .super_options
                .iter()
                .find_map(|opt| {
                    opt.strip_prefix("subvolid=")
                        .or_else(|| opt.strip_prefix("subvol="))
                })
                .unwrap_or(&entry.root)
                .to_string();
            if !seen_btrfs_subvols.insert((entry.mount_source.clone(), subvol_tag)) {
                continue;
            }
        } else if entry.mount_source.starts_with("/dev/")
            && !seen_non_btrfs_sources.insert(entry.mount_source.clone())
        {
            continue;
        }
        deduped.push(entry);
    }

    // Present `/` first, then `/home`, then remaining mounts alphabetically.
    deduped.sort_by(|a, b| {
        let rank = |mp: &str| -> u8 {
            if mp == "/" {
                0
            } else if mp == "/home" {
                1
            } else {
                2
            }
        };
        rank(&a.mount_point)
            .cmp(&rank(&b.mount_point))
            .then_with(|| a.mount_point.cmp(&b.mount_point))
    });

    deduped
}

/// Computes overflow-checked `VolumeCapacity` from POSIX `statvfs` counters:
/// - `total_bytes = f_blocks * unit`
/// - `free_bytes = f_bfree * unit` (actual physical unallocated blocks, so `used_bytes = total - free`)
/// - `available_free_bytes = f_bavail * unit` (unprivileged caller-available free bytes, accounting for ext4 reserved blocks)
pub fn compute_statvfs_capacity(
    f_blocks: u64,
    f_bfree: u64,
    f_bavail: u64,
    f_frsize: u64,
    f_bsize: u64,
) -> Option<VolumeCapacity> {
    let unit = if f_frsize > 0 { f_frsize } else { f_bsize };
    if unit == 0 || f_blocks == 0 {
        return None;
    }
    let total_bytes = f_blocks.checked_mul(unit)?;
    let free_bytes = f_bfree.checked_mul(unit)?;
    let avail_bytes = f_bavail.checked_mul(unit)?.min(free_bytes);
    compute_volume_wide_capacity(total_bytes, free_bytes, avail_bytes, Some(total_bytes))
}

#[derive(Debug, Clone, Default)]
pub struct LinuxBlockDeviceMetadata {
    pub fs_uuid: Option<String>,
    pub part_uuid: Option<String>,
    pub label: Option<String>,
    pub is_removable: bool,
}

/// Pure builder converting a deduplicated Linux mount entry, resolved block-device metadata,
/// and `statvfs` result into a `VolumeInfo` contract.
pub fn build_linux_volume_info(
    entry: &ParsedLinuxMountEntry,
    meta: &LinuxBlockDeviceMetadata,
    shared_btrfs_peers: usize,
    statvfs_result: Result<Option<VolumeCapacity>, i32>,
    observed_at: &str,
) -> VolumeInfo {
    let is_btrfs = entry.fs_type.eq_ignore_ascii_case("btrfs");
    let is_secondary_subvol = is_btrfs && entry.mount_point != "/" && shared_btrfs_peers > 1;

    let (volume_id, stable_id_kind, is_stable_id) = if let Some(ref uuid) = meta.fs_uuid {
        let id = if is_secondary_subvol {
            format!("linux-uuid:{uuid}:subvol={}", entry.mount_point)
        } else {
            format!("linux-uuid:{uuid}")
        };
        (id, StableIdKind::VolumeGuid, true)
    } else if let Some(ref puuid) = meta.part_uuid {
        let id = if is_secondary_subvol {
            format!("linux-partuuid:{puuid}:subvol={}", entry.mount_point)
        } else {
            format!("linux-partuuid:{puuid}")
        };
        (id, StableIdKind::VolumeGuid, true)
    } else {
        (
            format!("mount:{}", entry.mount_point),
            StableIdKind::MountFallback,
            false,
        )
    };

    let is_removable = meta.is_removable
        || entry.mount_point.starts_with("/media/")
        || entry.mount_point.starts_with("/run/media/");
    let drive_type = if is_removable {
        DriveType::Removable
    } else {
        DriveType::Fixed
    };

    let (container_id, mut capacity_note) = if is_btrfs && shared_btrfs_peers > 1 {
        let pool_tag = meta
            .fs_uuid
            .as_deref()
            .unwrap_or(entry.mount_source.as_str());
        (
            Some(format!("btrfs-pool:{pool_tag}")),
            Some(
                "Shares a Btrfs storage pool with sibling subvolumes — free space is shared across the pool, not additive."
                    .to_string(),
            ),
        )
    } else {
        (None, None)
    };

    let display_name = format_unix_volume_display_name(
        meta.label.as_deref(),
        &entry.mount_point,
        drive_type,
        HostOsFamily::Linux,
    );
    let fs_lower = entry.fs_type.to_ascii_lowercase();
    let is_case_sensitive = Some(!matches!(
        fs_lower.as_str(),
        "vfat" | "fat32" | "exfat" | "msdos" | "ntfs" | "ntfs3" | "fuseblk"
    ));

    match statvfs_result {
        Ok(Some(cap)) => {
            if cap.available_free_bytes < cap.free_bytes && capacity_note.is_none() {
                capacity_note = Some(
                    "Filesystem reserves blocks for root/system recovery; caller-available free space is lower than total unallocated blocks.".to_string(),
                );
            }
            let caller_avail = cap.available_free_bytes;
            VolumeInfo {
                volume_id,
                stable_id_kind,
                is_stable_id,
                drive_letter: None,
                mount_point: entry.mount_point.clone(),
                label: meta.label.clone(),
                display_name,
                file_system: Some(entry.fs_type.clone()),
                drive_type,
                is_removable,
                status: VolumeStatus::Ready,
                capacity: Some(cap),
                caller_available_free_bytes: Some(caller_avail),
                unavailable_reason: None,
                status_message: None,
                observed_at: observed_at.to_string(),
                container_id,
                capacity_note,
                is_case_sensitive,
            }
        }
        Ok(None) => VolumeInfo {
            volume_id,
            stable_id_kind,
            is_stable_id,
            drive_letter: None,
            mount_point: entry.mount_point.clone(),
            label: meta.label.clone(),
            display_name,
            file_system: Some(entry.fs_type.clone()),
            drive_type,
            is_removable,
            status: VolumeStatus::Unavailable,
            capacity: None,
            caller_available_free_bytes: None,
            unavailable_reason: Some(UnavailableReason::UnreliableVolumeTotal),
            status_message: Some(
                UnavailableReason::UnreliableVolumeTotal
                    .user_message_for_os(crate::domain::platform::HostOsFamily::Linux)
                    .to_string(),
            ),
            observed_at: observed_at.to_string(),
            container_id,
            capacity_note,
            is_case_sensitive,
        },
        Err(errno) => {
            let reason = if errno == 13 || errno == 1 {
                UnavailableReason::AccessDenied
            } else {
                UnavailableReason::IoError
            };
            VolumeInfo {
                volume_id,
                stable_id_kind,
                is_stable_id,
                drive_letter: None,
                mount_point: entry.mount_point.clone(),
                label: meta.label.clone(),
                display_name,
                file_system: Some(entry.fs_type.clone()),
                drive_type,
                is_removable,
                status: VolumeStatus::Unavailable,
                capacity: None,
                caller_available_free_bytes: None,
                unavailable_reason: Some(reason),
                status_message: Some(
                    reason
                        .user_message_for_os(crate::domain::platform::HostOsFamily::Linux)
                        .to_string(),
                ),
                observed_at: observed_at.to_string(),
                container_id,
                capacity_note,
                is_case_sensitive,
            }
        }
    }
}

pub fn extract_sys_block_base_device(dev_name: &str) -> Option<&str> {
    if dev_name.starts_with("nvme")
        || dev_name.starts_with("mmcblk")
        || dev_name.starts_with("loop")
    {
        if let Some(p_idx) = dev_name.rfind('p') {
            let suffix = &dev_name[p_idx + 1..];
            if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
                return Some(&dev_name[..p_idx]);
            }
        }
        return Some(dev_name);
    }
    let trimmed = dev_name.trim_end_matches(|c: char| c.is_ascii_digit());
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

#[allow(dead_code)]
fn collect_disk_symlink_map(dir: &Path) -> HashMap<std::path::PathBuf, String> {
    let mut map = HashMap::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return map;
    };
    for entry in rd.flatten() {
        let name = unescape_mountinfo_field(&entry.file_name().to_string_lossy());
        if let Ok(canon) = std::fs::canonicalize(entry.path()) {
            map.insert(canon, name);
        }
    }
    map
}

#[cfg(target_os = "linux")]
pub struct LinuxDriveProvider;

#[cfg(target_os = "linux")]
impl Default for LinuxDriveProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "linux")]
impl LinuxDriveProvider {
    pub fn new() -> Self {
        Self
    }

    fn query_statvfs(mount_point: &str) -> Result<Option<VolumeCapacity>, i32> {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;

        let c_path =
            CString::new(std::ffi::OsStr::new(mount_point).as_bytes()).map_err(|_| libc::EINVAL)?;
        // SAFETY: `vfs` is zero-initialized and `c_path` is a valid NUL-terminated C string.
        let mut vfs: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut vfs) };
        if rc != 0 {
            let errno = std::io::Error::last_os_error()
                .raw_os_error()
                .unwrap_or(libc::EIO);
            return Err(errno);
        }
        #[allow(clippy::unnecessary_cast)]
        Ok(compute_statvfs_capacity(
            vfs.f_blocks as u64,
            vfs.f_bfree as u64,
            vfs.f_bavail as u64,
            vfs.f_frsize as u64,
            vfs.f_bsize as u64,
        ))
    }

    fn is_block_device_removable(canon_dev: &Path) -> bool {
        let Some(dev_leaf) = canon_dev.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        let Some(base) = extract_sys_block_base_device(dev_leaf) else {
            return false;
        };
        let sys_rem = Path::new("/sys/block").join(base).join("removable");
        std::fs::read_to_string(sys_rem)
            .ok()
            .is_some_and(|s| s.trim() == "1")
    }
}

#[cfg(target_os = "linux")]
impl crate::platform::DriveProvider for LinuxDriveProvider {
    fn list_volumes(&self) -> crate::domain::error::AppResult<Vec<VolumeInfo>> {
        use chrono::{SecondsFormat, Utc};
        let raw_mountinfo = std::fs::read_to_string("/proc/self/mountinfo").map_err(|e| {
            crate::domain::error::AppError::drive_query(
                "Failed reading /proc/self/mountinfo on Linux.",
                e.raw_os_error().map(|c| c as u32),
            )
        })?;

        let parsed = parse_linux_mountinfo(&raw_mountinfo);
        let deduped = filter_and_deduplicate_linux_mounts(&parsed);
        let uuid_map = collect_disk_symlink_map(Path::new("/dev/disk/by-uuid"));
        let partuuid_map = collect_disk_symlink_map(Path::new("/dev/disk/by-partuuid"));
        let label_map = collect_disk_symlink_map(Path::new("/dev/disk/by-label"));

        let mut btrfs_source_counts: HashMap<String, usize> = HashMap::new();
        for e in &deduped {
            if e.fs_type.eq_ignore_ascii_case("btrfs") {
                *btrfs_source_counts
                    .entry(e.mount_source.clone())
                    .or_insert(0) += 1;
            }
        }

        let observed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        let mut out = Vec::with_capacity(deduped.len());

        for entry in &deduped {
            let canon_dev = std::fs::canonicalize(&entry.mount_source).ok();
            let meta = if let Some(ref cdev) = canon_dev {
                LinuxBlockDeviceMetadata {
                    fs_uuid: uuid_map.get(cdev).cloned(),
                    part_uuid: partuuid_map.get(cdev).cloned(),
                    label: label_map.get(cdev).cloned(),
                    is_removable: Self::is_block_device_removable(cdev),
                }
            } else {
                LinuxBlockDeviceMetadata::default()
            };

            let btrfs_peers = btrfs_source_counts
                .get(&entry.mount_source)
                .copied()
                .unwrap_or(0);
            let stat_res = Self::query_statvfs(&entry.mount_point);
            out.push(build_linux_volume_info(
                entry,
                &meta,
                btrfs_peers,
                stat_res,
                &observed_at,
            ));
        }

        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_unescapes_filters_and_deduplicates_linux_mountinfo_without_double_counting() {
        let sample = r#"
22 29 0:21 / /proc rw,nosuid,nodev,noexec,relatime shared:12 - proc proc rw
23 29 0:22 / /sys rw,nosuid,nodev,noexec,relatime shared:2 - sysfs sysfs rw
24 29 0:5 / /dev rw,nosuid,relatime shared:8 - devtmpfs udev rw,size=16384000k
25 29 0:23 / /run rw,nosuid,nodev,noexec,relatime shared:9 - tmpfs tmpfs rw,size=3276800k
29 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
35 29 259:1 / /boot/efi rw,relatime shared:15 - vfat /dev/nvme0n1p1 rw
78 29 7:0 / /snap/core22/1380 ro,nodev,relatime shared:30 - squashfs /dev/loop0 ro
94 29 259:2 /var/snap/firefox/common/host-hunspell /var/snap/firefox/common/host-hunspell ro,noexec - ext4 /dev/nvme0n1p2 rw
95 29 259:2 /home/alice/Shared /srv/shared-bind rw,relatime - ext4 /dev/nvme0n1p2 rw
120 29 0:55 / /mnt/nas rw,relatime - nfs4 192.168.1.10:/export/media rw
140 25 8:17 / /run/media/alice/My\040Passport\040SSD rw,nosuid,nodev - exfat /dev/sdb1 rw,uid=1000
"#;

        let parsed = parse_linux_mountinfo(sample);
        assert_eq!(parsed.len(), 11);

        let deduped = filter_and_deduplicate_linux_mounts(&parsed);
        let mounts: Vec<&str> = deduped.iter().map(|e| e.mount_point.as_str()).collect();
        assert_eq!(
            mounts,
            vec!["/", "/run/media/alice/My Passport SSD"],
            "pseudo, EFI, snap/loop, bind mounts, and NFS must be excluded without losing removable /run/media mounts"
        );

        // Verify UUID vs MountFallback & overflow-safe statvfs capacity accounting
        let root_cap = compute_statvfs_capacity(
            100_000_000, // 400 GiB total
            30_000_000,  // 120 GiB total free blocks
            25_000_000,  // 100 GiB caller-available (5% reserved for root)
            4096,
            4096,
        )
        .expect("statvfs capacity");
        assert_eq!(root_cap.total_bytes, 409_600_000_000);
        assert_eq!(root_cap.free_bytes, 122_880_000_000);
        assert_eq!(root_cap.available_free_bytes, 102_400_000_000);
        assert!(root_cap.has_quota_restriction);

        // Overflow guard returns None rather than wrapping
        assert!(compute_statvfs_capacity(u64::MAX, 10, 10, 4096, 4096).is_none());

        let root_vol = build_linux_volume_info(
            &deduped[0],
            &LinuxBlockDeviceMetadata {
                fs_uuid: Some("8f4e2a10-1122-3344-5566-778899aabbcc".into()),
                part_uuid: None,
                label: None,
                is_removable: false,
            },
            0,
            Ok(Some(root_cap)),
            "2026-12-15T12:00:00.000Z",
        );
        assert_eq!(
            root_vol.volume_id,
            "linux-uuid:8f4e2a10-1122-3344-5566-778899aabbcc"
        );
        assert_eq!(root_vol.stable_id_kind, StableIdKind::VolumeGuid);
        assert!(root_vol.is_stable_id);
        assert_eq!(root_vol.display_name, "System Root (/)");
        assert!(root_vol.capacity_note.is_some());

        let usb_vol = build_linux_volume_info(
            &deduped[1],
            &LinuxBlockDeviceMetadata {
                fs_uuid: None,
                part_uuid: None,
                label: Some("My Passport SSD".into()),
                is_removable: true,
            },
            0,
            Ok(compute_statvfs_capacity(10_000, 5_000, 5_000, 4096, 4096)),
            "2026-12-15T12:00:00.000Z",
        );
        assert_eq!(usb_vol.volume_id, "mount:/run/media/alice/My Passport SSD");
        assert_eq!(usb_vol.stable_id_kind, StableIdKind::MountFallback);
        assert!(!usb_vol.is_stable_id);
        assert!(usb_vol.is_removable);
        assert_eq!(usb_vol.drive_type, DriveType::Removable);
    }

    #[test]
    fn preserves_distinct_btrfs_subvolumes_with_shared_pool_container_metadata_while_dropping_btrfs_bind_mounts(
    ) {
        let btrfs_sample = r#"
31 1 0:36 /@ / rw,relatime shared:1 - btrfs /dev/nvme0n1p3 rw,subvolid=256,subvol=/@
32 31 0:37 /@home /home rw,relatime shared:2 - btrfs /dev/nvme0n1p3 rw,subvolid=257,subvol=/@home
99 31 0:36 /@/var/lib/foo /mnt/bind-dup rw,relatime - btrfs /dev/nvme0n1p3 rw,subvolid=256,subvol=/@
"#;
        let parsed = parse_linux_mountinfo(btrfs_sample);
        let deduped = filter_and_deduplicate_linux_mounts(&parsed);
        assert_eq!(deduped.len(), 2);
        assert_eq!(deduped[0].mount_point, "/");
        assert_eq!(deduped[1].mount_point, "/home");

        let meta = LinuxBlockDeviceMetadata {
            fs_uuid: Some("btrfs-1234".into()),
            ..Default::default()
        };
        let cap = compute_statvfs_capacity(50_000, 20_000, 20_000, 4096, 4096);
        let v_root = build_linux_volume_info(
            &deduped[0],
            &meta,
            2,
            Ok(cap.clone()),
            "2026-12-15T12:00:00.000Z",
        );
        let v_home =
            build_linux_volume_info(&deduped[1], &meta, 2, Ok(cap), "2026-12-15T12:00:00.000Z");
        assert_ne!(v_root.volume_id, v_home.volume_id);
        assert_eq!(
            v_root.container_id.as_deref(),
            Some("btrfs-pool:btrfs-1234")
        );
        assert_eq!(v_home.container_id, v_root.container_id);
        assert!(v_home
            .capacity_note
            .as_deref()
            .unwrap_or("")
            .contains("Btrfs"));
    }
}
