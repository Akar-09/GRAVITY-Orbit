use std::collections::HashMap;

use crate::domain::drive::{
    compute_volume_wide_capacity, format_unix_volume_display_name, DriveType, StableIdKind,
    UnavailableReason, VolumeCapacity, VolumeInfo, VolumeStatus,
};
use crate::domain::platform::HostOsFamily;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawMacosMountRecord {
    pub mount_point: String,
    pub mount_source: String,
    pub fs_type: String,
    pub is_local: bool,
    pub is_read_only: bool,
    pub is_dont_browse: bool,
    pub is_removable: bool,
    pub volume_uuid: Option<String>,
    pub volume_name: Option<String>,
    pub block_size: u64,
    pub total_blocks: u64,
    pub free_blocks: u64,
    pub avail_blocks: u64,
    pub is_case_sensitive: Option<bool>,
}

/// Extracts the APFS container disk identifier from a slice/snapshot device path:
/// - `"/dev/disk3s1s1"` -> `Some("apfs-container:disk3")`
/// - `"/dev/disk3s5"`   -> `Some("apfs-container:disk3")`
/// - `"apfs_snapshot@/dev/disk3s1s1"` -> `Some("apfs-container:disk3")`
pub fn extract_apfs_container_id(mount_source: &str, fs_type: &str) -> Option<String> {
    if !fs_type.eq_ignore_ascii_case("apfs") {
        return None;
    }
    let dev_part = mount_source
        .rsplit_once("/dev/")
        .map(|(_, tail)| tail)
        .unwrap_or(mount_source);
    let after_disk = dev_part.strip_prefix("disk")?;
    let container_digits: String = after_disk
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if container_digits.is_empty() {
        return None;
    }
    let remainder = &after_disk[container_digits.len()..];
    if !remainder.starts_with('s') {
        return None;
    }
    Some(format!("apfs-container:disk{container_digits}"))
}

pub fn format_uuid_16_bytes(bytes: &[u8; 16]) -> String {
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        bytes[0],
        bytes[1],
        bytes[2],
        bytes[3],
        bytes[4],
        bytes[5],
        bytes[6],
        bytes[7],
        bytes[8],
        bytes[9],
        bytes[10],
        bytes[11],
        bytes[12],
        bytes[13],
        bytes[14],
        bytes[15],
    )
}

const MACOS_PSEUDO_OR_NETWORK_FS: &[&str] = &[
    "afpfs", "autofs", "cddafs", "devfs", "fdesc", "ftp", "mtmfs", "nfs", "nullfs", "procfs",
    "smbfs", "VolFS", "volfs", "webdav",
];

pub fn is_user_facing_macos_mount(rec: &RawMacosMountRecord) -> bool {
    if !rec.is_local {
        return false;
    }
    let fs_lower = rec.fs_type.to_ascii_lowercase();
    if MACOS_PSEUDO_OR_NETWORK_FS
        .iter()
        .any(|f| f.eq_ignore_ascii_case(&fs_lower))
    {
        return false;
    }
    let mp = rec.mount_point.as_str();
    if !mp.starts_with('/') {
        return false;
    }
    if mp == "/dev"
        || mp.starts_with("/dev/")
        || mp == "/private/var/vm"
        || mp.starts_with("/private/var/")
        || mp.starts_with("/Volumes/.timemachine")
        || mp.starts_with("/Volumes/com.apple.TimeMachine.")
    {
        return false;
    }
    // Keep `/System/Volumes/Data` solely so we can unify it with `/` in the same APFS container,
    // while excluding all other internal APFS helper volumes (`VM`, `Preboot`, `Update`, `xarts`, `Recovery`, etc.).
    if mp.starts_with("/System/Volumes/") && mp != "/System/Volumes/Data" {
        return false;
    }
    // Respect `MNT_DONTBROWSE` for hidden helper/snapshot mounts (except `/` and `/System/Volumes/Data`).
    if rec.is_dont_browse && mp != "/" && mp != "/System/Volumes/Data" {
        return false;
    }
    true
}

