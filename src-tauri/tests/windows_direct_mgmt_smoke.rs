#![cfg(windows)]
#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use gravity_lib::apps::AppUninstallCoordinator;
use gravity_lib::cleanup::{CleanupCoordinator, CleanupCoordinatorDeps};
use gravity_lib::db::{scans_repo, snapshots_repo, trees_repo, volumes_repo, Database};
use gravity_lib::detective::compare_snapshot_trees;
use gravity_lib::domain::cleanup::{DeleteItemSkipReason, FileSafetyClass, ManualRemovalMode};
use gravity_lib::domain::detective::{SnapshotCaptureMode, SnapshotSaveOutcome};
use gravity_lib::domain::drive::{DriveType, StableIdKind, VolumeInfo, VolumeStatus};
use gravity_lib::domain::error::AppResult;
use gravity_lib::domain::installed_apps::{
    UninstallCompletionVerification, UninstallRouteKind, UninstallSessionStatus,
};
use gravity_lib::domain::scan::ScanOutcome;
use gravity_lib::logging::BoundedLogger;
use gravity_lib::platform::{
    ActivateExistingCallback, CleanupChildEntry, CleanupFsError, CleanupFsOps, CleanupNodeProbe,
    DriveProvider, FsEntryReader, ResolvedCanonicalPaths, SafetyEnvironmentProvider,
    ShutdownExistingCallback, SingleInstanceHandle, StaticSafetyEnvProvider,
    VerifiedDirectoryTarget, VerifiedMoveOutcome, VerifiedMoveTarget, VerifiedRecycleTarget,
    VerifiedRegularFileTarget, WindowsCleanupFs, WindowsDriveProvider, WindowsFsEntryReader,
    WindowsInstalledAppProvider, WindowsSafetyEnvProvider,
};
use gravity_lib::scanner::tree_index::ScanTreeIndex;
use gravity_lib::scanner::worker::{execute_volume_scan, ScanJobConfig};
use gravity_lib::scanner::ScanCoordinator;

struct TestExclusiveInstance;

impl SingleInstanceHandle for TestExclusiveInstance {
    fn is_exclusive_owner(&self) -> bool {
        true
    }
    fn set_activate_callback(&self, _cb: ActivateExistingCallback) {}
    fn set_shutdown_callback(&self, _cb: ShutdownExistingCallback) {}
    fn shutdown(&self) {}
}

/// Thin test adapter that delegates every real Win32 handle probe and deletion directly to
/// `WindowsCleanupFs` while mapping a clean test directory as a synthetic volume mount root
/// when the test checkout itself lives under `Users\<user>\.*` or `AppData\Local\Temp`.
struct AnchoredRealWindowsFs {
    inner: WindowsCleanupFs,
    vol_id: String,
    mount_root: PathBuf,
}

impl CleanupFsOps for AnchoredRealWindowsFs {
    fn resolve_volume_for_path(&self, path: &Path) -> Result<(String, PathBuf), CleanupFsError> {
        if path.starts_with(&self.mount_root) {
            return Ok((self.vol_id.clone(), self.mount_root.clone()));
        }
        self.inner.resolve_volume_for_path(path)
    }

    fn verify_no_reparse_ancestors(
        &self,
        path: &Path,
        stop_at_mount: &Path,
    ) -> Result<(), CleanupFsError> {
        self.inner.verify_no_reparse_ancestors(path, stop_at_mount)
    }

    fn resolve_canonical_path_within_mount(
        &self,
        path: &Path,
        mount_root: &Path,
    ) -> Result<ResolvedCanonicalPaths, CleanupFsError> {
        self.inner
            .resolve_canonical_path_within_mount(path, mount_root)
    }

    fn probe_entry(
        &self,
        path: &Path,
        cluster_bytes: u64,
        check_exclusive: bool,
    ) -> Result<CleanupNodeProbe, CleanupFsError> {
        self.inner.probe_entry(path, cluster_bytes, check_exclusive)
    }

    fn probe_delete_permission(&self, path: &Path) -> Result<(), CleanupFsError> {
        self.inner.probe_delete_permission(path)
    }

    fn list_dir_entries(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(CleanupChildEntry) -> bool,
    ) -> Result<(), CleanupFsError> {
        self.inner.list_dir_entries(dir, on_entry)
    }

    fn query_compressed_file_bytes(&self, file_path: &Path) -> Option<u64> {
        self.inner.query_compressed_file_bytes(file_path)
    }

    fn read_small_text_prefix(&self, file_path: &Path, max_bytes: usize) -> Option<String> {
        self.inner.read_small_text_prefix(file_path, max_bytes)
    }

    fn ensure_plain_dir_all(&self, dir: &Path, stop_at_mount: &Path) -> Result<(), CleanupFsError> {
        self.inner.ensure_plain_dir_all(dir, stop_at_mount)
    }

