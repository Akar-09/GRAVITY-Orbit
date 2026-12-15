use std::ffi::OsString;
#[cfg(windows)]
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Instant;

use gravity_lib::platform::fs_reader::{
    DirReadError, FileAllocError, FileSizingStrategy, FsEntryReader, RawDirEntry, ScannedNodeKind,
};
use gravity_lib::scanner::{execute_volume_scan, ScanJobConfig};

struct HighFanoutSyntheticFsReader {
    root: PathBuf,
    top_dirs: Vec<OsString>,
    sub_dirs_per_top: Vec<OsString>,
    files_per_leaf: Vec<(OsString, u64)>,
}

impl HighFanoutSyntheticFsReader {
    fn new(top_dir_count: usize, sub_dirs: usize, files_per_leaf: usize) -> Self {
        let root = PathBuf::from(r"X:\");
        let top_dirs = (0..top_dir_count)
            .map(|i| OsString::from(format!("workspace_{i:03}")))
            .collect();
        let sub_dirs_per_top = (0..sub_dirs)
            .map(|j| OsString::from(format!("module_{j:03}")))
            .collect();
        // Mix file sizes so the top-200 min-heap in DirectFileCollector sees both insertions,
        // evictions, and fast rejections across 500 files per leaf directory.
        let files_per_leaf = (0..files_per_leaf)
            .map(|k| {
                let ext = match k % 5 {
                    0 => "rs",
                    1 => "log",
                    2 => "mp4",
                    3 => "zip",
                    _ => "json",
                };
                // First 200 fill the heap, remaining 300 include mostly small omitted files + occasional larger files
                let logical_bytes = if k < 200 {
                    ((k as u64) + 50) * 4096
                } else if k % 25 == 0 {
                    500 * 4096 + (k as u64) * 128
                } else {
                    1024 + (k as u64 % 2048)
                };
                (
                    OsString::from(format!("artifact_item_{k:04}.{ext}")),
                    logical_bytes,
                )
            })
            .collect();

        Self {
            root,
            top_dirs,
            sub_dirs_per_top,
            files_per_leaf,
        }
    }
}

impl FsEntryReader for HighFanoutSyntheticFsReader {
    fn query_cluster_bytes(&self, _mount_root: &Path) -> u64 {
        4096
    }

    fn verify_volume_mounted(&self, _mount_root: &Path, _expected_volume_id: &str) -> bool {
        true
    }

    fn read_directory(
        &self,
        dir: &Path,
        on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
    ) -> Result<(), DirReadError> {
        if dir == self.root {
            for name in &self.top_dirs {
                if !on_entry(RawDirEntry {
                    name: name.clone(),
                    kind: ScannedNodeKind::Directory,
                }) {
                    break;
                }
            }
            return Ok(());
        }

        let rel = match dir.strip_prefix(&self.root) {
            Ok(r) => r,
            Err(_) => return Ok(()),
        };
        let depth = rel.components().count();
        if depth == 1 {
            for name in &self.sub_dirs_per_top {
                if !on_entry(RawDirEntry {
                    name: name.clone(),
                    kind: ScannedNodeKind::Directory,
                }) {
                    break;
                }
            }
        } else if depth == 2 {
            for (name, logical_bytes) in &self.files_per_leaf {
                if !on_entry(RawDirEntry {
                    name: name.clone(),
                    kind: ScannedNodeKind::RegularFile {
                        logical_bytes: *logical_bytes,
                        sizing: FileSizingStrategy::ClusterAligned,
                    },
                }) {
                    break;
                }
            }
        }
        Ok(())
    }

