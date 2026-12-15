use crate::domain::drive::VolumeInfo;
use crate::domain::error::{AppError, AppResult};

/// Read-only abstraction over local OS volume enumeration.
///
/// Production uses `WindowsDriveProvider` (direct Win32 kernel32 calls);
/// unit and integration tests can supply deterministic simulated volumes
/// including unavailable, removable, and re-lettered drives.
pub trait DriveProvider: Send + Sync {
    fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>>;

    fn get_volume(&self, volume_id_or_mount: &str) -> AppResult<VolumeInfo> {
        let target = volume_id_or_mount.trim();
        if target.is_empty() {
            return Err(AppError::Validation(
                "Volume identifier must not be empty.".into(),
            ));
        }

        let volumes = self.list_volumes()?;

        // Primary match: canonical stable volume_id
        if let Some(found) = volumes.iter().find(|v| v.volume_id == target) {
            return Ok(found.clone());
        }

        // Secondary match: mount point (e.g. "C:\", "/", "/Volumes/Data") or drive letter (e.g. "C" or "C:")
        if target.starts_with('/') {
            let clean_target = if target == "/" {
                "/"
            } else {
                target.trim_end_matches('/')
            };
            if let Some(found) = volumes.into_iter().find(|v| {
                let clean_v = if v.mount_point == "/" {
                    "/"
                } else {
                    v.mount_point.trim_end_matches('/')
                };
                if cfg!(target_os = "linux") {
                    clean_v == clean_target
                } else {
                    clean_v.eq_ignore_ascii_case(clean_target)
                }
            }) {
                return Ok(found);
            }
            return Err(AppError::VolumeNotFound(target.to_string()));
        }

        let normalized_letter = target
            .trim_end_matches('\\')
            .trim_end_matches(':')
            .to_ascii_uppercase();

        if let Some(found) = volumes.into_iter().find(|v| {
            v.drive_letter
                .as_deref()
                .map(|l| l.eq_ignore_ascii_case(&normalized_letter))
                .unwrap_or(false)
                || v.mount_point.eq_ignore_ascii_case(target)
        }) {
            return Ok(found);
        }

        Err(AppError::VolumeNotFound(target.to_string()))
    }
}

#[cfg(test)]
pub mod mock {
    use std::sync::Mutex;

    use super::DriveProvider;
    use crate::domain::drive::VolumeInfo;
    use crate::domain::error::AppResult;

    pub struct MockDriveProvider {
        volumes: Mutex<Vec<VolumeInfo>>,
    }

    impl MockDriveProvider {
        pub fn new(volumes: Vec<VolumeInfo>) -> Self {
            Self {
                volumes: Mutex::new(volumes),
            }
        }

        pub fn set_volumes(&self, next: Vec<VolumeInfo>) {
            let mut guard = self.volumes.lock().expect("mock lock");
            *guard = next;
        }
    }

    impl DriveProvider for MockDriveProvider {
        fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>> {
            let guard = self.volumes.lock().expect("mock lock");
            Ok(guard.clone())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::mock::MockDriveProvider;
    use super::DriveProvider;
    use crate::domain::drive::{
        compute_volume_wide_capacity, format_display_name, DriveType, StableIdKind,
        UnavailableReason, VolumeInfo, VolumeStatus,
    };
    use crate::domain::error::AppError;

    #[test]
    fn resolves_relettered_removable_drive_by_stable_volume_id() {
        let vol_id = "vol:{aaaa1111-bbbb-cccc-dddd-eeeeffff0000}";
        let initial = VolumeInfo {
            volume_id: vol_id.into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("E".into()),
            mount_point: "E:\\".into(),
            label: Some("PortableSSD".into()),
            display_name: format_display_name(Some("PortableSSD"), Some("E"), DriveType::Removable),
            file_system: Some("exFAT".into()),
            drive_type: DriveType::Removable,
            is_removable: true,
            status: VolumeStatus::Ready,
            capacity: compute_volume_wide_capacity(
                1_000_000_000_000,
                600_000_000_000,
                600_000_000_000,
                Some(1_000_000_000_000),
            ),
            caller_available_free_bytes: Some(600_000_000_000),
            unavailable_reason: None,
            status_message: None,
            observed_at: "2026-12-04T00:00:00Z".into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        };

        let provider = MockDriveProvider::new(vec![initial.clone()]);
        assert_eq!(
            provider.get_volume(vol_id).unwrap().drive_letter.as_deref(),
            Some("E")
        );

        // Simulate drive changing letter from E: to G:
        let mut relettered = initial;
        relettered.drive_letter = Some("G".into());
        relettered.mount_point = "G:\\".into();
        provider.set_volumes(vec![relettered]);

        let resolved = provider.get_volume(vol_id).expect("resolve by guid");
        assert_eq!(resolved.drive_letter.as_deref(), Some("G"));
        assert_eq!(resolved.mount_point, "G:\\");
    }

    #[test]
    fn surfaces_unavailable_drive_and_missing_volume_errors_cleanly() {
        let empty_reader = VolumeInfo {
            volume_id: "vol:{00000000-1111-2222-3333-444444444444}".into(),
            stable_id_kind: StableIdKind::VolumeGuid,
            is_stable_id: true,
            drive_letter: Some("F".into()),
            mount_point: "F:\\".into(),
            label: None,
            display_name: format_display_name(None, Some("F"), DriveType::Removable),
            file_system: None,
            drive_type: DriveType::Removable,
            is_removable: true,
            status: VolumeStatus::Unavailable,
            capacity: None,
            caller_available_free_bytes: None,
            unavailable_reason: Some(UnavailableReason::MediaNotPresent),
            status_message: Some(UnavailableReason::MediaNotPresent.user_message().into()),
            observed_at: "2026-12-04T00:00:00Z".into(),
            container_id: None,
            capacity_note: None,
            is_case_sensitive: None,
        };

        let provider = MockDriveProvider::new(vec![empty_reader]);
        let f_vol = provider.get_volume("F:").expect("found F:");
        assert_eq!(f_vol.status, VolumeStatus::Unavailable);
        assert_eq!(
            f_vol.unavailable_reason,
            Some(UnavailableReason::MediaNotPresent)
        );

        let missing = provider.get_volume("Z:");
        assert!(matches!(missing, Err(AppError::VolumeNotFound(_))));
    }
}