/// Unifies macOS APFS System (`/`) + Data (`/System/Volumes/Data`) volumes into a single
/// non-duplicated startup volume (`/`), excludes helper mounts, and tags any remaining volumes
/// sharing the same APFS container with `container_id` and a truthful shared-capacity note.
pub fn unify_and_build_macos_volumes(
    records: &[RawMacosMountRecord],
    observed_at: &str,
) -> Vec<VolumeInfo> {
    let filtered: Vec<&RawMacosMountRecord> = records
        .iter()
        .filter(|r| is_user_facing_macos_mount(r))
        .collect();

    let root_rec_opt = filtered.iter().copied().find(|r| r.mount_point == "/");
    let data_rec_opt = filtered
        .iter()
        .copied()
        .find(|r| r.mount_point == "/System/Volumes/Data");

    let merge_data_into_root = match (root_rec_opt, data_rec_opt) {
        (Some(r), Some(d)) => {
            let rc = extract_apfs_container_id(&r.mount_source, &r.fs_type);
            let dc = extract_apfs_container_id(&d.mount_source, &d.fs_type);
            rc.is_some() && rc == dc
        }
        _ => false,
    };

    let mut effective_records: Vec<RawMacosMountRecord> = Vec::new();
    for &rec in &filtered {
        if rec.mount_point == "/System/Volumes/Data" && merge_data_into_root {
            continue;
        }
        if rec.mount_point == "/" && merge_data_into_root {
            let data = data_rec_opt.expect("checked Some");
            let mut merged = rec.clone();
            // Use `/System/Volumes/Data`'s writable block stats so caller-available free space
            // reflects real writable user space rather than the read-only signed system snapshot.
            merged.block_size = data.block_size;
            merged.total_blocks = data.total_blocks;
            merged.free_blocks = data.free_blocks;
            merged.avail_blocks = data.avail_blocks;
            merged.is_read_only = data.is_read_only;
            if merged.volume_name.is_none() {
                merged.volume_name = data.volume_name.clone();
            }
            if merged.volume_uuid.is_none() {
                merged.volume_uuid = data.volume_uuid.clone();
            }
            if data.is_case_sensitive.is_some() {
                merged.is_case_sensitive = data.is_case_sensitive;
            }
            effective_records.push(merged);
        } else {
            effective_records.push(rec.clone());
        }
    }

    effective_records.sort_by(|a, b| {
        let a_root = a.mount_point == "/";
        let b_root = b.mount_point == "/";
        b_root
            .cmp(&a_root)
            .then_with(|| a.mount_point.cmp(&b.mount_point))
    });

    let mut container_counts: HashMap<String, usize> = HashMap::new();
    for rec in &effective_records {
        if let Some(cid) = extract_apfs_container_id(&rec.mount_source, &rec.fs_type) {
            *container_counts.entry(cid).or_insert(0) += 1;
        }
    }

    let mut out = Vec::with_capacity(effective_records.len());
    for rec in effective_records {
        let container_id = extract_apfs_container_id(&rec.mount_source, &rec.fs_type);
        let shared_container_peers = container_id
            .as_ref()
            .and_then(|c| container_counts.get(c).copied())
            .unwrap_or(0);

        let capacity_note = if rec.fs_type.eq_ignore_ascii_case("apfs") {
            if shared_container_peers > 1 {
                Some(
                    "Shares an APFS container pool with another volume — free space is shared across the container (not additive), and APFS snapshots, clones, and purgeable space can differ from summed file sizes."
                        .to_string(),
                )
            } else if rec.mount_point == "/" && merge_data_into_root {
                Some(
                    "Unified APFS startup container (System + Data firmlinks); APFS snapshots, clones, and macOS purgeable space can make Finder free space differ from raw unallocated blocks."
                        .to_string(),
                )
            } else {
                Some(
                    "APFS container space is shared dynamically; clones, sparse files, and local snapshots can make summed file sizes differ from physical container usage."
                        .to_string(),
                )
            }
        } else {
            None
        };

        let (volume_id, stable_id_kind, is_stable_id) = match rec.volume_uuid.as_deref() {
            Some(uuid) if !uuid.trim().is_empty() => (
                format!("macos-uuid:{}", uuid.trim().to_ascii_lowercase()),
                StableIdKind::VolumeGuid,
                true,
            ),
            _ => (
                format!("mount:{}", rec.mount_point),
                StableIdKind::MountFallback,
                false,
            ),
        };

        let drive_type = if rec.is_removable {
            DriveType::Removable
        } else {
            DriveType::Fixed
        };
        let display_name = format_unix_volume_display_name(
            rec.volume_name.as_deref(),
            &rec.mount_point,
            drive_type,
            HostOsFamily::Macos,
        );

        let cap_opt: Option<VolumeCapacity> = (rec.block_size > 0 && rec.total_blocks > 0)
            .then(|| {
                let total = rec.total_blocks.checked_mul(rec.block_size)?;
                let free = rec.free_blocks.checked_mul(rec.block_size)?;
                let avail = rec.avail_blocks.checked_mul(rec.block_size)?.min(free);
                compute_volume_wide_capacity(total, free, avail, Some(total))
            })
            .flatten();

        match cap_opt {
            Some(cap) => {
                let avail = cap.available_free_bytes;
                out.push(VolumeInfo {
                    volume_id,
                    stable_id_kind,
                    is_stable_id,
                    drive_letter: None,
                    mount_point: rec.mount_point,
                    label: rec.volume_name,
                    display_name,
                    file_system: Some(rec.fs_type),
                    drive_type,
                    is_removable: rec.is_removable,
                    status: VolumeStatus::Ready,
                    capacity: Some(cap),
                    caller_available_free_bytes: Some(avail),
                    unavailable_reason: None,
                    status_message: None,
                    observed_at: observed_at.to_string(),
                    container_id,
                    capacity_note,
                    is_case_sensitive: rec.is_case_sensitive,
                });
            }
            None => {
                out.push(VolumeInfo {
                    volume_id,
                    stable_id_kind,
                    is_stable_id,
                    drive_letter: None,
                    mount_point: rec.mount_point,
                    label: rec.volume_name,
                    display_name,
                    file_system: Some(rec.fs_type),
                    drive_type,
                    is_removable: rec.is_removable,
                    status: VolumeStatus::Unavailable,
                    capacity: None,
                    caller_available_free_bytes: None,
                    unavailable_reason: Some(UnavailableReason::UnreliableVolumeTotal),
                    status_message: Some(
                        UnavailableReason::UnreliableVolumeTotal
                            .user_message_for_os(crate::domain::platform::HostOsFamily::Macos)
                            .to_string(),
                    ),
                    observed_at: observed_at.to_string(),
                    container_id,
                    capacity_note,
                    is_case_sensitive: rec.is_case_sensitive,
                });
            }
        }
    }

    out
}