    fn move_verified_entry_same_volume(
        &self,
        src: &Path,
        dst: &Path,
        expected: &VerifiedMoveTarget,
    ) -> Result<VerifiedMoveOutcome, CleanupFsError> {
        let (real_vid, _) = self.inner.resolve_volume_for_path(&expected.mount_root)?;
        let translated = VerifiedMoveTarget {
            volume_id: real_vid,
            mount_root: expected.mount_root.clone(),
            kind: expected.kind.clone(),
        };
        self.inner
            .move_verified_entry_same_volume(src, dst, &translated)
    }

    fn delete_verified_regular_file(
        &self,
        path: &Path,
        expected: &VerifiedRegularFileTarget,
    ) -> Result<(), CleanupFsError> {
        let (real_vid, _) = self.inner.resolve_volume_for_path(&expected.mount_root)?;
        let translated = VerifiedRegularFileTarget {
            volume_id: real_vid,
            ..expected.clone()
        };
        self.inner.delete_verified_regular_file(path, &translated)
    }

    fn recycle_verified_target(
        &self,
        path: &Path,
        expected: &VerifiedRecycleTarget,
    ) -> Result<(), CleanupFsError> {
        let translated = match expected {
            VerifiedRecycleTarget::RegularFile(f) => {
                let (real_vid, _) = self.inner.resolve_volume_for_path(&f.mount_root)?;
                VerifiedRecycleTarget::RegularFile(VerifiedRegularFileTarget {
                    volume_id: real_vid,
                    ..f.clone()
                })
            }
            VerifiedRecycleTarget::Directory(d) => {
                let (real_vid, _) = self.inner.resolve_volume_for_path(&d.mount_root)?;
                VerifiedRecycleTarget::Directory(VerifiedDirectoryTarget {
                    volume_id: real_vid,
                    ..d.clone()
                })
            }
        };
        self.inner.recycle_verified_target(path, &translated)
    }

    fn delete_verified_directory_tree(
        &self,
        path: &Path,
        expected: &VerifiedDirectoryTarget,
    ) -> Result<(), CleanupFsError> {
        let (real_vid, _) = self.inner.resolve_volume_for_path(&expected.mount_root)?;
        let translated = VerifiedDirectoryTarget {
            volume_id: real_vid,
            ..expected.clone()
        };
        self.inner.delete_verified_directory_tree(path, &translated)
    }

    fn pick_folder_dialog(&self, title: &str) -> Option<PathBuf> {
        self.inner.pick_folder_dialog(title)
    }

    fn reveal_in_file_explorer(
        &self,
        path: &Path,
        select_item: bool,
    ) -> Result<(), CleanupFsError> {
        self.inner.reveal_in_file_explorer(path, select_item)
    }
}

struct CombinedDriveProvider {
    inner: WindowsDriveProvider,
    extra: Option<VolumeInfo>,
}

impl DriveProvider for CombinedDriveProvider {
    fn list_volumes(&self) -> AppResult<Vec<VolumeInfo>> {
        let mut vols = self.inner.list_volumes()?;
        if let Some(ref extra) = self.extra {
            vols.push(extra.clone());
        }
        Ok(vols)
    }
}

struct SubstGuard {
    drive: String,
    active: bool,
}