    fn query_allocated_bytes(&self, _file_path: &Path) -> Result<u64, FileAllocError> {
        Ok(4096)
    }
}

fn median_f64(values: &mut [f64]) -> f64 {
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = values.len() / 2;
    if values.len() % 2 == 1 {
        values[mid]
    } else {
        (values[mid - 1] + values[mid]) / 2.0
    }
}

#[test]
#[ignore = "Release performance benchmark invoked explicitly during Phase 08 verification"]
fn bench_phase08_scanner_throughput() {
    // 1. Deterministic 150,000-file synthetic volume (20 top * 15 sub = 300 leaf dirs * 500 files/dir = 150,000 files)
    let reader: Arc<dyn FsEntryReader> = Arc::new(HighFanoutSyntheticFsReader::new(20, 15, 500));
    let mut synthetic_ms = Vec::new();
    let mut encode_ms = Vec::new();
    let mut total_files = 0u64;
    let mut total_folders = 0u64;
    let mut compressed_len = 0usize;

    for iter in 0..6 {
        let cfg = ScanJobConfig {
            scan_id: format!("bench-syn-{iter}"),
            volume_id: "vol-syn".into(),
            mount_point: PathBuf::from(r"X:\"),
            is_removable: false,
            worker_threads_override: Some(4),
        };
        let t0 = Instant::now();
        let out = execute_volume_scan(
            cfg,
            Arc::clone(&reader),
            Arc::new(AtomicBool::new(false)),
            || None,
            |_| {},
        );
        let elapsed_scan = t0.elapsed().as_secs_f64() * 1000.0;

        let tree = out.tree_index.expect("tree index built");
        let t1 = Instant::now();
        let encoded = tree.encode_compressed_binary().expect("encode tree");
        let elapsed_enc = t1.elapsed().as_secs_f64() * 1000.0;

        total_files = out.summary.files_count;
        total_folders = out.summary.folders_count;
        compressed_len = encoded.bytes.len();

        // Iter 0 is warm-up
        if iter > 0 {
            synthetic_ms.push(elapsed_scan);
            encode_ms.push(elapsed_enc);
        }
    }

    let med_scan_ms = median_f64(&mut synthetic_ms);
    let med_enc_ms = median_f64(&mut encode_ms);
    let syn_files_per_sec = (total_files as f64) / (med_scan_ms / 1000.0);

    println!(
        "BENCH_SYNTHETIC_150K: files={total_files} folders={total_folders} median_scan_ms={med_scan_ms:.2} files_per_sec={syn_files_per_sec:.0} median_encode_ms={med_enc_ms:.2} blob_bytes={compressed_len} runs_ms={synthetic_ms:?}"
    );

    // 2. Real NTFS directory walk via WindowsFsEntryReader on a 15,000-file temporary tree
    #[cfg(windows)]
    {
        struct UnconditionalMountFsReader(gravity_lib::platform::WindowsFsEntryReader);
        impl FsEntryReader for UnconditionalMountFsReader {
            fn query_cluster_bytes(&self, _mount_root: &Path) -> u64 {
                4096
            }
            fn verify_volume_mounted(&self, mount_root: &Path, _expected_volume_id: &str) -> bool {
                mount_root.exists()
            }
            fn read_directory(
                &self,
                dir: &Path,
                on_entry: &mut dyn FnMut(RawDirEntry) -> bool,
            ) -> Result<(), DirReadError> {
                self.0.read_directory(dir, on_entry)
            }
            fn query_allocated_bytes(&self, file_path: &Path) -> Result<u64, FileAllocError> {
                self.0.query_allocated_bytes(file_path)
            }
        }

        let tmp = tempfile::tempdir().expect("create temp ntfs bench dir");
        // 50 folders * 300 files = 15,000 real NTFS files (>200 per folder)
        for d in 0..50 {
            let sub = tmp.path().join(format!("dir_{d:03}"));
            fs::create_dir_all(&sub).expect("create bench subdir");
            for f in 0..300 {
                let fp = sub.join(format!("sample_{f:04}.log"));
                fs::write(&fp, b"gravity-ntfs-bench").expect("write bench file");
            }
        }

        let ntfs_reader: Arc<dyn FsEntryReader> = Arc::new(UnconditionalMountFsReader(
            gravity_lib::platform::WindowsFsEntryReader::new(),
        ));
        let mut ntfs_ms = Vec::new();
        let mut ntfs_files = 0u64;
        let mut ntfs_folders = 0u64;

        for iter in 0..4 {
            let cfg = ScanJobConfig {
                scan_id: format!("bench-ntfs-{iter}"),
                volume_id: "vol-ntfs".into(),
                mount_point: tmp.path().to_path_buf(),
                is_removable: false,
                worker_threads_override: Some(4),
            };
            let t0 = Instant::now();
            let out = execute_volume_scan(
                cfg,
                Arc::clone(&ntfs_reader),
                Arc::new(AtomicBool::new(false)),
                || None,
                |_| {},
            );
            let elapsed = t0.elapsed().as_secs_f64() * 1000.0;
            ntfs_files = out.summary.files_count;
            ntfs_folders = out.summary.folders_count;
            if iter > 0 {
                ntfs_ms.push(elapsed);
            }
        }

        let med_ntfs_ms = median_f64(&mut ntfs_ms);
        let ntfs_fps = (ntfs_files as f64) / (med_ntfs_ms / 1000.0);
        println!(
            "BENCH_NTFS_15K: files={ntfs_files} folders={ntfs_folders} median_scan_ms={med_ntfs_ms:.2} files_per_sec={ntfs_fps:.0} runs_ms={ntfs_ms:?}"
        );
    }
}
