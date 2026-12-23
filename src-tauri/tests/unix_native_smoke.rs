#![cfg(unix)]

use std::fs;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use gravity_lib::apps::AppUninstallCoordinator;
use gravity_lib::cleanup::{CleanupCoordinator, CleanupCoordinatorDeps};
use gravity_lib::db::{scans_repo, snapshots_repo, trees_repo, volumes_repo, Database};
use gravity_lib::detective::compare_snapshot_trees;
use gravity_lib::domain::cleanup::{CleanupConfirmationOperation, ManualRemovalMode};
use gravity_lib::domain::detective::{SnapshotCaptureMode, SnapshotSaveOutcome};
use gravity_lib::domain::drive::{DriveType, StableIdKind, VolumeInfo, VolumeStatus};
use gravity_lib::domain::error::AppResult;
use gravity_lib::domain::explorer::{
    ExplorerListingRequest, ExplorerSortField, LargestFilesRequest, LargestFilesScope,
    SortDirection,
};
use gravity_lib::domain::platform::{HostOsFamily, PlatformCapabilities};
use gravity_lib::domain::scan::ScanOutcome;
use gravity_lib::logging::BoundedLogger;
use gravity_lib::platform::instance::NoopSingleInstanceHandle;
#[cfg(target_os = "linux")]
use gravity_lib::platform::LinuxDriveProvider;
#[cfg(target_os = "macos")]
use gravity_lib::platform::MacosDriveProvider;
use gravity_lib::platform::{
    CleanupFsOps, DriveProvider, FsEntryReader, SafetyEnvironmentSnapshot, StaticSafetyEnvProvider,
    UnixCleanupFs, UnixFsEntryReader, UnsupportedInstalledAppProvider,
};
use gravity_lib::scanner::tree_index::ScanTreeIndex;
use gravity_lib::scanner::worker::{execute_volume_scan, ScanJobConfig};
use gravity_lib::scanner::ScanCoordinator;

struct StaticVolumeProvider {
    volumes: Vec<VolumeInfo>,
}

impl DriveProvider for StaticVolumeProvider {
    fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>> {
        Ok(self.volumes.clone())
    }
}

#[test]
fn native_unix_real_volume_discovery_reports_truthful_root_mount_and_capacity() {
    #[cfg(target_os = "linux")]
    let provider = LinuxDriveProvider::new();
    #[cfg(target_os = "macos")]
    let provider = MacosDriveProvider::new();

    let volumes = provider
        .list_volumes()
        .expect("native OS volume discovery must succeed under standard non-root user");

    #[cfg(target_os = "macos")]
    {
        assert!(
            !volumes.is_empty(),
            "expected at least one local mounted volume"
        );
        let root = volumes
            .iter()
            .find(|v| v.mount_point == "/")
            .expect("root volume '/' must be discovered");
        assert_eq!(root.status, VolumeStatus::Ready);
        let cap = root
            .capacity
            .as_ref()
            .expect("root volume must report real capacity");
        assert!(cap.total_bytes > 0);
        assert!(cap.free_bytes <= cap.total_bytes);
        assert_eq!(cap.used_bytes + cap.free_bytes, cap.total_bytes);
        assert!(cap.available_free_bytes <= cap.free_bytes);
        assert!(
            !volumes
                .iter()
                .any(|v| v.mount_point == "/System/Volumes/Data"),
            "macOS must unify /System/Volumes/Data into '/' rather than double-counting it"
        );
        assert!(
            root.is_case_sensitive.is_some(),
            "macOS root volume should report pathconf(_PC_CASE_SENSITIVE)"
        );
    }

    #[cfg(target_os = "linux")]
    {
        use gravity_lib::platform::linux_drives::{
            is_eligible_local_linux_mount, parse_linux_mountinfo,
        };

        let raw_mountinfo =
            fs::read_to_string("/proc/self/mountinfo").expect("read /proc/self/mountinfo");
        let parsed = parse_linux_mountinfo(&raw_mountinfo);
        let root_entry = parsed
            .iter()
            .find(|e| e.mount_point == "/")
            .expect("Linux /proc/self/mountinfo must contain a '/' root entry");

        if is_eligible_local_linux_mount(root_entry) {
            // Real local Linux root filesystem (e.g. ext4/xfs/btrfs on Ubuntu 24.04 runner or desktop):
            // `/` must be reported with Ready status and truthful capacity.
            assert!(
                !volumes.is_empty(),
                "expected at least one local mounted volume on real Linux root"
            );
            let root = volumes
                .iter()
                .find(|v| v.mount_point == "/")
                .expect("eligible local Linux root volume '/' must be discovered");
            assert_eq!(root.status, VolumeStatus::Ready);
            let cap = root
                .capacity
                .as_ref()
                .expect("root volume must report real capacity");
            assert!(cap.total_bytes > 0);
            assert!(cap.free_bytes <= cap.total_bytes);
            assert_eq!(cap.used_bytes + cap.free_bytes, cap.total_bytes);
            assert!(cap.available_free_bytes <= cap.free_bytes);
        } else {
            // Containerized virtual root (e.g. `overlay` inside Fedora 44 CI container):
            // GRAVITY intentionally excludes virtual/overlay filesystems rather than exposing them.
            assert!(
                !volumes.iter().any(|v| v.mount_point == "/"),
                "virtual/container root filesystem '{}' at '/' must stay excluded from user volumes",
                root_entry.fs_type
            );
        }

        // Every visible local volume (if any exist in the host/container) must satisfy truthful capacity invariants.
        for vol in &volumes {
            if let Some(cap) = vol.capacity.as_ref() {
                assert!(cap.total_bytes > 0);
                assert!(cap.free_bytes <= cap.total_bytes);
                assert_eq!(cap.used_bytes + cap.free_bytes, cap.total_bytes);
                assert!(cap.available_free_bytes <= cap.free_bytes);
            }
        }

        for forbidden in ["/proc", "/sys", "/dev", "/run"] {
            assert!(
                !volumes.iter().any(|v| v.mount_point == forbidden),
                "Linux mount discovery must exclude pseudo/runtime mount {forbidden}"
            );
        }
    }
}