#[cfg(target_os = "macos")]
pub struct MacosDriveProvider;

#[cfg(target_os = "macos")]
impl Default for MacosDriveProvider {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_os = "macos")]
impl MacosDriveProvider {
    pub fn new() -> Self {
        Self
    }

    fn c_char_slice_to_string(buf: &[libc::c_char]) -> String {
        // SAFETY: `statfs` fixed-size C char arrays are NUL-terminated by the darwin kernel.
        let bytes: &[u8] =
            unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, buf.len()) };
        let nul_pos = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..nul_pos]).into_owned()
    }

    /// Queries macOS `getattrlist` for native `ATTR_VOL_NAME` and 128-bit `ATTR_VOL_UUID`.
    fn query_volume_uuid_and_name(mount_point: &str) -> (Option<String>, Option<String>) {
        use std::ffi::CString;

        const ATTR_BIT_MAP_COUNT: u16 = 5;
        const ATTR_VOL_INFO: u32 = 0x8000_0000;
        const ATTR_VOL_NAME: u32 = 0x0000_2000;
        const ATTR_VOL_UUID: u32 = 0x0004_0000;

        #[repr(C)]
        struct AttrList {
            bitmapcount: u16,
            reserved: u16,
            commonattr: u32,
            volattr: u32,
            dirattr: u32,
            fileattr: u32,
            forkattr: u32,
        }

        #[repr(C, packed(4))]
        struct VolAttrBuf {
            length: u32,
            name_ref: [i32; 2], // attrreference_t: (attr_dataoffset, attr_length)
            uuid: [u8; 16],
            name_storage: [u8; 512],
        }

        extern "C" {
            fn getattrlist(
                path: *const libc::c_char,
                attrList: *mut libc::c_void,
                attrBuf: *mut libc::c_void,
                attrBufSize: libc::size_t,
                options: libc::c_ulong,
            ) -> libc::c_int;
        }

        let Ok(c_path) = CString::new(mount_point.as_bytes()) else {
            return (None, None);
        };

        let mut alist = AttrList {
            bitmapcount: ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: 0,
            volattr: ATTR_VOL_INFO | ATTR_VOL_NAME | ATTR_VOL_UUID,
            dirattr: 0,
            fileattr: 0,
            forkattr: 0,
        };
        let mut buf = VolAttrBuf {
            length: 0,
            name_ref: [0; 2],
            uuid: [0u8; 16],
            name_storage: [0u8; 512],
        };

        // SAFETY: `c_path`, `alist`, and `buf` are valid stack allocations matching XNU `getattrlist`.
        let rc = unsafe {
            getattrlist(
                c_path.as_ptr(),
                (&mut alist as *mut AttrList).cast(),
                (&mut buf as *mut VolAttrBuf).cast(),
                std::mem::size_of::<VolAttrBuf>(),
                0,
            )
        };
        if rc != 0 {
            return (None, None);
        }

        let uuid_bytes = buf.uuid;
        let uuid_opt = if uuid_bytes.iter().any(|&b| b != 0) {
            Some(format_uuid_16_bytes(&uuid_bytes))
        } else {
            None
        };

        let name_ref = buf.name_ref;
        let data_offset = name_ref[0];
        let data_len = name_ref[1];
        let name_opt = if data_offset >= 0 && data_len > 0 {
            let base_offset = std::mem::offset_of!(VolAttrBuf, name_ref) as isize;
            let abs_start = base_offset + (data_offset as isize);
            let total_size = std::mem::size_of::<VolAttrBuf>() as isize;
            let raw_bytes: &[u8] = unsafe {
                std::slice::from_raw_parts(
                    (&buf as *const VolAttrBuf).cast::<u8>(),
                    std::mem::size_of::<VolAttrBuf>(),
                )
            };
            if abs_start >= 0 && abs_start + (data_len as isize) <= total_size {
                let slice =
                    &raw_bytes[abs_start as usize..(abs_start as usize + data_len as usize)];
                let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
                let s = String::from_utf8_lossy(&slice[..end]).trim().to_string();
                if s.is_empty() {
                    None
                } else {
                    Some(s)
                }
            } else {
                None
            }
        } else {
            None
        };

        (uuid_opt, name_opt)
    }

    /// Queries XNU `pathconf(mount_point, _PC_CASE_SENSITIVE)` (`_PC_CASE_SENSITIVE = 11` in
    /// Darwin `<sys/unistd.h>`) to detect case-sensitive APFS/HFS+ volumes accurately.
    fn query_volume_case_sensitivity(mount_point: &str) -> Option<bool> {
        use std::ffi::CString;
        const DARWIN_PC_CASE_SENSITIVE: libc::c_int = 11;
        let c_path = CString::new(mount_point.as_bytes()).ok()?;
        // SAFETY: `c_path` is NUL-terminated; `pathconf` returns `1` (case-sensitive),
        // `0` (case-insensitive), or `-1` (unsupported/error).
        let rc = unsafe { libc::pathconf(c_path.as_ptr(), DARWIN_PC_CASE_SENSITIVE) };
        match rc {
            1 => Some(true),
            0 => Some(false),
            _ => None,
        }
    }
}