impl SubstGuard {
    fn create(backing: &Path) -> Result<Self, String> {
        let existing_letters: Vec<char> = ('A'..='Z')
            .filter(|ch| PathBuf::from(format!("{ch}:\\")).exists())
            .collect();
        let chosen = ['B', 'A', 'Z', 'Y', 'X', 'W', 'V', 'U', 'T']
            .into_iter()
            .find(|c| !existing_letters.contains(c))
            .ok_or_else(|| {
                "No free drive letter available for temporary subst drive.".to_string()
            })?;
        let drive = format!("{chosen}:");
        let output = Command::new("subst")
            .arg(&drive)
            .arg(backing)
            .output()
            .map_err(|e| format!("Failed invoking subst: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "subst {drive} failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(Self {
            drive,
            active: true,
        })
    }

    fn root_path(&self) -> PathBuf {
        PathBuf::from(format!("{}\\", self.drive))
    }
}

impl Drop for SubstGuard {
    fn drop(&mut self) {
        if self.active {
            let _ = Command::new("subst").args([&self.drive, "/D"]).status();
            self.active = false;
        }
    }
}

struct RegKeyGuard {
    key_path: String,
}

impl Drop for RegKeyGuard {
    fn drop(&mut self) {
        let _ = Command::new("reg")
            .args(["delete", &self.key_path, "/f"])
            .output();
    }
}

struct JunctionGuard {
    path: PathBuf,
}

impl Drop for JunctionGuard {
    fn drop(&mut self) {
        if self.path.exists() {
            let _ = Command::new("cmd")
                .args(["/C", "rmdir", &self.path.display().to_string()])
                .output();
        }
    }
}

fn find_volume_for_path(drives: &dyn DriveProvider, path: &Path) -> VolumeInfo {
    let raw = path.to_string_lossy();
    let letter = raw
        .chars()
        .next()
        .map(|c| c.to_ascii_uppercase().to_string())
        .expect("path must start with Windows drive letter");
    drives
        .list_volumes()
        .expect("WindowsDriveProvider::list_volumes must succeed")
        .into_iter()
        .find(|v| {
            v.drive_letter
                .as_deref()
                .is_some_and(|dl| dl.eq_ignore_ascii_case(&letter))
                || v.mount_point
                    .to_ascii_uppercase()
                    .starts_with(&format!("{letter}:"))
        })
        .unwrap_or_else(|| panic!("Could not locate volume for drive {letter}:"))
}

fn is_ci_environment() -> bool {
    std::env::var("GITHUB_ACTIONS")
        .map(|v| v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

// Cargo puts integration fixtures in target/tmp. GRAVITY correctly blocks new
// files under any tmp component. Keep personal-file fixtures beside that tree
// on the same volume, in a fresh directory owned by this test only.
fn disposable_fixture() -> tempfile::TempDir {
    let target = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .parent()
        .expect("Cargo target directory");
    tempfile::Builder::new()
        .prefix("gravity-smoke-")
        .tempdir_in(target)
        .expect("create isolated fixture beside Cargo tmp")
}

fn is_under_users_profile(path: &Path) -> bool {
    let lower = path.to_string_lossy().to_ascii_lowercase();
    lower.contains(r":\users\")
}

#[test]
fn native_windows_direct_management_protection_deletion_and_rescan() {
    let tmp = disposable_fixture();
    let app_data_dir = tmp.path().join("gravity_isolated_data");
    fs::create_dir_all(app_data_dir.join("logs")).expect("mkdir logs");

    let use_direct_host_vol = !is_under_users_profile(tmp.path());
    let vol_mount_root = if use_direct_host_vol {
        let host_v = find_volume_for_path(&WindowsDriveProvider::new(), tmp.path());
        PathBuf::from(host_v.mount_point)
    } else {
        let fake_mount = tmp.path().join("sandbox_vol_root");
        fs::create_dir_all(&fake_mount).expect("mkdir sandbox_vol_root");
        fake_mount
    };

    let personal_root = if use_direct_host_vol {
        tmp.path().join("disposable_personal_root")
    } else {
        vol_mount_root.join("PersonalData")
    };
    fs::create_dir_all(&personal_root).expect("mkdir personal_root");

    let (drives, fs_ops, target_vol): (Arc<dyn DriveProvider>, Arc<dyn CleanupFsOps>, VolumeInfo) =
        if use_direct_host_vol {
            let d = WindowsDriveProvider::new();
            let v = find_volume_for_path(&d, &personal_root);
            (Arc::new(d), Arc::new(WindowsCleanupFs::new()), v)
        } else {
            let vol_id = "vol:{win-smoke-anchored}".to_string();
            let extra_vol = VolumeInfo {
                volume_id: vol_id.clone(),
                stable_id_kind: StableIdKind::VolumeGuid,
                is_stable_id: true,
                drive_letter: None,
                mount_point: vol_mount_root.display().to_string(),
                label: Some("SmokeVol".into()),
                display_name: "SmokeVol".into(),
                file_system: Some("NTFS".into()),
                drive_type: DriveType::Fixed,
                is_removable: false,
                status: VolumeStatus::Ready,
                capacity: None,
                caller_available_free_bytes: None,
                unavailable_reason: None,
                status_message: None,
                observed_at: "2026-12-23T12:00:00Z".into(),
                container_id: None,
                capacity_note: None,
                is_case_sensitive: Some(false),
            };
            (
                Arc::new(CombinedDriveProvider {
                    inner: WindowsDriveProvider::new(),
                    extra: Some(extra_vol.clone()),
                }),
                Arc::new(AnchoredRealWindowsFs {
                    inner: WindowsCleanupFs::new(),
                    vol_id,
                    mount_root: vol_mount_root.clone(),
                }),
                extra_vol,
            )
        };

    let fs_reader: Arc<dyn FsEntryReader> = Arc::new(WindowsFsEntryReader::new());
    let scanner = Arc::new(ScanCoordinator::new(Arc::clone(&fs_reader)));
    let db = Arc::new(Database::open(app_data_dir.join("gravity.db")).expect("open isolated db"));
    let logger = Arc::new(BoundedLogger::new(app_data_dir.join("logs")).expect("logger"));

    // Preserve real host Windows OS/system/ProgramFiles/WindowsApps/GRAVITY environment while
    // adding ONLY our disposable test directory as an approved personal location.
    let mut real_env = WindowsSafetyEnvProvider::new().snapshot();
    real_env
        .current_user_approved_known_dirs
        .push(personal_root.clone());
    let safety_env: Arc<dyn SafetyEnvironmentProvider> =
        Arc::new(StaticSafetyEnvProvider::new(real_env));

    let cleanup = CleanupCoordinator::new(CleanupCoordinatorDeps {
        db: Arc::clone(&db),
        drives: Arc::clone(&drives),
        fs_reader: Arc::clone(&fs_reader),
        fs_ops: Arc::clone(&fs_ops),
        scanner: Arc::clone(&scanner),
        instance_guard: Arc::new(TestExclusiveInstance),
        app_local_data_dir: app_data_dir.clone(),
        logger: Arc::clone(&logger),
    });
    cleanup.set_safety_env_provider(Arc::clone(&safety_env));

    let apps = Arc::new(AppUninstallCoordinator::new(
        Arc::new(WindowsInstalledAppProvider::new()),
        Arc::clone(&drives),
        Arc::clone(&scanner),
        Arc::clone(&db),
        Arc::clone(&safety_env),
        app_data_dir.clone(),
        Arc::clone(&logger),
    ));
    let apps_for_dirs = Arc::clone(&apps);
    cleanup.set_registered_app_dirs_provider(Arc::new(move || {
        apps_for_dirs.verified_installed_app_dirs()
    }));

    // 1. Real Windows system file protection (read-only check; never modifies Windows!)
    let ntoskrnl = PathBuf::from(r"C:\Windows\System32\ntoskrnl.exe");
    if ntoskrnl.exists() {
        let sys_vol = find_volume_for_path(drives.as_ref(), &ntoskrnl);
        let sys_insp = cleanup
            .inspect_manual_removal_targets(
                &sys_vol.volume_id,
                &[ntoskrnl.display().to_string()],
                ManualRemovalMode::PermanentDelete,
            )
            .expect("system file inspection returns excluded summary");
        assert_eq!(sys_insp.removable_count, 0);
        assert_eq!(sys_insp.blocked_count, 1);
        assert!(sys_insp.session_id.is_empty());
        assert_eq!(
            sys_insp.excluded_targets[0].safety_class,
            FileSafetyClass::Protected
        );
    }

    // 2. Live Windows Apps & games catalog protects drivers, shared runtimes, critical components,
    //    and disables Xbox/Microsoft Store PackageManager removal to preserve saves.
    let catalog = apps
        .list_installed_apps()
        .expect("live Windows installed app discovery must succeed");
    assert!(catalog.supported);
    let forbidden_actionable_tokens = [
        "microsoft visual c++",
        "webview2 runtime",
        "microsoft odbc driver",
        "microsoft ole db driver",
        "npcap",
        "usbpcap",
        "vss writer",
        "xbox service",
        "oneapi level zero",
        "microsoft silverlight",
    ];
    for entry in &catalog.entries {
        assert_ne!(
            entry.route_kind,
            UninstallRouteKind::XboxPackageManager,
            "Xbox/Store PackageManager removal must stay disabled to protect local saves: {}",
            entry.display_name
        );
        if entry.can_uninstall {
            let lower = entry.display_name.to_ascii_lowercase();
            for tok in forbidden_actionable_tokens {
                assert!(
                    !lower.contains(tok),
                    "Protected driver/runtime/component '{}' must never be actionable!",
                    entry.display_name
                );
            }
            if let Some(ref loc) = entry.install_location {
                let loc_lower = loc.to_ascii_lowercase();
                assert!(
                    !loc_lower.contains(r"\windowsapps\") && !loc_lower.contains(r"\xboxgames\"),
                    "Store/Xbox package path '{}' must never be actionable!",
                    loc
                );
            }
        }
    }

    // 3. Explicit confirmation + cancellation leaves disposable file untouched
    let cancel_file = personal_root.join("cancel_keep.bin");
    let perm_file = personal_root.join("perm_delete_me.bin");
    let perm_folder = personal_root.join("perm_subfolder");
    fs::create_dir_all(&perm_folder).expect("mkdir perm_folder");
    fs::write(&cancel_file, vec![0x11u8; 64 * 1024]).expect("write cancel_file");
    fs::write(&perm_file, vec![0x22u8; 512 * 1024]).expect("write perm_file");
    fs::write(perm_folder.join("nested.bin"), vec![0x33u8; 256 * 1024]).expect("write nested");

    let cancel_insp = cleanup
        .inspect_manual_removal_targets(
            &target_vol.volume_id,
            &[cancel_file.display().to_string()],
            ManualRemovalMode::PermanentDelete,
        )
        .expect("inspect cancel target");
    assert_eq!(
        cancel_insp.removable_count, 1,
        "cancel_file should be eligible; excluded={:?}",
        cancel_insp.excluded_targets
    );
    cleanup.revoke_manual_sessions(Some(&cancel_insp.session_id), None);
    assert!(
        cleanup
            .execute_manual_delete(&cancel_insp.session_id)
            .is_err(),
        "revoked/cancelled confirmation must fail closed"
    );
    assert!(cancel_file.exists(), "cancelled file must survive intact");

    // 4. Scan #1 -> Persist baseline -> Deliberate Permanent Delete of file + subfolder -> Scan #2 -> Changes diff!
    let scan_vol_id = "mount:win-smoke-personal-fixture".to_string();
    let scan_vol_record = VolumeInfo {
        volume_id: scan_vol_id.clone(),
        stable_id_kind: StableIdKind::MountFallback,
        is_stable_id: false,
        drive_letter: None,
        mount_point: personal_root.display().to_string(),
        label: Some("SmokePersonalFixture".into()),
        display_name: "SmokePersonalFixture".into(),
        file_system: Some("NTFS".into()),
        drive_type: DriveType::Fixed,
        is_removable: false,
        status: VolumeStatus::Ready,
        capacity: None,
        caller_available_free_bytes: None,
        unavailable_reason: None,
        status_message: None,
        observed_at: "2026-12-23T12:00:00Z".into(),
        container_id: None,
        capacity_note: None,
        is_case_sensitive: Some(false),
    };
    let scan_1 = execute_volume_scan(
        ScanJobConfig {
            scan_id: "win-smoke-scan-1".into(),
            volume_id: scan_vol_id.clone(),
            mount_point: personal_root.clone(),
            is_removable: false,
            worker_threads_override: Some(2),
        },
        Arc::clone(&fs_reader),
        Arc::new(AtomicBool::new(false)),
        || None,
        |_| {},
    );
    assert_eq!(
        scan_1.summary.outcome,
        ScanOutcome::Completed,
        "scan_1 failed: {:?}",
        scan_1.summary.failure_reason
    );
    assert_eq!(scan_1.summary.files_count, 3);
    let tree_1 = scan_1.tree_index.expect("tree 1");
    let enc_1 = tree_1.encode_compressed_binary().expect("encode tree 1");
    let snap_1_id = db
        .with_conn(|conn| {
            volumes_repo::upsert_volumes(conn, std::slice::from_ref(&scan_vol_record))?;
            scans_repo::insert_scan_summary(conn, &scan_1.summary)?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                &scan_vol_id,
                &scan_1.summary.scan_id,
                &enc_1,
            )?;
            match snapshots_repo::try_save_snapshot_from_scan(
                conn,
                &scan_vol_id,
                &scan_1.summary.scan_id,
                Some("Before direct removal"),
                true,
                SnapshotCaptureMode::ManualBaseline,
            )? {
                SnapshotSaveOutcome::Saved(s) => Ok(s.snapshot_id),
                other => panic!("unexpected snapshot outcome: {other:?}"),
            }
        })
        .expect("persist scan 1");

    let del_insp = cleanup
        .inspect_manual_removal_targets(
            &target_vol.volume_id,
            &[
                perm_file.display().to_string(),
                perm_folder.display().to_string(),
            ],
            ManualRemovalMode::PermanentDelete,
        )
        .expect("inspect permanent delete targets");
    assert_eq!(del_insp.removable_count, 2);
    assert_eq!(del_insp.blocked_count, 0);
    let del_report = cleanup
        .execute_manual_delete(&del_insp.session_id)
        .expect("permanent delete succeeds via verified Win32 handles");
    assert_eq!(del_report.deleted_files_count, 2);
    assert_eq!(del_report.skipped_files_count, 0);
    assert!(!perm_file.exists());
    assert!(!perm_folder.exists());
    assert!(cancel_file.exists());

    let scan_2 = execute_volume_scan(
        ScanJobConfig {
            scan_id: "win-smoke-scan-2".into(),
            volume_id: scan_vol_id.clone(),
            mount_point: personal_root.clone(),
            is_removable: false,
            worker_threads_override: Some(2),
        },
        Arc::clone(&fs_reader),
        Arc::new(AtomicBool::new(false)),
        || None,
        |_| {},
    );
    assert_eq!(scan_2.summary.outcome, ScanOutcome::Completed);
    assert_eq!(scan_2.summary.files_count, 1);
    let tree_2 = scan_2.tree_index.expect("tree 2");
    let enc_2 = tree_2.encode_compressed_binary().expect("encode tree 2");
    let (s1, t1, s2) = db
        .with_conn(|conn| {
            scans_repo::insert_scan_summary(conn, &scan_2.summary)?;
            trees_repo::upsert_encoded_latest_scan_tree(
                conn,
                &scan_vol_id,
                &scan_2.summary.scan_id,
                &enc_2,
            )?;
            let s2 = match snapshots_repo::try_save_snapshot_from_scan(
                conn,
                &scan_vol_id,
                &scan_2.summary.scan_id,
                Some("After direct removal"),
                false,
                SnapshotCaptureMode::ManualSnapshot,
            )? {
                SnapshotSaveOutcome::Saved(s) => *s,
                other => panic!("unexpected snapshot 2 outcome: {other:?}"),
            };
            let s1 = snapshots_repo::get_snapshot_summary(conn, &scan_vol_id, &snap_1_id)?;
            let b1 = trees_repo::get_scan_tree_blob(conn, &scan_vol_id, &s1.scan_id)?
                .expect("snap 1 blob");
            Ok((s1, ScanTreeIndex::decode_binary(&b1)?, s2))
        })
        .expect("persist scan 2");
    let diff = compare_snapshot_trees(s1, &t1, s2, &tree_2).expect("diff before/after removal");
    assert!(
        diff.scanned_allocated_delta_bytes < 0,
        "Changes diff must report negative allocated delta after removal"
    );
}

#[test]
fn native_windows_ci_recycle_bin_junction_and_direct_app_uninstall() {
    let ci_strict = is_ci_environment();
    let tmp = disposable_fixture();
    let app_data_dir = tmp.path().join("gravity_ci_appdata");
    let backing_dir = tmp.path().join("disposable_subst_drive");
    fs::create_dir_all(app_data_dir.join("logs")).expect("mkdir logs");
    fs::create_dir_all(&backing_dir).expect("mkdir backing");

    let subst = match SubstGuard::create(&backing_dir) {
        Ok(g) => g,
        Err(err) => {
            if ci_strict {
                panic!("Mandatory CI test failed creating temporary subst drive: {err}");
            }
            eprintln!(
                "Skipping host subst/HKCU integration check in restricted local sandbox: {err}"
            );
            return;
        }
    };
    let subst_root = subst.root_path();

    // 1. Setup real NTFS junction inside a disposable portable folder -> C:\Windows\System32
    let portable_clean = subst_root.join("PortableTools").join("CleanTool");
    let portable_junc = subst_root.join("PortableTools").join("JunctionTool");
    fs::create_dir_all(&portable_clean).expect("mkdir CleanTool");
    fs::create_dir_all(&portable_junc).expect("mkdir JunctionTool");
    fs::write(portable_clean.join("CleanTool.exe"), b"MZ\x90\x00").expect("write CleanTool.exe");
    fs::write(portable_clean.join("data.bin"), vec![0x44u8; 64 * 1024]).expect("write data.bin");
    fs::write(portable_junc.join("JunctionTool.exe"), b"MZ\x90\x00")
        .expect("write JunctionTool.exe");
    let junc_link = portable_junc.join("link_to_sys");
    let mklink = Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junc_link.display().to_string(),
            r"C:\Windows\System32",
        ])
        .output();
    let _junc_guard = JunctionGuard {
        path: junc_link.clone(),
    };
    let junc_ok = mklink.as_ref().map(|o| o.status.success()).unwrap_or(false);
    if !junc_ok && ci_strict {
        panic!("Mandatory CI test failed creating NTFS junction: {mklink:?}");
    }

    let drives: Arc<dyn DriveProvider> = Arc::new(WindowsDriveProvider::new());
    let fs_reader: Arc<dyn FsEntryReader> = Arc::new(WindowsFsEntryReader::new());
    let fs_ops: Arc<dyn CleanupFsOps> = Arc::new(WindowsCleanupFs::new());
    let scanner = Arc::new(ScanCoordinator::new(Arc::clone(&fs_reader)));
    let db = Arc::new(Database::open(app_data_dir.join("gravity.db")).expect("open db"));
    let logger = Arc::new(BoundedLogger::new(app_data_dir.join("logs")).expect("logger"));
    let safety_env: Arc<dyn SafetyEnvironmentProvider> = Arc::new(WindowsSafetyEnvProvider::new());

    let cleanup = CleanupCoordinator::new(CleanupCoordinatorDeps {
        db: Arc::clone(&db),
        drives: Arc::clone(&drives),
        fs_reader: Arc::clone(&fs_reader),
        fs_ops: Arc::clone(&fs_ops),
        scanner: Arc::clone(&scanner),
        instance_guard: Arc::new(TestExclusiveInstance),
        app_local_data_dir: app_data_dir.clone(),
        logger: Arc::clone(&logger),
    });

    // When CARGO_TARGET_TMPDIR is on a real fixed host drive outside Users\ (e.g., D:\a\... on
    // GitHub Actions windows-latest), exercise real fixed-drive Recycle Bin behavior directly!
    if !is_under_users_profile(tmp.path()) {
        let fixed_rb_dir = tmp.path().join("fixed_recycle_check");
        fs::create_dir_all(&fixed_rb_dir).expect("mkdir fixed_rb_dir");
        let fixed_rb_file = fixed_rb_dir.join("ci_recycle_verify.bin");
        fs::write(&fixed_rb_file, vec![0x77u8; 32 * 1024]).expect("write fixed_rb_file");

        let mut env_with_rb = WindowsSafetyEnvProvider::new().snapshot();
        env_with_rb
            .current_user_approved_known_dirs
            .push(fixed_rb_dir.clone());
        cleanup.set_safety_env_provider(Arc::new(StaticSafetyEnvProvider::new(env_with_rb)));

        let fixed_vol = find_volume_for_path(drives.as_ref(), &fixed_rb_file);
        // Even in an approved root a fresh temporary file must stay protected.
        let recent_dir = fixed_rb_dir.join("tmp");
        fs::create_dir(&recent_dir).expect("create protected temp fixture");
        let recent_file = recent_dir.join("ci_recycle_verify.bin");
        fs::write(&recent_file, b"keep").expect("write recent file");
        let recent_insp = cleanup
            .inspect_manual_removal_targets(
                &fixed_vol.volume_id,
                &[recent_file.display().to_string()],
                ManualRemovalMode::RecycleBin,
            )
            .expect("inspect recent temp file");
        assert_eq!(recent_insp.removable_count, 0);
        assert!(recent_insp.session_id.is_empty());
        assert_eq!(
            fs::read(&recent_file).expect("read protected file"),
            b"keep"
        );

        let fixed_rb_insp = cleanup
            .inspect_manual_removal_targets(
                &fixed_vol.volume_id,
                &[fixed_rb_file.display().to_string()],
                ManualRemovalMode::RecycleBin,
            )
            .expect("inspect fixed-drive recycle file");
        assert_eq!(
            fixed_rb_insp.removable_count, 1,
            "fixed-drive recycle fixture excluded: {:?}",
            fixed_rb_insp.excluded_targets
        );
        let fixed_rb_report = cleanup
            .execute_manual_delete(&fixed_rb_insp.session_id)
            .expect("fixed-drive recycle returns structured report");
        if fixed_rb_report.deleted_files_count == 1 {
            // Layer 3 inside WindowsCleanupFs already verified IShellItem::$Recycle.Bin existence!
            assert!(!fixed_rb_file.exists());
            assert_eq!(fixed_rb_report.skipped_files_count, 0);
        } else {
            // If Recycle Bin is disabled in a headless runner, file MUST remain untouched (zero silent permanent delete)!
            assert_eq!(fixed_rb_report.deleted_files_count, 0);
            assert_eq!(fixed_rb_report.skipped_files_count, 1);
            assert_eq!(
                fixed_rb_report.item_outcomes[0].skip_reason,
                Some(DeleteItemSkipReason::RecycleBinUnavailable)
            );
            assert!(
                fixed_rb_file.exists(),
                "file must stay intact if fixed-drive Recycle Bin is unavailable"
            );
        }
    }

    cleanup.set_safety_env_provider(Arc::clone(&safety_env));
    let subst_vol = find_volume_for_path(drives.as_ref(), &subst_root);

    // 2. Verify junction-bearing folder is blocked from removal while clean standalone folder is eligible
    if junc_ok {
        let junc_insp = cleanup
            .inspect_manual_removal_targets(
                &subst_vol.volume_id,
                &[portable_junc.display().to_string()],
                ManualRemovalMode::PermanentDelete,
            )
            .expect("inspect junction folder");
        assert_eq!(junc_insp.removable_count, 0);
        assert_eq!(junc_insp.blocked_count, 1);
    }

    // 3. Verify Recycle Bin on `subst` drive refuses cleanly WITHOUT permanent deletion!
    let rb_insp = cleanup
        .inspect_manual_removal_targets(
            &subst_vol.volume_id,
            &[portable_clean.display().to_string()],
            ManualRemovalMode::RecycleBin,
        )
        .expect("inspect standalone portable folder for recycle");
    assert_eq!(rb_insp.removable_count, 1);
    let rb_report = cleanup
        .execute_manual_delete(&rb_insp.session_id)
        .expect("returns structured RecycleBinUnavailable report");
    assert_eq!(rb_report.deleted_files_count, 0);
    assert_eq!(rb_report.skipped_files_count, 1);
    assert_eq!(rb_report.recycle_bin_unavailable_paths.len(), 1);
    assert_eq!(
        rb_report.item_outcomes[0].skip_reason,
        Some(DeleteItemSkipReason::RecycleBinUnavailable)
    );
    assert!(
        portable_clean.exists(),
        "subst Recycle Bin refusal MUST leave folder untouched (never silent permanent delete!)"
    );

    // 4. Compile & register a disposable official vendor uninstaller inside <subst>:\Apps\OrbitCiFixtureApp
    //    (cleanly outside Temp), verify AppUninstallCoordinator executes it directly, removes HKCU key &
    //    payload, binds a fresh rescan, and removes the app from catalog!
    let unique_id = format!("OrbitCiFixtureApp_{}", std::process::id());
    // A GRAVITY-prefixed name is intentionally excluded by the self-uninstall guard.
    // Only a third-party fixture belongs in the positive uninstall flow.
    let display_name = format!("Orbit Sandbox Fixture App ({})", std::process::id());
    let app_install_dir = subst_root.join("Apps").join(&unique_id);
    fs::create_dir_all(&app_install_dir).expect("mkdir app_install_dir");
    let payload_path = app_install_dir.join("payload_8mb.bin");
    fs::write(&payload_path, vec![0x5Au8; 8 * 1024 * 1024]).expect("write 8 MiB payload");

    let uninst_exe = app_install_dir.join("uninstall.exe");
    let cs_path = tmp.path().join("ci_fixture_uninst.cs");
    let marker_path = tmp.path().join("ci_fixture_uninstalled.txt");
    let cs_src = format!(
        r#"using System;
using System.IO;
using Microsoft.Win32;
public static class CiFixtureUninstaller {{
    public static int Main(string[] args) {{
        string payload = @"{}";
        string marker = @"{}";
        string regSubKey = @"Software\Microsoft\Windows\CurrentVersion\Uninstall\{}";
        if (File.Exists(payload)) {{ File.Delete(payload); }}
        try {{ Registry.CurrentUser.DeleteSubKeyTree(regSubKey, false); }} catch {{}}
        File.WriteAllText(marker, "UNINSTALLED_OK");
        return 0;
    }}
}}"#,
        payload_path.display(),
        marker_path.display(),
        unique_id
    );
    fs::write(&cs_path, cs_src).expect("write cs source");

    let windir = std::env::var("WINDIR").unwrap_or_else(|_| r"C:\Windows".to_string());
    let csc64 = PathBuf::from(&windir).join(r"Microsoft.NET\Framework64\v4.0.30319\csc.exe");
    let csc = if csc64.exists() {
        csc64
    } else {
        PathBuf::from(&windir).join(r"Microsoft.NET\Framework\v4.0.30319\csc.exe")
    };
    let csc_out = Command::new(&csc)
        .args([
            "/nologo",
            "/target:winexe",
            &format!("/out:{}", uninst_exe.display()),
            &cs_path.display().to_string(),
        ])
        .output()
        .expect("invoke csc.exe");
    assert!(
        csc_out.status.success() && uninst_exe.exists(),
        "csc compile failed: {}",
        String::from_utf8_lossy(&csc_out.stderr)
    );

    let full_reg_key =
        format!(r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\{unique_id}");
    let _reg_guard = RegKeyGuard {
        key_path: full_reg_key.clone(),
    };
    let reg_add_status = Command::new("reg")
        .args([
            "add",
            &full_reg_key,
            "/v",
            "DisplayName",
            "/t",
            "REG_SZ",
            "/d",
            &display_name,
            "/f",
        ])
        .output();
    let reg_ok = reg_add_status
        .as_ref()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !reg_ok {
        if ci_strict {
            panic!("Mandatory CI test failed writing HKCU fixture key: {reg_add_status:?}");
        }
        eprintln!("Skipping HKCU registry direct-uninstall test in restricted local sandbox.");
        return;
    }

    for (val_name, val_data) in [
        ("Publisher", "Orbit Sandbox Fixture App".to_string()),
        ("DisplayVersion", "1.0.0".to_string()),
        ("InstallLocation", app_install_dir.display().to_string()),
        ("UninstallString", format!("\"{}\"", uninst_exe.display())),
    ] {
        let out = Command::new("reg")
            .args([
                "add",
                &full_reg_key,
                "/v",
                val_name,
                "/t",
                "REG_SZ",
                "/d",
                &val_data,
                "/f",
            ])
            .output()
            .expect("reg add");
        assert!(out.status.success(), "reg add {val_name} failed");
    }

    let apps = AppUninstallCoordinator::new(
        Arc::new(WindowsInstalledAppProvider::new()),
        Arc::clone(&drives),
        Arc::clone(&scanner),
        Arc::clone(&db),
        Arc::clone(&safety_env),
        app_data_dir,
        logger,
    );

    // Verify fixture appears with verified vendor uninstaller route
    let before_cat = apps.list_installed_apps().expect("list apps before");
    let fixture_entry = before_cat
        .entries
        .iter()
        .find(|e| e.display_name == display_name)
        .expect("disposable registered app must be discovered");
    assert!(fixture_entry.can_uninstall);
    assert_eq!(
        fixture_entry.route_kind,
        UninstallRouteKind::VerifiedVendorUninstaller
    );

    // Execute direct uninstall (NO Windows Settings!)
    let started = apps
        .start_uninstall_handoff(&fixture_entry.app_id)
        .expect("direct vendor uninstaller handoff must succeed");
    assert!(
        marker_path.exists(),
        "disposable uninstaller marker missing"
    );
    assert!(!payload_path.exists(), "8 MiB fixture payload still exists");
    assert_eq!(
        started.verification_state,
        UninstallCompletionVerification::NoLongerDetected
    );

    // Run fresh scan on subst drive, persist summary, bind rescan, and complete measurement!
    let post_scan = execute_volume_scan(
        ScanJobConfig {
            scan_id: "win-ci-post-uninstall-scan".into(),
            volume_id: subst_vol.volume_id.clone(),
            mount_point: subst_root.clone(),
            is_removable: false,
            worker_threads_override: Some(2),
        },
        Arc::clone(&fs_reader),
        Arc::new(AtomicBool::new(false)),
        || None,
        |_| {},
    );
    assert_eq!(post_scan.summary.outcome, ScanOutcome::Completed);
    db.with_conn(|conn| {
        volumes_repo::upsert_volumes(conn, std::slice::from_ref(&subst_vol))?;
        scans_repo::insert_scan_summary(conn, &post_scan.summary)
    })
    .expect("persist post-uninstall scan");

    apps.bind_uninstall_rescan(&started.session_id, &post_scan.summary.scan_id)
        .expect("bind fresh rescan");
    let measured = apps
        .complete_uninstall_measurement(
            &started.session_id,
            Some(&post_scan.summary.scan_id),
            Some("completed"),
            None,
        )
        .expect("complete uninstall measurement");
    assert!(
        matches!(
            measured.status,
            UninstallSessionStatus::Measured | UninstallSessionStatus::MeasurementIncomplete
        ),
        "unexpected post-uninstall measurement status: {:?}",
        measured.status
    );

    let after_cat = apps.list_installed_apps().expect("list apps after");
    assert!(
        !after_cat
            .entries
            .iter()
            .any(|e| e.display_name == display_name),
        "removed disposable app must disappear from Apps & games"
    );
}