#[test]
fn native_unix_end_to_end_scan_cancel_drilldown_restart_diff_and_fail_closed_cleanup() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let app_data_dir = tmp.path().join("gravity_isolated_data");
    let fixture_root = tmp.path().join("disposable_volume");
    fs::create_dir_all(app_data_dir.join("logs")).expect("mkdir logs");
    fs::create_dir_all(fixture_root.join("Videos/2026")).expect("mkdir videos");
    fs::create_dir_all(fixture_root.join("Docs")).expect("mkdir docs");

    let video_a = fixture_root.join("Videos/2026/clip_a.mp4");
    let doc_a = fixture_root.join("Docs/notes.txt");
    fs::write(&video_a, vec![0x42u8; 64 * 1024]).expect("write clip_a");
    fs::write(&doc_a, vec![0x24u8; 8 * 1024]).expect("write notes");

    let vol_id = "mount:disposable-native-e2e".to_string();
    let vol = VolumeInfo {
        volume_id: vol_id.clone(),
        stable_id_kind: StableIdKind::MountFallback,
        is_stable_id: false,
        drive_letter: None,
        mount_point: fixture_root.to_string_lossy().into_owned(),
        label: Some("DisposableVol".into()),
        display_name: format!("DisposableVol ({})", fixture_root.display()),
        file_system: Some("apfs_or_ext4".into()),
        drive_type: DriveType::Fixed,
        is_removable: false,
        status: VolumeStatus::Ready,
        capacity: None,
        caller_available_free_bytes: None,
        unavailable_reason: None,
        status_message: None,
        observed_at: "2026-12-15T18:30:00Z".into(),
        container_id: None,
        capacity_note: None,
        is_case_sensitive: Some(true),
    };

    let drives: Arc<dyn DriveProvider> = Arc::new(StaticVolumeProvider {
        volumes: vec![vol.clone()],
    });
    let fs_reader: Arc<dyn FsEntryReader> = Arc::new(UnixFsEntryReader::new(Arc::clone(&drives)));
    let fs_ops: Arc<dyn CleanupFsOps> = Arc::new(UnixCleanupFs::new(Arc::clone(&drives)));

    // 1. Pre-cancelled scan terminates immediately as Cancelled without hanging
    let pre_cancel = Arc::new(AtomicBool::new(true));
    let cancelled_out = execute_volume_scan(
        ScanJobConfig {
            scan_id: "unix-cancel-1".into(),
            volume_id: vol_id.clone(),
            mount_point: fixture_root.clone(),
            is_removable: false,
            worker_threads_override: Some(2),
        },
        Arc::clone(&fs_reader),
        pre_cancel,
        || None,
        |_| {},
    );
    assert_eq!(cancelled_out.summary.outcome, ScanOutcome::Cancelled);

    // 2. Real Scan #1 -> verify drill-down, largest files, and SQLite persistence
    let out_1 = execute_volume_scan(
        ScanJobConfig {
            scan_id: "unix-scan-1".into(),
            volume_id: vol_id.clone(),
            mount_point: fixture_root.clone(),
            is_removable: false,
            worker_threads_override: Some(2),
        },
        Arc::clone(&fs_reader),
        Arc::new(AtomicBool::new(false)),
        || None,
        |_| {},
    );
    assert_eq!(out_1.summary.outcome, ScanOutcome::Completed);
    assert_eq!(out_1.summary.files_count, 2);
    assert_eq!(out_1.summary.scanned_logical_bytes, 72 * 1024);

    let tree_1 = out_1.tree_index.expect("tree 1");
    let root_listing = tree_1
        .query_listing(&ExplorerListingRequest {
            volume_id: vol_id.clone(),
            scan_id: out_1.summary.scan_id.clone(),
            dir_id: Some(0),
            focus_root_entry_name: None,
            reveal_key: None,
            category_filter: None,
            sort_field: ExplorerSortField::EstimatedBytes,
            sort_direction: SortDirection::Desc,
            offset: 0,
            limit: 50,
        })
        .expect("root drill-down");
    assert_eq!(root_listing.dir_total_files_count, 2);

    let largest = tree_1
        .query_largest_files(&LargestFilesRequest {
            volume_id: vol_id.clone(),
            scan_id: out_1.summary.scan_id.clone(),
            scope: LargestFilesScope::AllFiles,
            category_filter: None,
            limit: 20,
        })
        .expect("largest files");
    assert_eq!(largest.items.len(), 2);
    assert_eq!(largest.items[0].name, "clip_a.mp4");

    let db_path = app_data_dir.join("gravity.db");
    let snap_1_id = {
        let db = Database::open(db_path.clone()).expect("open db session 1");
        let enc_1 = tree_1.encode_compressed_binary().expect("encode tree 1");
        let snap_id = db
            .with_conn(|conn| {
                volumes_repo::upsert_volumes(conn, std::slice::from_ref(&vol))?;
                scans_repo::insert_scan_summary(conn, &out_1.summary)?;
                trees_repo::upsert_encoded_latest_scan_tree(
                    conn,
                    &vol_id,
                    &out_1.summary.scan_id,
                    &enc_1,
                )?;
                let res = snapshots_repo::try_save_snapshot_from_scan(
                    conn,
                    &vol_id,
                    &out_1.summary.scan_id,
                    Some("Before growth"),
                    true,
                    SnapshotCaptureMode::ManualBaseline,
                )?;
                match res {
                    SnapshotSaveOutcome::Saved(s) => Ok(s.snapshot_id),
                    other => panic!("unexpected snapshot outcome: {other:?}"),
                }
            })
            .expect("persist scan 1");
        db.checkpoint_wal_truncate().expect("WAL flush");
        snap_id
    };

    // 3. Mutate disposable fixture (+128 KiB new video), reopen SQLite (simulating app restart!),
    //    run Scan #2, save Snapshot #2, and verify exact diff growth!
    let video_b = fixture_root.join("Videos/2026/clip_b.mp4");
    fs::write(&video_b, vec![0x99u8; 128 * 1024]).expect("write clip_b");

    let out_2 = execute_volume_scan(
        ScanJobConfig {
            scan_id: "unix-scan-2".into(),
            volume_id: vol_id.clone(),
            mount_point: fixture_root.clone(),
            is_removable: false,
            worker_threads_override: Some(2),
        },
        Arc::clone(&fs_reader),
        Arc::new(AtomicBool::new(false)),
        || None,
        |_| {},
    );
    assert_eq!(out_2.summary.files_count, 3);
    assert_eq!(out_2.summary.scanned_logical_bytes, 200 * 1024);

    let db_reopened = Arc::new(Database::open(db_path).expect("reopen db after restart"));
    let tree_2 = out_2.tree_index.expect("tree 2");
    let enc_2 = tree_2.encode_compressed_binary().expect("encode tree 2");
    let (snap_1_loaded, tree_1_loaded, snap_2_loaded) = db_reopened
        .with_conn(|conn| {
            scans_repo::insert_scan_summary(conn, &out_2.summary)?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                &vol_id,
                &out_2.summary.scan_id,
                &enc_2,
            )?;
            let res2 = snapshots_repo::try_save_snapshot_from_scan(
                conn,
                &vol_id,
                &out_2.summary.scan_id,
                Some("After growth"),
                false,
                SnapshotCaptureMode::ManualSnapshot,
            )?;
            let s2 = match res2 {
                SnapshotSaveOutcome::Saved(s) => *s,
                other => panic!("unexpected snapshot 2 outcome: {other:?}"),
            };
            let s1 = snapshots_repo::get_snapshot_summary(conn, &vol_id, &snap_1_id)?;
            let b1 = trees_repo::get_scan_tree_blob(conn, &vol_id, &s1.scan_id)?
                .expect("snap 1 blob survived restart");
            let decoded_1 = ScanTreeIndex::decode_binary(&b1)?;
            Ok((s1, decoded_1, s2))
        })
        .expect("persist scan 2 and reload snap 1");

    let diff = compare_snapshot_trees(snap_1_loaded, &tree_1_loaded, snap_2_loaded, &tree_2)
        .expect("compare persisted snapshots across restart");
    assert!(
        diff.scanned_allocated_delta_bytes > 0,
        "restarted diff must detect positive allocated growth"
    );
    assert!(
        diff.top_growth_folders
            .iter()
            .any(|f| f.relative_path.contains("Videos")),
        "Videos folder must be attributed as top growth contributor"
    );

    // 4. Verify platform capabilities, CleanupCoordinator, and AppUninstallCoordinator fail closed on Linux/macOS!
    let caps = PlatformCapabilities::for_host(
        HostOsFamily::current(),
        std::env::consts::ARCH,
        false,
        false,
    );
    assert!(!caps.supports_verified_manual_delete);
    assert!(!caps.supports_verified_cleanup_delete);
    assert!(!caps.supports_verified_quarantine);
    assert!(!caps.supports_windows_app_uninstall);
    assert!(caps.supports_read_only_cleanup_inspection);

    let logger = Arc::new(BoundedLogger::new(app_data_dir.join("logs")).expect("logger"));
    let scanner = Arc::new(ScanCoordinator::new(Arc::clone(&fs_reader)));
    let cleanup = CleanupCoordinator::new(CleanupCoordinatorDeps {
        db: Arc::clone(&db_reopened),
        drives: Arc::clone(&drives),
        fs_reader,
        fs_ops,
        scanner: Arc::clone(&scanner),
        instance_guard: Arc::new(NoopSingleInstanceHandle),
        app_local_data_dir: app_data_dir.clone(),
        logger: Arc::clone(&logger),
    });

    assert!(cleanup
        .prepare_cleanup_confirmation(
            "fake-preview",
            CleanupConfirmationOperation::PermanentDelete,
            &["c1".into()],
        )
        .is_err());
    assert!(cleanup
        .inspect_manual_removal_targets(
            &vol_id,
            &[video_a.to_string_lossy().into_owned()],
            ManualRemovalMode::RecycleBin,
        )
        .is_err());
    assert!(cleanup
        .inspect_manual_removal_targets(
            &vol_id,
            &[video_a.to_string_lossy().into_owned()],
            ManualRemovalMode::PermanentDelete,
        )
        .is_err());
    assert!(cleanup.execute_manual_delete("fake-session").is_err());

    let apps = AppUninstallCoordinator::new(
        Arc::new(UnsupportedInstalledAppProvider),
        Arc::clone(&drives),
        scanner,
        Arc::clone(&db_reopened),
        Arc::new(StaticSafetyEnvProvider::new(
            SafetyEnvironmentSnapshot::default(),
        )),
        app_data_dir,
        logger,
    );
    let catalog = apps
        .list_installed_apps()
        .expect("unsupported catalog returns empty supported=false");
    assert!(!catalog.supported);
    assert!(catalog.entries.is_empty());
    assert!(apps.start_uninstall_handoff("app:test:fake").is_err());

    assert!(
        video_a.exists() && video_b.exists() && doc_a.exists(),
        "all fixture files must remain untouched in fail-closed read-only mode"
    );
}