#[cfg(target_os = "macos")]
impl crate::platform::DriveProvider for MacosDriveProvider {
    fn list_volumes(&self) -> crate::domain::error::AppResult<Vec<VolumeInfo>> {
        use chrono::{SecondsFormat, Utc};

        const MNT_DONTBROWSE_FLAG: u32 = 0x0010_0000;

        // SAFETY: Passing null with 0 buffer queries current mounted filesystem count.
        let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
        if count < 0 {
            let err = std::io::Error::last_os_error();
            return Err(crate::domain::error::AppError::drive_query(
                "Failed enumerating mounted macOS filesystems via getfsstat.",
                err.raw_os_error().map(|c| c as u32),
            ));
        }

        let cap = (count as usize).saturating_add(8);
        let mut raw_mounts: Vec<libc::statfs> = vec![unsafe { std::mem::zeroed() }; cap];
        let buf_bytes = (cap * std::mem::size_of::<libc::statfs>()) as libc::c_int;
        let filled =
            unsafe { libc::getfsstat(raw_mounts.as_mut_ptr(), buf_bytes, libc::MNT_NOWAIT) };
        if filled < 0 {
            let err = std::io::Error::last_os_error();
            return Err(crate::domain::error::AppError::drive_query(
                "Failed reading mounted macOS filesystem records.",
                err.raw_os_error().map(|c| c as u32),
            ));
        }

        let mut records = Vec::with_capacity(filled as usize);
        for st in raw_mounts.iter().take(filled as usize) {
            let mount_point = Self::c_char_slice_to_string(&st.f_mntonname);
            let mount_source = Self::c_char_slice_to_string(&st.f_mntfromname);
            let fs_type = Self::c_char_slice_to_string(&st.f_fstypename);
            let flags = st.f_flags;
            let is_local = (flags & (libc::MNT_LOCAL as u32)) != 0;
            let is_read_only = (flags & (libc::MNT_RDONLY as u32)) != 0;
            let is_dont_browse = (flags & MNT_DONTBROWSE_FLAG) != 0;
            let is_removable = mount_point.starts_with("/Volumes/") && !is_dont_browse;

            let (volume_uuid, volume_name, is_case_sensitive) = if is_local
                && (mount_point == "/" || mount_point == "/System/Volumes/Data" || !is_dont_browse)
            {
                let (u, n) = Self::query_volume_uuid_and_name(&mount_point);
                let cs = Self::query_volume_case_sensitivity(&mount_point);
                (u, n, cs)
            } else {
                (None, None, None)
            };

            records.push(RawMacosMountRecord {
                mount_point,
                mount_source,
                fs_type,
                is_local,
                is_read_only,
                is_dont_browse,
                is_removable,
                volume_uuid,
                volume_name,
                block_size: st.f_bsize as u64,
                total_blocks: st.f_blocks,
                free_blocks: st.f_bfree,
                avail_blocks: st.f_bavail,
                is_case_sensitive,
            });
        }

        let observed_at = Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true);
        Ok(unify_and_build_macos_volumes(&records, &observed_at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unifies_macos_apfs_system_and_data_volumes_filters_helpers_and_tags_shared_containers() {
        let records = vec![
            RawMacosMountRecord {
                mount_point: "/".into(),
                mount_source: "/dev/disk3s1s1".into(),
                fs_type: "apfs".into(),
                is_local: true,
                is_read_only: true,
                is_dont_browse: false,
                is_removable: false,
                volume_uuid: Some("11112222-3333-4444-5555-666677778888".into()),
                volume_name: Some("Macintosh HD".into()),
                block_size: 4096,
                total_blocks: 125_000_000,
                free_blocks: 40_000_000,
                avail_blocks: 0, // read-only system snapshot reports 0 writable blocks
                is_case_sensitive: Some(false),
            },
            RawMacosMountRecord {
                mount_point: "/dev".into(),
                mount_source: "devfs".into(),
                fs_type: "devfs".into(),
                is_local: true,
                is_read_only: false,
                is_dont_browse: true,
                is_removable: false,
                volume_uuid: None,
                volume_name: None,
                block_size: 512,
                total_blocks: 100,
                free_blocks: 0,
                avail_blocks: 0,
                is_case_sensitive: None,
            },
            RawMacosMountRecord {
                mount_point: "/System/Volumes/VM".into(),
                mount_source: "/dev/disk3s6".into(),
                fs_type: "apfs".into(),
                is_local: true,
                is_read_only: false,
                is_dont_browse: true,
                is_removable: false,
                volume_uuid: Some("aaaa".into()),
                volume_name: Some("VM".into()),
                block_size: 4096,
                total_blocks: 125_000_000,
                free_blocks: 40_000_000,
                avail_blocks: 38_000_000,
                is_case_sensitive: Some(false),
            },
            RawMacosMountRecord {
                mount_point: "/System/Volumes/Preboot".into(),
                mount_source: "/dev/disk3s2".into(),
                fs_type: "apfs".into(),
                is_local: true,
                is_read_only: false,
                is_dont_browse: true,
                is_removable: false,
                volume_uuid: Some("bbbb".into()),
                volume_name: Some("Preboot".into()),
                block_size: 4096,
                total_blocks: 125_000_000,
                free_blocks: 40_000_000,
                avail_blocks: 38_000_000,
                is_case_sensitive: Some(false),
            },
            RawMacosMountRecord {
                mount_point: "/System/Volumes/Data".into(),
                mount_source: "/dev/disk3s5".into(),
                fs_type: "apfs".into(),
                is_local: true,
                is_read_only: false,
                is_dont_browse: true,
                is_removable: false,
                volume_uuid: Some("99990000-aaaa-bbbb-cccc-ddddeeeeffff".into()),
                volume_name: Some("Data".into()),
                block_size: 4096,
                total_blocks: 125_000_000,
                free_blocks: 40_000_000,
                avail_blocks: 38_500_000, // true writable free space!
                is_case_sensitive: Some(false),
            },
            RawMacosMountRecord {
                mount_point: "/Volumes/ScratchAPFS".into(),
                mount_source: "/dev/disk3s7".into(),
                fs_type: "apfs".into(),
                is_local: true,
                is_read_only: false,
                is_dont_browse: false,
                is_removable: false,
                volume_uuid: Some("ABCD1234-5678-90AB-CDEF-1234567890AB".into()),
                volume_name: Some("ScratchAPFS".into()),
                block_size: 4096,
                total_blocks: 125_000_000,
                free_blocks: 40_000_000,
                avail_blocks: 38_500_000,
                is_case_sensitive: Some(true), // Case-sensitive APFS peer!
            },
            RawMacosMountRecord {
                mount_point: "/Volumes/SanDiskExtreme".into(),
                mount_source: "/dev/disk4s2".into(),
                fs_type: "exfat".into(),
                is_local: true,
                is_read_only: false,
                is_dont_browse: false,
                is_removable: true,
                volume_uuid: Some("eeeeffff-1111-2222-3333-444455556666".into()),
                volume_name: Some("SanDiskExtreme".into()),
                block_size: 4096,
                total_blocks: 250_000_000,
                free_blocks: 100_000_000,
                avail_blocks: 100_000_000,
                is_case_sensitive: Some(false),
            },
        ];

        let vols = unify_and_build_macos_volumes(&records, "2026-12-15T12:00:00.000Z");
        let mounts: Vec<&str> = vols.iter().map(|v| v.mount_point.as_str()).collect();
        assert_eq!(
            mounts,
            vec!["/", "/Volumes/SanDiskExtreme", "/Volumes/ScratchAPFS"],
            "System and Data must unify into '/', and VM/Preboot/devfs helpers must be excluded"
        );

        let root = &vols[0];
        assert_eq!(
            root.volume_id,
            "macos-uuid:11112222-3333-4444-5555-666677778888"
        );
        assert_eq!(root.stable_id_kind, StableIdKind::VolumeGuid);
        assert_eq!(root.display_name, "Macintosh HD (/)");
        assert_eq!(root.container_id.as_deref(), Some("apfs-container:disk3"));
        assert_eq!(
            root.caller_available_free_bytes,
            Some(38_500_000 * 4096),
            "Unified '/' must report Data volume's writable f_bavail rather than read-only snapshot 0"
        );
        assert!(root
            .capacity_note
            .as_deref()
            .unwrap_or("")
            .contains("Shares an APFS container pool"));

        let scratch = &vols[2];
        assert_eq!(scratch.container_id, root.container_id);
        assert_eq!(scratch.is_case_sensitive, Some(true));
        assert_eq!(root.is_case_sensitive, Some(false));
        assert_eq!(
            scratch.volume_id,
            "macos-uuid:abcd1234-5678-90ab-cdef-1234567890ab"
        );
    }
}
